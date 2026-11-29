//! Development-only self test.  Running the binary with
//!
//! ```text
//! videosr --selftest <video> [--output <file>]
//! ```
//!
//! executes the real pipeline with the real Tauri app handle and exits with
//! a machine-readable result.  It is compiled into debug builds only and is
//! used to validate the sidecars, models and pipeline without driving the UI.

#[cfg(debug_assertions)]
use std::sync::Arc;
#[cfg(debug_assertions)]
use std::time::Instant;

#[cfg(debug_assertions)]
use crate::paths::Paths;
#[cfg(debug_assertions)]
use crate::pipeline::{self, JobContext};
#[cfg(debug_assertions)]
use crate::procutil::JobControl;
#[cfg(debug_assertions)]
use crate::types::{JobSpec, Settings};

#[cfg(debug_assertions)]
pub fn maybe_run(app: &tauri::AppHandle) {
    let args: Vec<String> = std::env::args().collect();
    let Some(pos) = args.iter().position(|arg| arg == "--selftest") else {
        return;
    };
    let Some(input) = args.get(pos + 1).cloned() else {
        eprintln!("SELFTEST_FAIL missing input path");
        std::process::exit(2);
    };
    let output = args
        .iter()
        .position(|arg| arg == "--output")
        .and_then(|i| args.get(i + 1).cloned())
        .or_else(|| std::env::var("VIDEOSR_OUTPUT").ok());

    let app = app.clone();
    std::thread::spawn(move || {
        let paths = match Paths::resolve(&app) {
            Ok(paths) => paths,
            Err(error) => {
                eprintln!("SELFTEST_FAIL paths: {error}");
                std::process::exit(1);
            }
        };
        let job_id = "selftest".to_string();
        let temp = match paths.job_temp(&job_id) {
            Ok(temp) => temp,
            Err(error) => {
                eprintln!("SELFTEST_FAIL temp: {error}");
                std::process::exit(1);
            }
        };
        let mut settings = Settings::default();
        if let Ok(value) = std::env::var("VIDEOSR_MODEL") {
            settings.model = value;
        }
        if let Ok(value) = std::env::var("VIDEOSR_SCALE") {
            if let Ok(value) = value.parse() {
                settings.scale = value;
            }
        }
        if let Ok(value) = std::env::var("VIDEOSR_INTERP") {
            if let Ok(value) = value.parse() {
                settings.interp = value;
            }
        }
        if let Ok(value) = std::env::var("VIDEOSR_ENGINE") {
            settings.engine = value;
        }
        if let Ok(value) = std::env::var("VIDEOSR_STABILIZE") {
            settings.stabilize = matches!(value.as_str(), "1" | "true" | "yes");
        }
        if let Ok(value) = std::env::var("VIDEOSR_CRF") {
            if let Ok(value) = value.parse() {
                settings.crf = value;
            }
        }
        if let Ok(value) = std::env::var("VIDEOSR_DETAIL") {
            if let Ok(value) = value.parse() {
                settings.detail = value;
            }
        }
        if let Ok(value) = std::env::var("VIDEOSR_COREML_COMPUTE") {
            settings.coreml_compute = value;
        }
        let settings = settings.normalized();

        let ctx = JobContext {
            app: app.clone(),
            paths: paths.clone(),
            settings,
            job: JobSpec {
                id: job_id.clone(),
                input,
                output,
            },
            control: Arc::new(JobControl::default()),
            job_id: job_id.clone(),
            log_path: paths.log_path(&job_id),
            temp,
            started: Instant::now(),
        };
        match pipeline::run_job(&ctx) {
            Ok(done) => {
                match serde_json::to_string(&done) {
                    Ok(json) => println!("SELFTEST_OK {json}"),
                    Err(error) => println!("SELFTEST_OK output={} error={error}", done.output),
                }
                std::process::exit(0);
            }
            Err(error) => {
                eprintln!(
                    "SELFTEST_FAIL key={} params={} cancelled={} log={}",
                    error.key,
                    error.params,
                    error.cancelled,
                    error.log_tail.unwrap_or_default()
                );
                std::process::exit(1);
            }
        }
    });
}
