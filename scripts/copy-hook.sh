#!/usr/bin/env bash
# Builds hmux-hook and hmux-cli (debug) and copies them to
# src-tauri/binaries/<name>-<triple> so Tauri bundles them as sidecars
# (bundle.externalBin). The app links `hmux` -> hmux-cli at startup.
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
for bin in hmux-hook hmux-cli; do
  cp "target/$profile/$bin" "src-tauri/binaries/$bin-$triple"
  echo "copied $bin -> src-tauri/binaries/$bin-$triple"
done

# The daemon sidecar: every macOS bundle runs its agents in it. The flavour is
# HMUX_DAEMON_FEATURES (dev or qa), empty for prod: another flavour's daemon
# would open that flavour's data.
if [ "$(uname -s)" = "Darwin" ]; then
  release=()
  if [ "$profile" = "release" ]; then release=(--release); fi
  cargo build -p hmux-daemon --features "${HMUX_DAEMON_FEATURES:-}" ${release[@]+"${release[@]}"}
  cp "target/$profile/hmux-daemon" "src-tauri/binaries/hmux-daemon-$triple"
  echo "copied hmux-daemon -> src-tauri/binaries/hmux-daemon-$triple"
fi

# The Claude (ACP) tab's adapter sidecar.
"$root/scripts/fetch-acp-adapter.sh"
# The Codex tab's.
"$root/scripts/fetch-codex-adapter.sh"

# The dictation sidecar (macOS only; elsewhere build.rs leaves a placeholder
# and the app reports dictation as unsupported).
if [ "$(uname -s)" = "Darwin" ]; then
  swift build -c release --package-path tools/hmux-voice
  cp "tools/hmux-voice/.build/release/hmux-voice" "src-tauri/binaries/hmux-voice-$triple"
  echo "copied hmux-voice -> src-tauri/binaries/hmux-voice-$triple"

  # The simulator pane's helper.
  tools/hmux-sim/build.sh
  cp "tools/hmux-sim/.build/hmux-sim" "src-tauri/binaries/hmux-sim-$triple"
  echo "copied hmux-sim -> src-tauri/binaries/hmux-sim-$triple"
fi
