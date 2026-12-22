#!/usr/bin/env bash
# Build the agent-desktop helper binary and stage it beside the kawai binary.
#
# The computer lane's vendored engines spawn a small helper process for the
# operations the OS sandbox cannot do in-process:
#   - macOS: `agent-desktop-macos-helper` (clipboard read/write/clear; the
#     permission prompt + guided-pane helpers also re-exec the app binary
#     itself, see src-tauri/src/main.rs).
#   - Linux: `agent-desktop-linux-clipboard-owner` (clipboard write ownership).
#   - Windows: none — clipboard is native in-process.
#
# The helper is built from the agent-desktop submodule's own crate (not from
# src-tauri) so it stays a small standalone binary spawned per clipboard op.
# Staging destination is `src-tauri/target/<profile>/`, where the dev binary
# and the release binary live (and where the bundlers read it from:
# .github/tauri-litert.json copies it into Contents/MacOS for macOS and
# /usr/bin for the Linux deb/AppImage).
#
# Usage: scripts/stage-agent-desktop-helper.sh [debug|release]
set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROFILE="${1:-debug}"
case "$PROFILE" in
  debug) ;;
  release) ;;
  *)
    echo "usage: $0 [debug|release]" >&2
    exit 2
    ;;
esac

case "$(uname -s)" in
  Darwin)
    PACKAGE="agent-desktop-macos"
    HELPER="agent-desktop-macos-helper"
    ;;
  Linux)
    PACKAGE="agent-desktop-linux"
    HELPER="agent-desktop-linux-clipboard-owner"
    ;;
  *)
    exit 0
    ;;
esac

TARGET_DIR="$PROJECT_ROOT/agent-desktop/target"
cd "$PROJECT_ROOT"
if [ "$PROFILE" = "release" ]; then
  cargo build \
    --manifest-path agent-desktop/Cargo.toml \
    --target-dir "$TARGET_DIR" \
    -p "$PACKAGE" \
    --bin "$HELPER" \
    --release
else
  cargo build \
    --manifest-path agent-desktop/Cargo.toml \
    --target-dir "$TARGET_DIR" \
    -p "$PACKAGE" \
    --bin "$HELPER"
fi

DEST_DIR="$PROJECT_ROOT/src-tauri/target/$PROFILE"
mkdir -p "$DEST_DIR"
# install(1) materializes a fresh regular file (nlink == 1) with the mode the
# macOS helper identity check requires: executable, no group/world writes.
install -m 0755 "$TARGET_DIR/$PROFILE/$HELPER" "$DEST_DIR/$HELPER"
echo "staged $HELPER -> $DEST_DIR"
