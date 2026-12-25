#!/usr/bin/env bash
# Fill a fresh checkout's target/ with third-party build output from another
# checkout, so the first cargo command there compiles Hark's crates and not the
# ~500 dependencies underneath them.
#
#   scripts/seed-target.sh [checkout]          copy into <checkout>/target
#   scripts/seed-target.sh --save [checkout]   keep a copy for later worktrees
#
# WHY A COPY AND NOT ONE SHARED CARGO_TARGET_DIR. Cargo hashes a workspace crate
# by its path relative to the workspace root, so hark-app in two checkouts is the
# same unit, and freshness is judged by mtime. Two checkouts on one target dir
# therefore run each other's code and report success. Third-party crates come
# from the registry and are safe to reuse; workspace crates are never copied.
#
# The copy is a reflink (XFS, btrfs): it shares blocks with the donor until one
# side writes. Where the filesystem cannot do that, or no donor exists, this
# does nothing and cargo builds as usual. It never fails the caller.
set -u

SAVE=0
if [ "${1:-}" = "--save" ]; then SAVE=1; shift; fi

# As a SessionStart hook, stdout lands in the agent's context, so only a copy that
# happened is reported there. Reasons for doing nothing go to stderr.
say() { printf 'seed-target: %s\n' "$*"; }
skip() { say "$*, skipped" >&2; exit 0; }

ROOT=$(cd "${1:-.}" 2>/dev/null && { git rev-parse --show-toplevel 2>/dev/null || pwd; }) || exit 0
[ -d "$ROOT/crates/hark-app" ] || exit 0
command -v flock >/dev/null 2>&1 || skip "flock not found"

CACHE="${HARK_SEED_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/hark-target-seed}"
OWN="${CARGO_TARGET_DIR:-$ROOT/target}"
RUSTC=$(cd "$ROOT" && rustc -V 2>/dev/null) || exit 0

# Copies the third-party units of target dir $1 into target dir $2.
copy_units() (
  from=$1 to=$2
  # Cargo holds this lock for a whole build. A unit copied mid-write could carry
  # a finished fingerprint over a truncated library, so a busy donor is skipped.
  exec 9<"$from/debug/.cargo-build-lock" || exit 1
  flock -s -n 9 || exit 1

  units=()
  for unit in "$from"/debug/build/*/; do
    name=$(basename "$unit")
    # sherpa-onnx-sys records an absolute path into the donor's target/. Left
    # out, its build script reruns and finds the libraries copied below.
    [ "$name" = sherpa-onnx-sys ] && continue
    [ -d "$ROOT/crates/$name" ] && continue
    units+=("${unit%/}")
  done
  [ "${#units[@]}" -gt 0 ] || exit 1

  mkdir -p "$to/debug" || exit 1
  tmp=$(mktemp -d "$to/debug/seed.XXXXXX") || exit 1
  trap 'rm -rf "$tmp"' EXIT
  cp -a --reflink=always -t "$tmp" "${units[@]}" 2>/dev/null || exit 1
  if [ -d "$from/sherpa-onnx-prebuilt" ] && [ ! -e "$to/sherpa-onnx-prebuilt" ]; then
    cp -a --reflink=always "$from/sherpa-onnx-prebuilt" "$tmp.sherpa" 2>/dev/null &&
      mv -T "$tmp.sherpa" "$to/sherpa-onnx-prebuilt"
    rm -rf "$tmp.sherpa"
  fi
  cp -a "$from/.rustc_info.json" "$to/" 2>/dev/null
  # Cargo writes this tag only when it creates target/ itself. Backup tools read it.
  printf 'Signature: 8a477f597d28d172789f06886806bc55\n' >"$to/CACHEDIR.TAG"
  chmod 755 "$tmp"
  # -T with no clobber: if cargo created build/ meanwhile, its output wins.
  [ ! -e "$to/debug/build" ] && mv -T "$tmp" "$to/debug/build" || exit 1
  : >>"$to/debug/.cargo-build-lock"
  say "copied ${#units[@]} third-party crates from $from"
)

# A donor built by another rustc would be all misses.
usable() {
  [ -f "$1/debug/.cargo-build-lock" ] && [ -d "$1/debug/build" ] &&
    grep -qF "$RUSTC" "$1/.rustc_info.json" 2>/dev/null
}

if [ "$SAVE" = 1 ]; then
  usable "$OWN" || skip "nothing to save in $OWN"
  new="$CACHE.new.$$"
  if copy_units "$OWN" "$new"; then
    rm -rf "$CACHE" && mv -T "$new" "$CACHE" && say "saved to $CACHE"
  fi
  rm -rf "$new"
  exit 0
fi

[ -e "$OWN/debug/build" ] && skip "$OWN already has build output"

usable "$CACHE" && copy_units "$CACHE" "$OWN" && exit 0
while read -r other; do
  [ "$other/target" -ef "$OWN" ] && continue
  usable "$other/target" && copy_units "$other/target" "$OWN" && exit 0
done < <(git -C "$ROOT" worktree list --porcelain 2>/dev/null | sed -n 's/^worktree //p')

skip "no usable donor"
