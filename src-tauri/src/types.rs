use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Everything the pipeline needs for one export.  Field names are camelCase
/// on the wire so the frontend can use plain JavaScript objects.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub model: String,
    pub scale: u8,
    /// auto | coreml | ncnn
    pub engine: String,
    /// 1 = keep the source frame rate, 2/3/4 = interpolate.
    pub interp: u8,
    pub stabilize: bool,
    /// vidstab smoothing radius (1..=30).
    pub smooth: u8,
    /// x264 CRF (0..=51); 16 is the original app's default.
    pub crf: u8,
    /// Post-upscale detail/texture strength (0..=100).  0 disables the filter.
    pub detail: u8,
    /// -1 = automatic, otherwise an ncnn GPU index.
    pub gpu_id: i32,
    pub output_dir: Option<String>,
    /// Optional template; supports {name} {scale} {interp} {model} {crf}.
    pub filename_pattern: String,
    pub keep_temp: bool,
    /// auto | ane | gpu | cpu (CoreML only).
    pub coreml_compute: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: "realesrgan-x4plus".into(),
            scale: 2,
            engine: "auto".into(),
            interp: 1,
            stabilize: false,
            smooth: 10,
            crf: 16,
            detail: 25,
            gpu_id: -1,
            output_dir: None,
            filename_pattern: String::new(),
            keep_temp: false,
            coreml_compute: "ane".into(),
        }
    }
}

impl Settings {
    pub fn normalized(mut self) -> Self {
        self.scale = self.scale.clamp(1, 4);
        self.interp = self.interp.clamp(1, 4);
        self.smooth = self.smooth.clamp(1, 30);
        self.crf = self.crf.min(51);
        self.detail = self.detail.min(100);
        if !matches!(self.engine.as_str(), "auto" | "coreml" | "ncnn") {
            self.engine = "auto".into();
        }
        if !matches!(self.coreml_compute.as_str(), "auto" | "ane" | "gpu" | "cpu") {
            self.coreml_compute = "ane".into();
        }
        self
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    /// Set for built-in presets; the frontend translates this instead of `name`.
    pub name_key: Option<String>,
    pub builtin: bool,
    pub settings: Settings,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSpec {
    pub id: String,
    pub input: String,
    pub output: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub job_id: String,
    pub stage: String,
    pub percent: f32,
    pub message_key: String,
    pub message_params: serde_json::Value,
    pub frame: Option<u64>,
    pub total: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobDone {
    pub job_id: String,
    pub output: String,
    pub elapsed_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: String,
    pub frames: u64,
    pub timings: HashMap<String, u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobError {
    pub job_id: String,
    pub key: String,
    pub params: serde_json::Value,
    pub log_tail: Option<String>,
    pub cancelled: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchSummary {
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub fps: String,
    pub fps_value: f64,
    pub duration: f64,
    pub thumbnail: String,
    pub codec: String,
    pub audio: bool,
    pub frames: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Gpu {
    pub id: i32,
    pub name: String,
    pub discrete: bool,
    pub backend: String,
    pub memory_mb: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuInfo {
    pub gpus: Vec<Gpu>,
    pub preferred: i32,
    pub backend: String,
    pub missing: bool,
    pub no_driver: bool,
    pub fallback: bool,
    pub message: Option<String>,
}

impl Default for GpuInfo {
    fn default() -> Self {
        Self {
            gpus: Vec::new(),
            preferred: -1,
            backend: "ncnn".into(),
            missing: true,
            no_driver: true,
            fallback: true,
            message: Some("gpu.noGpu".into()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub title_zh: String,
    pub title_en: String,
    pub desc_zh: String,
    pub desc_en: String,
    pub kind: String,
    pub scales: Vec<u8>,
    pub license: String,
    pub homepage: String,
    pub size_bytes: u64,
    pub installed: bool,
    pub bundled: bool,
    pub data_installed: bool,
    pub coreml_installed: bool,
    pub ncnn_installed: bool,
    pub engine_support: Vec<String>,
    pub recommended: bool,
    pub coreml_tile: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvInfo {
    pub platform: String,
    pub arch: String,
    pub ffmpeg: bool,
    pub ffprobe: bool,
    pub realesrgan: bool,
    pub rife: bool,
    pub coreml: bool,
    pub models_root: String,
    pub data_root: String,
    pub logs_dir: String,
    pub default_engine: String,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFile {
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub zip: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestModel {
    pub id: String,
    /// platform key ("macos-arm64", "windows-x64", ...) -> files
    pub files: HashMap<String, Vec<ManifestFile>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelManifest {
    pub version: u32,
    pub base_url: String,
    pub models: Vec<ManifestModel>,
}

impl Default for ModelManifest {
    fn default() -> Self {
        Self {
            version: 1,
            base_url: String::new(),
            models: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    pub id: String,
    pub percent: f32,
    pub file: String,
    pub downloaded: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInstalled {
    pub id: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelError {
    pub id: String,
    pub key: String,
    pub params: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_valid_pipeline_settings() {
        let settings = Settings::default();
        assert_eq!(settings.model, "realesrgan-x4plus");
        assert_eq!(settings.scale, 2);
        assert_eq!(settings.interp, 1);
        assert_eq!(settings.crf, 16);
        assert_eq!(settings.detail, 25);
        assert_eq!(settings.gpu_id, -1);
        assert_eq!(settings.coreml_compute, "ane");
        assert_eq!(settings.normalized().engine, "auto");
    }

    #[test]
    fn normalized_clamps_numeric_ranges() {
        let settings = Settings {
            scale: 9,
            interp: 0,
            smooth: 99,
            crf: 200,
            detail: 200,
            ..Settings::default()
        }
        .normalized();
        assert_eq!(settings.scale, 4);
        assert_eq!(settings.interp, 1);
        assert_eq!(settings.smooth, 30);
        assert_eq!(settings.crf, 51);
        assert_eq!(settings.detail, 100);
    }

    #[test]
    fn normalized_keeps_lower_bounds() {
        let settings = Settings {
            scale: 0,
            interp: 1,
            smooth: 0,
            crf: 0,
            ..Settings::default()
        }
        .normalized();
        assert_eq!(settings.scale, 1);
        assert_eq!(settings.smooth, 1);
        assert_eq!(settings.crf, 0);
    }

    #[test]
    fn normalized_whitelists_engine_names() {
        let settings = Settings {
            engine: "tensorrt".into(),
            coreml_compute: "tpu".into(),
            ..Settings::default()
        }
        .normalized();
        assert_eq!(settings.engine, "auto");
        assert_eq!(settings.coreml_compute, "ane");
    }

    #[test]
    fn normalized_accepts_known_engines() {
        for engine in ["auto", "coreml", "ncnn"] {
            let settings = Settings {
                engine: engine.into(),
                ..Settings::default()
            }
            .normalized();
            assert_eq!(settings.engine, engine);
        }
        for compute in ["auto", "ane", "gpu", "cpu"] {
            let settings = Settings {
                coreml_compute: compute.into(),
                ..Settings::default()
            }
            .normalized();
            assert_eq!(settings.coreml_compute, compute);
        }
    }

    #[test]
    fn settings_use_camel_case_on_the_wire() {
        let value = serde_json::to_value(Settings::default()).unwrap();
        assert!(value.get("gpuId").is_some());
        assert!(value.get("coremlCompute").is_some());
        assert!(value.get("filenamePattern").is_some());
        assert!(value.get("gpu_id").is_none());
    }

    #[test]
    fn settings_deserialize_with_missing_fields() {
        let settings: Settings = serde_json::from_value(json!({ "scale": 2 })).unwrap();
        assert_eq!(settings.scale, 2);
        assert_eq!(settings.crf, 16);
    }

    #[test]
    fn progress_clamps_are_applied_by_the_emitter_not_the_type() {
        // Percent is an f32 in the payload; the pipeline clamps it before
        // emitting.  This guards the serialized shape the frontend reads.
        let progress = JobProgress {
            job_id: "j1".into(),
            stage: "upscale".into(),
            percent: 42.5,
            message_key: "stage.upscaleCoreml".into(),
            message_params: json!({ "model": "realesr-animevideov3" }),
            frame: Some(3),
            total: Some(10),
        };
        let value = serde_json::to_value(progress).unwrap();
        assert_eq!(value["jobId"], "j1");
        assert_eq!(value["messageKey"], "stage.upscaleCoreml");
        assert_eq!(value["frame"], 3);
    }

    #[test]
    fn manifest_files_default_optional_fields() {
        let file: ManifestFile =
            serde_json::from_value(json!({ "path": "a.bin", "size": 4 })).unwrap();
        assert_eq!(file.path, "a.bin");
        assert_eq!(file.size, 4);
        assert!(file.sha256.is_empty());
        assert!(!file.zip);
    }

    #[test]
    fn gpu_info_default_is_a_helpful_fallback() {
        let info = GpuInfo::default();
        assert!(info.missing);
        assert_eq!(info.preferred, -1);
        assert_eq!(info.message.as_deref(), Some("gpu.noGpu"));
    }
}
