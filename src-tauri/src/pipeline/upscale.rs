use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use crate::model_registry::{self, ncnn_model_name};
use crate::procutil::{count_files, path_string};

use super::probe::ProbeInfo;
use super::{emit, run_tool, JobContext, PipelineError};

pub fn run(
    ctx: &JobContext,
    input_dir: &Path,
    output_dir: &Path,
    frames: u64,
    _info: &ProbeInfo,
) -> Result<(PathBuf, u8), PipelineError> {
    let def = model_registry::find(&ctx.settings.model).ok_or_else(|| {
        PipelineError::with_params("error.modelUnknown", json!({ "model": ctx.settings.model }))
    })?;
    if def.kind != "upscale" {
        return Err(PipelineError::with_params(
            "error.modelUnknown",
            json!({ "model": ctx.settings.model }),
        ));
    }

    let (coreml_ok, ncnn_ok, _) = model_registry::installed(&ctx.paths, def);
    let engine = model_registry::select_engine(
        coreml_ok,
        ncnn_ok,
        &ctx.settings.engine,
        ctx.settings.scale,
        def.ncnn_native_scale,
    )
    .map_err(|key| PipelineError::with_params(key, json!({ "model": def.id })))?;

    std::fs::create_dir_all(output_dir).map_err(|e| {
        PipelineError::with_params("error.tempDir", json!({ "detail": e.to_string() }))
    })?;

    if engine == "coreml" {
        run_coreml(ctx, def, input_dir, output_dir, frames)
    } else {
        run_ncnn(ctx, def, input_dir, output_dir, frames)
    }
}

fn run_coreml(
    ctx: &JobContext,
    def: &'static model_registry::ModelDef,
    input_dir: &Path,
    output_dir: &Path,
    frames: u64,
) -> Result<(PathBuf, u8), PipelineError> {
    let sidecar = ctx
        .paths
        .coreml
        .as_ref()
        .filter(|p| p.exists())
        .ok_or_else(|| PipelineError::new("error.coremlUnavailable"))?;
    let coreml_dir = def
        .coreml_dir
        .ok_or_else(|| PipelineError::new("error.coremlModelMissing"))?;
    let model_path = ctx.paths.model_file(def.id, coreml_dir).ok_or_else(|| {
        PipelineError::with_params("error.coremlModelMissing", json!({ "model": def.id }))
    })?;

    let args = vec![
        "--input".to_string(),
        path_string(input_dir),
        "--output".to_string(),
        path_string(output_dir),
        "--model".to_string(),
        path_string(&model_path),
        "--compute".to_string(),
        ctx.settings.coreml_compute.clone(),
    ];

    emit(
        &ctx.app,
        &ctx.job_id,
        "upscale",
        15.0,
        "stage.upscaleCoreml",
        json!({ "model": def.id }),
        Some(0),
        Some(frames),
    );

    let app = ctx.app.clone();
    let job_id = ctx.job_id.clone();
    let on_line = Arc::new(move |line: &str, stderr: bool| {
        if stderr {
            return;
        }
        if let Some(rest) = line.strip_prefix("FRAME ") {
            let mut parts = rest.split_whitespace();
            if let (Some(done), Some(total)) = (parts.next(), parts.next()) {
                if let (Ok(done), Ok(total)) = (done.parse::<u64>(), total.parse::<u64>()) {
                    let percent = if total > 0 {
                        15.0 + 55.0 * (done as f32 / total as f32).min(1.0)
                    } else {
                        70.0
                    };
                    emit(
                        &app,
                        &job_id,
                        "upscale",
                        percent,
                        "stage.upscaleCoreml",
                        json!({ "model": def.id }),
                        Some(done),
                        Some(total),
                    );
                }
            }
        }
    });

    let app = ctx.app.clone();
    let job_id = ctx.job_id.clone();
    let dir = output_dir.to_path_buf();
    let mut last = 0u64;
    let on_poll = Box::new(move || {
        let count = count_files(&dir, "png");
        if count != last {
            last = count;
            let percent = 15.0 + 55.0 * (count as f32 / frames.max(1) as f32).min(1.0);
            emit(
                &app,
                &job_id,
                "upscale",
                percent,
                "stage.upscaleCoreml",
                json!({ "model": def.id }),
                Some(count),
                Some(frames),
            );
        }
    });

    run_tool(
        ctx,
        sidecar,
        &args,
        "error.upscaleFailed",
        Duration::from_millis(500),
        Some(on_line),
        Some(on_poll),
    )?;

    let count = count_files(output_dir, "png");
    if count == 0 {
        return Err(PipelineError::with_params(
            "error.upscaleFailed",
            json!({ "detail": "no output frames" }),
        ));
    }
    emit(
        &ctx.app,
        &ctx.job_id,
        "upscale",
        70.0,
        "stage.upscaleDone",
        json!({ "model": def.id }),
        Some(count),
        Some(count),
    );
    Ok((output_dir.to_path_buf(), 4))
}

fn run_ncnn(
    ctx: &JobContext,
    def: &'static model_registry::ModelDef,
    input_dir: &Path,
    output_dir: &Path,
    frames: u64,
) -> Result<(PathBuf, u8), PipelineError> {
    let ncnn_dir = def
        .ncnn_dir
        .ok_or_else(|| PipelineError::new("error.ncnnModelMissing"))?;
    let model_dir = ctx.paths.model_dir(def.id, ncnn_dir).ok_or_else(|| {
        PipelineError::with_params("error.ncnnModelMissing", json!({ "model": def.id }))
    })?;
    let model_name = ncnn_model_name(def, ctx.settings.scale).ok_or_else(|| {
        PipelineError::with_params("error.ncnnModelMissing", json!({ "model": def.id }))
    })?;
    if !model_dir.join(format!("{model_name}.param")).exists()
        || !model_dir.join(format!("{model_name}.bin")).exists()
    {
        return Err(PipelineError::with_params(
            "error.ncnnModelMissing",
            json!({ "model": def.id, "scale": ctx.settings.scale }),
        ));
    }
    let real_scale = if def.ncnn_native_scale == 0 {
        ctx.settings.scale
    } else {
        def.ncnn_native_scale
    };

    let mut args = vec![
        "-i".to_string(),
        path_string(input_dir),
        "-o".to_string(),
        path_string(output_dir),
        "-m".to_string(),
        path_string(&model_dir),
        "-n".to_string(),
        model_name,
        "-s".to_string(),
        real_scale.to_string(),
        "-f".to_string(),
        "png".to_string(),
        "-j".to_string(),
        "4:4:4".to_string(),
    ];
    if ctx.settings.gpu_id >= 0 {
        args.push("-g".into());
        args.push(ctx.settings.gpu_id.to_string());
    }

    emit(
        &ctx.app,
        &ctx.job_id,
        "upscale",
        15.0,
        "stage.upscaleNcnn",
        json!({ "model": def.id }),
        Some(0),
        Some(frames),
    );

    let app = ctx.app.clone();
    let job_id = ctx.job_id.clone();
    let dir = output_dir.to_path_buf();
    let mut last = 0u64;
    let on_poll = Box::new(move || {
        let count = count_files(&dir, "png");
        if count != last {
            last = count;
            let percent = 15.0 + 55.0 * (count as f32 / frames.max(1) as f32).min(1.0);
            emit(
                &app,
                &job_id,
                "upscale",
                percent,
                "stage.upscaleNcnn",
                json!({ "model": def.id }),
                Some(count),
                Some(frames),
            );
        }
    });

    run_tool(
        ctx,
        &ctx.paths.realesrgan,
        &args,
        "error.upscaleFailed",
        Duration::from_millis(500),
        None,
        Some(on_poll),
    )?;

    let count = count_files(output_dir, "png");
    if count == 0 {
        return Err(PipelineError::with_params(
            "error.upscaleFailed",
            json!({ "detail": "no output frames" }),
        ));
    }
    emit(
        &ctx.app,
        &ctx.job_id,
        "upscale",
        70.0,
        "stage.upscaleDone",
        json!({ "model": def.id }),
        Some(count),
        Some(count),
    );
    Ok((output_dir.to_path_buf(), real_scale))
}
