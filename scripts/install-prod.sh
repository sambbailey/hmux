#!/usr/bin/env bash
# Build release prod and install it to /Applications/hmux.app.
#
# Never quits or launches hmux: the running app keeps going (its agents live
# in tmux and survive a restart anyway). An installed bundle is updated in
# place, as the in-app update does it: it stays the same folder to macOS, which
# keeps the login item of hmux's server, and rsync replaces each file in one
# rename, so the hook is never missing.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

DEST="${HMUX_INSTALL_DEST:-/Applications/hmux.app}"
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister

if [ "${SKIP_BUILD:-0}" != 1 ]; then
  scripts/build-prod.sh
fi
SRC="$root/target/release/bundle/macos/hmux.app"
[ -d "$SRC" ] || { echo "install-prod: no release bundle at $SRC" >&2; exit 1; }

if [ -e "$DEST" ]; then
  /usr/bin/rsync -a --delete --checksum "$SRC/" "$DEST/"
else
  ditto "$SRC" "$DEST"
fi

# Only the real install is registered: a test copy elsewhere must never
# become what `open -b com.hmux.app` (the hook's relaunch) resolves to.
if [ "$DEST" = /Applications/hmux.app ]; then
  "$LSREGISTER" -f "$DEST"
fi

echo
echo "Installed $DEST ($(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$DEST/Contents/Info.plist"))"
echo "Quit hmux and reopen to update"
