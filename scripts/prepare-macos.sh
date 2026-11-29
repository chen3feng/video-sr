#!/usr/bin/env bash
# Prepare macOS sidecars for a local build or CI run.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/src-tauri/binaries"
CACHE="${VIDEOSR_CACHE:-$ROOT/.build/cache}"
mkdir -p "$BIN" "$CACHE"

ARCH="$(uname -m)"
case "$ARCH" in
  arm64) TRIPLE=aarch64-apple-darwin; SWIFT_TARGET=arm64-apple-macos13.0 ;;
  x86_64) TRIPLE=x86_64-apple-darwin; SWIFT_TARGET=x86_64-apple-macos13.0 ;;
  *) echo "unsupported arch: $ARCH" >&2; exit 1 ;;
esac

# ---- CoreML helper ---------------------------------------------------------
CORE="$BIN/videosr-coreml-$TRIPLE"
if [ ! -x "$CORE" ] || [ "$ROOT/src-tauri/coreml/main.swift" -nt "$CORE" ]; then
  echo "building $CORE"
  xcrun swiftc -O -target "$SWIFT_TARGET" \
    -o "$CORE" "$ROOT/src-tauri/coreml/main.swift"
  chmod +x "$CORE"
fi

# ---- Real-ESRGAN ncnn ------------------------------------------------------
RESRGAN="$BIN/realesrgan-ncnn-vulkan-$TRIPLE"
if [ ! -x "$RESRGAN" ]; then
  ZIP="$CACHE/realesrgan-ncnn-vulkan-macos.zip"
  if [ ! -f "$ZIP" ]; then
    curl -L --retry 5 -o "$ZIP" \
      https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-macos.zip
  fi
  rm -rf "$CACHE/realesrgan-macos"
  mkdir -p "$CACHE/realesrgan-macos"
  unzip -q -j "$ZIP" '*realesrgan-ncnn-vulkan' -d "$CACHE/realesrgan-macos"
  cp "$CACHE/realesrgan-macos/realesrgan-ncnn-vulkan" "$RESRGAN"
  chmod +x "$RESRGAN"
fi

# ---- RIFE ncnn -------------------------------------------------------------
RIFE="$BIN/rife-ncnn-vulkan-$TRIPLE"
if [ ! -x "$RIFE" ]; then
  ZIP="$CACHE/rife-ncnn-vulkan-macos.zip"
  if [ ! -f "$ZIP" ]; then
    curl -L --retry 5 -o "$ZIP" \
      https://github.com/nihui/rife-ncnn-vulkan/releases/download/20221029/rife-ncnn-vulkan-20221029-macos.zip
  fi
  rm -rf "$CACHE/rife-macos"
  mkdir -p "$CACHE/rife-macos"
  unzip -q -j "$ZIP" '*rife-ncnn-vulkan' -d "$CACHE/rife-macos"
  cp "$CACHE/rife-macos/rife-ncnn-vulkan" "$RIFE"
  chmod +x "$RIFE"
fi

# ---- FFmpeg ----------------------------------------------------------------
if [ ! -x "$BIN/ffmpeg-$TRIPLE" ] || [ ! -x "$BIN/ffprobe-$TRIPLE" ]; then
  "$ROOT/scripts/build-ffmpeg-macos.sh" "$BIN"
fi

# ---- sanity ----------------------------------------------------------------
for f in \
  "videosr-coreml-$TRIPLE" \
  "realesrgan-ncnn-vulkan-$TRIPLE" \
  "rife-ncnn-vulkan-$TRIPLE" \
  "ffmpeg-$TRIPLE" \
  "ffprobe-$TRIPLE"; do
  if [ ! -x "$BIN/$f" ]; then
    echo "missing sidecar: $f" >&2
    exit 1
  fi
done
for d in \
  "src-tauri/resources/models/realesr-animevideov3" \
  "src-tauri/resources/models/realesrgan-x4plus" \
  "src-tauri/resources/models/realesrgan-x4plus-anime" \
  "src-tauri/resources/models/rife-v4.6"; do
  if [ ! -d "$ROOT/$d" ]; then
    echo "missing models: $d" >&2
    exit 1
  fi
done
echo "macOS sidecars ready in $BIN"
