#!/usr/bin/env bash
# Builds mavvy-hook (debug) and copies it to src-tauri/binaries/mavvy-hook-<triple>
# so Tauri bundles it as a sidecar (bundle.externalBin).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
profile="${MAVVY_HOOK_PROFILE:-debug}"
cd "$root"
if [ "$profile" = "release" ]; then
  cargo build -p mavvy-hook --release
else
  cargo build -p mavvy-hook
fi
triple="$(rustc -vV | sed -n 's/^host: //p')"
mkdir -p src-tauri/binaries
cp "target/$profile/mavvy-hook" "src-tauri/binaries/mavvy-hook-$triple"
echo "copied mavvy-hook -> src-tauri/binaries/mavvy-hook-$triple"
