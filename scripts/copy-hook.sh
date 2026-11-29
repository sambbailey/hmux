#!/usr/bin/env bash
# Builds hootty-hook (debug) and copies it to src-tauri/binaries/hootty-hook-<triple>
# so Tauri bundles it as a sidecar (bundle.externalBin).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
profile="${HOOTTY_HOOK_PROFILE:-debug}"
cd "$root"
if [ "$profile" = "release" ]; then
  cargo build -p hootty-hook --release
else
  cargo build -p hootty-hook
fi
triple="$(rustc -vV | sed -n 's/^host: //p')"
mkdir -p src-tauri/binaries
cp "target/$profile/hootty-hook" "src-tauri/binaries/hootty-hook-$triple"
echo "copied hootty-hook -> src-tauri/binaries/hootty-hook-$triple"
