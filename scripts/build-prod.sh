#!/usr/bin/env bash
# Release build of the prod flavour (hmux, com.hmux.app) with a release
# hmux-hook sidecar. Prints the bundle path. See docs/dev-vs-prod.md.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

HMUX_HOOK_PROFILE=release scripts/copy-hook.sh
"$root/node_modules/.bin/tauri" build --bundles app

BUNDLE="$root/target/release/bundle/macos/hmux.app"
[ -d "$BUNDLE" ] || { echo "build-prod: bundle missing: $BUNDLE" >&2; exit 1; }
id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$BUNDLE/Contents/Info.plist")"
[ "$id" = "com.hmux.app" ] || { echo "build-prod: unexpected bundle id $id" >&2; exit 1; }
echo
echo "Built prod ($id): $BUNDLE"
