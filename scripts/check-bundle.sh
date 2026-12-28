#!/usr/bin/env bash
# Checks a built macOS bundle: check-bundle.sh <app> <bundle id> <data folder name>.
# Its own server, and only that one, must be in it: another flavour's daemon
# would open that flavour's data. Starts neither hmux nor a server.
set -euo pipefail
app="$1" id="$2" folder="$3"
fail() { echo "check-bundle: $*" >&2; exit 1; }

[ -d "$app" ] || fail "bundle missing: $app"
got="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Contents/Info.plist")"
[ "$got" = "$id" ] || fail "unexpected bundle id $got"
# The Claude tab's adapter must survive signing (it needs the JIT entitlements
# in src-tauri/entitlements.plist).
"$app/Contents/MacOS/claude-agent-acp" --version >/dev/null 2>&1 ||
  fail "bundled claude-agent-acp does not start (signing/entitlements?)"
"$app/Contents/MacOS/codex-acp" --version >/dev/null 2>&1 ||
  fail "bundled codex-acp does not start (signing/entitlements?)"
# The simulator helper: a check without Xcode still answers in JSON.
{ "$app/Contents/MacOS/hmux-sim" check 2>/dev/null || true; } | grep -q '"ok"' ||
  fail "bundled hmux-sim does not start (signing?)"
# token-path only prints a path: it creates nothing and starts no server.
token_path="$(env -u HMUX_DATA_DIR "$app/Contents/MacOS/hmux-daemon" token-path)"
case "$token_path" in
  */"$folder"/*) ;;
  *) fail "bundled hmux-daemon is another flavour's (token path: $token_path)" ;;
esac
agents="$(ls "$app/Contents/Library/LaunchAgents")"
[ "$agents" = "$id.server.plist" ] || fail "launch agents in the bundle: $agents"
label="$(/usr/libexec/PlistBuddy -c 'Print :Label' "$app/Contents/Library/LaunchAgents/$agents")"
[ "$label" = "$id.server" ] || fail "unexpected launch agent label $label"
echo "bundle ok: $app"
