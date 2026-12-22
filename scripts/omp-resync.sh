#!/usr/bin/env bash
# omp-resync.sh — keep the vendored oh-my-pi crates reproducible.
#
# The vendored oh-my-pi crates — the `builtin.coder` engines plus the
# in-process shell and the pure-Rust web reader — live as kawai copies in
# crates/vendor/omp-{edit,xfs,ast,vfs,diff,iso,builtins,shell,web} (tracked in
# the `crates` submodule). A copy is reproducible when it equals:
#
#     upstream crate at the pinned commit  +  patches/omp/<crate>/**
#
# except for Cargo.toml, which is kawai-owned (workspace inheritance inlined,
# [lints] dropped, sibling path deps, pcre2/wasm feature policy) and is never
# overwritten by this script.
#
# Modes:
#   --check            (default) rebuild the expected tree from the pinned ref
#                      + patch series and diff it against what is committed.
#                      Exits 1 on any drift. Needs no cargo.
#   --ref <git-ref>    move the vendor tree to <git-ref>: copy the upstream
#                      crate sources, apply the patch series, rewrite the
#                      vendor headers and scripts/omp-vendor.lock.
#   --emit-patches     regenerate patches/omp/** from the CURRENT vendor tree
#                      vs <ref> (default: the pinned ref). Run this after
#                      fixing a rejected patch by hand.
#   --manifests        report dependency drift between upstream manifests and
#                      the vendored ones (new/dropped dependency keys).
#
# Options:
#   --src <dir>        upstream checkout to read (default: $OMP_SRC, else
#                      ./oh-my-pi, else a cached clone)
#   --repo <url>       clone URL for the cache (default: the lock's OMP_REPO)
#   --no-network       never fetch/clone; fail if no local checkout
#   --cargo            after --ref, run cargo check/test -p code-tools
#   --force            allow --ref over a dirty vendor tree
#   -v, --verbose      print every patch applied
#
# The vendor tree lives in the `crates` submodule; patches + lock live in the
# kawai repo. A resync therefore produces two commits, by design.
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$root"

# shellcheck source=omp-vendor.lock
. scripts/omp-vendor.lock

# crate:upstream-dir. Order matters only for output; every crate is independent.
CRATES="omp-edit:edit omp-xfs:xfs omp-ast:ast omp-vfs:vfs omp-diff:diff omp-iso:iso omp-builtins:builtins omp-shell:shell omp-web:web omp-grep-searcher:vendor/grep-searcher omp-jaq-core:vendor/jaq-core omp-jaq-json:vendor/jaq-json omp-jaq-std:vendor/jaq-std"

mode="check"
target_ref=""
src_override="${OMP_SRC:-}"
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

ref="${target_ref:-$OMP_REF}"
repo="${repo_override:-$OMP_REPO}"
[ -n "$ref" ] || die "no ref: pass --ref <ref> or set OMP_REF in scripts/omp-vendor.lock"

tmp=$(mktemp -d "${TMPDIR:-/tmp}/omp-resync.XXXXXX")
cleanup() { rm -rf "$tmp"; }
trap cleanup EXIT

src=""

# --- upstream source --------------------------------------------------------

resolve_source() {
	local cand="${src_override:-}"
	if [ -z "$cand" ] && [ -d "$root/oh-my-pi/crates/edit" ]; then
		cand="$root/oh-my-pi"
	fi
	if [ -n "$cand" ] && [ -d "$cand/crates/edit" ]; then
		src="$cand"
		debug "upstream checkout: $src"
	else
		local cache="${KAWAI_OMP_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/kawai/oh-my-pi}"
		if [ -d "$cache/.git" ]; then
			src="$cache"
			debug "upstream cache: $src"
		else
			[ "$allow_network" = 1 ] ||
				die "no upstream checkout: set OMP_SRC/--src, or drop --no-network to clone $repo"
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
	local sha="$1" paths=()
	# One archive for all crates keeps the blobless clone from fetching the
	# same tree once per crate.
	for c in $CRATES; do paths+=("crates/${c##*:}"); done
	git -C "$src" archive --format=tar "$sha" "${paths[@]}" | tar -x -C "$tmp"
	[ -d "$tmp/crates/edit" ] || die "upstream archive for $sha did not contain crates/edit"
}

# --- patches ----------------------------------------------------------------

patch_files() {
	local crate="$1"
	local dir="patches/omp/$crate"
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
           scripts/omp-resync.sh --emit-patches"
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
	[ -d "$tmp/crates/$udir" ] || die "upstream crate crates/$udir missing from the export"
	[ -f "$manifest" ] || die "missing vendor manifest $manifest"
	cp -R "$tmp/crates/$udir" "$out"
	# The manifest is kawai's: never derive it from upstream.
	cp "$manifest" "$out/Cargo.toml"
	apply_patches "$crate" "$out" >/dev/null
}

# --- modes ------------------------------------------------------------------

lock_sha_check() {
	local got="$1"
	# The lock names a commit; `--check` may also be pointed at a tag through
	# the defaults, so a mismatch is always a lock error, never a silent pass.
	if [ "$got" != "$OMP_SHA" ]; then
		die "scripts/omp-vendor.lock pins '$OMP_REF' at $OMP_SHA but it resolves to $got
       (a moved tag, or a hand-edited lock) — record the commit:
           scripts/omp-resync.sh --ref $OMP_TAG
       or pin the resolved commit by hand in scripts/omp-vendor.lock"
	fi
}

mode_check() {
	local sha status=0 crate udir expected diffout
	sha=$(resolve_sha)
	lock_sha_check "$sha"
	export_upstream "$sha"
	say "oh-my-pi ${OMP_TAG:-$ref} ($(printf '%.12s' "$sha"))"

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
			printf '  %-9s ok (%s patch file(s))\n' "$crate" "$(patch_files "$crate" | wc -l | tr -d ' ')"
		else
			status=1
			printf '  %-9s DRIFT\n' "$crate"
			printf '%s\n' "$diffout" | sed 's/^/      /' | head -20
		fi
	done

	if [ "$status" = 0 ]; then
		say "vendor tree is reproducible from $ref + patches/omp/**"
	else
		say ""
		say "drift means the committed vendor sources are not upstream+patches."
		say "Either capture the difference (scripts/omp-resync.sh --emit-patches)"
		say "or rewrite the tree (scripts/omp-resync.sh --ref $ref)."
	fi
	return "$status"
}

mode_ref() {
	local sha crate udir expected label
	sha=$(resolve_sha)
	export_upstream "$sha"

	# The human label: the tag given as the ref, else the newest semver tag
	# pointing at the commit, else the ref itself (a SHA).
	tag_at_sha() {
		git -C "$src" tag --points-at "$sha" --list 'v[0-9]*' |
			LC_ALL=C sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1
	}
	label=""
	case "$ref" in
	v[0-9]*) label="$ref" ;;
	esac
	[ -n "$label" ] || label=$(tag_at_sha)
	if [ -z "$label" ] && [ "$allow_network" = 1 ]; then
		# A local checkout can predate a re-cut tag (upstream moves them), so
		# ask the remote before falling back to printing the SHA.
		debug "no local tag points at $(printf '%.12s' "$sha"); refreshing tags"
		git -C "$src" fetch --quiet --tags --force origin 2>/dev/null || true
		label=$(tag_at_sha)
	fi
	[ -n "$label" ] || label="$ref"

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
           scripts/omp-resync.sh --ref $ref --force
       (the tree is reproducible from the lock, so nothing is lost)."
	fi

	if [ "$sha" = "$OMP_SHA" ] && { [ "$ref" = "$OMP_REF" ] || [ "$ref" = "$OMP_TAG" ]; }; then
		say "already pinned at ${OMP_TAG:-$ref} ($(printf '%.12s' "$sha")) — nothing to copy; running --check"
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
		if head -n 1 "$manifest" | grep -q 'Vendored from oh-my-pi'; then
			sed "1s|@ [^)]*|@ ${label#v}|" "$manifest" >"$manifest.tmp"
			mv "$manifest.tmp" "$manifest"
		fi
		printf '  %-9s <- %s (%s patch file(s))\n' "$crate" "$label" "$(patch_files "$crate" | wc -l | tr -d ' ')"
	done

	# The pin is the commit, never the tag: upstream re-cuts releases.
	sed -e "s|^OMP_TAG=.*|OMP_TAG=\"$label\"|" \
		-e "s|^OMP_REF=.*|OMP_REF=\"$sha\"|" \
		-e "s|^OMP_SHA=.*|OMP_SHA=\"$sha\"|" \
		scripts/omp-vendor.lock >"$tmp/lock"
	mv "$tmp/lock" scripts/omp-vendor.lock

	say ""
	say "copied $label ($(printf '%.12s' "$sha")) into crates/vendor/omp-*"
	say "patches + lock live in the kawai repo; the vendor tree lives in the crates submodule."
	say ""
	say "verify:"
	say "  cargo check --manifest-path crates/Cargo.toml -p code-tools"
	say "  cargo test  --manifest-path crates/Cargo.toml -p code-tools"
	say "  EVAL_SUITE=coder cargo run --release --example agent_eval --features litert,coder -- models/<model>.litertlm"

	if [ "$want_cargo" = 1 ]; then
		say ""
		say "cargo check -p code-tools"
		cargo check --manifest-path crates/Cargo.toml -p code-tools
		say "cargo test -p code-tools"
		cargo test --manifest-path crates/Cargo.toml -p code-tools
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
		cp -R "$tmp/crates/$udir/." "$a/"
		# The manifest is kawai-owned, so it must not appear in the series.
		cp "crates/vendor/$crate/Cargo.toml" "$a/Cargo.toml"
		cp -R "crates/vendor/$crate/." "$b/"

		rm -rf "patches/omp/$crate"
		local changed
		changed=$(cd "$tmp/emit/$crate" && diff -rq a b 2>/dev/null | sed -n 's/^Files a\/\(.*\) and b\/.* differ$/\1/p' || true)
		if [ -z "$changed" ]; then
			printf '  %-9s no kawai patches\n' "$crate"
			continue
		fi
		while IFS= read -r rel; do
			[ -n "$rel" ] || continue
			mkdir -p "patches/omp/$crate/$(dirname -- "$rel")"
			(cd "$tmp/emit/$crate" &&
				git diff --no-index --no-color --src-prefix= --dst-prefix= "a/$rel" "b/$rel") \
				>"patches/omp/$crate/$rel.patch" || true
			[ -s "patches/omp/$crate/$rel.patch" ] || die "empty patch for $crate/$rel"
			printf '  %-9s %s\n' "$crate" "$rel"
		done <<<"$changed"

		# File-set drift (upstream added/removed a file) is a copy bug, not a patch.
		local only
		only=$(cd "$tmp/emit/$crate" && diff -rq a b 2>/dev/null | grep '^Only in' || true)
		[ -z "$only" ] || warn "$crate file sets differ (rerun --ref $ref):
$only"
	done

	say ""
	say "wrote patches/omp/** ($(find patches/omp -name '*.patch' | wc -l | tr -d ' ') file(s))"
	say "verify with: scripts/omp-resync.sh --check"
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
		dep_keys "$tmp/crates/$udir/Cargo.toml" >"$tmp/$crate.up"
		dep_keys "crates/vendor/$crate/Cargo.toml" >"$tmp/$crate.vendor"
		missing=$(comm -23 "$tmp/$crate.up" "$tmp/$crate.vendor" || true)
		extra=$(comm -13 "$tmp/$crate.up" "$tmp/$crate.vendor" || true)
		if [ -z "$missing" ] && [ -z "$extra" ]; then
			printf '  %-9s manifests agree on dependency keys\n' "$crate"
			continue
		fi
		printf '  %-9s dependency keys differ\n' "$crate"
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
