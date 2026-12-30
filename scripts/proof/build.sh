#!/bin/sh
# hmux's own Proof build: run from the source root; leaves the daemon, the UI
# and the scripts that start them in $HMUX_PROOF_OUT.
set -eu
: "${HMUX_PROOF_OUT:?}"
# The other scripts are taken from beside this one, so that an older checkout
# can be built with them.
here=$(cd "$(dirname "$0")" && pwd)
export CARGO_BUILD_JOBS=3
# The check command's build cache, shared by every worktree; the full-run slot's
# own, as runs at the same time never share one.
export CARGO_TARGET_DIR="${HMUX_CHECKS_TARGET:-$HOME/Library/Caches/hmux-checks/target}$(sh "$here/../slot-suffix.sh")"

# The cache may hold another worktree's build, which cargo would reuse.
sh "$here/../touch-sources.sh"
cargo build -p hmux-hook
cargo build -p hmux-daemon --features qa
(
  cd ui
  [ -d node_modules ] || npm ci --no-audit --no-fund
  npx ng build
)

mkdir -p "$HMUX_PROOF_OUT"
cp "$CARGO_TARGET_DIR/debug/hmux-daemon" "$CARGO_TARGET_DIR/debug/hmux-hook" "$HMUX_PROOF_OUT/"
rm -rf "$HMUX_PROOF_OUT/ui"
cp -R ui/dist/ui/browser "$HMUX_PROOF_OUT/ui"
for f in start.sh serve.mjs acp-echo.mjs stop.sh tauri-stub.js claude-stand-in; do
  cp "$here/$f" "$HMUX_PROOF_OUT/"
done
