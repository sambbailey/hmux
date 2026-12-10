#!/usr/bin/env bash
# Local drag-to-install .dmg of the prod app: builds the release app bundle
# (scripts/build-prod.sh) and packs it with scripts/make-dmg.sh, the same
# packaging CI uses. Output: target/release/bundle/dmg/hmux_<version>_aarch64.dmg
# With --open, mounts the new .dmg in Finder when done.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
version="$(node -p "require('./src-tauri/tauri.conf.json').version")"
scripts/build-prod.sh
dmg="target/release/bundle/dmg/hmux_${version}_aarch64.dmg"
scripts/make-dmg.sh target/release/bundle/macos/hmux.app "$dmg"
if [ "${1:-}" = "--open" ]; then
  open "$dmg"
fi
