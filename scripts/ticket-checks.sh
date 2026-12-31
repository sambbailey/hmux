#!/bin/sh
# The ticket board's check command: what CI runs for Rust and the UI, at low
# priority, stopping at the first failure. Runs in any worktree of the repo.
# Build jobs and nice level: docs/machine-settings.md.
#
# Runs only the side that changed since the base branch: ui/ the UI steps,
# crates/ and src-tauri/ the Rust steps, docs/ neither. Everything when unsure,
# or on the base branch itself (see scripts/check-sides.sh); `--all` forces
# everything. The daemon's tests run again as the dev and qa flavours only with
# `--all`. Do a full run (`scripts/ticket-checks.sh --all`) before a push.
#
# Below the disk's stop level it runs nothing and exits 75 (see below).
#
# Usage: scripts/ticket-checks.sh [--all]
set -eu

case "$#:${1:-}" in
  0: | 1:--all) ;;
  *)
    printf 'usage: %s [--all]\n' "$0" >&2
    exit 2
    ;;
esac

flavours=${1:-}

# Full runs queue on the machine.
if [ -z "${HMUX_CHECKS_QUEUED:-}" ]; then
  export HMUX_CHECKS_QUEUED=1
  exec "$(dirname "$0")/full-run.sh" "$0" "$@"
fi

# Not on a full disk (docs/machine-settings.md, HMUX_DISK_STOP_GB): exit 75 with
# a line starting `hmux: waiting for disk space`, which the board takes as a
# wait, not a failure. An hmux without `disk-room` is not asked.
if command -v hmux >/dev/null 2>&1 && hmux disk-room --supported >/dev/null 2>&1; then
  hmux disk-room "$HOME/Library/Caches" || exit 75
fi

# Low priority, and how many build jobs: by day 4 at nice 15, more in this
# machine's night window (scripts/check-limits.sh). Picked once, when the turn
# starts, and carried through the re-exec. A caller already niced adds to what
# it asks for, and one already nicer stays as it is.
if [ -z "${HMUX_CHECKS_NICED:-}" ]; then
  limits=$("$(dirname "$0")/check-limits.sh")
  printf '%s\n' "$limits" | sed 1d
  HMUX_CHECKS_NICED=$(printf '%s\n' "$limits" | sed -n 1p)
  export HMUX_CHECKS_NICED
  now=$(ps -o ni= -p $$ | tr -d ' ')
  level=${HMUX_CHECKS_NICED#* }
  [ "${now:-0}" -ge "$level" ] || exec nice -n $((level - ${now:-0})) "$0" "$@"
fi
jobs=${HMUX_CHECKS_NICED% *}
printf '== nice %s\n' "$(ps -o ni= -p $$ | tr -d ' ')"

# The runtime tests hold over 3000 files open at once, and Linux allows 1024 by
# default. Only the soft limit, for this run.
files=$(ulimit -Sn)
if [ "$files" != unlimited ] && [ "$files" -lt 10240 ]; then
  ulimit -Sn 10240 || printf 'open files stay at %s: some tests may fail\n' "$files"
fi

cd "$(dirname "$0")/.."

# What to run, said first so a reader of the output sees what did not.
choice=$(scripts/check-sides.sh "$@")
printf '%s\n' "$choice" | sed 1d
side=$(printf '%s\n' "$choice" | sed -n 1p)
case $side in
  both | rust | ui | none) ;;
  *) side=both ;;
esac

export CARGO_BUILD_JOBS="$jobs"
# One build cache for every worktree, outside them all.
# Runs that go at the same time never share one (see scripts/slot-suffix.sh).
export CARGO_TARGET_DIR="${HMUX_CHECKS_TARGET:-$HOME/Library/Caches/hmux-checks/target}$(scripts/slot-suffix.sh)"

# Tests that passed only on their second run (scripts/test-retry.sh): all of the
# machine's in one log, and this run's again at the end of the output.
export HMUX_FLAKY_LOG="${CARGO_TARGET_DIR%/*}/flaky.log"
mkdir -p "${CARGO_TARGET_DIR%/*}"
flaky_before=$(cat "$HMUX_FLAKY_LOG" 2>/dev/null | wc -l)

step() { printf '\n== %s\n' "$*"; "$@"; }

run_rust() {
  # The cache may hold another worktree's build, which cargo would reuse.
  step scripts/touch-sources.sh
  step cargo fmt --all -- --check
  step cargo clippy --workspace --all-targets -- -D warnings

  # Every test runs; the few that failed get one more run, alone.
  step scripts/rust-tests.sh --workspace
  if [ "$flavours" = --all ]; then
    step scripts/rust-tests.sh -p hmux-daemon --features dev
    step scripts/rust-tests.sh -p hmux-daemon --features qa
  else
    printf '\n== skipped the dev and qa daemon tests: they run with --all\n'
  fi
}

run_ui() {
  cd ui
  [ -d node_modules ] || step npm ci
  step npx tsc --noEmit -p tsconfig.app.json
  step npm test -- --watch=false
  cd ..
}

rust_time='Rust skipped'
ui_time='UI skipped'
if [ "$side" = rust ] || [ "$side" = both ]; then
  start=$(date +%s)
  run_rust
  rust_time="Rust $(($(date +%s) - start))s"
fi
if [ "$side" = ui ] || [ "$side" = both ]; then
  start=$(date +%s)
  run_ui
  ui_time="UI $(($(date +%s) - start))s"
fi

flaky=$(tail -n +$((flaky_before + 1)) "$HMUX_FLAKY_LOG" 2>/dev/null | cut -f3)
if [ -n "$flaky" ]; then
  printf '\n== FLAKY: these failed once, then passed alone. Is one of them new or touched here?\n'
  printf '%s\n' "$flaky" | sed 's/^/   /'
fi

# The last line says it too: hmux keeps only the end of the output.
if [ "$side" = none ]; then
  printf '\n== nothing to check: only docs/ changed\n'
else
  printf '\n== all checks passed: %s, %s\n' "$rust_time" "$ui_time"
fi
