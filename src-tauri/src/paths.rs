use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::Once;
use std::time::{Duration, SystemTime};

use tauri::Manager;

/// Resolved locations for bundled tools, models and per-user data.
///
/// Models can live in two places: the app bundle (development convenience and
/// the small built-in model) and the per-user data directory (downloaded
/// packs).  User data always wins so a downloaded upgrade can replace a
/// bundled copy without rebuilding the app.
#[derive(Clone, Debug)]
pub struct Paths {
    pub resource_dir: PathBuf,
    pub models_resource: PathBuf,
    pub models_data: PathBuf,
    pub logs_dir: PathBuf,
    pub temp_root: PathBuf,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub realesrgan: PathBuf,
    pub rife: PathBuf,
    pub coreml: Option<PathBuf>,
}

fn target_triple() -> &'static str {
    let triple = env!("TARGET_TRIPLE");
    if triple.is_empty() {
        "unknown"
    } else {
        triple
    }
}

fn sidecar_path(app: &tauri::AppHandle, name: &str) -> PathBuf {
    let triple = target_triple();
    let exe_suffix = std::env::consts::EXE_SUFFIX;
    let with_triple = format!("{name}-{triple}{exe_suffix}");
    let plain = format!("{name}{exe_suffix}");

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // Production: external binaries sit next to the main executable.
            candidates.push(dir.join(&plain));
            candidates.push(dir.join(&with_triple));
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest.join("binaries").join(&with_triple));
    candidates.push(manifest.join("binaries").join(&plain));
    if let Ok(resource_dir) = app.path().resource_dir() {
        candidates.push(resource_dir.join(&plain));
        candidates.push(resource_dir.join(&with_triple));
    }

    candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| candidates[0].clone())
}

fn first_existing(candidates: &[PathBuf]) -> PathBuf {
    candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| candidates[0].clone())
}

/// Remove temp directories left behind by a crash, force-quit or an older
/// build that only cleaned up after successful jobs.  Entries are judged by
/// their modification time, so a job that is still running is never touched.
fn prune_stale_dirs(root: &Path, max_age: Duration) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_dir() {
            continue;
        }
        let stale = metadata
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .map(|age| age > max_age)
            .unwrap_or(false);
        if stale {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// Windows sidecars (notably the OpenMP runtime shipped with Real-ESRGAN)
/// live in the resource directory.  Prepend the relevant folders to PATH so
/// every child process can find them without copying DLLs next to the exe.
#[cfg(windows)]
fn extend_windows_path(resource_dir: &Path) {
    static ONCE: Once = Once::new();
    let resource_dir = resource_dir.to_path_buf();
    ONCE.call_once(move || {
        let mut dirs: Vec<PathBuf> = vec![
            resource_dir.clone(),
            resource_dir.join("resources"),
            resource_dir.join("resources").join("win"),
        ];
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                dirs.push(dir.to_path_buf());
            }
        }
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        if let Ok(joined) = std::env::join_paths(dirs) {
            std::env::set_var("PATH", joined);
        }
    });
}

#[cfg(not(windows))]
fn extend_windows_path(_resource_dir: &Path) {}

impl Paths {
    pub fn resolve(app: &tauri::AppHandle) -> Result<Self, String> {
        let resource_dir = app
            .path()
            .resource_dir()
            .map_err(|e| format!("resource dir: {e}"))?;
        extend_windows_path(&resource_dir);
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        let models_resource = first_existing(&[
            resource_dir.join("resources").join("models"),
            resource_dir.join("models"),
            manifest.join("resources").join("models"),
        ]);

        let models_data = app
            .path()
            .app_data_dir()
            .map_err(|e| format!("data dir: {e}"))?
            .join("models");
        let logs_dir = app
            .path()
            .app_log_dir()
            .map_err(|e| format!("log dir: {e}"))?;
        let temp_root = app
            .path()
            .app_cache_dir()
            .map_err(|e| format!("cache dir: {e}"))?
            .join("jobs");
        for dir in [&models_data, &logs_dir, &temp_root] {
            let _ = std::fs::create_dir_all(dir);
        }
        // Reclaim space from jobs and previews that never finished (for
        // example because the app was force-quit mid-run).
        const STALE_AGE: Duration = Duration::from_secs(24 * 60 * 60);
        prune_stale_dirs(&temp_root, STALE_AGE);
        if let Some(cache_root) = temp_root.parent() {
            prune_stale_dirs(&cache_root.join("preview"), STALE_AGE);
        }

        let coreml = if cfg!(target_os = "macos") {
            Some(sidecar_path(app, "videosr-coreml"))
        } else {
            None
        };

        Ok(Self {
            resource_dir,
            models_resource,
            models_data,
            logs_dir,
            temp_root,
            ffmpeg: sidecar_path(app, "ffmpeg"),
            ffprobe: sidecar_path(app, "ffprobe"),
            realesrgan: sidecar_path(app, "realesrgan-ncnn-vulkan"),
            rife: sidecar_path(app, "rife-ncnn-vulkan"),
            coreml,
        })
    }

    pub fn manifest_path(&self) -> PathBuf {
        first_existing(&[
            self.resource_dir.join("resources").join("models.json"),
            self.resource_dir.join("models.json"),
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("resources")
                .join("models.json"),
        ])
    }

    /// Look up a file inside a model, preferring the downloaded copy.
    pub fn model_file(&self, model_id: &str, relative: &str) -> Option<PathBuf> {
        let data = self.models_data.join(model_id).join(relative);
        if data.exists() {
            return Some(data);
        }
        let resource = self.models_resource.join(model_id).join(relative);
        if resource.exists() {
            return Some(resource);
        }
        None
    }

    /// Look up a directory inside a model (for example the ncnn model folder).
    pub fn model_dir(&self, model_id: &str, relative: &str) -> Option<PathBuf> {
        let data = self.models_data.join(model_id).join(relative);
        if data.is_dir() {
            return Some(data);
        }
        let resource = self.models_resource.join(model_id).join(relative);
        if resource.is_dir() {
            return Some(resource);
        }
        None
    }

    /// Root directory of a model for size accounting and deletion.
    pub fn model_root(&self, model_id: &str) -> Option<PathBuf> {
        let data = self.models_data.join(model_id);
        if data.exists() {
            return Some(data);
        }
        let resource = self.models_resource.join(model_id);
        if resource.exists() {
            return Some(resource);
        }
        None
    }

    pub fn job_temp(&self, job_id: &str) -> Result<PathBuf, String> {
        let dir = self.temp_root.join(sanitize_job_id(job_id));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("clean temp: {e}"))?;
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("create temp: {e}"))?;
        Ok(dir)
    }

    pub fn log_path(&self, job_id: &str) -> PathBuf {
        self.logs_dir
            .join(format!("job-{}.log", sanitize_job_id(job_id)))
    }

    pub fn preview_temp(&self) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        self.temp_root
            .parent()
            .unwrap_or(&self.temp_root)
            .join("preview")
            .join(format!("p{stamp}"))
    }

    pub fn has_ffmpeg(&self) -> bool {
        self.ffmpeg.exists()
    }

    pub fn has_ffprobe(&self) -> bool {
        self.ffprobe.exists()
    }

    pub fn has_realesrgan(&self) -> bool {
        self.realesrgan.exists()
    }

    pub fn has_rife(&self) -> bool {
        self.rife.exists()
    }

    pub fn has_coreml(&self) -> bool {
        self.coreml.as_ref().map(|p| p.exists()).unwrap_or(false)
    }
}

/// Keep job ids from escaping the temp/log directories.
pub(crate) fn sanitize_job_id(job_id: &str) -> String {
    let safe: String = job_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        "job".to_string()
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    use super::sanitize_job_id;

    #[test]
    fn keeps_safe_ids_unchanged() {
        assert_eq!(sanitize_job_id("job-2024_01"), "job-2024_01");
    }

    #[test]
    fn replaces_path_separators_and_spaces() {
        assert_eq!(sanitize_job_id("../a/b c"), "___a_b_c");
        assert_eq!(sanitize_job_id("C:\\temp\\x"), "C__temp_x");
    }

    #[test]
    fn falls_back_for_empty_ids() {
        assert_eq!(sanitize_job_id(""), "job");
        assert_eq!(sanitize_job_id("视频"), "__");
    }
}
