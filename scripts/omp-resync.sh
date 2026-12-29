#!/usr/bin/env bash
# omp-resync.sh — keep the vendored oh-my-pi + tern crates reproducible.
#
# The vendored crates — the `builtin.coder` engines plus the in-process
# shell, the pure-Rust web reader, and the diff primitives they render with
# — live as kawai copies in crates/vendor/omp-* (tracked in the `crates`
# submodule). TWO upstreams feed one vendor tree:
#
#   oh-my-pi  (can1357/oh-my-pi)        omp-{edit,xfs,ast,vfs,iso,builtins,
#                                       shell,web,grep-searcher,jaq-*}
#   tern      (stencil-hq/tern)         omp-stencil-diff, omp-stencil-hash
#                                       (oh-my-pi ≥ 19.8.15 deleted its
#                                       crates/diff for this external crate)
#
# A copy is reproducible when it equals:
#
#     upstream crate at the pinned commit  +  patches/omp/<crate>/**
#
# except for Cargo.toml, which is kawai-owned (workspace inheritance inlined,
# [lints] dropped, sibling path deps, pcre2/wasm feature policy) and is never
# overwritten by this script.
#
# Modes (every mode runs BOTH sources; each keeps its own pin):
#   --check            (default) rebuild the expected tree from the pinned
#                      refs + patch series and diff it against what is
#                      committed. Exits 1 on any drift. Needs no cargo.
#   --ref <git-ref>    move the oh-my-pi pin: copy the upstream crate
#                      sources, apply the patch series, rewrite the vendor
#                      headers and scripts/omp-vendor.lock. The tern scope
#                      is checked against its own pin meanwhile.
#   --tern-ref <sha>   move the tern pin the same way (--ref meanwhile
#                      checks oh-my-pi).
#   --emit-patches     regenerate patches/omp/** from the CURRENT vendor
#                      tree vs the pinned refs. Run this after fixing a
#                      rejected patch by hand.
#   --manifests        report dependency drift between upstream manifests
#                      and the vendored ones (new/dropped dependency keys).
#
# Options:
#   --src <dir>        oh-my-pi checkout to read (default: $OMP_SRC, else
#                      ./oh-my-pi, else a cached clone)
#   --src-tern <dir>   tern checkout to read (default: $TERN_SRC, else the
#                      cached clone — no in-tree checkout is expected)
#   --repo <url>       clone URL for the oh-my-pi cache (default: the lock)
#   --tern-repo <url>  clone URL for the tern cache (default: the lock)
#   --no-network       never fetch/clone; fail if no usable checkout
#   --cargo            after --ref/--tern-ref, run cargo check/test -p
#                      code-tools
#   --force            allow a pin move over a dirty vendor tree
#   -v, --verbose      print every patch applied
#
# The vendor tree lives in the `crates` submodule; patches + lock live in
# the kawai repo. A resync therefore produces two commits, by design.
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$root"

# shellcheck source=omp-vendor.lock
. scripts/omp-vendor.lock

# crate:repo-root-dir — one list per source. Order matters only for output;
# every crate is independent.
OMP_CRATES="omp-edit:crates/edit omp-xfs:crates/xfs omp-ast:crates/ast omp-vfs:crates/vfs omp-iso:crates/iso omp-builtins:crates/builtins omp-shell:crates/shell omp-web:crates/web omp-grep-searcher:crates/vendor/grep-searcher omp-jaq-core:crates/vendor/jaq-core omp-jaq-json:crates/vendor/jaq-json omp-jaq-std:crates/vendor/jaq-std"
TERN_CRATES="omp-stencil-diff:lib/diff omp-stencil-hash:lib/hash omp-stencil-encoding:lib/encoding omp-stencil-filetype:lib/filetype omp-stencil-xml:lib/xml"

mode="check"
omp_target_ref=""
tern_target_ref=""
omp_src_override="${OMP_SRC:-}"
tern_src_override="${TERN_SRC:-}"
omp_repo_override=""
tern_repo_override=""
allow_network=1
want_cargo=0
force=0
verbose=0

say() { printf '%s\n' "$*"; }
warn() { printf 'warn: %s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }
vlog() { [ "$verbose" = 1 ] && printf '  %s\n' "$*" || true; }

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
		omp_target_ref="$2"
		shift
		;;
	--tern-ref)
		mode="ref"
		[ $# -ge 2 ] || die "--tern-ref needs a git ref"
		tern_target_ref="$2"
		shift
		;;
	--emit-patches)
		mode="emit"
		# Optional ref argument: the oh-my-pi ref to diff against.
		if [ $# -ge 2 ] && [ "${2#--}" = "$2" ]; then
			omp_target_ref="$2"
			shift
		fi
		;;
	--manifests) mode="manifests" ;;
	--src)
		[ $# -ge 2 ] || die "--src needs a directory"
		omp_src_override="$2"
		shift
		;;
	--src-tern)
		[ $# -ge 2 ] || die "--src-tern needs a directory"
		tern_src_override="$2"
		shift
		;;
	--repo)
		[ $# -ge 2 ] || die "--repo needs a URL"
		omp_repo_override="$2"
		shift
		;;
	--tern-repo)
		[ $# -ge 2 ] || die "--tern-repo needs a URL"
		tern_repo_override="$2"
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

tmp=$(mktemp -d "${TMPDIR:-/tmp}/omp-resync.XXXXXX")
cleanup() { rm -rf "$tmp"; }
trap cleanup EXIT

# ---------------------------------------------------------------------------
# Per-source scope. The mode bodies below read these globals; `with_source`
# binds them to one upstream so the same bodies serve both.
# ---------------------------------------------------------------------------
SRC="" REF="" TARGET_REF="" REPO="" CRATES="" LOCK_REF="" LOCK_SHA="" LOCK_TAG_LABEL="" CACHE="" SANITY_DIR="" HEADER_SED="" SCOPE_NAME=""

with_source() {
	SCOPE_NAME="$1"
	if [ "$1" = omp ]; then
		SRC="" REF="${omp_target_ref:-${OMP_REF}}" TARGET_REF="$omp_target_ref" REPO="${omp_repo_override:-$OMP_REPO}" CRATES="$OMP_CRATES" LOCK_REF="$OMP_REF" LOCK_SHA="$OMP_SHA" LOCK_TAG_LABEL="${OMP_TAG:-}" CACHE="${KAWAI_OMP_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/kawai/oh-my-pi}" SANITY_DIR="crates/edit" HEADER_SED='1s|@ [^)]*|@ %LABEL%|'
	else
		SRC="" REF="${tern_target_ref:-${TERN_REF}}" TARGET_REF="$tern_target_ref" REPO="${tern_repo_override:-$TERN_REPO}" CRATES="$TERN_CRATES" LOCK_REF="$TERN_REF" LOCK_SHA="$TERN_SHA" LOCK_TAG_LABEL="${TERN_TAG:-}" CACHE="${KAWAI_TERN_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/kawai/tern}" SANITY_DIR="lib/diff" HEADER_SED='1s|@ [0-9a-f]\{7,\}|@ %LABEL%|'
	fi
}

resolve_source() {
	local cand=""
	if [ "$SCOPE_NAME" = omp ]; then
		cand="$omp_src_override"
		[ -n "$cand" ] || [ ! -d "$root/oh-my-pi/crates/edit" ] || cand="$root/oh-my-pi"
	else
		cand="$tern_src_override"
	fi
	if [ -n "$cand" ]; then
		[ -d "$cand" ] || die "$SCOPE_NAME checkout '$cand' is not a directory"
		SRC="$cand"
		vlog "$SCOPE_NAME checkout: $SRC"
	else
		if [ -d "$CACHE/.git" ]; then
			SRC="$CACHE"
			vlog "$SCOPE_NAME cache: $SRC"
		else
			[ "$allow_network" = 1 ] ||
				die "no $SCOPE_NAME checkout: set OMP_SRC/--src (or TERN_SRC/--src-tern), or drop --no-network to clone $REPO"
			say "cloning $REPO (blobless, no checkout) into $CACHE"
			mkdir -p "$(dirname -- "$CACHE")"
			git clone --filter=blob:none --no-checkout --quiet "$REPO" "$CACHE"
			SRC="$CACHE"
		fi
	fi
	[ "$allow_network" = 1 ] || return 0
	git -C "$SRC" fetch --tags --quiet origin ||
		warn "git fetch failed; using the local clone as-is"
}

resolve_sha() {
	local sha=""
	sha=$(git -C "$SRC" rev-parse --verify --quiet "${REF}^{commit}" || true)
	if [ -z "$sha" ] && [ "$allow_network" = 1 ]; then
		git -C "$SRC" fetch --tags --quiet origin || true
		sha=$(git -C "$SRC" rev-parse --verify --quiet "${REF}^{commit}" || true)
	fi
	[ -n "$sha" ] || die "ref '$REF' not found in $SRC (fetch it, or check the name)"
	printf '%s' "$sha"
}

export_upstream() {
	local sha="$1" paths=()
	# One archive for all crates keeps the blobless clone from fetching the
	# same tree once per crate.
	for c in $CRATES; do paths+=("${c##*:}"); done
	git -C "$SRC" archive --format=tar "$sha" "${paths[@]}" | tar -x -C "$tmp"
	[ -d "$tmp/$SANITY_DIR" ] || die "$SCOPE_NAME archive for $sha did not contain $SANITY_DIR"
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
		vlog "applied $rel"
		count=$((count + 1))
	done < <(patch_files "$crate")
	printf '%s' "$count"
}

# build_expected <crate> <upstream-dir> <outdir> — the manifest is kawai's:
# never derive it from upstream.
build_expected() {
	local crate="$1" udir="$2" out="$3"
	local manifest="crates/vendor/$crate/Cargo.toml"
	[ -d "$tmp/$udir" ] || die "upstream crate $udir missing from the $SCOPE_NAME export"
	[ -f "$manifest" ] || die "missing vendor manifest $manifest"
	cp -R "$tmp/$udir" "$out"
	# The manifest is kawai's: never derive it from upstream.
	cp "$manifest" "$out/Cargo.toml"
	apply_patches "$crate" "$out" >/dev/null
}

# --- modes ------------------------------------------------------------------

lock_sha_check() {
	local got="$1"
	# The lock names a commit; `--check` may also be pointed at a tag through
	# the defaults, so a mismatch is always a lock error, never a silent pass.
	if [ "$got" != "$LOCK_SHA" ]; then
		die "$SCOPE_NAME pin resolves to $got but scripts/omp-vendor.lock pins $LOCK_SHA
       (a moved tag, or a hand-edited lock) — record the commit:
           scripts/omp-resync.sh --ref $REF"
	fi
}

scope_label() {
	# The human label: the given tag, else the newest semver tag at the SHA,
	# else the ref itself (a SHA — tern pins by SHA and has no tags).
	local sha="$1" label=""
	case "$REF" in
	v[0-9]*) label="$REF" ;;
	esac
	if [ -z "$label" ]; then
		label=$(git -C "$SRC" tag --points-at "$sha" --list 'v[0-9]*' |
			LC_ALL=C sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)
	fi
	if [ -z "$label" ] && [ "$allow_network" = 1 ]; then
		# A local checkout can predate a re-cut tag (upstream moves them), so
		# ask the remote before falling back to printing the SHA.
		vlog "no local tag points at $(printf '%.12s' "$sha"); refreshing tags"
		git -C "$SRC" fetch --quiet --tags --force origin 2>/dev/null || true
		label=$(git -C "$SRC" tag --points-at "$sha" --list 'v[0-9]*' |
			LC_ALL=C sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)
	fi
	[ -n "$label" ] || label="$REF"
	printf '%s' "$label"
}

mode_check() {
	local sha status=0 crate udir expected diffout
	sha=$(resolve_sha)
	lock_sha_check "$sha"
	export_upstream "$sha"
	say "$SCOPE_NAME ${LOCK_TAG_LABEL:-$REF} ($(printf '%.12s' "$sha"))"

	for entry in $CRATES; do
		crate="${entry%%:*}"
		udir="${entry##*:}"
		expected="$tmp/expected/$SCOPE_NAME/$crate"
		# The PARENT only: cp -R must create the dest itself (an existing
		# dest dir makes cp nest the crate one level deeper).
		mkdir -p "$(dirname -- "$expected")"
		build_expected "$crate" "$udir" "$expected" || {
			status=1
			continue
		}
		if diffout=$(diff -rq "$expected" "crates/vendor/$crate" 2>&1); then
			printf '  %-18s ok (%s patch file(s))\n' "$crate" "$(patch_files "$crate" | wc -l | tr -d ' ')"
		else
			status=1
			printf '  %-18s DRIFT\n' "$crate"
			printf '%s\n' "$diffout" | sed 's/^/      /' | head -20
		fi
	done

	if [ "$status" = 0 ]; then
		say "$SCOPE_NAME vendor tree is reproducible from $REF + patches/omp/**"
	else
		say ""
		say "drift means the committed vendor sources are not upstream+patches."
		say "Either capture the difference (scripts/omp-resync.sh --emit-patches)"
		say "or rewrite the tree (scripts/omp-resync.sh --ref $REF)."
	fi
	return "$status"
}

mode_ref() {
	local sha crate udir expected label
	sha=$(resolve_sha)
	export_upstream "$sha"
	label=$(scope_label "$sha")

	if [ "$force" = 0 ]; then
		local dirty=""
		for entry in $CRATES; do
			crate="${entry%%:*}"
			[ -n "$(git -C crates status --porcelain -- "vendor/$crate" 2>/dev/null)" ] &&
				dirty="$dirty $crate"
		done
		[ -z "$dirty" ] || die "$SCOPE_NAME vendor tree has uncommitted changes:$dirty
       commit them in the crates submodule first (a resync spans two repos),
       then move the pin again. To discard them instead:
           scripts/omp-resync.sh --ref $REF --force
       (the tree is reproducible from the lock, so nothing is lost)."
	fi

	if [ "$sha" = "$LOCK_SHA" ] && [ "$REF" = "$LOCK_REF" ]; then
		say "$SCOPE_NAME already pinned at ${LOCK_TAG_LABEL:-$REF} ($(printf '%.12s' "$sha")) — nothing to copy; checking"
		mode_check
		return
	fi

	# Build every crate first: a rejected patch must fail before any vendor
	# directory is replaced, or a resync aborts with a half-moved tree.
	for entry in $CRATES; do
		crate="${entry%%:*}"
		udir="${entry##*:}"
		expected="$tmp/expected/$SCOPE_NAME/$crate"
		mkdir -p "$(dirname -- "$expected")"
		build_expected "$crate" "$udir" "$expected"
	done

	for entry in $CRATES; do
		crate="${entry%%:*}"
		expected="$tmp/expected/$SCOPE_NAME/$crate"
		rm -rf "crates/vendor/$crate"
		cp -R "$expected" "crates/vendor/$crate"
		# Header line documents the release the sources came from.
		local manifest="crates/vendor/$crate/Cargo.toml"
		if head -n 1 "$manifest" | grep -q 'Vendored from'; then
			sed "1s|@ [^)]*|@ ${label#v}|" "$manifest" >"$manifest.tmp"
			mv "$manifest.tmp" "$manifest"
		fi
		printf '  %-18s <- %s (%s patch file(s))\n' "$crate" "$label" "$(patch_files "$crate" | wc -l | tr -d ' ')"
	done

	# The pin is the commit, never the tag: upstreams re-cut releases.
	if [ "$SCOPE_NAME" = omp ]; then
		sed -e "s|^OMP_TAG=.*|OMP_TAG=\"$label\"|" \
			-e "s|^OMP_REF=.*|OMP_REF=\"$sha\"|" \
			-e "s|^OMP_SHA=.*|OMP_SHA=\"$sha\"|" \
			scripts/omp-vendor.lock >"$tmp/lock"
	else
		sed -e "s|^TERN_TAG=.*|TERN_TAG=\"$label\"|" \
			-e "s|^TERN_REF=.*|TERN_REF=\"$sha\"|" \
			-e "s|^TERN_SHA=.*|TERN_SHA=\"$sha\"|" \
			scripts/omp-vendor.lock >"$tmp/lock"
	fi
	mv "$tmp/lock" scripts/omp-vendor.lock

	say ""
	say "$SCOPE_NAME: copied $label ($(printf '%.12s' "$sha")) into crates/vendor/"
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
	local sha crate udir rel a b
	sha=$(resolve_sha)
	export_upstream "$sha"

	for entry in $CRATES; do
		crate="${entry%%:*}"
		udir="${entry##*:}"
		a="$tmp/emit/$SCOPE_NAME/$crate/a"
		b="$tmp/emit/$SCOPE_NAME/$crate/b"
		mkdir -p "$a" "$b"
		cp -R "$tmp/$udir/." "$a/"
		# The manifest is kawai-owned, so it must not appear in the series.
		cp "crates/vendor/$crate/Cargo.toml" "$a/Cargo.toml"
		cp -R "crates/vendor/$crate/." "$b/"

		rm -rf "patches/omp/$crate"
		local changed
		changed=$(cd "$tmp/emit/$SCOPE_NAME/$crate" && diff -rq a b 2>/dev/null | sed -n 's/^Files a\/\(.*\) and b\/.* differ$/\1/p' || true)
		if [ -z "$changed" ]; then
			printf '  %-18s no kawai patches\n' "$crate"
			continue
		fi
		while IFS= read -r rel; do
			[ -n "$rel" ] || continue
			mkdir -p "patches/omp/$crate/$(dirname -- "$rel")"
			(cd "$tmp/emit/$SCOPE_NAME/$crate" &&
				git diff --no-index --no-color --src-prefix= --dst-prefix= "a/$rel" "b/$rel") \
				>"patches/omp/$crate/$rel.patch" || true
			[ -s "patches/omp/$crate/$rel.patch" ] || die "empty patch for $crate/$rel"
			printf '  %-18s %s\n' "$crate" "$rel"
		done <<<"$changed"

		# File-set drift (upstream added/removed a file) is a copy bug, not a patch.
		local only
		only=$(cd "$tmp/emit/$SCOPE_NAME/$crate" && diff -rq a b 2>/dev/null | grep '^Only in' || true)
		[ -z "$only" ] || warn "$crate file sets differ (rerun the pin move):
$only"
	done

	say ""
	say "wrote patches/omp/** ($(find patches/omp -name '*.patch' | wc -l | tr -d ' ') file(s))"
	say "verify with: scripts/omp-resync.sh --check"
}

mode_manifests() {
	local sha crate udir missing extra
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
		dep_keys "$tmp/$udir/Cargo.toml" >"$tmp/$crate.up"
		dep_keys "crates/vendor/$crate/Cargo.toml" >"$tmp/$crate.vendor"
		missing=$(comm -23 "$tmp/$crate.up" "$tmp/$crate.vendor" || true)
		extra=$(comm -13 "$tmp/$crate.up" "$tmp/$crate.vendor" || true)
		if [ -z "$missing" ] && [ -z "$extra" ]; then
			printf '  %-18s manifests agree on dependency keys\n' "$crate"
			continue
		fi
		printf '  %-18s dependency keys differ\n' "$crate"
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

# Run one mode for one source. Check/emit/manifests aggregate; a pin move
# only fires for the source whose target ref was given (the other source
# verifies against its pin meanwhile).
run_scope() {
	local scope="$1" mode="$2" status=0
	with_source "$scope"
	resolve_source
	case "$mode" in
	check)
		mode_check || status=1
		;;
	ref)
		if [ "$scope" = omp ]; then
			[ -n "$omp_target_ref" ] || REF="$OMP_REF"
		else
			[ -n "$tern_target_ref" ] || REF="$TERN_REF"
		fi
		mode_ref
		;;
	emit) mode_emit ;;
	manifests) mode_manifests ;;
	*) die "unknown mode $mode for $scope" ;;
	esac
	return "$status"
}

check_status=0
case "$mode" in
check)
	run_scope omp check || check_status=1
	run_scope tern check || check_status=1
	[ "$check_status" = 0 ] || exit 1
	;;
ref)
	[ -n "$omp_target_ref" ] || [ -n "$tern_target_ref" ] ||
		die "no ref: pass --ref <ref> / --tern-ref <sha>, or the pins in scripts/omp-vendor.lock"
	if [ -n "$omp_target_ref" ]; then
		run_scope omp ref
	else
		run_scope omp check
	fi
	if [ -n "$tern_target_ref" ]; then
		run_scope tern ref
	else
		run_scope tern check
	fi
	;;
emit)
	omp_target_ref="${omp_target_ref:-$OMP_REF}"
	tern_target_ref="$TERN_REF"
	run_scope omp emit
	run_scope tern emit
	;;
manifests)
	run_scope omp manifests
	run_scope tern manifests
	;;
*) die "unknown mode $mode" ;;
esac
