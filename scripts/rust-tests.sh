#!/bin/sh
# Run Rust tests: with cargo-nextest where it is installed (faster, one process
# per test) plus `cargo test --doc`, which nextest does not run; else with
# `cargo test`. Failed tests get one more run either way (test-retry.sh).
#
# Usage: scripts/rust-tests.sh <cargo test args, no `--`>
set -eu

retry="$(dirname "$0")/test-retry.sh"

if cargo nextest --version >/dev/null 2>&1; then
  printf '== with cargo-nextest\n'
  "$retry" cargo nextest run "$@"
  cargo test "$@" --doc
else
  printf '== with cargo test\n'
  "$retry" cargo test "$@"
fi
