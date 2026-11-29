use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use crate::procutil::{first_frame_number, path_string};

use super::probe::ProbeInfo;
use super::{emit, run_tool, JobContext, PipelineError};

fn parse_fps(text: &str) -> Option<f64> {
    let (num, den) = text.split_once('/')?;
    let num: f64 = num.parse().ok()?;
    let den: f64 = den.parse().ok()?;
    if num > 0.0 && den > 0.0 {
        Some(num / den)
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub fn run(
    ctx: &JobContext,
    frames_dir: &Path,
    input: &Path,
    output: &Path,
    info: &ProbeInfo,
    real_scale: u8,
    fps_out: &str,
    frames: u64,
) -> Result<(), PipelineError> {
    let start = first_frame_number(frames_dir);
    let pattern = frames_dir.join("frame_%08d.png");
    let fps_value = parse_fps(fps_out).unwrap_or(info.fps_value.max(1.0));
    let total_us = if fps_value > 0.0 {
        (frames as f64 / fps_value * 1_000_000.0) as u64
    } else {
        0
    };

    let mut filter = super::resize_filter(ctx.settings.scale, real_scale);
    if let Some(detail) = super::detail_filter(ctx.settings.detail) {
        filter.push(',');
        filter.push_str(&detail);
    }

    let build_args = |audio_copy: bool| -> Vec<String> {
        let mut args = vec![
            "-hide_banner".to_string(),
            "-y".to_string(),
            "-progress".to_string(),
            "pipe:1".to_string(),
            "-nostats".to_string(),
            "-start_number".to_string(),
            start.to_string(),
            "-framerate".to_string(),
            fps_out.to_string(),
            "-i".to_string(),
            path_string(&pattern),
            "-i".to_string(),
            path_string(input),
            "-vf".to_string(),
            filter.clone(),
            "-map".to_string(),
            "0:v:0".to_string(),
            "-map".to_string(),
            "1:a:0?".to_string(),
            "-c:v".to_string(),
            "libx264".to_string(),
            "-preset".to_string(),
            "medium".to_string(),
            "-crf".to_string(),
            ctx.settings.crf.to_string(),
            "-pix_fmt".to_string(),
            "yuv420p".to_string(),
            "-shortest".to_string(),
            "-movflags".to_string(),
            "+faststart".to_string(),
        ];
        if audio_copy {
            args.push("-c:a".into());
            args.push("copy".into());
        } else {
            args.push("-c:a".into());
            args.push("aac".into());
            args.push("-b:a".into());
            args.push("192k".into());
        }
        args.push(path_string(output));
        args
    };

    emit(
        &ctx.app,
        &ctx.job_id,
        "merge",
        85.0,
        "stage.merge",
        json!({}),
        Some(0),
        Some(frames),
    );

    let app = ctx.app.clone();
    let job_id = ctx.job_id.clone();
    let on_line = Arc::new(move |line: &str, stderr: bool| {
        if stderr {
            return;
        }
        let value = line
            .strip_prefix("out_time_us=")
            .or_else(|| line.strip_prefix("out_time_ms="));
        if let Some(value) = value {
            if let Ok(us) = value.trim().parse::<u64>() {
                let percent = if total_us > 0 {
                    85.0 + 14.0 * (us as f32 / total_us as f32).min(1.0)
                } else {
                    95.0
                };
                emit(
                    &app,
                    &job_id,
                    "merge",
                    percent,
                    "stage.merge",
                    json!({}),
                    None,
                    Some(frames),
                );
            }
        }
    });

    let args = build_args(true);
    let first = run_tool(
        ctx,
        &ctx.paths.ffmpeg,
        &args,
        "error.mergeFailed",
        Duration::from_millis(500),
        Some(on_line.clone()),
        None,
    );

    if let Err(error) = first {
        if error.cancelled {
            return Err(error);
        }
        let _ = std::fs::remove_file(output);
        super::append_log(ctx, "audio copy failed; retrying with AAC");
        let args = build_args(false);
        run_tool(
            ctx,
            &ctx.paths.ffmpeg,
            &args,
            "error.mergeFailed",
            Duration::from_millis(500),
            Some(on_line),
            None,
        )?;
    }

    if !output.exists() {
        return Err(PipelineError::with_log(
            "error.mergeFailed",
            json!({ "detail": "output not created" }),
            &ctx.log_path,
        ));
    }
    let size = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
    if size == 0 {
        return Err(PipelineError::with_log(
            "error.mergeFailed",
            json!({ "detail": "output is empty" }),
            &ctx.log_path,
        ));
    }

    emit(
        &ctx.app,
        &ctx.job_id,
        "merge",
        99.0,
        "stage.mergeDone",
        json!({}),
        Some(frames),
        Some(frames),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_fps;

    #[test]
    fn parses_fractional_fps() {
        assert_eq!(parse_fps("30000/1001"), Some(30000.0 / 1001.0));
        assert_eq!(parse_fps("60/1"), Some(60.0));
        assert_eq!(parse_fps("24/1"), Some(24.0));
    }

    #[test]
    fn rejects_invalid_fps_strings() {
        assert_eq!(parse_fps("0/1"), None);
        assert_eq!(parse_fps("60/0"), None);
        assert_eq!(parse_fps("60"), None);
        assert_eq!(parse_fps("abc/1"), None);
        assert_eq!(parse_fps(""), None);
    }
}
