#!/usr/bin/env bash
# Builds agmen-hook (debug) and copies it to src-tauri/binaries/agmen-hook-<triple>
# so Tauri bundles it as a sidecar (bundle.externalBin).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
profile="${AGMEN_HOOK_PROFILE:-debug}"
cd "$root"
if [ "$profile" = "release" ]; then
  cargo build -p agmen-hook --release
else
  cargo build -p agmen-hook
fi
triple="$(rustc -vV | sed -n 's/^host: //p')"
mkdir -p src-tauri/binaries
cp "target/$profile/agmen-hook" "src-tauri/binaries/agmen-hook-$triple"
echo "copied agmen-hook -> src-tauri/binaries/agmen-hook-$triple"
