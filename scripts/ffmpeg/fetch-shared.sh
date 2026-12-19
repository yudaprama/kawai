#!/usr/bin/env bash
# Fetches the pinned FFmpeg shared build the `media-edit` builds link against.
#
# `media-codec` links FFmpeg through `ffmpeg-the-third`, so a build of that
# feature needs development libraries (headers + import/unversioned stubs) AND
# the runtime shared objects. This script fetches one pinned LGPL shared build
# and unpacks it into a prefix; the caller then exports
#
#   FFMPEG_DIR=<prefix>        (what ffmpeg-sys's build script reads)
#   LD_LIBRARY_PATH=<prefix>/lib
#
# Ubuntu 22.04's own FFmpeg is 4.4 — too old for the bindings and without the
# codecs the encoder asks for (libopenh264, the software H.264 on Linux). The
# same build serves `cargo check --features media-edit` and the smokes.
#
# Usage: scripts/ffmpeg/fetch-shared.sh [prefix-dir] [linux64|win64]
#        (defaults: ffmpeg-dev, the host platform)
#
# macOS has no BtbN build: use Homebrew (`brew install ffmpeg`) and
# scripts/ffmpeg/stage-runtime.sh, which stages the dylibs for bundling.
#
# Desktop packaging (bundling libav* beside the app) is
# scripts/ffmpeg/stage-runtime.sh: PLAN-concat-editor.md §8.4.
set -euo pipefail

# BtbN FFmpeg-Builds, pinned by URL and digest. Bump both together.
linux64_url="https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-09-30-13-08/ffmpeg-n8.1.3-9-g29e619e767-linux64-lgpl-shared-8.1.tar.xz"
linux64_sha256="d4d7b6936f492c0b866b1cb4a29a1bbae09d6a064b4ec4eb90c95bed7969535a"
win64_url="https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-09-30-13-08/ffmpeg-n8.1.3-9-g29e619e767-win64-lgpl-shared-8.1.zip"
win64_sha256="3e47bda1607740550141e37c0e49d1e5182b34699f15adfd137ee266d346811a"

dest="${1:-ffmpeg-dev}"
case "${2:-}" in
  "") case "$(uname -s)" in MINGW*|MSYS*|CYGWIN*) platform=win64 ;; *) platform=linux64 ;; esac ;;
  linux64|win64) platform="$2" ;;
  *) echo "unknown platform '$2' (use linux64 or win64)" >&2; exit 2 ;;
esac
if [ "$platform" = "linux64" ]; then
  url="$linux64_url"
  sha256="$linux64_sha256"
else
  url="$win64_url"
  sha256="$win64_sha256"
fi

prefix="$(pwd)/$dest"
# Portable template: GNU mktemp (Linux CI) requires trailing X's, BSD
# (macOS) accepts it too.
archive="$(mktemp "${TMPDIR:-/tmp}/ffmpeg-shared.XXXXXX")"
trap 'rm -f "$archive"' EXIT

echo "fetching $url" >&2
curl -fsSL --retry 3 --retry-delay 2 -o "$archive" "$url"
# GNU sha256sum on Linux CI; shasum on BSD/macOS.
if command -v sha256sum >/dev/null 2>&1; then
  echo "$sha256  $archive" | sha256sum --check --status
else
  echo "$sha256  $archive" | shasum -a 256 --check --status
fi || {
  echo "sha256 mismatch for $url" >&2
  exit 1
}
mkdir -p "$dest"
case "$url" in
  *.zip)
    rm -rf "$dest.extract"
    mkdir -p "$dest.extract"
    if command -v unzip >/dev/null 2>&1; then
      unzip -q -o "$archive" -d "$dest.extract"
    elif command -v 7z >/dev/null 2>&1; then
      # Git Bash ships GNU tar, which cannot read zip; 7-Zip does (and is
      # preinstalled on the Windows runners). It is a Windows binary, so hand
      # it Windows paths.
      7z x -y -o"$(cygpath -w "$dest.extract")" "$(cygpath -w "$archive")" >/dev/null
    elif [ -x /c/Windows/System32/tar.exe ]; then
      # Windows' own bsdtar reads zip, unlike Git Bash's GNU tar.
      /c/Windows/System32/tar.exe -xf "$archive" -C "$dest.extract"
    else
      # bsdtar (macOS) reads zip; GNU tar does not.
      tar -xf "$archive" -C "$dest.extract"
    fi
    # The zip holds one top-level directory: flatten it into the prefix.
    top="$(find "$dest.extract" -mindepth 1 -maxdepth 1 -type d | head -n 1)"
    cp -a "${top:-$dest.extract}"/. "$dest"/
    rm -rf "$dest.extract"
    ;;
  *)
    tar -xf "$archive" --strip-components=1 -C "$dest"
    ;;
esac
"$dest/bin/ffmpeg" -version 2>/dev/null | head -n 1 >&2 || true

echo "FFMPEG_DIR=$prefix"
echo "LD_LIBRARY_PATH=$prefix/lib"
