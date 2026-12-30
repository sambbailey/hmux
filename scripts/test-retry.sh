#!/bin/sh
# Run a `cargo test` command, then give the few tests that failed one more run,
# alone, before calling it a failure. A test that slips on a busy machine then
# costs seconds, not a whole new run; one that fails twice still fails.
#
# Usage: scripts/test-retry.sh cargo test <cargo args, no `--`>
#
# A test that passed only on its second run is listed as FLAKY and added to
# $HMUX_FLAKY_LOG, if set. Nothing is run again when more than
# $HMUX_RETRY_MAX tests failed (default 5), or when the output does not account
# for every failure: a build error, a test program that crashed, a doc test.
set -u

max=${HMUX_RETRY_MAX:-5}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/test-retry.XXXXXX") || exit 1
trap 'rm -rf "$tmp"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
export CARGO_TERM_COLOR=never

# Run a command, showing its output and keeping it in $tmp/out. No pipefail in
# sh, so its exit code goes through a file.
run() {
  { "$@" 2>&1; echo $? >"$tmp/code"; } | tee "$tmp/out"
  return "$(cat "$tmp/code")"
}

run "$@" --no-fail-fast && exit 0
code=$(cat "$tmp/code")

# One line per failed test: the number of its test program among the failed
# ones, and its name. Then the programs as cargo names them, in the same order.
# A last `ok` line only if the counts agree.
awk '
  /^failures:$/ { n = 0; listing = 1; next }
  listing && /^    [^ ]+$/ { name[n++] = $1; next }
  /^test result: / {
    if ($3 == "FAILED.") {
      programs++
      if (n == 0 || n != $6 + 0) bad = 1
      for (i = 0; i < n; i++) print "test", programs, name[i]
    }
    n = 0; listing = 0; next
  }
  /^error: [0-9]+ targets? failed:$/ { said = $2; targets = 1; next }
  targets && /^    `.*`$/ {
    line = $0
    gsub(/^    `|`$/, "", line)
    if (sub(/^-p [^ ]+ /, "", line) && line ~ /^(--lib|--(bin|test) [^ ]+)$/) print "target", ++named, line
    else bad = 1
  }
  END { if (!bad && programs > 0 && programs == said && programs == named) print "ok" }
' "$tmp/out" >"$tmp/failed"

if ! grep -qx ok "$tmp/failed"; then
  printf '\n== not run again: this is more than failed tests\n'
  exit "$code"
fi
count=$(grep -c '^test ' "$tmp/failed")
if [ "$count" -gt "$max" ]; then
  printf '\n== not run again: %s tests failed, too many to be slips\n' "$count"
  exit "$code"
fi

printf '\n== %s failed: running only that again, alone\n' "$count"
sed -n 's/^test [0-9]* /   /p' "$tmp/failed"
programs=$(grep -c '^target ' "$tmp/failed")
p=1
while [ "$p" -le "$programs" ]; do
  target=$(sed -n "s/^target $p //p" "$tmp/failed")
  tests=$(sed -n "s/^test $p //p" "$tmp/failed")
  wanted=$(printf '%s\n' "$tests" | grep -c .)
  # The same cargo arguments, so nothing is built again. Names have no spaces.
  # shellcheck disable=SC2086
  if ! run "$@" $target -- --exact --test-threads=1 $tests; then
    printf '\n== failed twice, so not a slip:\n%s\n' "$tests"
    exit "$code"
  fi
  # Exit code 0 also when no test had that name.
  passed=$(awk '/^test result: ok\./ { n += $4 } END { print n + 0 }' "$tmp/out")
  if [ "$passed" -lt "$wanted" ]; then
    printf '\n== the second run did not run every failed test\n'
    exit "$code"
  fi
  p=$((p + 1))
done

printf '\n== FLAKY: failed once, then passed alone:\n'
sed -n 's/^test [0-9]* /   /p' "$tmp/failed"
if [ -n "${HMUX_FLAKY_LOG:-}" ]; then
  now=$(date '+%Y-%m-%d %H:%M')
  branch=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo '?')
  sed -n "s/^test [0-9]* //p" "$tmp/failed" | while read -r name; do
    printf '%s\t%s\t%s\n' "$now" "$branch" "$name"
  done >>"$HMUX_FLAKY_LOG" || printf 'could not write %s\n' "$HMUX_FLAKY_LOG"
fi
exit 0
