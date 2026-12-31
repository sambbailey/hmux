#!/bin/sh
# Run Rust tests: with cargo-nextest where it is installed (faster, one process
# per test) plus `cargo test --doc`, which nextest does not run; else with
# `cargo test`. Failed tests get one more run either way (test-retry.sh).
#
# Each run has a temp folder of its own, `$TMPDIR/hmt.<pid>`, removed when it
# ends however it ends, so what tests leave behind goes with it. Folders of
# earlier runs whose process is gone (killed) are removed first. Nothing else in
# $TMPDIR is touched. The name stays short: a socket path inside it may be at
# most 104 bytes.
#
# Usage: scripts/rust-tests.sh <cargo test args, no `--`>
set -eu

retry="$(dirname "$0")/test-retry.sh"

base=${TMPDIR:-/tmp}
base=${base%/}
for left in "$base"/hmt.*; do
  [ -d "$left" ] || continue
  pid=${left##*/hmt.}
  case $pid in '' | *[!0-9]*) continue ;; esac
  ps -p "$pid" >/dev/null 2>&1 || rm -rf "$left"
done
run_tmp=$base/hmt.$$
mkdir -p "$run_tmp"
trap 'rm -rf "$run_tmp"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
export TMPDIR="$run_tmp"

if cargo nextest --version >/dev/null 2>&1; then
  printf '== with cargo-nextest\n'
  "$retry" cargo nextest run "$@"
  cargo test "$@" --doc
else
  printf '== with cargo test\n'
  "$retry" cargo test "$@"
fi
