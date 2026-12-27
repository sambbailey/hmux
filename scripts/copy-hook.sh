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

# The daemon sidecar, for bundles that carry it (QA: scripts/build-qa.sh).
if [ -n "${HMUX_DAEMON_FEATURES:-}" ]; then
  if [ "$profile" = "release" ]; then
    cargo build -p hmux-daemon --features "$HMUX_DAEMON_FEATURES" --release
  else
    cargo build -p hmux-daemon --features "$HMUX_DAEMON_FEATURES"
  fi
  cp "target/$profile/hmux-daemon" "src-tauri/binaries/hmux-daemon-$triple"
  echo "copied hmux-daemon -> src-tauri/binaries/hmux-daemon-$triple"
fi

# The Claude (ACP) tab's adapter sidecar.
"$root/scripts/fetch-acp-adapter.sh"

# The dictation sidecar (macOS only; elsewhere build.rs leaves a placeholder
# and the app reports dictation as unsupported).
if [ "$(uname -s)" = "Darwin" ]; then
  swift build -c release --package-path tools/hmux-voice
  cp "tools/hmux-voice/.build/release/hmux-voice" "src-tauri/binaries/hmux-voice-$triple"
  echo "copied hmux-voice -> src-tauri/binaries/hmux-voice-$triple"
fi
