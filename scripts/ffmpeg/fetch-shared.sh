#!/usr/bin/env bash
# Fetches the pinned FFmpeg shared build the `media-edit` CI gate links against.
#
# `media-codec` links FFmpeg through `ffmpeg-the-third`, so a build of that
# feature needs development libraries (headers + unversioned .so stubs) AND the
# runtime shared objects. This script fetches one pinned LGPL shared build and
# unpacks it into a prefix; CI then exports
#
#   FFMPEG_DIR=<prefix>        (what ffmpeg-sys's build script reads)
#   LD_LIBRARY_PATH=<prefix>/lib
#
# Ubuntu 22.04's own FFmpeg is 4.4 — too old for the bindings and without the
# codecs the encoder asks for (libopenh264, the software H.264 on Linux). The
# same build serves `cargo check --features media-edit` (linux-check) and the
# media_edit_smoke run (media-smoke).
#
# Usage: scripts/ffmpeg/fetch-shared.sh [prefix-dir]   (default: ffmpeg-dev)
#
# Desktop packaging (bundling libav* beside the app on macOS/Linux/Windows) is
# a separate, later step: PLAN-concat-editor.md §8.4.
set -euo pipefail

# BtbN FFmpeg-Builds, pinned by URL and digest. Bump both together.
FFMPEG_URL="https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-09-30-13-08/ffmpeg-n8.1.3-9-g29e619e767-linux64-lgpl-shared-8.1.tar.xz"
FFMPEG_SHA256="d4d7b6936f492c0b866b1cb4a29a1bbae09d6a064b4ec4eb90c95bed7969535a"

dest="${1:-ffmpeg-dev}"
prefix="$(pwd)/$dest"
# Portable template: GNU mktemp (Linux CI) requires trailing X's, BSD
# (macOS) accepts it too.
archive="$(mktemp "${TMPDIR:-/tmp}/ffmpeg-shared.XXXXXX")"
trap 'rm -f "$archive"' EXIT

echo "fetching $FFMPEG_URL"
curl -fsSL --retry 3 --retry-delay 2 -o "$archive" "$FFMPEG_URL"
# GNU sha256sum on Linux CI; shasum on BSD/macOS.
if command -v sha256sum >/dev/null 2>&1; then
  echo "$FFMPEG_SHA256  $archive" | sha256sum --check --status
else
  echo "$FFMPEG_SHA256  $archive" | shasum -a 256 --check --status
fi || {
  echo "sha256 mismatch for $FFMPEG_URL" >&2
  exit 1
}
mkdir -p "$dest"
tar -xf "$archive" --strip-components=1 -C "$dest"
"$dest/bin/ffmpeg" -version | head -n 1 >&2 || true

echo "FFMPEG_DIR=$prefix"
echo "LD_LIBRARY_PATH=$prefix/lib"
