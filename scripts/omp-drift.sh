#!/usr/bin/env bash
# omp-drift.sh — is the vendored oh-my-pi pin behind upstream?
#
# The engine crates behind `builtin.coder` are kawai copies pinned by
# scripts/omp-vendor.lock. This check answers one question: has upstream
# tagged a release newer than the pin (or moved the tag the pin carries), and
# did it touch the crates we vendor? It never modifies anything — bumping is
# `scripts/omp-resync.sh --ref <ref>`.
#
# Modes:
#   (default)   compare the pin against upstream's newest tag
#   --json      machine-readable summary on stdout
#
# Options:
#   --src <dir>     local oh-my-pi checkout (default: $OMP_SRC, else ./oh-my-pi)
#   --repo <url>    upstream URL (default: the lock's OMP_REPO)
#   --offline       never reach the network; use the local checkout's tags only
#   --limit <n>     commits listed in the "review" hint (default 15)
#   -v, --verbose   print each step
#
# Exit codes:
#   0  the pin is current
#   1  upstream is ahead (a newer release, or the pinned tag moved) — resync
#   2  the comparison could not be made (offline without a checkout, network)
#
# In GitHub Actions a non-current result also emits a workflow annotation,
# which is how a scheduled run turns into visible awareness instead of a red X.
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
cd "$root"

# shellcheck source=omp-vendor.lock
. scripts/omp-vendor.lock

# The crates kawai vendors, as upstream directory names, mirroring
# scripts/omp-resync.sh's vendor set (the forks live under crates/vendor/
# upstream).
CRATES="edit xfs ast vfs diff iso builtins shell web vendor/grep-searcher vendor/jaq-core vendor/jaq-json vendor/jaq-std"

mode="text"
src_override="${OMP_SRC:-}"
repo_override=""
allow_network=1
limit=15
verbose=0

say() { printf '%s\n' "$*"; }
warn() { printf 'warn: %s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 2; }
debug() { [ "$verbose" = 1 ] && printf '  %s\n' "$*" || true; }
# Workflow command on stderr so `--json` keeps stdout machine-readable; the
# runner collects both streams into the log it parses.
annotate() { printf '::warning title=oh-my-pi drift::%s\n' "$*" >&2; }

usage() {
	sed -n '2,/^set -euo/p' "${BASH_SOURCE[0]}" | sed '$d' | sed 's/^# \{0,1\}//'
	exit "${1:-0}"
}

while [ $# -gt 0 ]; do
	case "$1" in
	--json) mode="json" ;;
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
	--offline) allow_network=0 ;;
	--limit)
		[ $# -ge 2 ] || die "--limit needs a number"
		limit="$2"
		shift
		;;
	-v | --verbose) verbose=1 ;;
	-h | --help) usage 0 ;;
	*) die "unknown argument: $1 (try --help)" ;;
	esac
	shift
done

repo="${repo_override:-$OMP_REPO}"
pinned_tag="${OMP_TAG:-}"
pinned_sha="$OMP_SHA"
pinned_label="${OMP_TAG:-$(printf '%.12s' "$OMP_SHA")}"

# --- helpers ----------------------------------------------------------------

# Newest tag by numeric MAJOR.MINOR.PATCH, read from stdin — portable across
# BSD and GNU sort.
newest_tag() {
	local tags
	tags=$(sed -n 's/^v\{0,1\}\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)$/\1/p')
	[ -n "$tags" ] || return 1
	printf 'v%s' "$(printf '%s\n' "$tags" | LC_ALL=C sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)"
}

# exit 0 when $1 is a strictly newer version than $2
newer_than() {
	local a b
	a=$(printf '%s' "$1" | sed 's/^[vV]//')
	b=$(printf '%s' "$2" | sed 's/^[vV]//')
	[ -n "$a" ] && [ -n "$b" ] || return 1
	[ "$(printf '%s\n%s\n' "$a" "$b" | LC_ALL=C sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)" = "$a" ] &&
		[ "$a" != "$b" ]
}

local_src() {
	local cand="${src_override:-}"
	if [ -z "$cand" ] && [ -d "$root/oh-my-pi/crates/edit" ]; then
		cand="$root/oh-my-pi"
	fi
	if [ -n "$cand" ] && [ -d "$cand/crates/edit" ]; then
		printf '%s' "$cand"
	fi
}

# "v19.4.9 <sha>" lines, newest-independent.
remote_tags() {
	git ls-remote --tags --refs "$repo" 2>/dev/null |
		sed -n 's|^\([0-9a-f]\{40\}\)[[:space:]]*refs/tags/\(v[0-9][0-9.]*\)$|\2 \1|p'
}

local_tags() {
	git -C "$1" for-each-ref --format='%(refname:short) %(objectname)' 'refs/tags/v[0-9]*' 2>/dev/null
}

# --- resolve the comparison -------------------------------------------------

src=$(local_src)
tag_list=""
tag_source=""

if [ "$allow_network" = 1 ]; then
	debug "ls-remote $repo"
	tag_list=$(remote_tags || true)
	[ -n "$tag_list" ] && tag_source="remote"
fi
if [ -z "$tag_list" ] && [ -n "$src" ]; then
	debug "local tags of $src"
	tag_list=$(local_tags "$src" || true)
	[ -n "$tag_list" ] && tag_source="local"
fi

newest=""
if [ -n "$tag_list" ]; then
	newest=$(printf '%s\n' "$tag_list" | awk 'NF{print $1}' | newest_tag || true)
fi

if [ -z "$newest" ]; then
	msg="could not determine upstream's newest tag (no network, no local checkout)"
	[ -n "${GITHUB_ACTIONS:-}" ] && annotate "$msg"
	if [ "$mode" = json ]; then
		printf '{"status":"unknown","reason":"%s","pinned":{"tag":"%s","sha":"%s"},"upstream":null,"commits":null,"crates":""}\n' \
			"$msg" "$pinned_tag" "$pinned_sha"
	else
		say "error: $msg"
		say "hint: pass --src <checkout>, or drop --offline"
	fi
	exit 2
fi

newest_sha=$(printf '%s\n' "$tag_list" | awk -v t="$newest" '$1 == t { print $2 }')

# A pin is stale when upstream tagged a newer release, or when the tag the pin
# carries was re-cut (upstream moves release tags — v19.4.9 was re-cut 31
# minutes after it was first pushed).
behind=0
reason=""
if [ -n "$pinned_tag" ] && [ "$pinned_tag" = "$newest" ]; then
	if [ -n "$newest_sha" ] && [ "$newest_sha" != "$pinned_sha" ]; then
		behind=1
		reason="tag $newest was re-cut upstream"
	fi
elif [ -n "$pinned_tag" ] && newer_than "$newest" "$pinned_tag"; then
	behind=1
	reason="upstream released $newest"
elif [ -z "$pinned_tag" ] && [ -n "$newest_sha" ] && [ "$newest_sha" != "$pinned_sha" ]; then
	behind=1
	reason="the pin is not $newest's commit (pin carries no tag label)"
fi

# Commit counts are advisory: they need the objects, so they are best-effort.
# The same blobless cache `omp-resync.sh` uses, so a weekly run pays the clone
# once and a resync afterwards reuses it.
ensure_local_repo() {
	local cache="${KAWAI_OMP_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/kawai/oh-my-pi}"
	if [ -d "$cache/.git" ]; then
		src="$cache"
		debug "upstream cache: $src"
		return 0
	fi
	[ "$allow_network" = 1 ] || return 1
	debug "cloning $repo (blobless, no checkout) into $cache"
	mkdir -p "$(dirname -- "$cache")"
	if git clone --filter=blob:none --no-checkout --quiet "$repo" "$cache" 2>/dev/null; then
		src="$cache"
		return 0
	fi
	warn "could not clone $repo; commit counts unavailable"
	return 1
}

total=""
diff_busy=""
counts_ok=0
if [ "$behind" = 1 ]; then
	[ -n "$src" ] || ensure_local_repo || true
fi
if [ "$behind" = 1 ] && [ -n "$src" ]; then
	if [ "$allow_network" = 1 ]; then
		debug "fetching tags into $src"
		# A re-cut release makes a plain `--tags` fetch refuse ("would clobber
		# existing tag"); force just that tag so the counts are real.
		if ! git -C "$src" fetch --quiet --tags origin 2>/dev/null; then
			git -C "$src" fetch --quiet --force origin "refs/tags/$newest:refs/tags/$newest" 2>/dev/null ||
				warn "git fetch failed; commit counts may be partial"
		fi
	fi
	if git -C "$src" rev-parse --verify --quiet "$newest^{commit}" >/dev/null 2>&1 &&
		git -C "$src" rev-parse --verify --quiet "$pinned_sha^{commit}" >/dev/null 2>&1; then
		counts_ok=1
		total=$(git -C "$src" rev-list --count "$pinned_sha..$newest" 2>/dev/null || true)
		for c in $CRATES; do
			n=$(git -C "$src" rev-list --count "$pinned_sha..$newest" -- "crates/$c" 2>/dev/null || true)
			[ -n "$n" ] && [ "$n" != 0 ] && diff_busy="$diff_busy $c:$n"
		done
	fi
fi

# --- report -----------------------------------------------------------------

pathspec=""
for c in $CRATES; do pathspec="$pathspec crates/$c"; done

if [ "$mode" = json ]; then
	printf '{"status":"%s","reason":"%s","pinned":{"tag":"%s","sha":"%s"},"upstream":{"tag":"%s","sha":"%s"},"commits":%s,"crates":"%s"}\n' \
		"$([ "$behind" = 1 ] && echo behind || echo current)" "$reason" \
		"$pinned_tag" "$pinned_sha" "$newest" "$newest_sha" \
		"${total:-null}" "${diff_busy# }"
	[ "$behind" = 1 ] && [ -n "${GITHUB_ACTIONS:-}" ] &&
		annotate "$reason — run scripts/omp-resync.sh --ref $newest"
	exit "$behind"
fi

say "pinned     $pinned_label ($(printf '%.12s' "$pinned_sha"))"
say "upstream   $newest ($(printf '%.12s' "${newest_sha:-unknown}"))"
[ "$tag_source" = local ] && say "note       tags read from the local checkout — fetch before acting on this"
if [ "$behind" = 0 ]; then
	say "status     current${reason:+ — $reason}"
	exit 0
fi

say "status     BEHIND — $reason${total:+, $total commit(s)}"
if [ "$counts_ok" = 0 ]; then
	say "engines    commit counts unavailable (no upstream history locally)"
elif [ -n "$diff_busy" ]; then
	say "engines    touched:"
	for entry in $diff_busy; do
		printf '             %-5s %s commit(s)\n' "${entry%%:*}" "${entry##*:}"
	done
else
	say "engines    none of the vendored crates changed"
fi
say ""
say "review:"
say "  git -C ${src:-<oh-my-pi>} log --oneline -n $limit $pinned_sha..$newest --$pathspec"
say "bump:"
say "  scripts/omp-resync.sh --ref $newest"
say "then verify:"
say "  scripts/omp-resync.sh --check && cargo test --manifest-path crates/Cargo.toml -p code-tools"

if [ -n "${GITHUB_ACTIONS:-}" ]; then
	annotate "$reason — run scripts/omp-resync.sh --ref $newest"
fi
exit 1
