#!/usr/bin/env bash
# Shell exports for an Android cross-build against the static FFmpeg prefix
# made by `scripts/ffmpeg/build-android.sh`:
#
#   eval "$(scripts/ffmpeg/export-android-env.sh aarch64-linux-android)"
#   cargo ndk -t arm64-v8a -P 26 check --features release-android
set -euo pipefail

target=${1:?target triple: aarch64-linux-android or x86_64-linux-android}
repo=$(cd "$(dirname "$0")/../.." && pwd)
ffmpeg=$repo/.ffmpeg-android/$target
[ -d "$ffmpeg/lib" ] || { echo "no FFmpeg for $target: run scripts/ffmpeg/build-android.sh $target" >&2; exit 1; }

ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}
if [ -z "$ndk" ]; then
  sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}
  ndk=$(ls -d "$sdk"/ndk/* 2>/dev/null | sort -V | tail -1 || true)
fi
[ -d "$ndk" ] || { echo "no Android NDK: set ANDROID_NDK_HOME" >&2; exit 1; }
host_tag=$(ls "$ndk/toolchains/llvm/prebuilt" | head -1)
sysroot="$ndk/toolchains/llvm/prebuilt/$host_tag/sysroot"

echo "export FFMPEG_DIR='$ffmpeg'"
echo "export ANDROID_NDK_HOME='$ndk' ANDROID_NDK_ROOT='$ndk'"
# bindgen (ffmpeg-sys, ocr-rs, cognee-litert-lm) parses C headers with its own
# libclang, which does not know the NDK sysroot until told.
echo "export BINDGEN_EXTRA_CLANG_ARGS_${target//-/_}='--sysroot=$sysroot'"
# Android 15+ uses 16 KB pages; the whole native lib must be aligned to match.
echo "export RUSTFLAGS='${RUSTFLAGS:+$RUSTFLAGS }-C link-arg=-Wl,-z,max-page-size=16384'"
