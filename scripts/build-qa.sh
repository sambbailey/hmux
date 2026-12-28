#!/usr/bin/env bash
# Debug build of the QA flavour ("hmux QA", com.hmux.app.qa): cargo feature
# `qa` plus the src-tauri/tauri.qa.conf.json overlay. It has its own bundle
# id, data dir (~/Library/Application Support/hmux-qa) and tmux socket
# (`hmux-qa`), so it runs beside prod and dev without touching either.
# With --open, quits a running hmux QA (never prod or dev) and opens the new
# build. Env HMUX_DATA_DIR / HMUX_TMUX_SOCKET still override the data dir and
# socket (a tester can give each run a throwaway one). See docs/dev-vs-prod.md.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

# HMUX_QA_BUILD, if set, is built into the daemon, which logs it at startup
# (docs/qa/2026-12-27-hmuxserver-proof.md, check 3).
HMUX_QA_BUILD="${HMUX_QA_BUILD:-}" HMUX_DAEMON_FEATURES=qa scripts/copy-hook.sh
"$root/node_modules/.bin/tauri" build --debug --bundles app \
  --features qa --config src-tauri/tauri.qa.conf.json

BUNDLE="$root/target/debug/bundle/macos/hmux QA.app"
[ -d "$BUNDLE" ] || { echo "build-qa: bundle missing: $BUNDLE" >&2; exit 1; }
id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$BUNDLE/Contents/Info.plist")"
[ "$id" = "com.hmux.app.qa" ] || { echo "build-qa: unexpected bundle id $id" >&2; exit 1; }
echo
"$BUNDLE/Contents/MacOS/claude-agent-acp" --version >/dev/null 2>&1 || {
  echo "build-qa: bundled claude-agent-acp does not start (signing/entitlements?)" >&2; exit 1; }
# The daemon must be the qa build, or it opens prod's data. token-path only
# prints a path: it creates nothing and starts no server.
token_path="$(env -u HMUX_DATA_DIR "$BUNDLE/Contents/MacOS/hmux-daemon" token-path)"
case "$token_path" in
  */hmux-qa/*) ;;
  *) echo "build-qa: bundled hmux-daemon is not the qa build (token path: $token_path)" >&2; exit 1 ;;
esac
[ -f "$BUNDLE/Contents/Library/LaunchAgents/$id.server.plist" ] || {
  echo "build-qa: launch agent plist missing from the bundle" >&2; exit 1; }
echo "Built qa ($id): $BUNDLE"

if [ "${1:-}" = "--open" ]; then
  # `is running` never launches the app; `quit` only ever targets the qa id.
  if [ "$(osascript -e 'application id "com.hmux.app.qa" is running' 2>/dev/null)" = "true" ]; then
    osascript -e 'tell application id "com.hmux.app.qa" to quit' >/dev/null 2>&1 || true
    for _ in $(seq 1 50); do
      [ "$(osascript -e 'application id "com.hmux.app.qa" is running' 2>/dev/null)" = "true" ] || break
      sleep 0.2
    done
  fi
  open "$BUNDLE"
fi
