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
# `--recheck <checked> <base>` answers instead whether checks that passed on
# commit <checked> must run again, the base (now at <base>) having been merged
# in: the last line is `skip: <reason>` or `run: <reason>`, with exit 0. It
# skips only when the base's new commits and the ticket's changes are on
# different sides, or either touches docs only. See .hmux/recheck-needed.
#
# Usage: scripts/check-sides.sh [--all | --recheck <checked> <base>]
set -eu

recheck=

all() {
  if [ -n "$recheck" ]; then
    printf 'run: %s\n' "$1"
  else
    printf 'both\n== running everything: %s\n' "$1"
  fi
  exit 0
}

case "$#:${1:-}" in
  0:) ;;
  1:--all) all '--all was given' ;;
  *:--recheck)
    recheck=1
    [ "$#" -eq 3 ] || all 'usage: --recheck <checked> <base>'
    ;;
  *)
    printf 'usage: %s [--all | --recheck <checked> <base>]\n' "$0" >&2
    exit 2
    ;;
esac

top=$(git rev-parse --show-toplevel) || all 'not a git repository'
cd "$top"

tmp=$(mktemp -d) || all 'no temporary folder'
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM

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

# Sets `rust` and `ui`, each to why that side is touched or to nothing, for
# the changed files listed in the file $1. Ends the script when in doubt.
sides() {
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
  done <"$1"

  if [ -z "$rust" ]; then
    reads "$tmp/for-rust" 'crates/*.rs' 'src-tauri/*.rs'
    rust=$hit
  fi
  if [ -z "$ui" ]; then
    reads "$tmp/for-ui" ui 'scripts/*.mjs'
    ui=$hit
  fi
}

# What the sides are called in an answer: $1 is Rust's reason, $2 the UI's.
named() {
  if [ -n "$1" ] && [ -n "$2" ]; then
    printf 'Rust and the UI'
  elif [ -n "$1" ]; then
    printf 'Rust'
  else
    printf 'the UI'
  fi
}

answer() {
  printf '%s: %s\n' "$1" "$2"
  exit 0
}

# The files that differ between the common ancestor of $1 and $2, and $2.
changed() {
  from=$(git merge-base "$1" "$2") || all 'no common history'
  git -c core.quotePath=false diff --name-only --no-renames "$from" "$2" ||
    all 'git could not list the changes'
}

if [ -n "$recheck" ]; then
  checked=$(git rev-parse -q --verify "$2^{commit}") || all "unknown commit $2"
  tip=$(git rev-parse -q --verify "$3^{commit}") || all "unknown commit $3"

  changed "$checked" "$tip" >"$tmp/base"
  [ -s "$tmp/base" ] || answer skip 'the base has nothing new since the checks'
  sides "$tmp/base"
  base_rust=$rust
  base_ui=$ui
  [ -n "$base_rust$base_ui" ] || answer skip "the base's new commits only touch docs"

  changed "$tip" HEAD >"$tmp/ticket"
  rust=
  ui=
  [ ! -s "$tmp/ticket" ] || sides "$tmp/ticket"
  [ -n "$rust$ui" ] || answer skip 'nothing this ticket changed is checked'

  both_rust=
  both_ui=
  [ -z "$base_rust" ] || both_rust=$rust
  [ -z "$base_ui" ] || both_ui=$ui
  [ -z "$both_rust$both_ui" ] ||
    answer run "the base's new commits touch $(named "$both_rust" "$both_ui"), like this ticket"
  answer skip "the base's new commits only touch $(named "$base_rust" "$base_ui"), and this ticket only touches $(named "$rust" "$ui")"
fi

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

{
  git -c core.quotePath=false diff --name-only --no-renames "$fork" &&
    git -c core.quotePath=false ls-files --others --exclude-standard
} >"$tmp/files" || all 'git could not list the changes'
[ -s "$tmp/files" ] || all "nothing changed since $name"

sides "$tmp/files"

if [ -n "$rust" ] && [ -n "$ui" ]; then
  printf 'both\n== running everything\n== Rust: %s\n== UI: %s\n' "$rust" "$ui"
elif [ -n "$rust" ]; then
  printf 'rust\n== Rust only: %s\n== skipped UI: no UI file changed, and the UI reads none of the changes\n' "$rust"
elif [ -n "$ui" ]; then
  printf 'ui\n== UI only: %s\n== skipped Rust: no Rust file changed, and Rust reads none of the changes\n' "$ui"
else
  printf 'none\n== only docs/ changed, and no test reads them\n== skipped Rust and skipped UI\n'
fi
