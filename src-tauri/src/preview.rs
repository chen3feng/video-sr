use std::path::Path;
use std::time::Duration;

use base64::Engine;
use tauri::AppHandle;

use crate::model_registry::{self, ncnn_model_name};
use crate::paths::Paths;
use crate::pipeline::probe;
use crate::procutil::{path_string, run_capture_timeout};
use crate::types::{Settings, VideoInfo};

fn error_with_detail(key: &str, detail: impl std::fmt::Display) -> String {
    format!("{key}|{detail}")
}

pub fn video_info(app: &AppHandle, input: &str) -> Result<VideoInfo, String> {
    let paths = Paths::resolve(app)?;
    probe::video_info(&paths, Path::new(input)).map_err(|e| error_with_detail(&e.key, e.params))
}

pub fn upscaled_frame(
    app: &AppHandle,
    input: &str,
    time: f64,
    settings: Settings,
) -> Result<String, String> {
    let paths = Paths::resolve(app)?;
    let settings = settings.normalized();
    let temp = paths.preview_temp();
    std::fs::create_dir_all(&temp).map_err(|e| format!("error.previewFailed|{e}"))?;

    let result = upscaled_frame_inner(&paths, input, time, &settings, &temp);
    let _ = std::fs::remove_dir_all(&temp);
    result
}

fn upscaled_frame_inner(
    paths: &Paths,
    input: &str,
    time: f64,
    settings: &Settings,
    temp: &Path,
) -> Result<String, String> {
    let in_png = temp.join("in.png");
    probe::extract_frame(paths, Path::new(input), time, 720, &in_png)
        .map_err(|e| error_with_detail(&e.key, e.params))?;

    let mut out_png = in_png.clone();
    let mut real_scale = 1u8;

    if settings.scale > 1 {
        let def = model_registry::find(&settings.model)
            .ok_or_else(|| error_with_detail("error.modelUnknown", &settings.model))?;
        let (coreml_ok, ncnn_ok, _) = model_registry::installed(paths, def);
        let engine = model_registry::select_engine(
            coreml_ok,
            ncnn_ok,
            &settings.engine,
            settings.scale,
            def.ncnn_native_scale,
        )
        .map_err(|key| error_with_detail(key, def.id))?;

        out_png = temp.join("up.png");
        real_scale = if engine == "coreml" {
            let sidecar = paths
                .coreml
                .as_ref()
                .filter(|p| p.exists())
                .ok_or_else(|| error_with_detail("error.coremlUnavailable", ""))?;
            let coreml_dir = def
                .coreml_dir
                .ok_or_else(|| error_with_detail("error.coremlModelMissing", def.id))?;
            let model_path = paths
                .model_file(def.id, coreml_dir)
                .ok_or_else(|| error_with_detail("error.coremlModelMissing", def.id))?;
            let args = vec![
                "--input".to_string(),
                path_string(&in_png),
                "--output".to_string(),
                path_string(&out_png),
                "--model".to_string(),
                path_string(&model_path),
                "--compute".to_string(),
                settings.coreml_compute.clone(),
            ];
            let out = run_capture_timeout(sidecar, &args, Duration::from_secs(120))
                .map_err(|e| error_with_detail("error.previewFailed", e))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return Err(error_with_detail(
                    "error.previewFailed",
                    stderr.chars().take(1000).collect::<String>(),
                ));
            }
            4u8
        } else {
            let ncnn_dir = def
                .ncnn_dir
                .ok_or_else(|| error_with_detail("error.ncnnModelMissing", def.id))?;
            let model_dir = paths
                .model_dir(def.id, ncnn_dir)
                .ok_or_else(|| error_with_detail("error.ncnnModelMissing", def.id))?;
            let model_name = ncnn_model_name(def, settings.scale)
                .ok_or_else(|| error_with_detail("error.ncnnModelMissing", def.id))?;
            let real_scale = if def.ncnn_native_scale == 0 {
                settings.scale
            } else {
                def.ncnn_native_scale
            };
            let args = vec![
                "-i".to_string(),
                path_string(&in_png),
                "-o".to_string(),
                path_string(&out_png),
                "-m".to_string(),
                path_string(&model_dir),
                "-n".to_string(),
                model_name,
                "-s".to_string(),
                real_scale.to_string(),
                "-f".to_string(),
                "png".to_string(),
                "-j".to_string(),
                "2:2:2".to_string(),
            ];
            let out = run_capture_timeout(&paths.realesrgan, &args, Duration::from_secs(180))
                .map_err(|e| error_with_detail("error.previewFailed", e))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return Err(error_with_detail(
                    "error.previewFailed",
                    stderr.chars().take(1000).collect::<String>(),
                ));
            }
            real_scale
        };
    }

    let mut filters: Vec<String> = Vec::new();
    if real_scale != settings.scale {
        filters.push(crate::pipeline::resize_filter(settings.scale, real_scale));
    }
    if let Some(detail) = crate::pipeline::detail_filter(settings.detail) {
        filters.push(detail);
    }
    if filters.is_empty() {
        return read_png_base64(&out_png);
    }

    let final_png = temp.join("final.png");
    let args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-y".to_string(),
        "-i".to_string(),
        path_string(&out_png),
        "-vf".to_string(),
        filters.join(","),
        path_string(&final_png),
    ];
    let out = run_capture_timeout(&paths.ffmpeg, &args, Duration::from_secs(60))
        .map_err(|e| error_with_detail("error.previewFailed", e))?;
    if !out.status.success() {
        return Err(error_with_detail(
            "error.previewFailed",
            String::from_utf8_lossy(&out.stderr),
        ));
    }
    read_png_base64(&final_png)
}

fn read_png_base64(path: &Path) -> Result<String, String> {
    let data = std::fs::read(path).map_err(|e| format!("error.previewFailed|{e}"))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(data);
    Ok(format!("data:image/png;base64,{b64}"))
}
