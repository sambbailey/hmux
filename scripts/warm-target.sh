#!/bin/sh
# Starts this checkout's target/ with the dependencies the board's checks have
# already built, as copy-on-write clones, so its first build compiles only
# hmux's own packages. For the board's setup command; always exits 0.
#
# Packages named hmux* are never copied: every checkout names them alike, and
# cargo could take another checkout's build for this one's (see
# scripts/touch-sources.sh).
#
# $HMUX_CHECKS_TARGET: the cache to copy from. $HMUX_WARM_MIN_FREE_GB (15) and
# $HMUX_WARM_WAIT (10, seconds to wait for a build in the cache) are for tests.
set -u

stop() {
  printf 'warm-target: %s\n' "$1"
  exit 0
}

src=${HMUX_CHECKS_TARGET:-$HOME/Library/Caches/hmux-checks/target}
top=$(git rev-parse --show-toplevel 2>/dev/null) || stop 'not a git checkout'
dst=$top/target

# cargo's layout with one folder a package; an older one keeps our packages
# apart less plainly.
[ -d "$src/debug/build/hmux-core" ] || stop "no warm cache at $src"
[ ! -e "$dst/debug" ] || stop 'target/debug is already here'

case $(uname) in
  Darwin) clone='cp -c -p' lock_tool=lockf ;;
  *) clone='cp --reflink=always -p' lock_tool=flock ;;
esac

# Run again while holding the lock a build in the cache takes, so nothing is
# copied half written.
if [ -z "${HMUX_WARM_LOCKED:-}" ]; then
  min=${HMUX_WARM_MIN_FREE_GB:-15}
  free=$(df -Pk "$top" | awk 'NR == 2 { print int($4 / 1048576) }')
  [ "${free:-0}" -ge "$min" ] || stop "only ${free:-0} GB free, under $min"
  command -v "$lock_tool" >/dev/null 2>&1 || stop "no $lock_tool to lock the cache with"
  lock=$src/debug/.cargo-build-lock
  [ -f "$lock" ] || stop "no warm cache at $src"
  export HMUX_WARM_LOCKED=1
  wait=${HMUX_WARM_WAIT:-10}
  if [ "$lock_tool" = lockf ]; then
    lockf -s -k -t "$wait" "$lock" "$0" && exit 0
  else
    flock -w "$wait" "$lock" "$0" && exit 0
  fi
  stop 'the cache is busy with a build'
fi

tmp=$dst/.warm-$$
had_target=
[ ! -d "$dst" ] || had_target=1
undo() {
  rm -rf "$tmp"
  [ -n "$had_target" ] || rmdir "$dst" 2>/dev/null
}
trap undo EXIT
trap 'exit 0' HUP INT TERM
mkdir -p "$tmp/build" || stop 'cannot write target/'

# One file first: a disk that cannot clone would copy everything in full.
probe=$(find "$src/debug/build/hmux-core" -type f | head -n 1)
$clone "$probe" "$tmp/probe" 2>/dev/null || stop 'this disk cannot clone files'
rm "$tmp/probe"

set --
for dir in "$src"/debug/build/*; do
  case ${dir##*/} in
    hmux*) ;;
    *) set -- "$@" "$dir" ;;
  esac
done
[ "$#" -gt 0 ] || stop 'the cache holds no dependencies'
$clone -R "$@" "$tmp/build/" || stop 'the copy failed'
for name in .rustc_info.json CACHEDIR.TAG; do
  [ ! -f "$src/$name" ] || [ -e "$dst/$name" ] || $clone "$src/$name" "$dst/$name"
done
# Renamed whole, so a stopped copy is never built from.
[ ! -e "$dst/debug" ] || stop 'target/debug appeared meanwhile'
mv "$tmp" "$dst/debug" || stop 'the copy failed'
had_target=1
stop "copied $# built dependencies from $src"
