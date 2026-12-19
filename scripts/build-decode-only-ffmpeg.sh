#!/usr/bin/env bash
# Reproducible Decode-Only FFmpeg builder for Saker macOS arm64 distribution slimming.
# Strips all software encoders (libx265, libx264, libSvtAv1Enc, libvpx), muxers, and capture
# devices so Saker.app drops from ~71 MB (Homebrew full FFmpeg) to ~32-38 MB.
#
# Usage:
#   ./scripts/build-decode-only-ffmpeg.sh [PREFIX=/tmp/saker-ffmpeg-decode-only]
set -euo pipefail

PREFIX="${1:-/tmp/saker-ffmpeg-decode-only}"
FFMPEG_VER="${FFMPEG_VER:-7.1.1}"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

echo "=== Downloading FFmpeg ${FFMPEG_VER} ==="
curl -fsSL "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VER}.tar.xz" -o "$WORK_DIR/ffmpeg.tar.xz"
tar -xf "$WORK_DIR/ffmpeg.tar.xz" -C "$WORK_DIR"
cd "$WORK_DIR/ffmpeg-${FFMPEG_VER}"

echo "=== Configuring Decode-Only ARM64 Apple Silicon FFmpeg (VideoToolbox + CoreAudio) ==="
./configure \
  --prefix="$PREFIX" \
  --arch=arm64 \
  --enable-shared \
  --disable-static \
  --disable-programs \
  --disable-doc \
  --disable-debug \
  --disable-encoders \
  --disable-muxers \
  --disable-devices \
  --disable-avdevice \
  --disable-postproc \
  --enable-videotoolbox \
  --enable-audiotoolbox \
  --enable-neon \
  --enable-pic \
  --extra-cflags="-O3 -mmacosx-version-min=13.0" \
  --extra-ldflags="-mmacosx-version-min=13.0"

echo "=== Building & Installing to ${PREFIX} ==="
make -j"$(sysctl -n hw.ncpu)"
make install

echo "=== Decode-Only FFmpeg installed cleanly ==="
ls -lh "$PREFIX/lib/"*.dylib
