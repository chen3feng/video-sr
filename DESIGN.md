# VideoSR design notes

**English** | [简体中文](DESIGN.zh-CN.md)

## Goals

1. Match or beat the original desktop app on the same hardware.
2. Use the best available engine per platform instead of copying one stack.
3. Keep the pipeline local, dependency-light and easy to package.
4. Make the inference engine the bottleneck, not frame I/O, encoding or UI.

## Why these engines

The original app used Real-ESRGAN ncnn (Vulkan) and RIFE ncnn on both
platforms. On Apple Silicon that leaves a lot of performance unused: ncnn
talks to the GPU through MoltenVK, while the same networks can run as CoreML
ML Programs on the Neural Engine.

We therefore use:

- **macOS:** CoreML ML Program, FP16, `ct.ImageType` input and `ct.TensorType`
  output, deployment target macOS 13. The upscaler sidecar tiles the frame,
  runs each tile on the ANE (or GPU/CPU), and stitches with half-overlap
  cropping. The output matches the ncnn implementation closely (PSNR > 50 dB
  on the validation patterns).
- **Windows and macOS fallback:** upstream Real-ESRGAN ncnn Vulkan and RIFE
  ncnn Vulkan. These are the same binaries the original app shipped, so
  performance is at least equivalent on identical hardware.

The engines are bundled. Models are separate data so they can be replaced or
downloaded without shipping a new binary.

## Process architecture

```
┌───────────────────────────── Tauri app ─────────────────────────────┐
│  WebView (src/)                 Rust core (src-tauri/src/)          │
│  - UI state                     - commands (IPC)                    │
│  - queue rendering              - batch thread                      │
│  - i18n                         - pipeline stages                   │
│  - preview requests             - process supervision               │
│                                 - model registry / downloads        │
└───────────────┬─────────────────────────────┬───────────────────────┘
                │ Tauri events                │ child processes
                ▼                             ▼
        job-progress / done            ffmpeg, ffprobe,
        model-download / installed     realesrgan-ncnn-vulkan,
                                       rife-ncnn-vulkan,
                                       videosr-coreml
```

- One batch runs at a time. `BatchState` holds an atomic `running` flag and a
  `JobControl` with a cancellation flag and the current child PID.
- Each job runs on a dedicated thread. Commands return immediately; progress
  is pushed to the WebView through Tauri events.
- Child processes run in their own process group on Unix and with
  `CREATE_NO_WINDOW` on Windows. Cancellation sends `SIGTERM`/`SIGKILL` to the
  group or `taskkill /T /F` on Windows.
- On Windows, the resource directory and `resources/win` are prepended to
  `PATH` so the OpenMP runtime DLLs shipped with the ncnn sidecars resolve.

## Pipeline stages

`pipeline::run_job` is a straight-line function with explicit progress bands:

| Stage            | Progress | Notes                                                                  |
| ---------------- | -------- | ---------------------------------------------------------------------- |
| probe            | 1%       | ffprobe JSON; rejects audio-only/attached-pic streams                  |
| stabilize detect | 2–4%     | `vidstabdetect` writes `transforms.trf`                                |
| extract          | 5–15%    | PNG sequence `frame_%08d.png`, optional `vidstabtransform` + `unsharp` |
| upscale          | 15–70%   | CoreML or ncnn; native scale, then Lanczos + CAS if needed             |
| interpolate      | 70–85%   | RIFE `-n frames*interp`, `-u` for >1080p                               |
| merge            | 85–99%   | image sequence + original audio, libx264 CRF, `+faststart`             |
| done             | 100%     | temp cleanup unless keep-temp                                          |

Details that matter:

- Frame extraction uses `-start_number 0`. RIFE writes `00000001.png` style
  names, so `normalize_interp_names` renames them to the pipeline's
  `frame_%08d.png` contract before merging.
- Interpolation uses the number of frames that actually exist after upscaling,
  not the probe estimate. This avoids short or failed last frames.
- Merge tries stream-copy for audio and retries with AAC 192k if the source
  codec cannot be copied into MP4.
- Output names are resolved before encoding and de-duplicated with `_2`, `_3`
  suffixes so a batch never overwrites an existing file or its input.
- GAN-based upscalers trade texture for a clean, low-noise result, which reads
  as smoothed skin on live-action footage. After upscaling, `detail_filter`
  appends FFmpeg's contrast-adaptive sharpener (`cas=strength=0..0.9`) so local
  contrast can be restored without halo artefacts. The strength comes from the
  `detail` setting (default 25, 0 disables the filter); the preview applies the
  same filter chain so it matches the final output.
- Engine choice in `auto` mode prefers the engine that produces the requested
  scale natively. `realesr-animevideov3` ships native 2x/3x ncnn weights, so
  2x/3x use ncnn, while 4x still prefers CoreML. Models with a fixed 4x network
  (`realesrgan-x4plus`, `realesrgan-x4plus-anime`) always use CoreML on macOS
  and downsample with Lanczos afterwards.

## CoreML sidecar

`src-tauri/coreml/main.swift` is a small Swift CLI:

```
videosr-coreml --input <file|dir> --output <file|dir> --model <x.mlmodelc>
               [--compute all|ane|gpu|cpu] [--overlap N] [--tile N]
```

- Loads the compiled `.mlmodelc` and reads the input image constraint to pick
  the tile size (256 for the v3 models, 512 for x4plus).
- Converts each tile to a BGRA `CVPixelBuffer`, runs the model, copies the
  FP16 NCHW output to RGBA, and writes a PNG through ImageIO.
- Overlap is split at the midpoint between adjacent tiles, which avoids seams
  and gaps.
- `rgbaBytes` deliberately does not flip the CGBitmapContext; its memory is
  already top-row-first. An earlier flip caused vertically mirrored output.
- Progress is printed as `FRAME <i> <n>` and `DONE <path>`.

The model conversion script used during development lives outside the app
build; the compiled `.mlmodelc` directories are checked in with the models.

## Models and distribution

`model_registry.rs` is the single source of truth for model metadata: scales,
ncnn directory/name, native scale, CoreML directory and tile size, license and
homepage. The default settings use `realesrgan-x4plus` at 2x, which keeps more
texture on live-action skin than the anime-tuned models; `recommended` in the
registry drives the UI badge, not the default. `Paths` resolves a file by
checking the user data directory first, then the app resources, so a downloaded
pack overrides a bundled one.

The download manager (`models.rs`) reads `resources/models.json`:

```json
{
  "version": 1,
  "baseUrl": "https://example.invalid/models",
  "models": [
    {
      "id": "realesrgan-x4plus",
      "files": {
        "macos-arm64": [
          { "path": "realesrgan-x4plus/realesrgan-x4plus.bin", "size": 33424520, "sha256": "..." }
        ]
      }
    }
  ]
}
```

Downloads use `.part` files, SHA-256 and size verification, three attempts,
and progress events. Zip entries are extracted with `enclosed_name` to prevent
path traversal. With an empty `baseUrl` the app uses bundled models and
disables download buttons.

## Frontend

- Plain HTML/CSS/JS served from `src/`; no bundler or framework.
- `app.js` keeps a single `state` object and renders from it. Progress events
  update only the affected job row (queued through `requestAnimationFrame`).
- `i18n.js` loads flat JSON dictionaries, detects the system language, falls
  back to English, and emits `i18n:changed`. The backend never sends localized
  text: errors and stages are keys plus parameters.
- The preview extracts a 720 px frame, runs the selected engine, and returns a
  base64 PNG. Changing settings marks the preview stale instead of silently
  showing an outdated result. The divider between the original and upscaled
  halves is pointer-draggable and keyboard-adjustable (`role="separator"`).
- Drag and drop uses the Tauri webview drag-drop event, with an HTML5 fallback.

## Error model

`PipelineError` carries a translation key, a JSON parameter object, an optional
log tail and a cancelled flag. The frontend maps keys to localized strings and
shows the log tail in the job row/log drawer. Model download errors use the
same key|detail convention so the UI can distinguish a configuration problem
from a network failure.

## Testing and quality gates

- Rust unit tests sit in `#[cfg(test)]` modules next to the code they cover and
  avoid spawning sidecars: settings normalization, preset merging, model
  resolution and engine selection, filename templates, frame renumbering,
  ffmpeg escaping, download verification and zip extraction, GPU JSON parsing,
  and the error-key mapping. Filesystem tests use `tempfile`.
- Node tests (`node --test`) load `i18n.js` in a `vm` sandbox with stubbed
  `localStorage`, `navigator` and `fetch`, and cross-check both locale files
  against the keys used in `index.html`, `app.js` and the Rust sources.
- `npm run check` (ESLint, Prettier, Node tests) and `npm run check:rust`
  (`rustfmt --check`, `clippy -D warnings`) are the local gates; CI runs the
  same commands on every push and pull request.

## Packaging

- Tauri sidecars use the target-triple naming convention:
  `ffmpeg-<triple>[.exe]`, and so on. The CoreML helper is macOS-only and is
  added through `tauri.macos.conf.json`.
- Models and `models.json` are Tauri resources. Windows additionally ships the
  ncnn DLLs in `resources/win`.
- CI builds a DMG on `macos-14` and an NSIS installer on `windows-latest`,
  caching the downloaded sidecars and the FFmpeg build.
- No signing or notarization is configured.

## Future work

- Point `models.json` at a release host and move the large packs out of the
  installer.
- Add a per-job output override in the queue UI (the backend already accepts
  one).
- Add AV1/HEVC encoding options and a hardware encoder path.
- Exercise the Windows build on real hardware and add a Windows self-test.
