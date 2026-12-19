#!/usr/bin/env bash
# Runs a command with the FFmpeg runtime staged and its environment exported.
#
#   scripts/ffmpeg/with-runtime.sh tauri build -- --features release-desktop \
#     --config .github/tauri-litert.json --config ffmpeg-runtime/bundle.json
#
# The staging step needs FFmpeg development libraries first: Homebrew on macOS
# (`brew install ffmpeg`), or scripts/ffmpeg/fetch-shared.sh on Linux/Windows.
# See scripts/ffmpeg/stage-runtime.sh.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
eval "$(bash "$here/stage-runtime.sh")"
exec "$@"
