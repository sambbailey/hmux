#!/usr/bin/env bash
# Debug build of the dev flavour ("hmux Dev", com.hmux.app.dev): cargo
# feature `dev` plus the src-tauri/tauri.dev.conf.json overlay (name, id,
# DEV icon). With --open, quits a running hmux Dev (never prod) and opens
# the new build. See docs/dev-vs-prod.md.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

scripts/copy-hook.sh
"$root/node_modules/.bin/tauri" build --debug --bundles app \
  --features dev --config src-tauri/tauri.dev.conf.json

BUNDLE="$root/target/debug/bundle/macos/hmux Dev.app"
[ -d "$BUNDLE" ] || { echo "build-dev: bundle missing: $BUNDLE" >&2; exit 1; }
id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$BUNDLE/Contents/Info.plist")"
[ "$id" = "com.hmux.app.dev" ] || { echo "build-dev: unexpected bundle id $id" >&2; exit 1; }
# The Claude tab's adapter must survive signing (it needs the JIT
# entitlements in src-tauri/entitlements.plist); fail the build if not.
"$BUNDLE/Contents/MacOS/claude-agent-acp" --version >/dev/null 2>&1 || {
  echo "build-dev: bundled claude-agent-acp does not start (signing/entitlements?)" >&2; exit 1; }
echo
echo "Built dev ($id): $BUNDLE"

if [ "${1:-}" = "--open" ]; then
  # `is running` never launches the app; `quit` only ever targets the dev id.
  if [ "$(osascript -e 'application id "com.hmux.app.dev" is running' 2>/dev/null)" = "true" ]; then
    osascript -e 'tell application id "com.hmux.app.dev" to quit' >/dev/null 2>&1 || true
    for _ in $(seq 1 50); do
      [ "$(osascript -e 'application id "com.hmux.app.dev" is running' 2>/dev/null)" = "true" ] || break
      sleep 0.2
    done
  fi
  open "$BUNDLE"
fi
