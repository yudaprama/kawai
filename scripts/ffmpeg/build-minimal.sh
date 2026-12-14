#!/usr/bin/env bash
set -euo pipefail

# build-minimal.sh — Build the minimal LGPL ffmpeg sidecar from pinned sources.
#
# Produces ONE static ffmpeg binary (~3.6 MB) that encodes storyboard video:
# H.264 via libopenh264 (BSD-2) + native AAC + MP4 muxing, no GPL component
# anywhere (verified: `ffmpeg -buildconf` carries no --enable-gpl). The binary
# runs as a SUBPROCESS beside the app — never linked into the Cargo graph — so
# Android/iOS builds stay C-free and the LGPL aggregation is clean.
#
# Codec component list (the minimal recipe, probed 2026-12-13 — extend only
# with a new proven need, never enable autodetect):
#   demuxers  image2 wav concat mov        (mov = reading MP4 back)
#   muxer     mp4
#   decoders  png pcm_s16le aac h264
#   encoders  libopenh264 aac
#   filters   format scale apad aresample aformat concat
#   swscale   (rgba→yuv420p conversion for Jolteon stills)
#
# Supported here: macOS arm64/x86_64 and Linux (build host's arch). The lane
# is desktop-only (the renderer, Jolteon, is omitted on Android with the same
# memory argument as jolteon/sculta); the future Android encoder is
# MediaCodec + MediaMuxer via the platform framework, NOT this binary —
# Android 10+ W^X forbids exec() from app-writable dirs, so a sidecar cannot
# run there (see AGENTS.md, the BoneDry in-process note). Do NOT extend this
# script to cross-compile Android — it would be dead weight in the APK.
#
# Inputs: LOCK (source tarball sha256 pins) in this directory.
# Output: <repo>/scripts/ffmpeg/out/ffmpeg            (host binary)
#
# Requires on PATH: curl, tar, make, clang (Xcode CLT / gcc), pkg-config.
# No nasm needed: openh264 assembles its arm64 NEON with the C compiler.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_ROOT="${FFMPEG_BUILD_DIR:-/tmp/kawai-ffmpeg-build}"
OUT_DIR="$SCRIPT_DIR/out"
JOBS="$(sysctl -n hw.ncpu 2>/dev/null || nproc)"

# ── pins (scripts/ffmpeg/LOCK) ────────────────────────────────────────────
FFMPEG_TAG="n8.1"
FFMPEG_SHA256="dd308201bb1239a1b73185f80c6b4121f4efdfa424a009ce544fd00bf736bb2e"
OPENH264_TAG="v2.7.0"
OPENH264_SHA256="5178775c8b440073e70920e97d195efff721c0e56d0a78cc82c919e95d54924d"

mkdir -p "$OUT_ROOT" "$OUT_DIR"
cd "$OUT_ROOT"

# ── fetch + verify the pinned tarballs ────────────────────────────────────
fetch() { # name url sha256
  local dest="$1"
  if [ ! -f "$dest" ]; then
    echo "[ffmpeg-sidecar] downloading $1"
    curl -sL --max-time 600 -o "$dest" "$2"
  fi
  echo "$3  $dest" | shasum -a 256 -c - >/dev/null
}
fetch "ffmpeg-$FFMPEG_TAG.tar.gz" "https://github.com/FFmpeg/ffmpeg/archive/refs/tags/$FFMPEG_TAG.tar.gz" "$FFMPEG_SHA256"
fetch "openh264-$OPENH264_TAG.tar.gz" "https://github.com/cisco/openh264/archive/refs/tags/$OPENH264_TAG.tar.gz" "$OPENH264_SHA256"

# ── openh264 static (BSD-2) ───────────────────────────────────────────────
OH264="$OUT_ROOT/oh264"
if [ ! -f "$OH264/lib/libopenh264.a" ]; then
  rm -rf "$OUT_ROOT/openh264-2.7.0"
  tar xzf "openh264-$OPENH264_TAG.tar.gz"
  echo "[ffmpeg-sidecar] building openh264 $OPENH264_TAG"
  make -C "$OUT_ROOT/openh264-2.7.0" ARCH="$(uname -m | sed 's/aarch64/arm64/')" BUILDTYPE=Release -j"$JOBS" > openh264-build.log 2>&1
  make -C "$OUT_ROOT/openh264-2.7.0" install-static PREFIX="$OH264" > /dev/null
fi

# ── minimal ffmpeg (LGPLv2.1) ──────────────────────────────────────────────
# FFmpeg's release tarball unpacks under the repository's own spelling —
# `FFmpeg-<tag>` (capital F). A case-insensitive checkout (macOS APFS)
# resolves that against `ffmpeg-<tag>`; Linux CI's ext4 does not, and the `cd`
# below died with "No such file or directory" the first time the sidecar cache
# missed. Extract into the directory we name instead of relying on the
# tarball's root entry.
FFDIR="$OUT_ROOT/ffmpeg-$FFMPEG_TAG"
rm -rf "$FFDIR"
mkdir -p "$FFDIR"
tar xzf "ffmpeg-$FFMPEG_TAG.tar.gz" --strip-components=1 -C "$FFDIR"
[ -f "$FFDIR/configure" ] || { echo "FAIL: ffmpeg sources missing in $FFDIR" >&2; exit 1; }
cd "$FFDIR"
echo "[ffmpeg-sidecar] configuring ffmpeg $FFMPEG_TAG (minimal LGPL)"
PKG_CONFIG_PATH="$OH264/lib/pkgconfig" ./configure \
  --prefix="$OUT_ROOT/out" \
  --disable-everything --disable-autodetect --disable-network --disable-doc --disable-debug \
  --disable-shared --enable-static --enable-pic --enable-small \
  --enable-zlib --enable-swscale \
  --enable-libopenh264 \
  --extra-cflags="-I$OH264/include" \
  --extra-ldflags="-L$OH264/lib" \
  --enable-encoder=libopenh264,aac \
  --enable-decoder=png,pcm_s16le,aac,h264 \
  --enable-demuxer=image2,wav,concat,mov \
  --enable-muxer=mp4 \
  --enable-protocol=file,pipe \
  --enable-filter=format,scale,apad,aresample,aformat,concat \
  > ffmpeg-configure.log 2>&1
echo "[ffmpeg-sidecar] building"
make -j"$JOBS" > ffmpeg-build.log 2>&1

# ── verify the license story before handing the binary over ───────────────
if ./ffmpeg -buildconf 2>/dev/null | grep -q "enable-gpl"; then
  echo "FAIL: GPL flag present in the build" >&2
  exit 1
fi
./ffmpeg -hide_banner -encoders 2>/dev/null | grep -q libopenh264 || {
  echo "FAIL: libopenh264 encoder missing" >&2
  exit 1
}

cp ffmpeg "$OUT_DIR/ffmpeg"
echo "[ffmpeg-sidecar] done: $OUT_DIR/ffmpeg ($(du -h "$OUT_DIR/ffmpeg" | cut -f1))"
