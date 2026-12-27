#!/usr/bin/env bash
# Terminal benchmark: typing, a 17 MB file, Ctrl-C in a flood and complete
# output, for the native terminal (tmux control mode) and Classic (`tmux
# attach`). Drives a release build of hmux QA on throwaway data and its own
# tmux socket; prod and dev are never touched. The window must be visible, so
# it comes to the front for about a minute.
#
#   scripts/bench-terminal.sh [--build] [rounds]     (default 3 rounds)
#
# Needs a build with one extra line: see the top of bench-terminal.js.
#
# Prints a table; exits 1 if the native terminal misses a target
# (docs/superpowers/specs/2026-12-26-native-terminal-design.md).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
if [ "${1:-}" = "--build" ]; then
  shift
  HMUX_DAEMON_FEATURES=qa HMUX_HOOK_PROFILE=release scripts/copy-hook.sh >/dev/null
  node_modules/.bin/tauri build --bundles app --features qa --config src-tauri/tauri.qa.conf.json
fi
rounds="${1:-3}"
app="$root/target/release/bundle/macos/hmux QA.app"
cli="$root/target/release/hmux-cli"
qa_id=com.hmux.app.qa
[ -d "$app" ] && [ -x "$cli" ] || { echo "build first: $0 --build" >&2; exit 2; }
running() { pgrep -f "hmux QA.app/Contents/MacOS/hmux$" >/dev/null; }
running && { echo "hmux QA is already running; quit it first" >&2; exit 2; }

dir="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/hmux-qa-bench.XXXXXX")" && pwd -P)"
data="$dir/data"; sock="$data/hmux.sock"; tsock="hmux-qa-bench-$$"
mkdir -p "$data" "$dir/proj"
q() { local s="$1"; shift; "$cli" qa "$s" --socket "$sock" "$@"; }
js() { q eval --json -- "$1"; }
stop() {
  running || return 0
  q quit >/dev/null 2>&1 || true
  for _ in $(seq 50); do running || return 0; sleep 0.2; done
}
cleanup() {
  stop
  tmux -L "$tsock" kill-serv 2>/dev/null || true
  rm -f "/tmp/tmux-$(id -u)/$tsock"
  case "$dir" in */hmux-qa-bench.??????) rm -rf "$dir" ;; esac
}
trap cleanup EXIT

awk 'BEGIN { for (i = 0; i < 200000; i++) printf "\033[3%dm%07d\033[0m the quick brown fox jumps over the lazy dog and keeps running along\n", i % 7 + 1, i }' >"$dir/bulk.txt"
suite="$(sed "s|__BULK__|$dir/bulk.txt|g" scripts/bench-terminal.js)"

for round in $(seq "$rounds"); do
  for mode in Native Classic; do
    [ "$mode" = Native ] && on=true || on=false
    f="$data/settings.json"; [ -f "$f" ] || echo '{}' >"$f"
    jq ".nativeTerminal = $on" "$f" >"$f.new" && mv "$f.new" "$f"
    open -n "$app" --env "HMUX_DATA_DIR=$data" --env "HMUX_TMUX_SOCKET=$tsock"
    for _ in $(seq 100); do js 1 >/dev/null 2>&1 && break; sleep 0.2; done
    sleep 2
    osascript -e "tell application id \"$qa_id\" to activate"
    ws="$(q state --json | jq -r '(.data // .).workspaces[] | select(.name == "bench") | .id')"
    if [ -z "$ws" ]; then
      q add-project "$dir/proj" --name bench >/dev/null
      ws="$(q state --json | jq -r '(.data // .).workspaces[] | select(.name == "bench") | .id')"
    fi
    id="$(q new-agent "$ws" --kind shell --name "$mode$round" --json | jq -r '(.data // .).id')"
    q select-agent "$id" >/dev/null
    sleep 2.5
    js "$suite" >/dev/null
    r=null
    for _ in $(seq 120); do r="$(js 'window.__r')"; [ "$r" != null ] && break; sleep 0.4; done
    echo "$r" | jq -c --arg m "$mode" '{mode: $m} + (. // {})' | tee -a "$dir/results"
    stop
  done
done
python3 -I - "$dir/results" <<'PY'
import json, statistics as st, sys
rows = [json.loads(l) for l in open(sys.argv[1])]
def med(mode, *path):
    out = []
    for r in rows:
        if r["mode"] != mode: continue
        for p in path: r = r.get(p) if isinstance(r, dict) else None
        out.append(float("inf") if not isinstance(r, (int, float)) else r)
    return st.median(out)
N = {k: med("Native", *k.split(".")) for k in ("typing.median", "typing.p95", "bulk17MB.ms", "bulk17MB.worstFrameMs", "ctrlC.ms", "integrity")}
C = {k: med("Classic", *k.split(".")) for k in N}
# One display frame (8 ms) of slack: typing is measured in whole frames.
ok = {"typing.median": N["typing.median"] <= C["typing.median"] + 8, "typing.p95": N["typing.p95"] <= C["typing.p95"] + 8,
      "bulk17MB.ms": N["bulk17MB.ms"] <= 1.2 * C["bulk17MB.ms"], "bulk17MB.worstFrameMs": N["bulk17MB.worstFrameMs"] <= 50,
      "ctrlC.ms": N["ctrlC.ms"] <= 100, "integrity": min(r.get("integrity", 0) for r in rows if r["mode"] == "Native") == 6}
print("%-24s %9s %9s" % ("median", "Native", "Classic"))
for k in N: print("%-24s %9.1f %9.1f  %s" % (k, N[k], C[k], "ok" if ok[k] else "MISSED"))
sys.exit(0 if all(ok.values()) else 1)
PY
