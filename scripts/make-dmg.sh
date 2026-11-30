#!/usr/bin/env bash
# Builds the drag-to-install .dmg from a built hmux.app without Finder:
# app + an Applications shortcut + the saved window layout
# (src-tauri/dmg/DS_Store: icon positions by name, window size). Works on a
# headless CI runner, where Tauri's own dmg step cannot place the icons.
#
#   scripts/make-dmg.sh <path/to/hmux.app> <out.dmg> [codesign identity]
#
# To change the layout: open a dmg built on a Mac with Finder, arrange the
# window, and copy its .DS_Store to src-tauri/dmg/DS_Store.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
app="${1:?usage: make-dmg.sh <hmux.app> <out.dmg> [identity]}"
out="${2:?usage: make-dmg.sh <hmux.app> <out.dmg> [identity]}"
identity="${3:-}"
layout="$root/src-tauri/dmg/DS_Store"

[ -d "$app" ] || { echo "make-dmg: no app at $app" >&2; exit 1; }
[ -f "$layout" ] || { echo "make-dmg: missing layout $layout" >&2; exit 1; }
[ "$(basename "$app")" = "hmux.app" ] || { echo "make-dmg: the layout expects the app to be named hmux.app" >&2; exit 1; }

stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/hmux.app"
ln -s /Applications "$stage/Applications"
cp "$layout" "$stage/.DS_Store"

mkdir -p "$(dirname "$out")"
rm -f "$out"
# hdiutil sometimes cannot finish ("Resource busy") while Spotlight reads the
# new image: retry a few times.
for attempt in 1 2 3; do
  if hdiutil create -volname hmux -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$out" >/dev/null; then break; fi
  echo "make-dmg: hdiutil failed (attempt $attempt)" >&2
  [ "$attempt" = 3 ] && exit 1
  sleep 5
done

if [ -n "$identity" ]; then
  codesign --force --sign "$identity" --timestamp "$out"
fi
echo "make-dmg: wrote $out"
