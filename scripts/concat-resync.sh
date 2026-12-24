#!/usr/bin/env bash
# concat-resync.sh — keep the vendored Concat engine crates reproducible.
#
# The Concat crates behind the `media-edit` lane live as kawai copies in
# crates/vendor/concat-{core,stretch,media,text,doc,render,effects,export,
# vision,log} (tracked in the `crates` submodule). A copy is reproducible
# when it equals:
#
#     upstream crate at the pinned commit  +  patches/concat/<crate>/**
#
# except for Cargo.toml, which is kawai-owned (workspace inheritance inlined,
# [lints] dropped, sibling path deps) and is never overwritten by this script.
#
# Modes:
#   --check            (default) rebuild the expected tree from the pinned ref
#                      + patch series and diff it against what is committed.
#                      Exits 1 on any drift. Needs no cargo.
#   --ref <git-ref>    move the vendor tree to <git-ref>: copy the upstream
#                      crate sources, apply the patch series, rewrite the
#                      vendor headers and scripts/concat-vendor.lock.
#   --emit-patches     regenerate patches/concat/** from the CURRENT vendor
#                      tree vs <ref> (default: the pinned ref). Run this after
#                      fixing a rejected patch by hand.
#   --manifests        report dependency drift between upstream manifests and
#                      the vendored ones (new/dropped dependency keys).
#
# Options:
#   --src <dir>        upstream checkout to read (default: $CONCAT_SRC, else
#                      ./concat, else a cached clone)
#   --repo <url>       clone URL for the cache (default: the lock's CONCAT_REPO)
#   --no-network       never fetch/clone; fail if no local checkout
#   --cargo            after --ref, run cargo check -p concat-media
#   --force            allow --ref over a dirty vendor tree
#   -v, --verbose      print every patch applied
#
# The vendor tree lives in the `crates` submodule; patches + lock live in the
# kawai repo. A resync therefore produces two commits, by design.
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$root"

# shellcheck source=concat-vendor.lock
. scripts/concat-vendor.lock

# crate:upstream-dir (under src/crates/<dir> of the Concat repo).
# Order matters only for output; every crate is independent.
CRATES="concat-core:concat-core concat-stretch:concat-stretch concat-media:concat-media concat-doc:concat-doc concat-render:concat-render concat-effects:concat-effects concat-export:concat-export concat-vision:concat-vision concat-log:concat-log"

mode="check"
target_ref=""
src_override="${CONCAT_SRC:-}"
repo_override=""
allow_network=1
want_cargo=0
force=0
verbose=0

say() { printf '%s\n' "$*"; }
warn() { printf 'warn: %s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }
debug() { [ "$verbose" = 1 ] && printf '  %s\n' "$*" || true; }

usage() {
	sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'
	exit "${1:-0}"
}

while [ $# -gt 0 ]; do
	case "$1" in
	--check) mode="check" ;;
	--ref)
		mode="ref"
		[ $# -ge 2 ] || die "--ref needs a git ref"
		target_ref="$2"
		shift
		;;
	--emit-patches)
		mode="emit"
		# Optional ref argument.
		if [ $# -ge 2 ] && [ "${2#--}" = "$2" ]; then
			target_ref="$2"
			shift
		fi
		;;
	--manifests) mode="manifests" ;;
	--src)
		[ $# -ge 2 ] || die "--src needs a directory"
		src_override="$2"
		shift
		;;
	--repo)
		[ $# -ge 2 ] || die "--repo needs a URL"
		repo_override="$2"
		shift
		;;
	--no-network) allow_network=0 ;;
	--cargo) want_cargo=1 ;;
	--force) force=1 ;;
	-v | --verbose) verbose=1 ;;
	-h | --help) usage 0 ;;
	*) die "unknown argument: $1 (try --help)" ;;
	esac
	shift
done

ref="${target_ref:-$CONCAT_REF}"
repo="${repo_override:-$CONCAT_REPO}"
[ -n "$ref" ] || die "no ref: pass --ref <ref> or set CONCAT_REF in scripts/concat-vendor.lock"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/concat-resync.XXXXXX")
cleanup() { rm -rf "$tmp"; }
trap cleanup EXIT

src=""

# --- upstream source --------------------------------------------------------

resolve_source() {
	local cand="${src_override:-}"
	if [ -z "$cand" ] && [ -d "$root/concat/src/crates/concat-core" ]; then
		cand="$root/concat"
	fi
	if [ -n "$cand" ] && [ -d "$cand/src/crates/concat-core" ]; then
		src="$cand"
		debug "upstream checkout: $src"
	else
		local cache="${KAWAI_CONCAT_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/kawai/concat}"
		if [ -d "$cache/.git" ]; then
			src="$cache"
			debug "upstream cache: $src"
		else
			[ "$allow_network" = 1 ] ||
				die "no upstream checkout: set CONCAT_SRC/--src, or drop --no-network to clone $repo"
			say "cloning $repo (blobless, no checkout) into $cache"
			mkdir -p "$(dirname -- "$cache")"
			git clone --filter=blob:none --no-checkout --quiet "$repo" "$cache"
			src="$cache"
		fi
		[ "$allow_network" = 1 ] || return 0
		git -C "$src" fetch --tags --quiet origin ||
			warn "git fetch failed; using the local clone as-is"
	fi
}
resolve_source

resolve_sha() {
	local sha
	sha=$(git -C "$src" rev-parse --verify --quiet "$ref^{commit}" || true)
	if [ -z "$sha" ] && [ "$allow_network" = 1 ]; then
		git -C "$src" fetch --tags --quiet origin || true
		sha=$(git -C "$src" rev-parse --verify --quiet "$ref^{commit}" || true)
	fi
	[ -n "$sha" ] || die "ref '$ref' not found in $src (fetch it, or check the name)"
	printf '%s' "$sha"
}

export_upstream() {
	local sha="$1" paths=("src/Cargo.toml")
	# One archive for all crates keeps the blobless clone from fetching the
	# same tree once per crate. The workspace manifest rides along so the human
	# version label and the manifest mode can read it.
	for c in $CRATES; do paths+=("src/crates/${c##*:}"); done
	git -C "$src" archive --format=tar "$sha" "${paths[@]}" | tar -x -C "$tmp"
	[ -d "$tmp/src/crates/concat-core" ] || die "upstream archive for $sha did not contain src/crates/concat-core"
}

# Human label for a commit: a v-tag pointing at it, else the workspace
# package version, else the ref itself. Concat carries no tags today, so the
# version is the normal answer.
upstream_label() {
	local sha="$1" label
	label=$(git -C "$src" tag --points-at "$sha" --list 'v[0-9]*' |
		LC_ALL=C sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)
	if [ -z "$label" ] && [ -f "$tmp/src/Cargo.toml" ]; then
		label=$(awk -F'"' '/^version[[:space:]]*=/ { print $2; exit }' "$tmp/src/Cargo.toml")
	fi
	[ -n "$label" ] || label="$ref"
	printf '%s' "$label"
}

# --- patches ----------------------------------------------------------------

patch_files() {
	local crate="$1"
	local dir="patches/concat/$crate"
	[ -d "$dir" ] || return 0
	find "$dir" -type f -name '*.patch' | LC_ALL=C sort
}

apply_patches() {
	local crate="$1" dest="$2" p rel count=0
	while IFS= read -r p; do
		[ -n "$p" ] || continue
		rel="${p#"$root"/}"
		if ! (cd "$dest" && git apply --whitespace=nowarn -p1 "$root/$p"); then
			die "patch rejected: $rel
       upstream changed near the hunk. Fix the file in crates/vendor/$crate by hand,
       then re-emit the series:
           scripts/concat-resync.sh --emit-patches"
		fi
		debug "applied $rel"
		count=$((count + 1))
	done < <(patch_files "$crate")
	printf '%s' "$count"
}

# build_expected <crate> <upstream-dir> <outdir> [manifest-source]
build_expected() {
	local crate="$1" udir="$2" out="$3"
	local manifest="${4:-crates/vendor/$crate/Cargo.toml}"
	[ -d "$tmp/src/crates/$udir" ] || die "upstream crate src/crates/$udir missing from the export"
	[ -f "$manifest" ] || die "missing vendor manifest $manifest"
	cp -R "$tmp/src/crates/$udir" "$out"
	# The manifest is kawai's: never derive it from upstream.
	cp "$manifest" "$out/Cargo.toml"
	apply_patches "$crate" "$out" >/dev/null
}

# --- modes ------------------------------------------------------------------

lock_sha_check() {
	local got="$1"
	# The lock names a commit; `--check` may also be pointed at a tag through
	# the defaults, so a mismatch is always a lock error, never a silent pass.
	if [ "$got" != "$CONCAT_SHA" ]; then
		die "scripts/concat-vendor.lock pins '$CONCAT_REF' at $CONCAT_SHA but it resolves to $got
       (a moved ref, or a hand-edited lock) — record the commit:
           scripts/concat-resync.sh --ref $CONCAT_VERSION
       or pin the resolved commit by hand in scripts/concat-vendor.lock"
	fi
}

mode_check() {
	local sha status=0 crate udir expected diffout
	sha=$(resolve_sha)
	lock_sha_check "$sha"
	export_upstream "$sha"
	say "Concat ${CONCAT_VERSION:-$ref} ($(printf '%.7s' "$sha"))"

	for entry in $CRATES; do
		crate="${entry%%:*}"
		udir="${entry##*:}"
		expected="$tmp/expected/$crate"
		mkdir -p "$tmp/expected"
		build_expected "$crate" "$udir" "$expected" || {
			status=1
			continue
		}
		if diffout=$(diff -rq "$expected" "crates/vendor/$crate" 2>&1); then
			printf '  %-14s ok (%s patch file(s))\n' "$crate" "$(patch_files "$crate" | wc -l | tr -d ' ')"
		else
			status=1
			printf '  %-14s DRIFT\n' "$crate"
			printf '%s\n' "$diffout" | sed 's/^/      /' | head -20
		fi
	done

	if [ "$status" = 0 ]; then
		say "vendor tree is reproducible from $ref + patches/concat/**"
	else
		say ""
		say "drift means the committed vendor sources are not upstream+patches."
		say "Either capture the difference (scripts/concat-resync.sh --emit-patches)"
		say "or rewrite the tree (scripts/concat-resync.sh --ref $ref)."
	fi
	return "$status"
}

mode_ref() {
	local sha crate udir expected label all_present=1
	sha=$(resolve_sha)
	export_upstream "$sha"
	label=$(upstream_label "$sha")

	if [ "$force" = 0 ]; then
		local dirty=""
		for entry in $CRATES; do
			crate="${entry%%:*}"
			[ -n "$(git -C crates status --porcelain -- "vendor/$crate" 2>/dev/null)" ] &&
				dirty="$dirty $crate"
		done
		[ -z "$dirty" ] || die "vendor tree has uncommitted changes:$dirty
       commit them in the crates submodule first (a resync spans two repos),
       then move the pin again. To discard them instead:
           scripts/concat-resync.sh --ref $ref --force
       (the tree is reproducible from the lock, so nothing is lost)."
	fi

	for entry in $CRATES; do
		crate="${entry%%:*}"
		[ -f "crates/vendor/$crate/src/lib.rs" ] || all_present=0
	done

	if [ "$sha" = "$CONCAT_SHA" ] && { [ "$ref" = "$CONCAT_REF" ] || [ "$ref" = "$CONCAT_VERSION" ]; } && [ "$all_present" = 1 ]; then
		say "already pinned at ${CONCAT_VERSION:-$ref} ($(printf '%.7s' "$sha")) — nothing to copy; running --check"
		mode_check
		return
	fi

	# Build every crate first: a rejected patch must fail before any vendor
	# directory is replaced, or a resync aborts with a half-moved tree.
	for entry in $CRATES; do
		crate="${entry%%:*}"
		udir="${entry##*:}"
		expected="$tmp/expected/$crate"
		mkdir -p "$tmp/expected"
		build_expected "$crate" "$udir" "$expected"
	done

	for entry in $CRATES; do
		crate="${entry%%:*}"
		expected="$tmp/expected/$crate"
		rm -rf "crates/vendor/$crate"
		cp -R "$expected" "crates/vendor/$crate"
		# Header line documents the release the sources came from.
		local manifest="crates/vendor/$crate/Cargo.toml"
		if head -n 1 "$manifest" | grep -q 'Vendored from Concat'; then
			sed "1s|@ [^)]*|@ ${label}|" "$manifest" >"$manifest.tmp"
			mv "$manifest.tmp" "$manifest"
		fi
		printf '  %-14s <- %s (%s patch file(s))\n' "$crate" "$label" "$(patch_files "$crate" | wc -l | tr -d ' ')"
	done

	# The pin is the commit, never a tag: upstream carries no tags.
	sed -e "s|^CONCAT_VERSION=.*|CONCAT_VERSION=\"$label\"|" \
		-e "s|^CONCAT_REF=.*|CONCAT_REF=\"$sha\"|" \
		-e "s|^CONCAT_SHA=.*|CONCAT_SHA=\"$sha\"|" \
		scripts/concat-vendor.lock >"$tmp/lock"
	mv "$tmp/lock" scripts/concat-vendor.lock

	say ""
	say "copied ${label} ($(printf '%.7s' "$sha")) into crates/vendor/concat-*"
	say "patches + lock live in the kawai repo; the vendor tree lives in the crates submodule."
	say ""
	say "verify:"
	say "  scripts/concat-resync.sh --check"
	say "  cargo check --manifest-path crates/Cargo.toml -p concat-media"

	if [ "$want_cargo" = 1 ]; then
		say ""
		say "cargo check -p concat-media"
		cargo check --manifest-path crates/Cargo.toml -p concat-media
	fi
}

mode_emit() {
	local sha="$1" crate udir rel a b
	sha=$(resolve_sha)
	export_upstream "$sha"

	for entry in $CRATES; do
		crate="${entry%%:*}"
		udir="${entry##*:}"
		a="$tmp/emit/$crate/a"
		b="$tmp/emit/$crate/b"
		mkdir -p "$a" "$b"
		cp -R "$tmp/src/crates/$udir/." "$a/"
		# The manifest is kawai-owned, so it must not appear in the series.
		cp "crates/vendor/$crate/Cargo.toml" "$a/Cargo.toml"
		cp -R "crates/vendor/$crate/." "$b/"

		rm -rf "patches/concat/$crate"
		local changed
		changed=$(cd "$tmp/emit/$crate" && diff -rq a b 2>/dev/null | sed -n 's/^Files a\/\(.*\) and b\/.* differ$/\1/p' || true)
		if [ -z "$changed" ]; then
			printf '  %-14s no kawai patches\n' "$crate"
			continue
		fi
		while IFS= read -r rel; do
			[ -n "$rel" ] || continue
			mkdir -p "patches/concat/$crate/$(dirname -- "$rel")"
			(cd "$tmp/emit/$crate" &&
				git diff --no-index --no-color --src-prefix= --dst-prefix= "a/$rel" "b/$rel") \
				>"patches/concat/$crate/$rel.patch" || true
			[ -s "patches/concat/$crate/$rel.patch" ] || die "empty patch for $crate/$rel"
			printf '  %-14s %s\n' "$crate" "$rel"
		done <<<"$changed"

		# File-set drift (upstream added/removed a file) is a copy bug, not a patch.
		local only
		only=$(cd "$tmp/emit/$crate" && diff -rq a b 2>/dev/null | grep '^Only in' || true)
		[ -z "$only" ] || warn "$crate file sets differ (rerun --ref $ref):
$only"
	done

	say ""
	say "wrote patches/concat/** ($(find patches/concat -name '*.patch' 2>/dev/null | wc -l | tr -d ' ') file(s))"
	say "verify with: scripts/concat-resync.sh --check"
}

mode_manifests() {
	local sha="$1" crate udir missing extra
	sha=$(resolve_sha)
	export_upstream "$sha"

	dep_keys() {
		awk '
			/^\[/ {
				tbl = $0
				gsub(/[][]/, "", tbl)
				next
			}
			tbl ~ /dependencies$/ {
				line = $0
				sub(/[[:space:]]*#.*/, "", line)
				if (line ~ /^[A-Za-z0-9_-]+[[:space:]]*(\.workspace[[:space:]]*=|=[[:space:]]*\{|=[[:space:]]*")/) {
					split(line, parts, /[[:space:]]*(\.workspace[[:space:]]*=|=[[:space:]]*)/)
					print tbl ":" parts[1]
				}
			}
		' "$1" | LC_ALL=C sort -u
	}

	for entry in $CRATES; do
		crate="${entry%%:*}"
		udir="${entry##*:}"
		dep_keys "$tmp/src/crates/$udir/Cargo.toml" >"$tmp/$crate.up"
		dep_keys "crates/vendor/$crate/Cargo.toml" >"$tmp/$crate.vendor"
		missing=$(comm -23 "$tmp/$crate.up" "$tmp/$crate.vendor" || true)
		extra=$(comm -13 "$tmp/$crate.up" "$tmp/$crate.vendor" || true)
		if [ -z "$missing" ] && [ -z "$extra" ]; then
			printf '  %-14s manifests agree on dependency keys\n' "$crate"
			continue
		fi
		printf '  %-14s dependency keys differ\n' "$crate"
		if [ -n "$missing" ]; then
			printf '      upstream-only (add to the vendor manifest):\n'
			printf '%s\n' "$missing" | sed 's/^/        /'
		fi
		if [ -n "$extra" ]; then
			printf '      vendor-only (kawai addition, expected):\n'
			printf '%s\n' "$extra" | sed 's/^/        /'
		fi
	done
}

case "$mode" in
check) mode_check ;;
ref) mode_ref ;;
emit) mode_emit "$ref" ;;
manifests) mode_manifests "$ref" ;;
*) die "unknown mode $mode" ;;
esac
