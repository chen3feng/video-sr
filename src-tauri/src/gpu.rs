use std::path::Path;

use serde_json::Value;

use crate::paths::Paths;
use crate::procutil::run_capture;
use crate::types::{Gpu, GpuInfo};

#[cfg(target_os = "macos")]
pub fn detect(paths: &Paths) -> GpuInfo {
    let mut name = String::new();
    let sysctl = if Path::new("/usr/sbin/sysctl").exists() {
        Path::new("/usr/sbin/sysctl")
    } else {
        Path::new("sysctl")
    };
    if let Ok(out) = run_capture(sysctl, &["-n".into(), "machdep.cpu.brand_string".into()]) {
        name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    }
    if name.is_empty() {
        name = "Apple Silicon GPU".into();
    } else if !name.to_lowercase().contains("gpu") {
        name.push_str(" GPU");
    }
    let backend = if paths.has_coreml() { "coreml" } else { "ncnn" };
    GpuInfo {
        gpus: vec![Gpu {
            id: 0,
            name,
            discrete: cfg!(target_arch = "aarch64"),
            backend: backend.into(),
            memory_mb: None,
        }],
        preferred: 0,
        backend: backend.into(),
        missing: false,
        no_driver: false,
        fallback: false,
        message: None,
    }
}

#[cfg(target_os = "windows")]
pub fn detect(_paths: &Paths) -> GpuInfo {
    let script = "Get-CimInstance Win32_VideoController | Select-Object Name,AdapterRAM | ConvertTo-Json -Compress";
    let args = vec![
        "-NoProfile".to_string(),
        "-NonInteractive".to_string(),
        "-Command".to_string(),
        script.to_string(),
    ];
    let Ok(out) = run_capture(Path::new("powershell"), &args) else {
        return detect_failed();
    };
    if !out.status.success() {
        return detect_failed();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_windows_gpus(text.trim()).unwrap_or_else(|_| detect_failed())
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn detect_failed() -> GpuInfo {
    GpuInfo {
        missing: false,
        no_driver: false,
        fallback: true,
        message: Some("gpu.detectFailed".into()),
        ..GpuInfo::default()
    }
}

/// Parse the JSON emitted by the Windows PowerShell query.  Kept free of
/// platform calls so it can be unit tested on every host.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn parse_windows_gpus(text: &str) -> Result<GpuInfo, ()> {
    let value = serde_json::from_str::<Value>(text).map_err(|_| ())?;
    let items = match value {
        Value::Array(items) => items,
        Value::Object(_) => vec![value],
        _ => Vec::new(),
    };

    let mut gpus: Vec<Gpu> = items
        .into_iter()
        .filter_map(|item| {
            let name = item.get("Name")?.as_str()?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let lower = name.to_lowercase();
            let discrete = [
                "nvidia",
                "geforce",
                "rtx",
                "gtx",
                "quadro",
                "radeon",
                "amd",
                "arc ",
                "intel arc",
            ]
            .iter()
            .any(|k| lower.contains(k))
                && !lower.contains("intel(r) uhd")
                && !lower.contains("intel(r) iris");
            let memory = item
                .get("AdapterRAM")
                .and_then(|v| v.as_u64())
                .filter(|v| *v > 0)
                .map(|v| v / 1024 / 1024);
            Some(Gpu {
                id: 0,
                name,
                discrete,
                backend: "ncnn".into(),
                memory_mb: memory,
            })
        })
        .collect();

    if gpus.is_empty() {
        return Ok(GpuInfo::default());
    }
    gpus.sort_by(|a, b| {
        b.discrete
            .cmp(&a.discrete)
            .then_with(|| a.name.cmp(&b.name))
    });
    for (i, gpu) in gpus.iter_mut().enumerate() {
        gpu.id = i as i32;
    }
    let preferred = gpus.iter().find(|g| g.discrete).map(|g| g.id).unwrap_or(0);
    Ok(GpuInfo {
        gpus,
        preferred,
        backend: "ncnn".into(),
        missing: false,
        no_driver: false,
        fallback: false,
        message: None,
    })
}

#[cfg(all(unix, not(target_os = "macos")))]
pub fn detect(_paths: &Paths) -> GpuInfo {
    GpuInfo::default()
}

#[cfg(test)]
mod tests {
    use super::parse_windows_gpus;

    #[test]
    fn sorts_discrete_gpus_first_and_renumbers_ids() {
        let text = r#"[
            {"Name": "Intel(R) UHD Graphics 630", "AdapterRAM": 1073741824},
            {"Name": "NVIDIA GeForce RTX 4070", "AdapterRAM": 8589934592},
            {"Name": "Microsoft Basic Display Adapter"}
        ]"#;
        let info = parse_windows_gpus(text).unwrap();
        assert_eq!(info.gpus.len(), 3);
        assert_eq!(info.gpus[0].name, "NVIDIA GeForce RTX 4070");
        assert!(info.gpus[0].discrete);
        assert_eq!(info.gpus[0].id, 0);
        assert_eq!(info.gpus[0].memory_mb, Some(8192));
        assert_eq!(info.preferred, 0);
        assert!(!info.missing);
        assert!(info.message.is_none());
        // Integrated and unknown adapters keep their relative alphabetical order.
        assert_eq!(info.gpus[1].name, "Intel(R) UHD Graphics 630");
        assert!(!info.gpus[1].discrete);
        assert_eq!(info.gpus[1].id, 1);
        assert_eq!(info.gpus[2].name, "Microsoft Basic Display Adapter");
        assert_eq!(info.gpus[2].id, 2);
    }

    #[test]
    fn accepts_a_single_object() {
        // ConvertTo-Json emits a bare object when there is only one adapter.
        let text = r#"{"Name": "AMD Radeon RX 6800", "AdapterRAM": 0}"#;
        let info = parse_windows_gpus(text).unwrap();
        assert_eq!(info.gpus.len(), 1);
        assert!(info.gpus[0].discrete);
        assert_eq!(info.gpus[0].memory_mb, None);
        assert_eq!(info.preferred, 0);
    }

    #[test]
    fn integrated_only_machines_prefer_the_first_adapter() {
        let text = r#"[
            {"Name": "Intel(R) Iris(R) Xe Graphics"},
            {"Name": "Intel(R) UHD Graphics"}
        ]"#;
        let info = parse_windows_gpus(text).unwrap();
        assert!(info.gpus.iter().all(|g| !g.discrete));
        assert_eq!(info.preferred, 0);
    }

    #[test]
    fn empty_lists_fall_back_to_the_default_info() {
        let info = parse_windows_gpus("[]").unwrap();
        assert!(info.missing);
        assert_eq!(info.message.as_deref(), Some("gpu.noGpu"));
    }

    #[test]
    fn invalid_json_is_reported_as_an_error() {
        assert!(parse_windows_gpus("not json").is_err());
        assert!(parse_windows_gpus("").is_err());
    }

    #[test]
    fn adapters_without_a_name_are_skipped() {
        let text = r#"[{"Name": ""}, {"AdapterRAM": 1024}]"#;
        let info = parse_windows_gpus(text).unwrap();
        assert!(info.gpus.is_empty());
        assert!(info.missing);
    }
}
