#!/bin/sh
# Chooses what scripts/ticket-checks.sh runs, from the files changed since the
# branch left its base, plus uncommitted and untracked ones. The first line of
# output is `both`, `rust`, `ui` or `none`; the rest says why. Changes nothing.
#
# - ui/ runs the UI; crates/ and src-tauri/ run Rust; docs/ runs neither.
# - A file the other side's sources read by a relative path runs that side too.
# - Package files (Cargo.toml, Cargo.lock, package.json, package-lock.json),
#   any other path, the base branch itself, no changes, no base, or any doubt:
#   everything.
#
# The base is $HMUX_BASE_BRANCH, else the branch origin/HEAD names.
# Limit: a path a test joins from separate pieces is not found.
#
# Usage: scripts/check-sides.sh [--all]
set -eu

all() {
  printf 'both\n== running everything: %s\n' "$1"
  exit 0
}

case "$#:${1:-}" in
  0:) ;;
  1:--all) all '--all was given' ;;
  *)
    printf 'usage: %s [--all]\n' "$0" >&2
    exit 2
    ;;
esac

top=$(git rev-parse --show-toplevel) || all 'not a git repository'
cd "$top"

name=${HMUX_BASE_BRANCH:-}
if [ -z "$name" ]; then
  head=$(git symbolic-ref -q refs/remotes/origin/HEAD) ||
    all 'no base branch: HMUX_BASE_BRANCH and origin/HEAD are unset'
  name=${head#refs/remotes/origin/}
fi
base=$(git rev-parse -q --verify "refs/heads/$name^{commit}") ||
  base=$(git rev-parse -q --verify "refs/remotes/origin/$name^{commit}") ||
  all "base branch $name not found"
[ "$(git symbolic-ref -q --short HEAD || true)" != "$name" ] ||
  all "this is the base branch ($name)"
fork=$(git merge-base "$base" HEAD) || all "no common history with $name"

tmp=$(mktemp -d) || all 'no temporary folder'
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM

{
  git -c core.quotePath=false diff --name-only --no-renames "$fork" &&
    git -c core.quotePath=false ls-files --others --exclude-standard
} >"$tmp/files" || all 'git could not list the changes'
[ -s "$tmp/files" ] || all "nothing changed since $name"

# Patterns for one changed path, as a source on the other side would write it:
# the file itself, or a folder above it in quotes.
patterns() {
  printf '../%s\n' "$1"
  dir=$1
  while [ "${dir%/*}" != "$dir" ]; do
    dir=${dir%/*}
    printf "../%s\"\n../%s/\"\n../%s'\n../%s/'\n" "$dir" "$dir" "$dir" "$dir"
  done
}

: >"$tmp/for-rust"
: >"$tmp/for-ui"
rust=
ui=
while IFS= read -r f; do
  case $f in
    \"*) all "unlisted path $f" ;;
  esac
  case ${f##*/} in
    Cargo.toml | Cargo.lock | package.json | package-lock.json) all "$f changed" ;;
  esac
  case $f in
    ui/*)
      ui="$f changed"
      patterns "$f" >>"$tmp/for-rust"
      ;;
    crates/* | src-tauri/*)
      rust="$f changed"
      patterns "$f" >>"$tmp/for-ui"
      ;;
    docs/*)
      patterns "$f" >>"$tmp/for-rust"
      patterns "$f" >>"$tmp/for-ui"
      ;;
    *) all "unlisted path $f" ;;
  esac
done <"$tmp/files"

# Sets `hit` to the first source under the paths that holds a pattern.
reads() {
  hit=
  # An empty pattern file must not be searched with.
  [ -s "$1" ] || return 0
  list=$1
  shift
  status=0
  git grep --untracked -o -F -f "$list" -- "$@" >"$tmp/hits" || status=$?
  [ "$status" -le 1 ] || all 'git grep failed'
  [ "$status" -ne 0 ] || hit=$(sed -n '1s/:/ reads /p' "$tmp/hits")
}

if [ -z "$rust" ]; then
  reads "$tmp/for-rust" 'crates/*.rs' 'src-tauri/*.rs'
  rust=$hit
fi
if [ -z "$ui" ]; then
  reads "$tmp/for-ui" ui 'scripts/*.mjs'
  ui=$hit
fi

if [ -n "$rust" ] && [ -n "$ui" ]; then
  printf 'both\n== running everything\n== Rust: %s\n== UI: %s\n' "$rust" "$ui"
elif [ -n "$rust" ]; then
  printf 'rust\n== Rust only: %s\n== skipped UI: no UI file changed, and the UI reads none of the changes\n' "$rust"
elif [ -n "$ui" ]; then
  printf 'ui\n== UI only: %s\n== skipped Rust: no Rust file changed, and Rust reads none of the changes\n' "$ui"
else
  printf 'none\n== only docs/ changed, and no test reads them\n== skipped Rust and skipped UI\n'
fi
