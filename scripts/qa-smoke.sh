#!/usr/bin/env bash
# Smoke check of the QA driver against a RUNNING hmux QA (scripts/build-qa.sh
# --open). Never touches prod or dev: it refuses any socket that is not the
# QA app's. Usage: scripts/qa-smoke.sh [SOCKET]
set -uo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
HMUX="${HMUX_CLI:-$root/target/debug/hmux-cli}"
SOCK="${1:-${HMUX_QA_SOCKET:-$HOME/Library/Application Support/hmux-qa/hmux.sock}}"

case "$SOCK" in
  *hmux-qa*) ;;
  *) echo "refusing: $SOCK is not a hmux-qa socket" >&2; exit 2 ;;
esac
[ -x "$HMUX" ] || { echo "build the CLI first: cargo build -p hmux-hook" >&2; exit 2; }
[ -S "$SOCK" ] || { echo "no running hmux QA at $SOCK (scripts/build-qa.sh --open)" >&2; exit 2; }

fails=0
q() { "$HMUX" qa "$@" --socket "$SOCK"; }
check() { # name, expected substring, command...
  local name="$1" want="$2"; shift 2
  local got; got="$("$@" 2>&1)"
  if [[ "$got" == *"$want"* ]]; then echo "PASS  $name"; else echo "FAIL  $name: wanted '$want', got: $got"; fails=$((fails+1)); fi
}

proj="$(mktemp -d)"
trap 'rmdir "$proj" 2>/dev/null || true' EXIT

check "app answers state"          "workspaces"        q state
check "add a project"              "$(basename "$proj")" q add-project "$proj"
sleep 1 # let the window render the new project and the flavour tag
check "title bar shows the QA tag" "QA"                q text '.chrome .hmx-tag[data-tone=qa]'
check "settings button exists"     "\"disabled\":false" q text '.chrome button.settings'
q click '.chrome button.settings' >/dev/null 2>&1
sleep 0.5
check "settings panel opens"       "Settings"          q text 'hmx-settings-panel'
q key Escape >/dev/null 2>&1
check "eval returns JSON"          "2"                 q eval '1 + 1'
# WebKit words it "Can't find variable"; other engines "is not defined".
check "eval reports page errors"   "variable"          q eval 'nope_not_defined'
check "bad selector is bad_args"   "invalid CSS"       q click '##'

echo
[ "$fails" = 0 ] && echo "qa-smoke: all passed" || echo "qa-smoke: $fails failed"
exit "$fails"
