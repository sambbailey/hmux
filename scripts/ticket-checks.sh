#!/bin/sh
# The ticket board's check command: what CI runs for Rust and the UI, at low
# priority, stopping at the first failure. Runs in any worktree of the repo.
#
# Runs only the side that changed since the base branch: ui/ the UI steps,
# crates/ and src-tauri/ the Rust steps, docs/ neither. Everything when unsure,
# or on the base branch itself (see scripts/check-sides.sh); `--all` forces
# everything. Do a full run (`scripts/ticket-checks.sh --all`) before a push.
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

# One full run on the machine at a time.
if [ -z "${HMUX_CHECKS_QUEUED:-}" ]; then
  export HMUX_CHECKS_QUEUED=1
  exec "$(dirname "$0")/full-run.sh" "$0" "$@"
fi

# Low priority, nice 15 at most: a caller already niced adds to it, and close
# to 20 zsh can't lower a background job further and says so in its output
# (two hmux-hook tests read that output).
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

# What to run, said first so a reader of the output sees what did not.
choice=$(scripts/check-sides.sh "$@")
printf '%s\n' "$choice" | sed 1d
side=$(printf '%s\n' "$choice" | sed -n 1p)
case $side in
  both | rust | ui | none) ;;
  *) side=both ;;
esac

export CARGO_BUILD_JOBS=3
# One build cache for every worktree, outside them all.
export CARGO_TARGET_DIR="${HMUX_CHECKS_TARGET:-$HOME/Library/Caches/hmux-checks/target}"

step() { printf '\n== %s\n' "$*"; "$@"; }

run_rust() {
  # The cache may hold another worktree's build, which cargo would reuse.
  step scripts/touch-sources.sh
  step cargo fmt --all -- --check
  step cargo clippy --workspace --all-targets -- -D warnings

  # A worktree has placeholder sidecars, which the daemon's e2e test cannot run
  # in a workspace run: it runs by itself below, after the real one is built.
  placeholders=
  for f in src-tauri/binaries/*; do
    if [ -e "$f" ] && [ "$(wc -c <"$f")" -lt 4096 ]; then placeholders=1; fi
  done
  if [ -n "$placeholders" ]; then
    step cargo test --workspace --exclude hmux-daemon
    step cargo test -p hmux-daemon --lib --bins
    step cargo build -p hmux-hook
    step cargo test -p hmux-daemon --test e2e
  else
    step cargo test --workspace
  fi
  step cargo test -p hmux-daemon --features dev
  step cargo test -p hmux-daemon --features qa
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

# The last line says it too: hmux keeps only the end of the output.
if [ "$side" = none ]; then
  printf '\n== nothing to check: only docs/ changed\n'
else
  printf '\n== all checks passed: %s, %s\n' "$rust_time" "$ui_time"
fi
