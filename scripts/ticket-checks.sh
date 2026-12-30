#!/bin/sh
# The ticket board's check command: what CI runs for Rust and the UI, at low
# priority, stopping at the first failure. Runs in any worktree of the repo.
set -eu

# One full run on the machine at a time.
if [ -z "${HMUX_CHECKS_QUEUED:-}" ]; then
  export HMUX_CHECKS_QUEUED=1
  exec "$(dirname "$0")/full-run.sh" "$0" "$@"
fi

# Low priority, nice 15 at most: a caller already niced adds to it, and at 20
# the tests' own processes barely run.
if [ -z "${HMUX_CHECKS_NICED:-}" ]; then
  now=$(ps -o ni= -p $$ | tr -d ' ')
  export HMUX_CHECKS_NICED=1
  [ "${now:-0}" -ge 15 ] || exec nice -n $((15 - ${now:-0})) "$0" "$@"
fi
printf '== nice %s\n' "$(ps -o ni= -p $$ | tr -d ' ')"

# The runtime tests hold over 3000 files open at once, and Linux allows 1024 by
# default. Only the soft limit, for this run.
files=$(ulimit -Sn)
if [ "$files" != unlimited ] && [ "$files" -lt 10240 ]; then
  ulimit -Sn 10240 || printf 'open files stay at %s: some tests may fail\n' "$files"
fi

cd "$(dirname "$0")/.."
export CARGO_BUILD_JOBS=3
# One build cache for every worktree, outside them all.
export CARGO_TARGET_DIR="${HMUX_CHECKS_TARGET:-$HOME/Library/Caches/hmux-checks/target}"

step() { printf '\n== %s\n' "$*"; "$@"; }

# The cache may hold another worktree's build, which cargo would reuse.
step scripts/touch-sources.sh
step cargo fmt --all -- --check
step cargo clippy --workspace --all-targets -- -D warnings

step cargo test --workspace
step cargo test -p hmux-daemon --features dev
step cargo test -p hmux-daemon --features qa

cd ui
[ -d node_modules ] || step npm ci
step npx tsc --noEmit -p tsconfig.app.json
step npm test -- --watch=false
printf '\n== all checks passed\n'
