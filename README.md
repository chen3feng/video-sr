# VideoSR

**English** | [简体中文](README.zh-CN.md)

A local-first video super-resolution and frame-interpolation desktop app for
Apple Silicon macOS and Windows x64, with a new UI and a native CoreML engine
on macOS.

Everything runs on your machine. There is no account, activation server,
watermark or telemetry.

## Features

- **Upscale** with Real-ESRGAN models at 2x/3x/4x.
- **Interpolate** to 2x/3x/4x frame rate with RIFE v4.6.
- **Stabilize** shaky footage with a two-pass vid.stab analysis.
- **Batch queue** with per-job progress, logs, retry and open-output actions.
- **Presets** (six built in, plus your own).
- **Detail strength**: contrast-adaptive sharpening after upscaling to counter
  the smoothed look of GAN models.
- **Before/after preview** with a draggable split and a time scrubber.
- **Model manager** with install/repair/delete and a download manifest.
- **Chinese and English UI**, following the system language on first launch.
- **macOS native acceleration** through CoreML ML Program (ANE/GPU/CPU).
- **ncnn Vulkan** fallback on macOS and the default engine on Windows.

## Pipeline

```text
input ──► ffprobe ──► [vid.stab detect]
                         │
                         ▼
                 ffmpeg PNG frames
                         │
                         ▼
          Real-ESRGAN (CoreML or ncnn)   (optional, scale > 1)
                         │
                         ▼
                 RIFE ncnn (optional)     (interp > 1)
                         │
                         ▼
        ffmpeg + libx264 CRF N + original audio
```

Temporary frames live in the app cache directory and are removed after each job
(whether it succeeds, fails or is cancelled) unless _Keep temporary frames_ is
enabled. Leftovers from a crash are swept on the next launch. Job logs are
written to the app log directory and can be opened from the status bar.

## Requirements

- macOS 13+ on Apple Silicon, or Windows 10/11 x64.
- Node.js 20+ and Rust stable for building.
- A Vulkan-capable GPU for the ncnn engine. CoreML uses the Apple Neural
  Engine on Apple Silicon.

## Build (macOS)

```bash
npm install
./scripts/prepare-macos.sh      # downloads/builds sidecars, compiles the CoreML helper
npm run dev                     # development window
npm run build:mac               # .app + .dmg in src-tauri/target/.../bundle
```

`prepare-macos.sh` builds a static FFmpeg 8.1.2 with libx264, libvidstab and
zlib. The first run takes several minutes; later runs reuse `.build/` and
`src-tauri/binaries/`.

## Build (Windows)

On a Windows machine with Rust and Node installed:

```powershell
npm install
pwsh scripts/prepare-windows.ps1
npm run build:win
```

The script downloads the FFmpeg essentials build and the upstream Real-ESRGAN
and RIFE ncnn packages, renames the executables for Tauri's sidecar naming,
and puts the OpenMP runtime DLLs in `src-tauri/resources/win/`.

The repository also contains a GitHub Actions workflow
(`.github/workflows/build.yml`) that builds both platforms and uploads the DMG
and NSIS installer as artifacts.

## Development

```bash
npm install
npm run dev            # development window
npm run check          # ESLint + Prettier check + Node unit tests
npm run test:rust      # Rust unit tests
npm run check:rust     # rustfmt --check + clippy -D warnings
```

Unit tests cover the pure parts of the pipeline: settings normalization, preset
merging, model resolution and engine selection, filename templates, frame
renumbering, ffmpeg argument escaping, download checksums and zip extraction,
GPU JSON parsing, and locale key parity. The UI is exercised with Playwright
during development but is not part of CI because it needs a browser download.

CI (`.github/workflows/ci.yml`) runs on every push and pull request:

- `frontend`: Node 20, `npm ci`, then `npm run check`.
- `rust`: macOS runner, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`.

`build.yml` is kept for packaging and runs on pushes to `main`, version tags
and manual dispatch.

## Models

Models are stored under `src-tauri/resources/models/<model-id>/` and are
bundled with the app in this version:

| Model                     | Kind          | Engine        | Native scale |
| ------------------------- | ------------- | ------------- | ------------ |
| `realesr-animevideov3`    | upscale       | CoreML + ncnn | 2/3/4        |
| `realesr-general-x4v3`    | upscale       | CoreML        | 4            |
| `realesrgan-x4plus`       | upscale       | CoreML + ncnn | 4            |
| `realesrgan-x4plus-anime` | upscale       | CoreML + ncnn | 4            |
| `rife-v4.6`               | interpolation | ncnn          | —            |

The default model is `realesrgan-x4plus`, which keeps more texture on
live-action skin; the anime models are intended for animation.

When a network is faster than 4x, the app runs the network at its native scale
and downsamples to the requested size with Lanczos. This keeps quality high
without maintaining a separate network per scale.

In automatic engine mode the app prefers an engine that can produce the
requested scale natively. `realesr-animevideov3` has native 2x/3x ncnn
weights, so 2x/3x runs use ncnn instead of the fixed-4x CoreML path; at 4x,
CoreML remains the default because it is faster.

The model manager also understands a download manifest
(`src-tauri/resources/models.json`). Set `baseUrl` to a release host and add
per-platform file entries to enable on-demand downloads; downloaded packs go
to the user data directory and take precedence over bundled files. With an
empty `baseUrl`, the bundled copies are used and the download buttons are
disabled.

## Project layout

```text
src/                    frontend (plain HTML/CSS/JS, no build step)
  index.html
  app.js
  i18n.js
  locales/{en-US,zh-CN}.json
tests/                  Node unit tests for i18n and locale parity
src-tauri/
  src/                  Rust backend: commands, pipeline, model registry
  coreml/main.swift     CoreML upscaler sidecar
  binaries/             sidecars (gitignored; prepared by scripts)
  resources/models/     bundled models
scripts/                sidecar and FFmpeg build helpers
.github/workflows/      ci.yml (checks) and build.yml (packaging)
```

## Performance notes

Measured on an Apple Silicon machine with the CoreML engine:

- `realesr-animevideov3` 4x, 256 px tiles: about 9.5 ms per tile on the ANE.
- `realesrgan-x4plus-anime` 4x, 512 px tiles: about 200 ms per tile.
- `realesrgan-x4plus` 4x, 512 px tiles: about 680 ms per tile on the ANE
  (`all` and GPU compute are slower for this network).

On a 3-second 320x180 test clip, the full CoreML 2x pipeline processed 90
frames in about 7.8 s including process startup and model load; the ncnn
pipeline took about 16.7 s. CoreML output matches ncnn closely (PSNR above
50 dB on the test patterns used during development).

The pipeline is designed so the inference engine is the bottleneck, not the
frame extraction, merging or UI.

## Known limitations

- Windows builds are produced by CI and have not been exercised on Windows
  hardware in the development environment used for this version.
- CoreML packs are macOS-only; on Windows the CoreML-only
  `realesr-general-x4v3` model is hidden.
- The model download server is not configured in this version, so the app
  relies on bundled models.
- There is no code signing or notarization; the first launch may need a
  right-click → Open on macOS or an "unblock" on Windows.

## Third-party software

See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and
`src-tauri/resources/LICENSES/`. FFmpeg is built with
`--enable-gpl --enable-version3`, so the distributed binaries are GPLv3; x264
is GPL and vid.stab is LGPL. If you redistribute a build, comply with those
licenses.
