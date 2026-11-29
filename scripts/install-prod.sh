#!/usr/bin/env bash
# Build release prod and install it to /Applications/hmux.app.
#
# Never quits or launches hmux: the running app keeps going (its agents live
# in tmux and survive a restart anyway). The new bundle is staged next to the
# old one and swapped in with two renames, so the hook path
# /Applications/hmux.app/Contents/MacOS/hmux-hook is missing only for an
# instant and a running hmux is never overwritten in place.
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

parent="$(dirname "$DEST")"
stage="$parent/.hmux.app.installing.$$"
old="$parent/.hmux.app.old.$$"
rm -rf "$stage"
ditto "$SRC" "$stage"
if [ -e "$DEST" ]; then
  mv "$DEST" "$old"
fi
mv "$stage" "$DEST"
rm -rf "$old"

# Only the real install is registered: a test copy elsewhere must never
# become what `open -b com.hmux.app` (the hook's relaunch) resolves to.
if [ "$DEST" = /Applications/hmux.app ]; then
  "$LSREGISTER" -f "$DEST"
fi

echo
echo "Installed $DEST ($(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$DEST/Contents/Info.plist"))"
echo "Quit hmux and reopen to update"
