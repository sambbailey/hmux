#!/usr/bin/env bash
# Builds hmux-hook (debug) and copies it to src-tauri/binaries/hmux-hook-<triple>
# so Tauri bundles it as a sidecar (bundle.externalBin).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
profile="${HMUX_HOOK_PROFILE:-debug}"
cd "$root"
if [ "$profile" = "release" ]; then
  cargo build -p hmux-hook --release
else
  cargo build -p hmux-hook
fi
triple="$(rustc -vV | sed -n 's/^host: //p')"
mkdir -p src-tauri/binaries
cp "target/$profile/hmux-hook" "src-tauri/binaries/hmux-hook-$triple"
echo "copied hmux-hook -> src-tauri/binaries/hmux-hook-$triple"
