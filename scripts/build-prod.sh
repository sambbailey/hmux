#!/usr/bin/env bash
# Release build of the prod flavour (hmux, com.hmux.app) with a release
# hmux-hook sidecar. Prints the bundle path. See docs/dev-vs-prod.md.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

HMUX_DAEMON_FEATURES="" HMUX_HOOK_PROFILE=release scripts/copy-hook.sh
"$root/node_modules/.bin/tauri" build --bundles app

BUNDLE="$root/target/release/bundle/macos/hmux.app"
id=com.hmux.app
scripts/check-bundle.sh "$BUNDLE" "$id" hmux
echo
echo "Built prod ($id): $BUNDLE"
