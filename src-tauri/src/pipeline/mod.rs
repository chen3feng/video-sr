pub mod merge;
pub mod probe;
pub mod upscale;

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

use crate::paths::Paths;
use crate::procutil::{
    count_files, filter_escape, path_string, run_poll, tail_file, unique_suffix_path, JobControl,
    LineHandler, RunOptions,
};
use crate::types::{JobDone, JobProgress, JobSpec, Settings};

use probe::ProbeInfo;

#[derive(Debug, Clone)]
pub struct PipelineError {
    pub key: String,
    pub params: Value,
    pub log_tail: Option<String>,
    pub cancelled: bool,
}

impl PipelineError {
    pub fn new(key: &str) -> Self {
        Self {
            key: key.into(),
            params: json!({}),
            log_tail: None,
            cancelled: false,
        }
    }

    pub fn with_params(key: &str, params: Value) -> Self {
        Self {
            key: key.into(),
            params,
            log_tail: None,
            cancelled: false,
        }
    }

    pub fn cancelled() -> Self {
        Self {
            key: "error.cancelled".into(),
            params: json!({}),
            log_tail: None,
            cancelled: true,
        }
    }

    pub fn with_log(key: &str, params: Value, log: &Path) -> Self {
        Self {
            key: key.into(),
            params,
            log_tail: tail_file(log, 8000),
            cancelled: false,
        }
    }
}

pub struct JobContext {
    pub app: AppHandle,
    pub paths: Paths,
    pub settings: Settings,
    pub job: JobSpec,
    pub control: Arc<JobControl>,
    pub job_id: String,
    pub log_path: PathBuf,
    pub temp: PathBuf,
    pub started: Instant,
}

// Progress events carry a lot of small fields; grouping them into a struct
// would only move the same values to the call sites.
#[allow(clippy::too_many_arguments)]
pub fn emit(
    app: &AppHandle,
    job_id: &str,
    stage: &str,
    percent: f32,
    key: &str,
    params: Value,
    frame: Option<u64>,
    total: Option<u64>,
) {
    let _ = app.emit(
        "job-progress",
        JobProgress {
            job_id: job_id.to_string(),
            stage: stage.to_string(),
            percent: percent.clamp(0.0, 100.0),
            message_key: key.to_string(),
            message_params: params,
            frame,
            total,
        },
    );
}

pub(crate) fn append_log(ctx: &JobContext, line: &str) {
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ctx.log_path)
    {
        let _ = writeln!(file, "[videosr] {line}");
    }
}

/// ffmpeg filter that converts the engine's native output size into the
/// requested scale.  Some engines are fixed at 4x (x4plus and every CoreML
/// pack) while the user may have asked for 2x or 3x.
pub(crate) fn resize_filter(requested: u8, real: u8) -> String {
    let requested = requested.max(1) as u32;
    let real = real.max(1) as u32;
    if requested != real {
        format!(
            "scale=trunc(iw*{requested}/{real}/2)*2:trunc(ih*{requested}/{real}/2)*2:flags=lanczos"
        )
    } else {
        "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string()
    }
}

/// Contrast-adaptive sharpening for the final frames.  GAN upscalers tend to
/// smooth skin and other low-contrast texture; CAS restores local contrast
/// with fewer halos than a plain unsharp mask.
pub(crate) fn detail_filter(detail: u8) -> Option<String> {
    if detail == 0 {
        return None;
    }
    let strength = (detail.min(100) as f32 / 100.0) * 0.9;
    Some(format!("cas=strength={strength:.2}"))
}

fn format_command(program: &Path, args: &[String]) -> String {
    let mut parts = vec![program.to_string_lossy().to_string()];
    for arg in args {
        if arg.is_empty() || arg.contains(' ') || arg.contains('"') {
            parts.push(format!("\"{}\"", arg.replace('"', "\\\"")));
        } else {
            parts.push(arg.clone());
        }
    }
    parts.join(" ")
}

pub(crate) fn check_cancel(ctx: &JobContext) -> Result<(), PipelineError> {
    if ctx.control.is_cancelled() {
        Err(PipelineError::cancelled())
    } else {
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_tool(
    ctx: &JobContext,
    program: &Path,
    args: &[String],
    fail_key: &str,
    poll: Duration,
    on_line: Option<LineHandler>,
    on_poll: Option<Box<dyn FnMut() + Send>>,
) -> Result<(), PipelineError> {
    check_cancel(ctx)?;
    append_log(ctx, &format!("$ {}", format_command(program, args)));
    if !program.exists() {
        return Err(PipelineError::with_params(
            "error.toolMissing",
            json!({ "tool": program.to_string_lossy() }),
        ));
    }
    let outcome = run_poll(RunOptions {
        program,
        args,
        log_path: &ctx.log_path,
        control: &ctx.control,
        poll,
        on_line,
        on_poll,
    })
    .map_err(|e| PipelineError::with_log(fail_key, json!({ "detail": e }), &ctx.log_path))?;
    if outcome.cancelled {
        return Err(PipelineError::cancelled());
    }
    if !outcome.status.success() {
        return Err(PipelineError::with_log(
            fail_key,
            json!({ "code": outcome.status.code() }),
            &ctx.log_path,
        ));
    }
    Ok(())
}

pub fn run_job(ctx: &JobContext) -> Result<JobDone, PipelineError> {
    let result = run_job_inner(ctx);
    // Failed and cancelled jobs used to leave their extracted/upscaled frames
    // behind because cleanup only ran on success.  Clean up on every path
    // unless the user asked to keep the temporary frames.
    if !ctx.settings.keep_temp {
        let _ = std::fs::remove_dir_all(&ctx.temp);
    } else if result.is_ok() {
        append_log(ctx, &format!("temp kept at {}", ctx.temp.display()));
    }
    result
}

fn run_job_inner(ctx: &JobContext) -> Result<JobDone, PipelineError> {
    let input = PathBuf::from(&ctx.job.input);
    if !input.is_file() {
        return Err(PipelineError::with_params(
            "error.inputMissing",
            json!({ "path": ctx.job.input }),
        ));
    }

    append_log(
        ctx,
        &format!(
            "job {} input={} model={} scale={} interp={} engine={}",
            ctx.job_id,
            ctx.job.input,
            ctx.settings.model,
            ctx.settings.scale,
            ctx.settings.interp,
            ctx.settings.engine
        ),
    );

    check_cancel(ctx)?;
    emit(
        &ctx.app,
        &ctx.job_id,
        "probe",
        1.0,
        "stage.probe",
        json!({}),
        None,
        None,
    );
    let probe_start = Instant::now();
    let info = probe::probe(&ctx.paths, &input).map_err(|e| {
        if e.log_tail.is_some() {
            e
        } else {
            PipelineError {
                log_tail: tail_file(&ctx.log_path, 4000),
                ..e
            }
        }
    })?;
    let probe_ms = probe_start.elapsed().as_millis() as u64;

    let output = resolve_output(ctx, &info)?;
    let output_display = path_string(&output);

    let in_dir = ctx.temp.join("in");
    let up_dir = ctx.temp.join("up");
    let interp_dir = ctx.temp.join("interp");
    for dir in [&in_dir, &up_dir, &interp_dir] {
        std::fs::create_dir_all(dir).map_err(|e| {
            PipelineError::with_params("error.tempDir", json!({ "detail": e.to_string() }))
        })?;
    }

    let mut timings: HashMap<String, u64> = HashMap::new();
    timings.insert("probe".into(), probe_ms);

    let trf = ctx.temp.join("transforms.trf");
    if ctx.settings.stabilize {
        let start = Instant::now();
        stabilize(ctx, &input, &trf)?;
        timings.insert("stabilize".into(), start.elapsed().as_millis() as u64);
    }

    check_cancel(ctx)?;
    let extract_start = Instant::now();
    let frames_in = extract(ctx, &input, &info, &in_dir, &trf)?;
    timings.insert("extract".into(), extract_start.elapsed().as_millis() as u64);
    if frames_in == 0 {
        return Err(PipelineError::with_log(
            "error.extractEmpty",
            json!({}),
            &ctx.log_path,
        ));
    }

    check_cancel(ctx)?;
    let upscale_start = Instant::now();
    let (frames_up, real_scale) = if ctx.settings.scale > 1 {
        upscale::run(ctx, &in_dir, &up_dir, frames_in, &info)?
    } else {
        (in_dir.clone(), 1)
    };
    timings.insert("upscale".into(), upscale_start.elapsed().as_millis() as u64);

    check_cancel(ctx)?;
    let interp_start = Instant::now();
    // The upscaler may legitimately produce a slightly different frame count
    // (for example a failed tile on the last frame).  Always interpolate the
    // frames that actually exist instead of trusting the probe.
    let frames_ready = count_files(&frames_up, "png");
    if frames_ready == 0 {
        return Err(PipelineError::with_log(
            "error.extractEmpty",
            json!({}),
            &ctx.log_path,
        ));
    }
    let (frames_final, fps_out, total_final) = if ctx.settings.interp > 1 && frames_ready > 1 {
        interpolate(
            ctx,
            &frames_up,
            &interp_dir,
            frames_ready,
            &info,
            real_scale,
        )?
    } else {
        let fps = format!("{}/{}", info.fps_num, info.fps_den);
        (frames_up, fps, frames_ready)
    };
    timings.insert("interp".into(), interp_start.elapsed().as_millis() as u64);

    check_cancel(ctx)?;
    let merge_start = Instant::now();
    merge::run(
        ctx,
        &frames_final,
        &input,
        &output,
        &info,
        real_scale,
        &fps_out,
        total_final,
    )?;
    timings.insert("merge".into(), merge_start.elapsed().as_millis() as u64);

    let elapsed_ms = ctx.started.elapsed().as_millis() as u64;
    timings.insert("total".into(), elapsed_ms);

    emit(
        &ctx.app,
        &ctx.job_id,
        "done",
        100.0,
        "stage.done",
        json!({}),
        None,
        None,
    );

    Ok(JobDone {
        job_id: ctx.job_id.clone(),
        output: output_display,
        elapsed_ms,
        width: info.width.saturating_mul(ctx.settings.scale as u32),
        height: info.height.saturating_mul(ctx.settings.scale as u32),
        fps: fps_out,
        frames: total_final,
        timings,
    })
}

fn stabilize(ctx: &JobContext, input: &Path, trf: &Path) -> Result<(), PipelineError> {
    emit(
        &ctx.app,
        &ctx.job_id,
        "stabilize",
        2.0,
        "stage.stabilizeDetect",
        json!({}),
        None,
        None,
    );
    let vf = format!(
        "vidstabdetect=shakiness=6:accuracy=12:result={}",
        filter_escape(trf)
    );
    let args = vec![
        "-hide_banner".to_string(),
        "-y".to_string(),
        "-i".to_string(),
        path_string(input),
        "-vf".to_string(),
        vf,
        "-f".to_string(),
        "null".to_string(),
        "-".to_string(),
    ];
    run_tool(
        ctx,
        &ctx.paths.ffmpeg,
        &args,
        "error.stabilizeFailed",
        Duration::from_millis(1000),
        None,
        None,
    )?;
    if !trf.exists() {
        return Err(PipelineError::with_log(
            "error.stabilizeFailed",
            json!({ "detail": "transforms file not created" }),
            &ctx.log_path,
        ));
    }
    emit(
        &ctx.app,
        &ctx.job_id,
        "stabilize",
        4.0,
        "stage.stabilizeApply",
        json!({}),
        None,
        None,
    );
    Ok(())
}

fn extract(
    ctx: &JobContext,
    input: &Path,
    info: &ProbeInfo,
    out_dir: &Path,
    trf: &Path,
) -> Result<u64, PipelineError> {
    emit(
        &ctx.app,
        &ctx.job_id,
        "extract",
        5.0,
        "stage.extract",
        json!({}),
        None,
        None,
    );
    let pattern = out_dir.join("frame_%08d.png");
    let mut args = vec![
        "-hide_banner".to_string(),
        "-y".to_string(),
        "-progress".to_string(),
        "pipe:1".to_string(),
        "-nostats".to_string(),
        "-i".to_string(),
        path_string(input),
    ];
    if ctx.settings.stabilize {
        let vf = format!(
            "vidstabtransform=input={}:smoothing={}:optzoom=1:interpol=bicubic,unsharp=5:5:0.8:3:3:0.4",
            filter_escape(trf),
            ctx.settings.smooth
        );
        args.push("-vf".into());
        args.push(vf);
    }
    args.push("-start_number".into());
    args.push("0".into());
    args.push(path_string(&pattern));

    let total = info
        .frames
        .unwrap_or_else(|| (info.duration * info.fps_value).round().max(0.0) as u64);
    let app = ctx.app.clone();
    let job_id = ctx.job_id.clone();
    let on_line = Arc::new(move |line: &str, stderr: bool| {
        if stderr {
            return;
        }
        if let Some(value) = line.strip_prefix("frame=") {
            if let Ok(frame) = value.trim().parse::<u64>() {
                let percent = if total > 0 {
                    5.0 + 10.0 * (frame as f32 / total as f32).min(1.0)
                } else {
                    10.0
                };
                emit(
                    &app,
                    &job_id,
                    "extract",
                    percent,
                    "stage.extract",
                    json!({}),
                    Some(frame),
                    if total > 0 { Some(total) } else { None },
                );
            }
        }
    });

    run_tool(
        ctx,
        &ctx.paths.ffmpeg,
        &args,
        "error.extractFailed",
        Duration::from_millis(500),
        Some(on_line),
        None,
    )?;
    let count = count_files(out_dir, "png");
    emit(
        &ctx.app,
        &ctx.job_id,
        "extract",
        15.0,
        "stage.extract",
        json!({}),
        Some(count),
        Some(count),
    );
    Ok(count)
}

fn interpolate(
    ctx: &JobContext,
    frames_dir: &Path,
    out_dir: &Path,
    frames_in: u64,
    info: &ProbeInfo,
    real_scale: u8,
) -> Result<(PathBuf, String, u64), PipelineError> {
    let model_dir = ctx
        .paths
        .model_dir("rife-v4.6", "rife-v4.6")
        .ok_or_else(|| PipelineError::new("error.rifeModelMissing"))?;
    if !model_dir.join("flownet.param").exists() || !model_dir.join("flownet.bin").exists() {
        return Err(PipelineError::new("error.rifeModelMissing"));
    }
    let total = frames_in.saturating_mul(ctx.settings.interp as u64);
    let mut args = vec![
        "-i".to_string(),
        path_string(frames_dir),
        "-o".to_string(),
        path_string(out_dir),
        "-m".to_string(),
        path_string(&model_dir),
        "-n".to_string(),
        total.to_string(),
        "-j".to_string(),
        "2:2:2".to_string(),
    ];
    if ctx.settings.gpu_id >= 0 {
        args.push("-g".into());
        args.push(ctx.settings.gpu_id.to_string());
    }
    let out_w = info.width.saturating_mul(real_scale as u32);
    let out_h = info.height.saturating_mul(real_scale as u32);
    if out_w.saturating_mul(out_h) > 1920 * 1080 {
        args.push("-u".into());
    }
    std::fs::create_dir_all(out_dir).map_err(|e| {
        PipelineError::with_params("error.tempDir", json!({ "detail": e.to_string() }))
    })?;

    emit(
        &ctx.app,
        &ctx.job_id,
        "interp",
        70.0,
        "stage.interpolate",
        json!({}),
        Some(0),
        Some(total),
    );
    let app = ctx.app.clone();
    let job_id = ctx.job_id.clone();
    let dir = out_dir.to_path_buf();
    let mut last = 0u64;
    let on_poll = Box::new(move || {
        let count = count_files(&dir, "png");
        if count != last {
            last = count;
            let percent = 70.0 + 15.0 * (count as f32 / total.max(1) as f32).min(1.0);
            emit(
                &app,
                &job_id,
                "interp",
                percent,
                "stage.interpolate",
                json!({}),
                Some(count),
                Some(total),
            );
        }
    });

    run_tool(
        ctx,
        &ctx.paths.rife,
        &args,
        "error.interpFailed",
        Duration::from_millis(500),
        None,
        Some(on_poll),
    )?;

    // RIFE writes plain `00000001.png` style names, while the rest of the
    // pipeline (and the merge step) expects `frame_%08d.png` starting at 0.
    normalize_interp_names(out_dir)?;

    let count = count_files(out_dir, "png");
    if count == 0 {
        return Err(PipelineError::with_log(
            "error.interpEmpty",
            json!({}),
            &ctx.log_path,
        ));
    }
    let fps_num = info.fps_num as u64 * ctx.settings.interp as u64;
    let fps = format!("{}/{}", fps_num, info.fps_den.max(1));
    emit(
        &ctx.app,
        &ctx.job_id,
        "interp",
        85.0,
        "stage.interpolate",
        json!({}),
        Some(count),
        Some(count),
    );
    Ok((out_dir.to_path_buf(), fps, count))
}

fn normalize_interp_names(dir: &Path) -> Result<(), PipelineError> {
    let mut frames: Vec<(u64, PathBuf)> = Vec::new();
    let entries = std::fs::read_dir(dir).map_err(|e| {
        PipelineError::with_params("error.interpFailed", json!({ "detail": e.to_string() }))
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("png"))
            != Some(true)
        {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .trim_start_matches("frame_");
        if let Ok(number) = stem.parse::<u64>() {
            frames.push((number, path));
        }
    }
    frames.sort_by_key(|(number, _)| *number);
    for (index, (_, path)) in frames.iter().enumerate() {
        let target = dir.join(format!("frame_{index:08}.png"));
        if *path != target {
            std::fs::rename(path, &target).map_err(|e| {
                PipelineError::with_params("error.interpFailed", json!({ "detail": e.to_string() }))
            })?;
        }
    }
    Ok(())
}

/// Build the output filename from the source stem and the current settings.
pub(crate) fn output_name(settings: &Settings, stem: &str) -> String {
    if settings.filename_pattern.trim().is_empty() {
        let mut name = stem.to_string();
        if settings.scale > 1 {
            name.push_str(&format!("_{}x", settings.scale));
        }
        if settings.interp > 1 {
            name.push_str(&format!("_{}xFPS", settings.interp));
        }
        if settings.stabilize {
            name.push_str("_stab");
        }
        if settings.scale == 1 && settings.interp == 1 && !settings.stabilize {
            name.push_str("_sr");
        }
        return format!("{name}.mp4");
    }

    let mut name = settings
        .filename_pattern
        .replace("{name}", stem)
        .replace("{scale}", &settings.scale.to_string())
        .replace("{interp}", &settings.interp.to_string())
        .replace("{model}", &settings.model)
        .replace("{crf}", &settings.crf.to_string());
    if Path::new(&name).extension().is_none() {
        name.push_str(".mp4");
    }
    name
}

fn resolve_output(ctx: &JobContext, info: &ProbeInfo) -> Result<PathBuf, PipelineError> {
    let input = PathBuf::from(&ctx.job.input);
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output")
        .to_string();

    let generated = output_name(&ctx.settings, &stem);

    let output = if let Some(explicit) = ctx.job.output.as_ref().filter(|s| !s.trim().is_empty()) {
        let path = PathBuf::from(explicit);
        if path.is_dir() || explicit.ends_with('/') || explicit.ends_with('\\') {
            path.join(&generated)
        } else {
            path
        }
    } else {
        let base = ctx
            .settings
            .output_dir
            .as_ref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| input.parent().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        base.join(&generated)
    };

    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            PipelineError::with_params("error.outputDir", json!({ "detail": e.to_string() }))
        })?;
    }
    let output = unique_suffix_path(&output);
    append_log(ctx, &format!("output {}", output.display()));
    let _ = info;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn settings(scale: u8, interp: u8, stabilize: bool) -> Settings {
        Settings {
            scale,
            interp,
            stabilize,
            ..Settings::default()
        }
    }

    #[test]
    fn resize_filter_downsamples_fixed_scale_engines() {
        assert_eq!(
            resize_filter(2, 4),
            "scale=trunc(iw*2/4/2)*2:trunc(ih*2/4/2)*2:flags=lanczos"
        );
        assert_eq!(
            resize_filter(3, 4),
            "scale=trunc(iw*3/4/2)*2:trunc(ih*3/4/2)*2:flags=lanczos"
        );
    }

    #[test]
    fn resize_filter_keeps_native_output_but_forces_even_dimensions() {
        assert_eq!(resize_filter(4, 4), "scale=trunc(iw/2)*2:trunc(ih/2)*2");
        assert_eq!(resize_filter(1, 1), "scale=trunc(iw/2)*2:trunc(ih/2)*2");
    }

    #[test]
    fn resize_filter_treats_zero_as_one() {
        assert_eq!(resize_filter(0, 0), "scale=trunc(iw/2)*2:trunc(ih/2)*2");
    }

    #[test]
    fn detail_filter_is_off_at_zero_and_scales_with_strength() {
        assert_eq!(detail_filter(0), None);
        assert_eq!(detail_filter(10), Some("cas=strength=0.09".to_string()));
        assert_eq!(detail_filter(50), Some("cas=strength=0.45".to_string()));
        assert_eq!(detail_filter(100), Some("cas=strength=0.90".to_string()));
        // Values above the UI range are clamped instead of producing an
        // invalid filter.
        assert_eq!(detail_filter(200), Some("cas=strength=0.90".to_string()));
    }

    #[test]
    fn default_names_describe_the_pipeline() {
        assert_eq!(output_name(&settings(4, 1, false), "clip"), "clip_4x.mp4");
        assert_eq!(
            output_name(&settings(2, 2, false), "clip"),
            "clip_2x_2xFPS.mp4"
        );
        assert_eq!(
            output_name(&settings(4, 2, true), "clip"),
            "clip_4x_2xFPS_stab.mp4"
        );
        assert_eq!(output_name(&settings(1, 1, false), "clip"), "clip_sr.mp4");
        assert_eq!(output_name(&settings(1, 1, true), "clip"), "clip_stab.mp4");
    }

    #[test]
    fn filename_patterns_expand_tokens_and_add_mp4() {
        let mut s = settings(2, 3, false);
        s.model = "realesr-animevideov3".into();
        s.crf = 18;
        s.filename_pattern = "{name}-{model}-{scale}x-{interp}fps-crf{crf}".into();
        assert_eq!(
            output_name(&s, "movie"),
            "movie-realesr-animevideov3-2x-3fps-crf18.mp4"
        );
    }

    #[test]
    fn filename_patterns_keep_an_explicit_extension() {
        let mut s = settings(2, 1, false);
        s.filename_pattern = "{name}_sr.mkv".into();
        assert_eq!(output_name(&s, "movie"), "movie_sr.mkv");
    }

    #[test]
    fn filename_patterns_ignore_blank_patterns() {
        let mut s = settings(2, 1, false);
        s.filename_pattern = "   ".into();
        assert_eq!(output_name(&s, "movie"), "movie_2x.mp4");
    }

    #[test]
    fn normalize_interp_names_sorts_and_reindexes_frames() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "00000010.png",
            "00000002.png",
            "00000007.png",
            "frame_00000003.png",
            "notes.txt",
        ] {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        normalize_interp_names(dir.path()).unwrap();
        let mut names: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".png"))
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "frame_00000000.png",
                "frame_00000001.png",
                "frame_00000002.png",
                "frame_00000003.png"
            ]
        );
        assert!(dir.path().join("notes.txt").exists());
    }

    #[test]
    fn normalize_interp_names_handles_an_empty_directory() {
        let dir = tempfile::tempdir().unwrap();
        normalize_interp_names(dir.path()).unwrap();
    }

    #[test]
    fn pipeline_errors_carry_the_expected_fields() {
        let err = PipelineError::cancelled();
        assert!(err.cancelled);
        assert_eq!(err.key, "error.cancelled");

        let err = PipelineError::with_params("error.toolMissing", json!({ "tool": "ffmpeg" }));
        assert!(!err.cancelled);
        assert_eq!(err.params["tool"], "ffmpeg");
        assert!(err.log_tail.is_none());
    }

    #[test]
    fn format_command_quotes_only_when_needed() {
        let text = format_command(
            Path::new("/bin/ffmpeg"),
            &[
                "-i".into(),
                "/tmp/a b.mp4".into(),
                "-vf".into(),
                "scale=2:2".into(),
            ],
        );
        assert_eq!(text, "/bin/ffmpeg -i \"/tmp/a b.mp4\" -vf scale=2:2");
    }

    #[test]
    fn format_command_escapes_embedded_quotes() {
        let text = format_command(Path::new("tool"), &[String::from("say \"hi\"")]);
        assert_eq!(text, "tool \"say \\\"hi\\\"\"");
    }
}
