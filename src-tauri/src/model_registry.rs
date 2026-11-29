use std::path::Path;

use walkdir::WalkDir;

use crate::paths::Paths;

pub struct ModelDef {
    pub id: &'static str,
    pub title_zh: &'static str,
    pub title_en: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub kind: &'static str,
    pub scales: &'static [u8],
    pub ncnn_dir: Option<&'static str>,
    /// ncnn model name; `{scale}` is replaced with the requested scale.
    pub ncnn_model: Option<&'static str>,
    /// 0 means "the requested scale"; otherwise the network is fixed at this scale.
    pub ncnn_native_scale: u8,
    pub coreml_dir: Option<&'static str>,
    pub coreml_tile: u32,
    pub license: &'static str,
    pub homepage: &'static str,
    pub recommended: bool,
}

pub const MODELS: &[ModelDef] = &[
    ModelDef {
        id: "realesr-animevideov3",
        title_zh: "动漫视频 v3",
        title_en: "Anime Video v3",
        desc_zh: "轻量快速，适合动漫、番剧和线条清晰的视频。",
        desc_en: "Light and fast; tuned for anime, cartoons and clean line art.",
        kind: "upscale",
        scales: &[2, 3, 4],
        ncnn_dir: Some("realesr-animevideov3"),
        ncnn_model: Some("realesr-animevideov3-x{scale}"),
        ncnn_native_scale: 0,
        coreml_dir: Some("coreml/animevideov3.mlmodelc"),
        coreml_tile: 256,
        license: "BSD-3-Clause",
        homepage: "https://github.com/xinntao/Real-ESRGAN",
        recommended: false,
    },
    ModelDef {
        id: "realesr-general-x4v3",
        title_zh: "通用视频 v3",
        title_en: "General Video v3",
        desc_zh: "面向实拍视频的通用模型，细节和噪点平衡较好。",
        desc_en: "General purpose model for live-action video with balanced detail and noise.",
        kind: "upscale",
        scales: &[2, 3, 4],
        ncnn_dir: Some("realesr-general-x4v3"),
        ncnn_model: None,
        ncnn_native_scale: 4,
        coreml_dir: Some("coreml/general-x4v3.mlmodelc"),
        coreml_tile: 256,
        license: "BSD-3-Clause",
        homepage: "https://github.com/xinntao/Real-ESRGAN",
        recommended: false,
    },
    ModelDef {
        id: "realesrgan-x4plus",
        title_zh: "高清通用 x4plus",
        title_en: "High Fidelity x4plus",
        desc_zh: "细节最丰富，速度较慢，适合高质量实拍素材。",
        desc_en: "Maximum detail at a slower speed; best for high quality live-action footage.",
        kind: "upscale",
        scales: &[2, 3, 4],
        ncnn_dir: Some("realesrgan-x4plus"),
        ncnn_model: Some("realesrgan-x4plus"),
        ncnn_native_scale: 4,
        coreml_dir: Some("coreml/x4plus.mlmodelc"),
        coreml_tile: 512,
        license: "BSD-3-Clause",
        homepage: "https://github.com/xinntao/Real-ESRGAN",
        recommended: true,
    },
    ModelDef {
        id: "realesrgan-x4plus-anime",
        title_zh: "动漫高清 x4plus",
        title_en: "Anime x4plus",
        desc_zh: "更锐利的动漫线条，适合高质量动画修复。",
        desc_en: "Sharper anime line work for high quality animation restoration.",
        kind: "upscale",
        scales: &[2, 3, 4],
        ncnn_dir: Some("realesrgan-x4plus-anime"),
        ncnn_model: Some("realesrgan-x4plus-anime"),
        ncnn_native_scale: 4,
        coreml_dir: Some("coreml/x4plus-anime.mlmodelc"),
        coreml_tile: 512,
        license: "BSD-3-Clause",
        homepage: "https://github.com/xinntao/Real-ESRGAN",
        recommended: false,
    },
    ModelDef {
        id: "rife-v4.6",
        title_zh: "RIFE 补帧 v4.6",
        title_en: "RIFE Interpolation v4.6",
        desc_zh: "帧率插值组件，用于 2x/3x/4x 流畅补帧。",
        desc_en: "Frame interpolation component for 2x/3x/4x smooth motion.",
        kind: "interp",
        scales: &[1],
        ncnn_dir: Some("rife-v4.6"),
        ncnn_model: Some("rife-v4.6"),
        ncnn_native_scale: 1,
        coreml_dir: None,
        coreml_tile: 0,
        license: "MIT",
        homepage: "https://github.com/nihui/rife-ncnn-vulkan",
        recommended: true,
    },
];

pub fn find(id: &str) -> Option<&'static ModelDef> {
    MODELS.iter().find(|m| m.id == id)
}

pub fn ncnn_model_name(def: &ModelDef, scale: u8) -> Option<String> {
    def.ncnn_model
        .map(|template| template.replace("{scale}", &scale.to_string()))
}

pub fn platform_key() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x64"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x64"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "windows-arm64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x64"
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64"),
    )))]
    {
        "unsupported"
    }
}

pub fn coreml_supported() -> bool {
    cfg!(target_os = "macos")
}

/// Check which engine packs are present for a model.
pub fn installed(paths: &Paths, def: &ModelDef) -> (bool, bool, bool) {
    let coreml = if coreml_supported() {
        def.coreml_dir
            .map(|dir| paths.model_file(def.id, dir).is_some())
            .unwrap_or(false)
    } else {
        false
    };

    let ncnn = if def.kind == "interp" {
        let dir = def.ncnn_dir.and_then(|d| paths.model_dir(def.id, d));
        dir.map(|d| d.join("flownet.param").exists() && d.join("flownet.bin").exists())
            .unwrap_or(false)
    } else if let (Some(ncnn_dir), Some(_)) = (def.ncnn_dir, def.ncnn_model) {
        def.scales.iter().any(|scale| {
            let Some(dir) = paths.model_dir(def.id, ncnn_dir) else {
                return false;
            };
            let Some(name) = ncnn_model_name(def, *scale) else {
                return false;
            };
            dir.join(format!("{name}.param")).exists() && dir.join(format!("{name}.bin")).exists()
        })
    } else {
        false
    };

    (coreml, ncnn, coreml || ncnn)
}

pub fn engine_support(def: &ModelDef) -> Vec<String> {
    let mut engines = Vec::new();
    if coreml_supported() && def.coreml_dir.is_some() {
        engines.push("coreml".to_string());
    }
    if def.ncnn_dir.is_some() && def.ncnn_model.is_some() {
        engines.push("ncnn".to_string());
    }
    engines
}

pub fn dir_size(path: &Path) -> u64 {
    WalkDir::new(path)
        .into_iter()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Resolve the engine to use.  The error side is the i18n key the caller
/// should surface when the requested engine has no installed pack.
///
/// In automatic mode, prefer an engine that can produce the requested scale
/// natively.  CoreML packs are fixed at 4x, so a 2x/3x request is rendered at
/// 4x and downsampled; when ncnn has native weights for that scale we use
/// them instead to keep the synthesized detail.
pub fn select_engine(
    coreml_ok: bool,
    ncnn_ok: bool,
    requested: &str,
    scale: u8,
    ncnn_native_scale: u8,
) -> Result<&'static str, &'static str> {
    match requested {
        "coreml" => {
            if coreml_ok {
                Ok("coreml")
            } else {
                Err("error.coremlModelMissing")
            }
        }
        "ncnn" => {
            if ncnn_ok {
                Ok("ncnn")
            } else {
                Err("error.ncnnModelMissing")
            }
        }
        _ => {
            let ncnn_is_native = ncnn_native_scale == 0 || ncnn_native_scale == scale;
            if ncnn_ok && ncnn_is_native && scale > 1 && scale < 4 {
                Ok("ncnn")
            } else if coreml_ok {
                Ok("coreml")
            } else if ncnn_ok {
                Ok("ncnn")
            } else {
                Err("error.modelMissing")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn test_paths(dir: &Path) -> Paths {
        Paths {
            resource_dir: dir.join("resources"),
            models_resource: dir.join("resources").join("models"),
            models_data: dir.join("data").join("models"),
            logs_dir: dir.join("logs"),
            temp_root: dir.join("temp"),
            ffmpeg: dir.join("ffmpeg"),
            ffprobe: dir.join("ffprobe"),
            realesrgan: dir.join("realesrgan"),
            rife: dir.join("rife"),
            coreml: Some(dir.join("coreml")),
        }
    }

    #[test]
    fn model_ids_are_unique() {
        let mut ids: Vec<&str> = MODELS.iter().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), MODELS.len());
    }

    #[test]
    fn find_returns_known_models_only() {
        assert_eq!(find("realesr-animevideov3").unwrap().kind, "upscale");
        assert_eq!(find("rife-v4.6").unwrap().kind, "interp");
        assert!(find("nope").is_none());
    }

    #[test]
    fn ncnn_names_substitute_the_scale() {
        let anime = find("realesr-animevideov3").unwrap();
        assert_eq!(
            ncnn_model_name(anime, 2).as_deref(),
            Some("realesr-animevideov3-x2")
        );
        assert_eq!(
            ncnn_model_name(anime, 4).as_deref(),
            Some("realesr-animevideov3-x4")
        );
        let x4plus = find("realesrgan-x4plus").unwrap();
        assert_eq!(
            ncnn_model_name(x4plus, 2).as_deref(),
            Some("realesrgan-x4plus")
        );
        let general = find("realesr-general-x4v3").unwrap();
        assert_eq!(ncnn_model_name(general, 4), None);
    }

    #[test]
    fn every_upscale_model_supports_its_declared_scales() {
        for def in MODELS.iter().filter(|m| m.kind == "upscale") {
            assert!(!def.scales.is_empty(), "{} has no scales", def.id);
            for scale in def.scales {
                assert!(
                    ncnn_model_name(def, *scale).is_some() || def.ncnn_native_scale == 4,
                    "{} cannot run ncnn at {scale}x",
                    def.id
                );
            }
        }
    }

    #[test]
    fn select_engine_honours_explicit_requests() {
        assert_eq!(select_engine(true, true, "coreml", 4, 4), Ok("coreml"));
        assert_eq!(select_engine(true, true, "ncnn", 2, 0), Ok("ncnn"));
        assert_eq!(
            select_engine(false, true, "coreml", 4, 4),
            Err("error.coremlModelMissing")
        );
        assert_eq!(
            select_engine(true, false, "ncnn", 2, 0),
            Err("error.ncnnModelMissing")
        );
    }

    #[test]
    fn select_engine_prefers_coreml_for_four_x() {
        assert_eq!(select_engine(true, true, "auto", 4, 4), Ok("coreml"));
        assert_eq!(select_engine(false, true, "auto", 4, 4), Ok("ncnn"));
        assert_eq!(
            select_engine(false, false, "auto", 4, 4),
            Err("error.modelMissing")
        );
    }

    #[test]
    fn select_engine_prefers_native_ncnn_weights_below_four_x() {
        // animevideov3 has native 2x/3x ncnn weights, so avoid CoreML's
        // 4x-then-downsample path.
        assert_eq!(select_engine(true, true, "auto", 2, 0), Ok("ncnn"));
        assert_eq!(select_engine(true, true, "auto", 3, 0), Ok("ncnn"));
        // x4plus is fixed at 4x in both engines; CoreML stays faster.
        assert_eq!(select_engine(true, true, "auto", 2, 4), Ok("coreml"));
        // Without a usable CoreML pack, ncnn is the only option.
        assert_eq!(select_engine(false, true, "auto", 2, 4), Ok("ncnn"));
    }

    #[test]
    fn installed_detects_ncnn_and_coreml_packs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let anime = find("realesr-animevideov3").unwrap();
        assert_eq!(installed(&paths, anime), (false, false, false));

        let ncnn_dir = paths
            .models_resource
            .join(anime.id)
            .join(anime.ncnn_dir.unwrap());
        fs::create_dir_all(&ncnn_dir).unwrap();
        for scale in anime.scales {
            let name = ncnn_model_name(anime, *scale).unwrap();
            fs::write(ncnn_dir.join(format!("{name}.param")), b"p").unwrap();
            fs::write(ncnn_dir.join(format!("{name}.bin")), b"b").unwrap();
        }
        let (coreml, ncnn, any) = installed(&paths, anime);
        assert!(!coreml);
        assert!(ncnn);
        assert!(any);

        if coreml_supported() {
            let coreml_dir = paths
                .models_resource
                .join(anime.id)
                .join(anime.coreml_dir.unwrap());
            fs::create_dir_all(&coreml_dir).unwrap();
            fs::write(coreml_dir.join("coremldata.bin"), b"x").unwrap();
            let (coreml, ncnn, any) = installed(&paths, anime);
            assert!(coreml);
            assert!(ncnn);
            assert!(any);
        }
    }

    #[test]
    fn installed_requires_both_rife_weights() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let rife = find("rife-v4.6").unwrap();
        let model_dir = paths
            .models_resource
            .join(rife.id)
            .join(rife.ncnn_dir.unwrap());
        fs::create_dir_all(&model_dir).unwrap();
        fs::write(model_dir.join("flownet.param"), b"p").unwrap();
        assert!(!installed(&paths, rife).1);
        fs::write(model_dir.join("flownet.bin"), b"b").unwrap();
        assert!(installed(&paths, rife).1);
    }

    #[test]
    fn user_data_wins_over_bundled_models() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let anime = find("realesr-animevideov3").unwrap();
        let rel = anime.coreml_dir.unwrap();
        let data_dir = paths.models_data.join(anime.id).join(rel);
        let res_dir = paths.models_resource.join(anime.id).join(rel);
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&res_dir).unwrap();
        fs::write(data_dir.join("coremldata.bin"), b"data").unwrap();
        fs::write(res_dir.join("coremldata.bin"), b"res").unwrap();
        let picked = paths
            .model_file(anime.id, &format!("{rel}/coremldata.bin"))
            .unwrap();
        assert!(picked.starts_with(&paths.models_data));
    }

    #[test]
    fn dir_size_sums_files_recursively() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("nested")).unwrap();
        fs::write(dir.path().join("a.bin"), b"1234").unwrap();
        fs::write(dir.path().join("nested").join("b.bin"), b"123456").unwrap();
        assert_eq!(dir_size(dir.path()), 10);
    }

    #[test]
    fn engine_support_matches_platform_capabilities() {
        let anime = find("realesr-animevideov3").unwrap();
        let engines = engine_support(anime);
        assert!(engines.contains(&"ncnn".to_string()));
        assert_eq!(engines.contains(&"coreml".to_string()), coreml_supported());
        assert!(engine_support(find("rife-v4.6").unwrap()).contains(&"ncnn".to_string()));
    }
}
