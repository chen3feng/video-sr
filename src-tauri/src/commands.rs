use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::config;
use crate::gpu;
use crate::model_registry;
use crate::models;
use crate::paths::Paths;
use crate::pipeline::{self, JobContext};
use crate::preview;
use crate::procutil;
use crate::state::AppState;
use crate::types::{
    BatchSummary, EnvInfo, GpuInfo, JobError, JobSpec, ModelError, ModelInfo, ModelInstalled,
    ModelManifest, Preset, Settings, VideoInfo,
};

#[tauri::command]
pub fn cmd_check_environment(app: AppHandle) -> Result<EnvInfo, String> {
    let paths = Paths::resolve(&app)?;
    let mut warnings = Vec::new();
    if !paths.has_ffmpeg() {
        warnings.push("env.ffmpegMissing".to_string());
    }
    if !paths.has_ffprobe() {
        warnings.push("env.ffprobeMissing".to_string());
    }
    if !paths.has_realesrgan() {
        warnings.push("env.realesrganMissing".to_string());
    }
    if !paths.has_rife() {
        warnings.push("env.rifeMissing".to_string());
    }
    if cfg!(target_os = "macos") && !paths.has_coreml() {
        warnings.push("env.coremlMissing".to_string());
    }
    let default_engine = if cfg!(target_os = "macos") && paths.has_coreml() {
        "coreml"
    } else {
        "ncnn"
    };
    Ok(EnvInfo {
        platform: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        ffmpeg: paths.has_ffmpeg(),
        ffprobe: paths.has_ffprobe(),
        realesrgan: paths.has_realesrgan(),
        rife: paths.has_rife(),
        coreml: paths.has_coreml(),
        models_root: paths.models_resource.to_string_lossy().to_string(),
        data_root: paths.models_data.to_string_lossy().to_string(),
        logs_dir: paths.logs_dir.to_string_lossy().to_string(),
        default_engine: default_engine.to_string(),
        warnings,
    })
}

#[tauri::command]
pub fn cmd_list_models(app: AppHandle) -> Result<Vec<ModelInfo>, String> {
    let paths = Paths::resolve(&app)?;
    let mut result = Vec::new();
    for def in model_registry::MODELS {
        let engine_support = model_registry::engine_support(def);
        // Models that cannot run on this platform (for example a CoreML-only
        // model on Windows) are hidden instead of showing an unusable card.
        if engine_support.is_empty() {
            continue;
        }
        let (coreml, ncnn, installed) = model_registry::installed(&paths, def);
        let size = paths
            .model_root(def.id)
            .map(|p| model_registry::dir_size(&p))
            .unwrap_or(0);
        let bundled = paths.models_resource.join(def.id).exists();
        let data_installed = paths.models_data.join(def.id).exists();
        result.push(ModelInfo {
            id: def.id.to_string(),
            title_zh: def.title_zh.to_string(),
            title_en: def.title_en.to_string(),
            desc_zh: def.desc_zh.to_string(),
            desc_en: def.desc_en.to_string(),
            kind: def.kind.to_string(),
            scales: def.scales.to_vec(),
            license: def.license.to_string(),
            homepage: def.homepage.to_string(),
            size_bytes: size,
            installed,
            bundled,
            data_installed,
            coreml_installed: coreml,
            ncnn_installed: ncnn,
            engine_support,
            recommended: def.recommended,
            coreml_tile: def.coreml_tile,
        });
    }
    Ok(result)
}

#[tauri::command]
pub fn cmd_model_manifest(app: AppHandle) -> Result<ModelManifest, String> {
    let paths = Paths::resolve(&app)?;
    Ok(models::load_manifest(&paths))
}

#[tauri::command]
pub fn cmd_download_model(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    {
        let mut downloads = state.downloads.lock().unwrap();
        if !downloads.insert(id.clone()) {
            return Err("model.downloadInProgress".into());
        }
    }
    let paths = match Paths::resolve(&app) {
        Ok(paths) => paths,
        Err(e) => {
            state.downloads.lock().unwrap().remove(&id);
            return Err(e);
        }
    };
    let app_for_thread = app.clone();
    let id_for_thread = id.clone();
    std::thread::spawn(move || {
        let result = models::download_model(&app_for_thread, &paths, &id_for_thread);
        match result {
            Ok(()) => {
                let _ = app_for_thread.emit(
                    "model-installed",
                    ModelInstalled {
                        id: id_for_thread.clone(),
                    },
                );
            }
            Err(error) => {
                let (key, params) = split_model_error(&error);
                let _ = app_for_thread.emit(
                    "model-error",
                    ModelError {
                        id: id_for_thread.clone(),
                        key,
                        params,
                    },
                );
            }
        }
        if let Some(state) = app_for_thread.try_state::<AppState>() {
            state.downloads.lock().unwrap().remove(&id_for_thread);
        }
    });
    Ok(())
}

fn split_model_error(error: &str) -> (String, serde_json::Value) {
    if error.starts_with("model.") && !error.contains(' ') {
        (error.to_string(), json!({}))
    } else {
        ("model.downloadFailed".into(), json!({ "detail": error }))
    }
}

#[tauri::command]
pub fn cmd_delete_model(app: AppHandle, id: String) -> Result<(), String> {
    let paths = Paths::resolve(&app)?;
    models::delete_model(&paths, &id)
}

#[tauri::command]
pub fn cmd_list_gpus(app: AppHandle) -> Result<GpuInfo, String> {
    let paths = Paths::resolve(&app)?;
    Ok(gpu::detect(&paths))
}

#[tauri::command]
pub async fn cmd_probe_video(app: AppHandle, input: String) -> Result<VideoInfo, String> {
    tauri::async_runtime::spawn_blocking(move || preview::video_info(&app, &input))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn cmd_preview_upscaled(
    app: AppHandle,
    input: String,
    time: f64,
    settings: Settings,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        preview::upscaled_frame(&app, &input, time, settings)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn cmd_start_batch(
    app: AppHandle,
    state: State<'_, AppState>,
    jobs: Vec<JobSpec>,
    settings: Settings,
) -> Result<usize, String> {
    if jobs.is_empty() {
        return Err("error.noJobs".into());
    }
    if state
        .batch
        .running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("error.batchRunning".into());
    }
    state.batch.control.reset();

    let paths = match Paths::resolve(&app) {
        Ok(paths) => paths,
        Err(e) => {
            state.batch.running.store(false, Ordering::SeqCst);
            return Err(e);
        }
    };
    let settings = settings.normalized();

    let mut seen: HashSet<String> = HashSet::new();
    let mut prepared: Vec<JobSpec> = Vec::with_capacity(jobs.len());
    for mut job in jobs {
        if job.id.trim().is_empty() || !seen.insert(job.id.clone()) {
            job.id = state.batch.new_job_id();
            seen.insert(job.id.clone());
        }
        prepared.push(job);
    }
    let total = prepared.len();

    let batch = Arc::clone(&state.batch);
    let app_for_thread = app.clone();
    let settings_for_thread = settings;
    std::thread::spawn(move || {
        let started = Instant::now();
        let mut done = 0usize;
        let mut failed = 0usize;
        let mut cancelled = false;

        for job in prepared {
            if batch.control.is_cancelled() {
                cancelled = true;
                break;
            }
            let job_id = job.id.clone();
            let input = job.input.clone();
            let _ = app_for_thread.emit("job-started", json!({ "jobId": job_id, "input": input }));
            let temp = match paths.job_temp(&job_id) {
                Ok(temp) => temp,
                Err(e) => {
                    failed += 1;
                    let _ = app_for_thread.emit(
                        "job-error",
                        JobError {
                            job_id,
                            key: "error.tempDir".into(),
                            params: json!({ "detail": e }),
                            log_tail: None,
                            cancelled: false,
                        },
                    );
                    continue;
                }
            };
            let ctx = JobContext {
                app: app_for_thread.clone(),
                paths: paths.clone(),
                settings: settings_for_thread.clone(),
                job,
                control: Arc::clone(&batch.control),
                job_id: job_id.clone(),
                log_path: paths.log_path(&job_id),
                temp,
                started: Instant::now(),
            };
            match pipeline::run_job(&ctx) {
                Ok(info) => {
                    done += 1;
                    let _ = app_for_thread.emit("job-done", info);
                }
                Err(error) => {
                    let was_cancelled = error.cancelled;
                    if was_cancelled {
                        cancelled = true;
                    } else {
                        failed += 1;
                    }
                    let _ = app_for_thread.emit(
                        "job-error",
                        JobError {
                            job_id,
                            key: error.key,
                            params: error.params,
                            log_tail: error.log_tail,
                            cancelled: was_cancelled,
                        },
                    );
                    if was_cancelled {
                        break;
                    }
                }
            }
            if batch.control.is_cancelled() {
                cancelled = true;
                break;
            }
        }

        batch.running.store(false, Ordering::SeqCst);
        let _ = app_for_thread.emit(
            "batch-done",
            BatchSummary {
                total,
                done,
                failed,
                cancelled,
                elapsed_ms: started.elapsed().as_millis() as u64,
            },
        );
    });

    Ok(total)
}

#[tauri::command]
pub fn cmd_cancel_batch(state: State<'_, AppState>) -> Result<(), String> {
    state.batch.control.cancel();
    Ok(())
}

#[tauri::command]
pub fn cmd_load_settings(app: AppHandle) -> Result<Settings, String> {
    Ok(config::load(&app).settings)
}

#[tauri::command]
pub fn cmd_save_settings(app: AppHandle, settings: Settings) -> Result<(), String> {
    let mut config = config::load(&app);
    config.settings = settings.normalized();
    config::save(&app, &config)
}

#[tauri::command]
pub fn cmd_load_presets(app: AppHandle) -> Result<Vec<Preset>, String> {
    let config = config::load(&app);
    Ok(config::all_presets(&config))
}

#[tauri::command]
pub fn cmd_save_presets(app: AppHandle, presets: Vec<Preset>) -> Result<(), String> {
    let mut config = config::load(&app);
    config.presets = presets.into_iter().filter(|p| !p.builtin).collect();
    config::save(&app, &config)
}

#[tauri::command]
pub fn cmd_read_log(app: AppHandle, job_id: String) -> Result<String, String> {
    let paths = Paths::resolve(&app)?;
    Ok(procutil::tail_file(&paths.log_path(&job_id), 20000).unwrap_or_default())
}

#[tauri::command]
pub fn cmd_open_logs(app: AppHandle) -> Result<(), String> {
    let paths = Paths::resolve(&app)?;
    procutil::open_external(&paths.logs_dir.to_string_lossy())
}

#[tauri::command]
pub fn cmd_open_path(path: String) -> Result<(), String> {
    if !Path::new(&path).exists() {
        return Err("error.pathMissing".into());
    }
    procutil::open_external(&path)
}

#[tauri::command]
pub fn cmd_open_url(url: String) -> Result<(), String> {
    procutil::open_external(&url)
}

#[tauri::command]
pub fn cmd_pick_video_files(title: String) -> Result<Vec<String>, String> {
    let files = rfd::FileDialog::new()
        .set_title(title)
        .add_filter(
            "Video",
            &[
                "mp4", "mkv", "mov", "avi", "webm", "m4v", "ts", "mts", "m2ts", "flv", "wmv",
                "mpg", "mpeg",
            ],
        )
        .pick_files()
        .unwrap_or_default();
    Ok(files
        .into_iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect())
}

#[tauri::command]
pub fn cmd_pick_directory(title: String) -> Result<Option<String>, String> {
    let path = rfd::FileDialog::new().set_title(title).pick_folder();
    Ok(path.map(|p| p.to_string_lossy().to_string()))
}

#[tauri::command]
pub fn cmd_pick_save_file(title: String, default_name: String) -> Result<Option<String>, String> {
    let mut dialog = rfd::FileDialog::new().set_title(title);
    if !default_name.is_empty() {
        dialog = dialog.set_file_name(default_name);
    }
    let path = dialog.add_filter("MP4", &["mp4"]).save_file();
    Ok(path.map(|p| p.to_string_lossy().to_string()))
}

#[cfg(test)]
mod tests {
    use super::split_model_error;

    #[test]
    fn locale_keys_pass_through_unchanged() {
        let (key, params) = split_model_error("model.noBaseUrl");
        assert_eq!(key, "model.noBaseUrl");
        assert_eq!(params, serde_json::json!({}));
    }

    #[test]
    fn technical_errors_become_a_generic_key_with_detail() {
        let (key, params) = split_model_error("HTTP 404 for https://example.com/a.zip");
        assert_eq!(key, "model.downloadFailed");
        assert_eq!(params["detail"], "HTTP 404 for https://example.com/a.zip");
    }

    #[test]
    fn sentences_that_start_with_model_are_not_treated_as_keys() {
        let (key, params) = split_model_error("model file is corrupt");
        assert_eq!(key, "model.downloadFailed");
        assert!(params["detail"].is_string());
    }
}
