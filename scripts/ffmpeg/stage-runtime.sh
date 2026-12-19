#!/usr/bin/env bash
# Stages the FFmpeg runtime libraries beside the app and writes the Tauri config
# fragment that bundles them (`media-edit` packaging; PLAN-concat-editor.md §8.4).
#
# Run once per release build, after the development libraries exist:
#
#   Linux/Windows:  scripts/ffmpeg/fetch-shared.sh ffmpeg-dev [linux64|win64]
#   macOS:          brew install ffmpeg
#
#   eval "$(bash scripts/ffmpeg/stage-runtime.sh)"     # exports FFMPEG_DIR (and
#                                                      # RUSTFLAGS on macOS)
#   tauri build ... --config ffmpeg-runtime/bundle.json
#
# What it writes (repo root):
#   ffmpeg-runtime/                 the libraries the app loads at runtime
#   ffmpeg-runtime/bundle.json      a Tauri config fragment, merged with --config
#   ffmpeg-prefix/                  macOS only: FFMPEG_DIR (include -> brew,
#                                   lib -> unversioned symlinks into the runtime)
#
# Platform rules:
#   * macOS: Homebrew's dylibs are rewritten (install id and every dependency)
#     to @rpath/<name> so the copies in Contents/Frameworks resolve through the
#     app's @executable_path/../Frameworks rpath; the transitive closure is
#     copied, because a Homebrew dylib depends on many others.
#   * Linux/Windows: the BtbN shared build is self-contained; its runtime
#     objects go to /usr/lib in the deb/AppImage and beside the exe on Windows.
#
# Usage: scripts/ffmpeg/stage-runtime.sh [macos|linux|windows]
#        (default: detected from uname; the argument exists for testing the
#         generated JSON on another platform)
set -euo pipefail

platform="${1:-}"
if [ -z "$platform" ]; then
  case "$(uname -s)" in
    Darwin*) platform=macos ;;
    MINGW*|MSYS*|CYGWIN*) platform=windows ;;
    *) platform=linux ;;
  esac
fi

runtime="ffmpeg-runtime"
prefix="ffmpeg-dev"
mkdir -p "$runtime"
# Drop a previous run's libraries so a renamed dependency never lingers.
find "$runtime" -maxdepth 1 -type f \
  \( -name '*.dylib' -o -name '*.so*' -o -name '*.dll' -o -name 'bundle.json' \) -delete

# Resolves a symlink chain to the real file (no `readlink -f` on BSD).
resolve_link() {
  local path="$1" target hops=0
  while [ -L "$path" ] && [ "$hops" -lt 10 ]; do
    target="$(readlink "$path")"
    case "$target" in
      /*) path="$target" ;;
      *) path="$(dirname "$path")/$target" ;;
    esac
    hops=$((hops + 1))
  done
  printf '%s\n' "$path"
}

# Names of the staged files, sorted, one per line.
staged_names() {
  find "$runtime" -maxdepth 1 -type f \
    \( -name '*.dylib' -o -name '*.so*' -o -name '*.dll' \) -exec basename {} \; | sort
}

# ── macOS: rewrite Homebrew dylibs into a self-contained @rpath set ──────────
stage_macos() {
  local brew_prefix ffmpeg_prefix include todo=() copied=" " src real name id dep depname
  brew_prefix="$(brew --prefix)"
  ffmpeg_prefix="$(brew --prefix ffmpeg)"
  include="$ffmpeg_prefix/include"

  # The libraries the build links (ffmpeg-the-third's feature set).
  for lib in avutil avcodec avformat avfilter swscale swresample; do
    [ -e "$ffmpeg_prefix/lib/lib$lib.dylib" ] && todo+=("$ffmpeg_prefix/lib/lib$lib.dylib")
  done

  while [ "${#todo[@]}" -gt 0 ]; do
    src="${todo[0]}"
    todo=("${todo[@]:1}")
    real="$(resolve_link "$src")"
    # Stage under the name the linker/dyld will ask for: the dylib's own
    # install id's basename (libavcodec.62.dylib), not the fully-versioned
    # file name (libavcodec.62.28.102.dylib) that realpath resolves to.
    id="$(otool -D "$real" 2>/dev/null | tail -n +2 | head -n 1)"
    name="$(basename "${id:-$real}")"
    case "$copied" in *" $name "*) continue ;; esac
    copied="$copied$name "
    cp -f "$real" "$runtime/$name"
    install_name_tool -id "@rpath/$name" "$runtime/$name"
    while read -r dep; do
      case "$dep" in
        @rpath/*)
          depname="$(basename "$dep")"
          install_name_tool -change "$dep" "@rpath/$depname" "$runtime/$name"
          if [ -e "$ffmpeg_prefix/lib/$depname" ]; then
            todo+=("$ffmpeg_prefix/lib/$depname")
          elif [ -e "$brew_prefix/lib/$depname" ]; then
            todo+=("$brew_prefix/lib/$depname")
          elif [ ! -e "$runtime/$depname" ]; then
            echo "unresolved $dep referenced by $name" >&2
            exit 1
          fi
          ;;
        "$brew_prefix"*|/usr/local/*|/opt/homebrew/*)
          depname="$(basename "$dep")"
          install_name_tool -change "$dep" "@rpath/$depname" "$runtime/$name"
          todo+=("$dep")
          ;;
      esac
    done < <(otool -L "$runtime/$name" | tail -n +2 | awk '{print $1}')
  done

  # Every non-system reference must now name a staged file (or dyld fails at
  # launch, long after CI).
  for file in "$runtime"/*.dylib; do
    while read -r dep; do
      case "$dep" in
        @rpath/*) [ -e "$runtime/$(basename "$dep")" ] || { echo "$file needs missing $dep" >&2; exit 1; } ;;
        /usr/lib/*|/System/*) ;;
        *) echo "$file still references $dep" >&2; exit 1 ;;
      esac
    done < <(otool -L "$file" | tail -n +2 | awk '{print $1}')
  done

  # install_name_tool invalidates the signature; ad-hoc sign keeps dyld happy
  # (the app also carries the disable-library-validation entitlement).
  for file in "$runtime"/*.dylib; do
    codesign --force --sign - "$file" >/dev/null 2>&1 || true
  done

  # FFMPEG_DIR: the brew headers, and unversioned symlinks (`libavcodec.dylib`)
  # so the linker's -lavcodec finds the rewritten copies.
  mkdir -p ffmpeg-prefix/lib
  ln -sfn "$include" ffmpeg-prefix/include
  for file in "$runtime"/*.dylib; do
    name="$(basename "$file")"
    ln -sfn "../../$runtime/$name" "ffmpeg-prefix/lib/${name%%.*}.dylib"
  done

  echo "FFMPEG_DIR=$(pwd)/ffmpeg-prefix"
  # Link-time resolution of the @rpath dependencies; the bundle resolves them
  # through @executable_path/../Frameworks at runtime.
  echo "RUSTFLAGS=-C link-arg=-Wl,-rpath,$(pwd)/$runtime"
}

# ── Linux: runtime objects from the BtbN prefix, keyed by soname ────────────
stage_linux() {
  local file soname name
  for file in "$prefix"/lib/lib*.so.*; do
    [ -e "$file" ] || continue
    soname=""
    if command -v readelf >/dev/null 2>&1; then
      soname="$(readelf -d "$file" 2>/dev/null | sed -n 's/.*SONAME.*\[\(.*\)\].*/\1/p' | head -n 1)"
    fi
    name="${soname:-$(basename "$file")}"
    cp -Lf "$file" "$runtime/$name"
  done
  echo "FFMPEG_DIR=$(pwd)/$prefix"
  echo "LD_LIBRARY_PATH=$(pwd)/$prefix/lib"
}

# ── Windows: DLLs beside the exe, MSVC import libraries for the link ────────
stage_windows() {
  local file base name
  for file in "$prefix"/bin/*.dll; do
    [ -e "$file" ] || continue
    cp -f "$file" "$runtime/$(basename "$file")"
  done
  # rustc emits -lavcodec; link.exe searches avcodec.lib. The MinGW import
  # archives (libavcodec.dll.a) are the same COFF import objects under another
  # name.
  for file in "$prefix"/lib/lib*.dll.a; do
    [ -e "$file" ] || continue
    base="$(basename "$file")"
    name="${base#lib}"
    name="${name%.dll.a}"
    cp -f "$file" "$prefix/lib/$name.lib"
  done
  # rustc/link.exe need a native path; Git Bash's cygpath converts it.
  local path
  path="$(pwd)/$prefix"
  if command -v cygpath >/dev/null 2>&1; then
    path="$(cygpath -w "$path")"
  fi
  echo "FFMPEG_DIR=$path"
}

write_bundle_json() {
  local names first name
  names="$(staged_names)"
  case "$1" in
    macos)
      printf '{\n  "bundle": {\n    "macOS": {\n      "files": {'
      first=1
      while IFS= read -r name; do
        [ -n "$name" ] || continue
        [ "$first" -eq 1 ] || printf ','
        first=0
        printf '\n        "Frameworks/%s": "../%s/%s"' "$name" "$runtime" "$name"
      done <<< "$names"
      printf '\n      }\n    }\n  }\n}\n'
      ;;
    linux)
      printf '{\n  "bundle": {\n    "linux": {\n      "deb": {\n        "files": {'
      first=1
      while IFS= read -r name; do
        [ -n "$name" ] || continue
        [ "$first" -eq 1 ] || printf ','
        first=0
        printf '\n          "/usr/lib/%s": "../%s/%s"' "$name" "$runtime" "$name"
      done <<< "$names"
      printf '\n        }\n      },\n      "appimage": {\n        "files": {'
      first=1
      while IFS= read -r name; do
        [ -n "$name" ] || continue
        [ "$first" -eq 1 ] || printf ','
        first=0
        printf '\n          "/usr/lib/%s": "../%s/%s"' "$name" "$runtime" "$name"
      done <<< "$names"
      printf '\n        }\n      }\n    }\n  }\n}\n'
      ;;
    windows)
      printf '{\n  "bundle": {\n    "resources": {'
      first=1
      while IFS= read -r name; do
        [ -n "$name" ] || continue
        [ "$first" -eq 1 ] || printf ','
        first=0
        printf '\n      "../%s/%s": "%s"' "$runtime" "$name" "$name"
      done <<< "$names"
      printf '\n    }\n  }\n}\n'
      ;;
  esac
}

case "$platform" in
  macos) stage_macos ;;
  linux) stage_linux ;;
  windows) stage_windows ;;
  *) echo "unknown platform '$platform' (use macos, linux or windows)" >&2; exit 2 ;;
esac

write_bundle_json "$platform" > "$runtime/bundle.json"
echo "staged $(staged_names | wc -l | tr -d ' ') runtime libraries in $runtime/ ($platform)" >&2
