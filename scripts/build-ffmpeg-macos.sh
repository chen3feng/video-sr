#!/usr/bin/env bash
# Build a static FFmpeg/ffprobe with libx264, libvidstab and zlib on macOS.
# Usage: scripts/build-ffmpeg-macos.sh [output-dir]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/src-tauri/binaries}"
BUILD="${VIDEOSR_FFMPEG_BUILD:-$ROOT/.build/ffmpeg}"
PREFIX="$BUILD/prefix"
FFMPEG_VERSION="${FFMPEG_VERSION:-8.1.2}"

mkdir -p "$BUILD" "$PREFIX/lib/pkgconfig" "$PREFIX/include" "$OUT"

if ! command -v cmake >/dev/null 2>&1; then
  brew install cmake
fi
if [ ! -f "$(brew --prefix x264 2>/dev/null)/lib/libx264.a" ]; then
  brew install x264
fi
X264="$(brew --prefix x264)"

# ---- vid.stab (static) -----------------------------------------------------
if [ ! -d "$BUILD/vid.stab" ]; then
  git clone --depth 1 https://github.com/georgmartius/vid.stab.git "$BUILD/vid.stab"
fi
if [ ! -f "$PREFIX/lib/libvidstab.a" ]; then
  cmake -S "$BUILD/vid.stab" -B "$BUILD/build-vidstab" \
    -DCMAKE_INSTALL_PREFIX="$PREFIX" \
    -DCMAKE_BUILD_TYPE=Release \
    -DBUILD_SHARED_LIBS=OFF \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0
  cmake --build "$BUILD/build-vidstab" -j "$(sysctl -n hw.ncpu)"
  cmake --install "$BUILD/build-vidstab"
fi

# ---- zlib (static) ---------------------------------------------------------
if [ ! -f "$PREFIX/lib/libz.a" ]; then
  if [ ! -f "$BUILD/zlib-1.3.1.tar.gz" ]; then
    curl -L --retry 5 -o "$BUILD/zlib-1.3.1.tar.gz" \
      https://github.com/madler/zlib/releases/download/v1.3.1/zlib-1.3.1.tar.gz
  fi
  tar xf "$BUILD/zlib-1.3.1.tar.gz" -C "$BUILD"
  (
    cd "$BUILD/zlib-1.3.1"
    CFLAGS="-fPIC -mmacosx-version-min=13.0" ./configure --prefix="$PREFIX" --static
    make -j "$(sysctl -n hw.ncpu)"
    make install
  )
fi

# ---- x264 ------------------------------------------------------------------
rm -f "$PREFIX/lib/libx264.a"
cp "$X264/lib/libx264.a" "$PREFIX/lib/"
cp "$X264/include/x264.h" "$PREFIX/include/"
cp "$X264/include/x264_config.h" "$PREFIX/include/"
cat > "$PREFIX/lib/pkgconfig/x264.pc" <<EOF
prefix=$PREFIX
exec_prefix=\${prefix}
libdir=\${prefix}/lib
includedir=\${prefix}/include

Name: x264
Description: H.264 encoder
Version: 3222
Libs: -L\${libdir} -lx264
Libs.private: -lpthread -lm
Cflags: -I\${includedir}
EOF

# ---- FFmpeg ----------------------------------------------------------------
if [ ! -f "$BUILD/ffmpeg-$FFMPEG_VERSION.tar.xz" ]; then
  curl -L --retry 5 -o "$BUILD/ffmpeg-$FFMPEG_VERSION.tar.xz" \
    "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz"
fi
if [ ! -d "$BUILD/ffmpeg-$FFMPEG_VERSION" ]; then
  tar xf "$BUILD/ffmpeg-$FFMPEG_VERSION.tar.xz" -C "$BUILD"
fi

cd "$BUILD/ffmpeg-$FFMPEG_VERSION"
make distclean >/dev/null 2>&1 || true
export PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig"
export MACOSX_DEPLOYMENT_TARGET=13.0
./configure \
  --prefix="$BUILD/out" \
  --enable-gpl --enable-version3 \
  --enable-static --disable-shared \
  --disable-doc --disable-ffplay --disable-debug \
  --disable-autodetect \
  --enable-zlib \
  --enable-libx264 --enable-libvidstab \
  --pkg-config-flags=--static \
  --extra-cflags="-I$PREFIX/include -mmacosx-version-min=13.0" \
  --extra-ldflags="-L$PREFIX/lib -mmacosx-version-min=13.0"
make -j "$(sysctl -n hw.ncpu)"
make install

case "$(uname -m)" in
  arm64) TRIPLE=aarch64-apple-darwin ;;
  x86_64) TRIPLE=x86_64-apple-darwin ;;
  *) echo "unsupported arch: $(uname -m)" >&2; exit 1 ;;
esac

cp "$BUILD/out/bin/ffmpeg" "$OUT/ffmpeg-$TRIPLE"
cp "$BUILD/out/bin/ffprobe" "$OUT/ffprobe-$TRIPLE"
chmod +x "$OUT/ffmpeg-$TRIPLE" "$OUT/ffprobe-$TRIPLE"

"$OUT/ffmpeg-$TRIPLE" -hide_banner -version | head -1
"$OUT/ffmpeg-$TRIPLE" -hide_banner -filters 2>/dev/null | grep -E 'vidstab(detect|transform)' || {
  echo "vid.stab filters missing" >&2
  exit 1
}
"$OUT/ffmpeg-$TRIPLE" -hide_banner -encoders 2>/dev/null | grep -E ' png ' >/dev/null || {
  echo "PNG encoder missing" >&2
  exit 1
}
