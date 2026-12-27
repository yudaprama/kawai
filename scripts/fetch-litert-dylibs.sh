#!/usr/bin/env bash
set -euo pipefail

# fetch-litert-dylibs.sh — Download the prebuilt LiteRT-LM native libraries
# for the vendored engine commit and extract them into
# cognee-litert-lm/native/.
#
# The always-public yudaprama/LiteRT-LM fork publishes one GitHub release
# per commit (tag `litert-native-<sha12>`) carrying:
#   native-macos-arm64.tar.gz
#   native-linux-x86_64.tar.gz
#   native-windows-x86_64.zip
#   native-android-arm64.tar.gz
#   SHA256SUMS
#
# Usage:
#   scripts/fetch-litert-dylibs.sh [macos-arm64|linux-x86_64|windows-x86_64|android-arm64]
#
# With no argument the platform is detected from uname. Exits non-zero (with a
# one-line reason) when the release or asset is unavailable or fails checksum
# verification, so CI workflows can fall back to a local bazel build.
#
# The archive layout mirrors cognee-litert-lm/native/:
#   desktop → files at archive root, extracted into cognee-litert-lm/native/
#   android → aarch64-linux-android/ directory, extracted into the same dir.

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
VENDOR_DIR="$ROOT_DIR/cognee-litert-lm/vendor/LiteRT-LM"
DEST_DIR="$ROOT_DIR/cognee-litert-lm/native"
REPO="${KAWAI_LITERT_NATIVE_REPO:-yudaprama/LiteRT-LM}"

detect_platform() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os:$arch" in
    Darwin:arm64) echo "macos-arm64" ;;
    Linux:x86_64|Linux:amd64) echo "linux-x86_64" ;;
    MINGW*:x86_64|MSYS*:x86_64|CYGWIN*:x86_64|Windows_NT:x86_64) echo "windows-x86_64" ;;
    *)
      echo "ERROR: cannot detect a supported platform from '$os/$arch'; pass one explicitly" >&2
      exit 2
      ;;
  esac
}

PLATFORM="${1:-$(detect_platform)}"
case "$PLATFORM" in
  macos-arm64)
    ASSET="native-macos-arm64.tar.gz"
    REQUIRED=(liblitert-lm.dylib liblitert-omni.dylib libwebgpu_dawn.dylib)
    ;;
  linux-x86_64)
    ASSET="native-linux-x86_64.tar.gz"
    REQUIRED=(liblitert-lm.so liblitert-omni.so libwebgpu_dawn.so)
    ;;
  windows-x86_64)
    ASSET="native-windows-x86_64.zip"
    REQUIRED=(litert-lm.dll litert-lm.lib litert-omni.dll webgpu_dawn.dll)
    ;;
  android-arm64)
    ASSET="native-android-arm64.tar.gz"
    REQUIRED=(
      aarch64-linux-android/liblitert-lm.so
      aarch64-linux-android/liblitert-omni.so
      aarch64-linux-android/libwebgpu_dawn.so
    )
    ;;
  *)
    echo "ERROR: unknown platform '$PLATFORM' (expected macos-arm64|linux-x86_64|windows-x86_64|android-arm64)" >&2
    exit 2
    ;;
esac

if [ ! -d "$VENDOR_DIR/.git" ] && [ ! -f "$VENDOR_DIR/.git" ]; then
  echo "ERROR: vendored LiteRT-LM checkout not found at $VENDOR_DIR (submodule not initialized?)" >&2
  exit 1
fi

VENDOR_SHA="$(git -C "$VENDOR_DIR" rev-parse HEAD)"
SHORT_SHA="${VENDOR_SHA:0:12}"
TAG="litert-native-$SHORT_SHA"
BASE_URL="https://github.com/$REPO/releases/download/$TAG"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/litert-fetch.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' EXIT

SHA256SUMS="$TMP_DIR/SHA256SUMS"
ARCHIVE="$TMP_DIR/$ASSET"

curl_retry() {
  curl -fsSL --retry 3 --connect-timeout 20 \
    --retry-delay 2 "$@"
}

if ! curl_retry -o "$ARCHIVE" "$BASE_URL/$ASSET"; then
  echo "prebuilt LiteRT-LM asset unavailable: $REPO $TAG $ASSET — falling back to local build" >&2
  exit 1
fi

if ! curl_retry -o "$SHA256SUMS" "$BASE_URL/SHA256SUMS"; then
  echo "SHA256SUMS unavailable for $REPO $TAG — refusing an unverified download" >&2
  exit 1
fi

hash_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    openssl dgst -sha256 "$1" | awk '{print $NF}'
  fi
}

EXPECTED="$(awk -v f="$ASSET" '$2 == f || $2 == ("*" f) {print $1; exit}' "$SHA256SUMS")"
if [ -z "$EXPECTED" ]; then
  echo "SHA256SUMS for $REPO $TAG has no entry for $ASSET" >&2
  exit 1
fi
ACTUAL="$(hash_file "$ARCHIVE")"
EXPECTED_LC="$(printf '%s' "$EXPECTED" | tr '[:upper:]' '[:lower:]')"
ACTUAL_LC="$(printf '%s' "$ACTUAL" | tr '[:upper:]' '[:lower:]')"
if [ "$ACTUAL_LC" != "$EXPECTED_LC" ]; then
  echo "checksum mismatch for $ASSET: expected $EXPECTED, got $ACTUAL" >&2
  exit 1
fi

EXTRACT_DIR="$TMP_DIR/extract"
mkdir -p "$EXTRACT_DIR"
case "$ASSET" in
  *.zip)
    if command -v unzip >/dev/null 2>&1; then
      unzip -oq "$ARCHIVE" -d "$EXTRACT_DIR"
    else
      if command -v cygpath >/dev/null 2>&1; then
        EXTRACT_WIN="$(cygpath -w "$EXTRACT_DIR")"
        ARCHIVE_WIN="$(cygpath -w "$ARCHIVE")"
      else
        EXTRACT_WIN="$EXTRACT_DIR"
        ARCHIVE_WIN="$ARCHIVE"
      fi
      powershell.exe -NoProfile -Command \
        "Expand-Archive -Force -Path '$ARCHIVE_WIN' -DestinationPath '$EXTRACT_WIN'"
    fi
    ;;
  *)
    tar -xzf "$ARCHIVE" -C "$EXTRACT_DIR"
    ;;
esac

for rel in "${REQUIRED[@]}"; do
  if [ ! -s "$EXTRACT_DIR/$rel" ]; then
    echo "archive $ASSET is missing required file $rel" >&2
    exit 1
  fi
done

# Clear stale libs for this platform before copying: a dev machine or a
# restored cache can hold a set built from a different commit/platform, and
# an extra old dylib in native/ would shadow the freshly fetched companion.
mkdir -p "$DEST_DIR"
case "$PLATFORM" in
  android-arm64)
    mkdir -p "$DEST_DIR/aarch64-linux-android"
    rm -f "$DEST_DIR/aarch64-linux-android/"*.so
    ;;
  windows-x86_64)
    rm -f "$DEST_DIR/"*.dll "$DEST_DIR/litert-lm.lib"
    ;;
  macos-arm64)
    rm -f "$DEST_DIR/"*.dylib
    ;;
  linux-x86_64)
    rm -f "$DEST_DIR/"*.so
    ;;
esac

case "$PLATFORM" in
  android-arm64)
    cp -f "$EXTRACT_DIR/aarch64-linux-android/"*.so "$DEST_DIR/aarch64-linux-android/"
    ;;
  windows-x86_64)
    cp -f "$EXTRACT_DIR/"*.dll "$DEST_DIR/"
    cp -f "$EXTRACT_DIR/litert-lm.lib" "$DEST_DIR/litert-lm.lib"
    ;;
  macos-arm64)
    cp -f "$EXTRACT_DIR/"*.dylib "$DEST_DIR/"
    ;;
  linux-x86_64)
    cp -f "$EXTRACT_DIR/"*.so "$DEST_DIR/"
    ;;
esac

echo "✓ Fetched prebuilt LiteRT-LM $TAG ($ASSET) into $DEST_DIR"
