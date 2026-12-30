#!/usr/bin/env bash
# Signed App Store Connect build of the iPhone app (com.hmux.phone), for
# TestFlight. Prints the .ipa's path; uploads nothing. See docs/testflight.md.
#   APPLE_DEVELOPMENT_TEAM=<team id> scripts/build-testflight.sh
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
: "${APPLE_DEVELOPMENT_TEAM:?set it to your Apple team id}"
export APPLE_DEVELOPMENT_TEAM LANG=en_US.UTF-8
# Xcode's export runs Apple's rsync, which starts the first one on PATH as its
# other half; with Homebrew's it stops at "Copy failed".
export PATH="/usr/bin:/bin:$PATH"

apple="$root/phone/gen/apple"
ipa="$apple/build/arm64/hmux.ipa"
# App Store Connect refuses a build number it has seen: use the time, in UTC.
build="$(date -u +%Y%m%d%H%M)"

# Tauri writes the version, team and export method into these tracked files.
kept="$(mktemp -d)"
tracked=(ExportOptions.plist hmux-phone_iOS/Info.plist hmux-phone.xcodeproj/project.pbxproj)
for f in "${tracked[@]}"; do mkdir -p "$kept/$(dirname "$f")"; cp "$apple/$f" "$kept/$f"; done
restore() {
  for f in "${tracked[@]}"; do cp "$kept/$f" "$apple/$f"; done
  rm -rf "$kept"
}
trap restore EXIT

rm -f "$ipa"
(cd "$root/ui" && npx ng build --configuration production,phone)
(cd "$root/phone" && npm run -s tauri -- ios build --ci --export-method app-store-connect \
  --config "{\"bundle\":{\"iOS\":{\"bundleVersion\":\"$build\"}}}")

# What App Store Connect, or the alerts, would trip over.
out="$(mktemp -d)"
trap 'rm -rf "$out"; restore' EXIT
unzip -q "$ipa" -d "$out"
app="$out/Payload/hmux.app"
fail() { echo "build-testflight: $1" >&2; exit 1; }
[ "$(plutil -extract CFBundleIdentifier raw "$app/Info.plist")" = com.hmux.phone ] || fail "wrong bundle id"
[ "$(plutil -extract CFBundleVersion raw "$app/Info.plist")" = "$build" ] || fail "wrong build number"
[ -f "$app/PrivacyInfo.xcprivacy" ] || fail "no privacy manifest"
codesign --verify --strict "$app" || fail "bad signature"
codesign -d --entitlements - --xml "$app" 2>/dev/null >"$out/ent.plist"
[ "$(plutil -extract aps-environment raw "$out/ent.plist")" = production ] || fail "alerts are not set to production"
[ "$(plutil -extract get-task-allow raw "$out/ent.plist" 2>/dev/null || echo false)" = false ] || fail "signed for development"

echo
echo "Built $(plutil -extract CFBundleShortVersionString raw "$app/Info.plist") ($build): $ipa"
