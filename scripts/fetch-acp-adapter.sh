#!/usr/bin/env bash
# Fetches the pinned claude-agent-acp adapter (Apache-2.0) for this machine
# into src-tauri/binaries/claude-agent-acp-<triple>, where Tauri bundles it as
# a sidecar next to the hmux executable. Only the adapter is extracted: the
# release zip also carries Anthropic's `claude`, which hmux does not ship
# (the adapter runs the user's installed Claude Code instead).
# The zip is cached in ~/Library/Caches/hmux-build and checked against a
# pinned SHA-256. Skips the download when the pinned version is in place.
set -euo pipefail
VERSION=0.113.0
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
triple="$(rustc -vV | sed -n 's/^host: //p')"
case "$triple" in
  aarch64-apple-darwin) arch=arm64; sha=68064a101b35cb4b671861270909435c083fdcd35701043394d6e376b192b482 ;;
  x86_64-apple-darwin) arch=x64; sha=3ecfe12daa3171bc9a2dbdb07b616ac053e360aa548f69c61f051b8450d9078b ;;
  *) echo "fetch-acp-adapter: unsupported target $triple" >&2; exit 1 ;;
esac
out="src-tauri/binaries/claude-agent-acp-$triple"
stamp="$out.version"
if [ -x "$out" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$VERSION" ]; then
  echo "claude-agent-acp $VERSION already in place"
  exit 0
fi
cache="${HOME}/Library/Caches/hmux-build"
zip="$cache/claude-agent-acp-$VERSION-darwin-$arch.zip"
mkdir -p "$cache" src-tauri/binaries
if [ ! -f "$zip" ] || [ "$(shasum -a 256 "$zip" | cut -d' ' -f1)" != "$sha" ]; then
  url="https://github.com/agentclientprotocol/claude-agent-acp/releases/download/v$VERSION/claude-agent-acp-darwin-$arch.zip"
  echo "downloading $url"
  curl -fsSL "$url" -o "$zip.part"
  mv "$zip.part" "$zip"
fi
got="$(shasum -a 256 "$zip" | cut -d' ' -f1)"
if [ "$got" != "$sha" ]; then
  echo "fetch-acp-adapter: checksum mismatch for $zip: $got" >&2
  rm -f "$zip"
  exit 1
fi
unzip -p "$zip" claude-agent-acp > "$out.tmp"
chmod 755 "$out.tmp"
mv "$out.tmp" "$out"
echo "$VERSION" > "$stamp"
echo "claude-agent-acp $VERSION -> $out"
