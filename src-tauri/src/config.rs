use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::types::{Preset, Settings};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub settings: Settings,
    pub presets: Vec<Preset>,
}

fn config_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|e| format!("config dir: {e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("create config dir: {e}"))?;
    Ok(dir.join("config.json"))
}

pub fn load(app: &tauri::AppHandle) -> Config {
    let Ok(path) = config_path(app) else {
        return Config::default();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Config::default();
    };
    let mut config: Config = serde_json::from_str(&text).unwrap_or_default();
    config.settings = config.settings.normalized();
    config
}

pub fn save(app: &tauri::AppHandle, config: &Config) -> Result<(), String> {
    let path = config_path(app)?;
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| format!("write config: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("replace config: {e}"))?;
    Ok(())
}

fn preset(id: &str, name_key: &str, settings: Settings) -> Preset {
    Preset {
        id: id.into(),
        name: String::new(),
        name_key: Some(name_key.into()),
        builtin: true,
        settings,
    }
}

pub fn builtin_presets() -> Vec<Preset> {
    let base = Settings::default();

    let fast_anime = Settings {
        model: "realesr-animevideov3".into(),
        scale: 4,
        interp: 1,
        stabilize: false,
        crf: 20,
        ..base.clone()
    };

    let balanced = Settings {
        model: "realesr-general-x4v3".into(),
        scale: 4,
        interp: 2,
        stabilize: false,
        crf: 16,
        ..base.clone()
    };

    let quality = Settings {
        model: "realesrgan-x4plus".into(),
        scale: 4,
        interp: 2,
        stabilize: false,
        crf: 14,
        ..base.clone()
    };

    let anime_quality = Settings {
        model: "realesrgan-x4plus-anime".into(),
        scale: 4,
        interp: 2,
        stabilize: false,
        crf: 16,
        ..base.clone()
    };

    let smooth = Settings {
        model: "realesr-animevideov3".into(),
        scale: 4,
        interp: 2,
        stabilize: false,
        crf: 16,
        ..base.clone()
    };

    let stabilized = Settings {
        model: "realesr-general-x4v3".into(),
        scale: 2,
        interp: 1,
        stabilize: true,
        smooth: 12,
        crf: 18,
        ..base
    };

    vec![
        preset("builtin-fast-anime", "presets.fastAnime", fast_anime),
        preset("builtin-balanced", "presets.balanced", balanced),
        preset("builtin-quality", "presets.quality", quality),
        preset(
            "builtin-anime-quality",
            "presets.animeQuality",
            anime_quality,
        ),
        preset("builtin-smooth60", "presets.smooth60", smooth),
        preset("builtin-stabilized", "presets.stabilized", stabilized),
    ]
}

pub fn all_presets(config: &Config) -> Vec<Preset> {
    let builtins = builtin_presets();
    let mut result = builtins.clone();
    for preset in &config.presets {
        if preset.builtin || builtins.iter().any(|b| b.id == preset.id) {
            continue;
        }
        result.push(preset.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_presets_have_unique_ids_and_name_keys() {
        let presets = builtin_presets();
        assert_eq!(presets.len(), 6);
        let mut ids: Vec<&str> = presets.iter().map(|p| p.id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), presets.len());
        assert!(presets.iter().all(|p| p.builtin));
        assert!(presets.iter().all(|p| p
            .name_key
            .as_deref()
            .is_some_and(|k| k.starts_with("presets."))));
    }

    #[test]
    fn builtin_presets_only_use_installed_models_and_valid_ranges() {
        let presets = builtin_presets();
        for preset in &presets {
            assert!(
                crate::model_registry::find(&preset.settings.model).is_some(),
                "{} references an unknown model",
                preset.id
            );
            let settings = preset.settings.clone().normalized();
            assert_eq!(settings.scale, preset.settings.scale);
            assert_eq!(settings.interp, preset.settings.interp);
            assert_eq!(settings.smooth, preset.settings.smooth);
            assert_eq!(settings.crf, preset.settings.crf);
            assert_eq!(settings.engine, "auto");
        }
    }

    #[test]
    fn all_presets_appends_user_presets_after_builtins() {
        let user = Preset {
            id: "user-1".into(),
            name: "Mine".into(),
            name_key: None,
            builtin: false,
            settings: Settings::default(),
        };
        let config = Config {
            settings: Settings::default(),
            presets: vec![user.clone()],
        };
        let result = all_presets(&config);
        assert_eq!(result.len(), builtin_presets().len() + 1);
        assert_eq!(result.last().unwrap().id, "user-1");
    }

    #[test]
    fn all_presets_ignores_duplicate_and_builtin_ids() {
        let duplicate = Preset {
            id: "builtin-balanced".into(),
            name: "Hijack".into(),
            name_key: None,
            builtin: false,
            settings: Settings::default(),
        };
        let flagged = Preset {
            id: "user-2".into(),
            name: "Flagged".into(),
            name_key: None,
            builtin: true,
            settings: Settings::default(),
        };
        let config = Config {
            settings: Settings::default(),
            presets: vec![duplicate, flagged],
        };
        let result = all_presets(&config);
        assert_eq!(result.len(), builtin_presets().len());
        assert!(result
            .iter()
            .filter(|p| p.id == "builtin-balanced")
            .all(|p| p.builtin));
    }

    #[test]
    fn config_round_trips_through_json() {
        let config = Config {
            settings: Settings {
                scale: 2,
                interp: 2,
                ..Settings::default()
            },
            presets: vec![Preset {
                id: "user-3".into(),
                name: "Round trip".into(),
                name_key: None,
                builtin: false,
                settings: Settings::default(),
            }],
        };
        let text = serde_json::to_string(&config).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.settings.scale, 2);
        assert_eq!(back.settings.interp, 2);
        assert_eq!(back.presets.len(), 1);
        assert_eq!(back.presets[0].name, "Round trip");
    }

    #[test]
    fn partial_config_json_is_filled_with_defaults() {
        let config: Config = serde_json::from_str("{\"settings\":{\"scale\":99}}").unwrap();
        assert_eq!(config.settings.scale, 99);
        assert_eq!(config.settings.crf, 16);
        assert!(config.presets.is_empty());
        let normalized = config.settings.normalized();
        assert_eq!(normalized.scale, 4);
    }
}
