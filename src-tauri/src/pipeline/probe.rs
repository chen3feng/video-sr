use std::path::Path;
use std::time::Duration;

use base64::Engine;
use serde_json::{json, Value};

use crate::paths::Paths;
use crate::procutil::{path_string, run_capture_timeout};
use crate::types::VideoInfo;

use super::PipelineError;

#[derive(Clone, Debug)]
pub struct ProbeInfo {
    pub width: u32,
    pub height: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub fps_value: f64,
    pub duration: f64,
    pub frames: Option<u64>,
    pub audio: bool,
    pub codec: String,
}

fn parse_rate(text: &str) -> Option<(u32, u32)> {
    let (num, den) = text.split_once('/')?;
    let num: u32 = num.parse().ok()?;
    let den: u32 = den.parse().ok()?;
    if num == 0 || den == 0 {
        None
    } else {
        Some((num, den))
    }
}

pub fn probe(paths: &Paths, input: &Path) -> Result<ProbeInfo, PipelineError> {
    let args = vec![
        "-v".to_string(),
        "error".to_string(),
        "-print_format".to_string(),
        "json".to_string(),
        "-show_format".to_string(),
        "-show_streams".to_string(),
        path_string(input),
    ];
    let out = run_capture_timeout(&paths.ffprobe, &args, Duration::from_secs(30))
        .map_err(|e| PipelineError::with_params("error.probeFailed", json!({ "detail": e })))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(PipelineError::with_params(
            "error.probeFailed",
            json!({ "detail": stderr.chars().take(2000).collect::<String>() }),
        ));
    }
    let value: Value = serde_json::from_slice(&out.stdout).map_err(|e| {
        PipelineError::with_params("error.probeFailed", json!({ "detail": e.to_string() }))
    })?;

    let streams = value
        .get("streams")
        .and_then(|s| s.as_array())
        .cloned()
        .unwrap_or_default();
    let video = streams
        .iter()
        .find(|s| {
            s.get("codec_type").and_then(|v| v.as_str()) == Some("video")
                && s.pointer("/disposition/attached_pic")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    == 0
        })
        .ok_or_else(|| PipelineError::new("error.noVideoStream"))?;

    let width = video.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let height = video.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    if width == 0 || height == 0 {
        return Err(PipelineError::new("error.invalidVideo"));
    }

    let rate_text = video
        .get("r_frame_rate")
        .and_then(|v| v.as_str())
        .filter(|s| *s != "0/0")
        .or_else(|| video.get("avg_frame_rate").and_then(|v| v.as_str()))
        .unwrap_or("30/1");
    let (fps_num, fps_den) = parse_rate(rate_text).unwrap_or((30, 1));
    let fps_value = fps_num as f64 / fps_den as f64;

    let duration = value
        .pointer("/format/duration")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| {
            video
                .get("duration")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<f64>().ok())
        })
        .unwrap_or(0.0);

    let frames = video
        .get("nb_frames")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n > 0);

    let audio = streams
        .iter()
        .any(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio"));
    let codec = video
        .get("codec_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    Ok(ProbeInfo {
        width,
        height,
        fps_num,
        fps_den,
        fps_value,
        duration,
        frames,
        audio,
        codec,
    })
}

pub fn video_info(paths: &Paths, input: &Path) -> Result<VideoInfo, PipelineError> {
    let info = probe(paths, input)?;
    let thumbnail = thumbnail_base64(paths, input, info.duration);
    let frames = info.frames.or_else(|| {
        if info.duration > 0.0 {
            Some((info.duration * info.fps_value).round().max(1.0) as u64)
        } else {
            None
        }
    });
    Ok(VideoInfo {
        width: info.width,
        height: info.height,
        fps: format!("{}/{}", info.fps_num, info.fps_den),
        fps_value: info.fps_value,
        duration: info.duration,
        thumbnail,
        codec: info.codec,
        audio: info.audio,
        frames,
    })
}

fn thumbnail_base64(paths: &Paths, input: &Path, duration: f64) -> String {
    let time = if duration > 0.0 {
        (duration * 0.1).min(1.0)
    } else {
        0.0
    };
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
    ];
    if time > 0.05 {
        args.push("-ss".into());
        args.push(format!("{time:.3}"));
    }
    args.extend([
        "-i".into(),
        path_string(input),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        "scale=640:-2".into(),
        "-f".into(),
        "image2pipe".into(),
        "-vcodec".into(),
        "png".into(),
        "-".into(),
    ]);
    let Ok(out) = run_capture_timeout(&paths.ffmpeg, &args, Duration::from_secs(20)) else {
        return String::new();
    };
    if !out.status.success() || out.stdout.is_empty() {
        return String::new();
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(&out.stdout);
    format!("data:image/png;base64,{b64}")
}

pub fn extract_frame(
    paths: &Paths,
    input: &Path,
    time: f64,
    width: u32,
    output: &Path,
) -> Result<(), PipelineError> {
    let mut args = vec![
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
        "-y".to_string(),
    ];
    if time > 0.05 {
        args.push("-ss".into());
        args.push(format!("{time:.3}"));
    }
    args.extend([
        "-i".into(),
        path_string(input),
        "-frames:v".into(),
        "1".into(),
    ]);
    if width > 0 {
        args.push("-vf".into());
        args.push(format!("scale={width}:-2"));
    }
    args.push(path_string(output));
    let out = run_capture_timeout(&paths.ffmpeg, &args, Duration::from_secs(30))
        .map_err(|e| PipelineError::with_params("error.previewFailed", json!({ "detail": e })))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(PipelineError::with_params(
            "error.previewFailed",
            json!({ "detail": stderr.chars().take(2000).collect::<String>() }),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_rate;

    #[test]
    fn parses_rational_frame_rates() {
        assert_eq!(parse_rate("30000/1001"), Some((30000, 1001)));
        assert_eq!(parse_rate("24/1"), Some((24, 1)));
        assert_eq!(parse_rate(" 25 / 2 "), None);
    }

    #[test]
    fn rejects_zero_and_malformed_rates() {
        assert_eq!(parse_rate("0/1"), None);
        assert_eq!(parse_rate("1/0"), None);
        assert_eq!(parse_rate("0/0"), None);
        assert_eq!(parse_rate("30"), None);
        assert_eq!(parse_rate("a/b"), None);
        assert_eq!(parse_rate(""), None);
    }
}
