#!/usr/bin/env bash
# Builds FFmpeg's libraries for Android from source as static archives the
# engine links in-process (option A of PLAN-concat-editor.md §7.1).
#
#   scripts/ffmpeg/build-android.sh [aarch64-linux-android|x86_64-linux-android] [out-dir]
#   eval "$(scripts/ffmpeg/export-android-env.sh aarch64-linux-android)"
#
# The result is a prefix - include/ + lib/ (static .a archives and pkg-config
# files) - that `media-codec` / `concat-media` take through FFMPEG_DIR, exactly
# as they take a Homebrew or BtbN shared build on the desktop. There is NO
# runtime .so to stage into jniLibs: the archives link into libkawai_lib.so,
# so Android 10+ W^X is satisfied with no sidecar.
#
# Needs the Android NDK (ANDROID_NDK_HOME / ANDROID_NDK_ROOT, or the newest
# under $ANDROID_HOME/ndk). LGPL FFmpeg with the phone's hardware codecs on -
# MediaCodec through JNI - and none of the desktop GPL encoders.
set -euo pipefail

target=${1:?target triple: aarch64-linux-android or x86_64-linux-android}
repo=$(cd "$(dirname "$0")/../.." && pwd)
out=${2:-$repo/.ffmpeg-android/$target}
# The 8.1 branch's 8.1.4 patch: 8.1 and 8.1.2 mis-decoded ten-bit HLG phone
# clips (full-range BT.2020) from their second keyframe on; 8.1.4 reads right.
version=${FFMPEG_VERSION:-8.1.4}
# Android 8.0 is where AAudio appears; 16 KB page alignment is for Android 15+.
android_api=${ANDROID_API:-26}
jobs=$(getconf _NPROCESSORS_ONLN 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)

work=${FFMPEG_WORK_DIR:-$repo/.ffmpeg-android/src}
src=$work/ffmpeg-$version
mkdir -p "$work"
if [ ! -f "$src/configure" ]; then
  echo "Fetching FFmpeg $version"
  curl -fsSL --retry 5 --retry-all-errors -o "$work/ffmpeg-$version.tar.xz" \
    "https://ffmpeg.org/releases/ffmpeg-$version.tar.xz"
  tar -xf "$work/ffmpeg-$version.tar.xz" -C "$work"
fi

# One build tree per target, so two targets can share one source tree.
build=$work/build-$target
rm -rf "$build"
mkdir -p "$build"

common=(
  --prefix="$out"
  --enable-cross-compile
  --enable-static --disable-shared --enable-pic
  --disable-programs --disable-doc
  --disable-debug
  # Nothing external: zlib comes from the NDK; bzip2 and lzma do not.
  --enable-zlib --disable-bzlib --disable-lzma
  --disable-iconv --disable-sdl2 --disable-xlib --disable-libxcb
  --disable-vulkan --disable-opencl --disable-vaapi --disable-vdpau
)

case "$target" in
  aarch64-linux-android|x86_64-linux-android)
    ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-}}
    if [ -z "$ndk" ]; then
      sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}
      ndk=$(ls -d "$sdk"/ndk/* 2>/dev/null | sort -V | tail -1 || true)
    fi
    [ -d "$ndk" ] || { echo "no Android NDK: set ANDROID_NDK_HOME" >&2; exit 1; }
    host_tag=$(ls "$ndk/toolchains/llvm/prebuilt" | head -1)
    bin=$ndk/toolchains/llvm/prebuilt/$host_tag/bin
    echo "Building FFmpeg $version for $target with NDK at $ndk (API $android_api)"
    if [ "$target" = aarch64-linux-android ]; then
      arch=(--arch=aarch64 --cpu=armv8-a)
    else
      # The emulator's x86_64 build is never shipped; skip hand-written asm.
      arch=(--arch=x86_64 --disable-x86asm)
    fi
    (cd "$build" && "$src/configure" "${common[@]}" \
      --target-os=android "${arch[@]}" \
      --sysroot="$ndk/toolchains/llvm/prebuilt/$host_tag/sysroot" \
      --cc="$bin/$target$android_api-clang" \
      --cxx="$bin/$target$android_api-clang++" \
      --ar="$bin/llvm-ar" --nm="$bin/llvm-nm" --ranlib="$bin/llvm-ranlib" --strip="$bin/llvm-strip" \
      --enable-jni --enable-mediacodec \
      --extra-cflags="-fno-omit-frame-pointer" \
      --extra-ldflags="-Wl,-z,max-page-size=16384")
    ;;
  *)
    echo "unknown target $target" >&2; exit 1 ;;
esac

make -C "$build" -j"$jobs" install
echo "FFmpeg $version for $target is in $out"
echo "  export FFMPEG_DIR=$out"
