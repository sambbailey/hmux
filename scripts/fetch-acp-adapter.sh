#!/usr/bin/env bash
# Fetches the pinned claude-agent-acp adapter (Apache-2.0) for this machine
# into src-tauri/binaries/claude-agent-acp-<triple>, where Tauri bundles it as
# a sidecar next to the hmux executable. Only the adapter is extracted: the
# release zip also carries Anthropic's `claude`, which hmux does not ship
# (the adapter runs the user's installed Claude Code instead).
# The archive is cached (~/Library/Caches/hmux-build on macOS,
# ~/.cache/hmux-build on Linux) and checked against a pinned SHA-256. Skips the download when the pinned version is in place.
set -euo pipefail
VERSION=0.113.0
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) triple=aarch64-apple-darwin ;;
  Darwin-x86_64) triple=x86_64-apple-darwin ;;
  Linux-x86_64) triple=x86_64-unknown-linux-gnu ;;
  Linux-aarch64|Linux-arm64) triple=aarch64-unknown-linux-gnu ;;
  *) triple="$(uname -s)-$(uname -m)" ;;
esac
case "$triple" in
  aarch64-apple-darwin) arch=arm64; sha=68064a101b35cb4b671861270909435c083fdcd35701043394d6e376b192b482 ;;
  x86_64-apple-darwin) arch=x64; sha=3ecfe12daa3171bc9a2dbdb07b616ac053e360aa548f69c61f051b8450d9078b ;;
  x86_64-unknown-linux-gnu) arch=x64; sha=493595c4caef6dfb5d20f187ae96f887188262a281b0db95bb794d1977ddaf02 ;;
  aarch64-unknown-linux-gnu) arch=arm64; sha=b695145e2ef07bb8ff9ce8aa9277e5538ff834a6c625fc4b5710116ded228abf ;;
  *) echo "fetch-acp-adapter: unsupported target $triple" >&2; exit 1 ;;
esac
out="src-tauri/binaries/claude-agent-acp-$triple"
stamp="$out.version"
if [ -x "$out" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$VERSION" ]; then
  echo "claude-agent-acp $VERSION already in place"
  exit 0
fi
sum256() { if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
case "$triple" in
  *-apple-darwin) os=darwin; ext=zip; cache="${HOME}/Library/Caches/hmux-build" ;;
  *) os=linux; ext=tar.gz; cache="${XDG_CACHE_HOME:-$HOME/.cache}/hmux-build" ;;
esac
pkg="$cache/claude-agent-acp-$VERSION-$os-$arch.$ext"
mkdir -p "$cache" src-tauri/binaries
if [ ! -f "$pkg" ] || [ "$(sum256 "$pkg")" != "$sha" ]; then
  url="https://github.com/agentclientprotocol/claude-agent-acp/releases/download/v$VERSION/claude-agent-acp-$os-$arch.$ext"
  echo "downloading $url"
  curl -fsSL "$url" -o "$pkg.part"
  mv "$pkg.part" "$pkg"
fi
got="$(sum256 "$pkg")"
if [ "$got" != "$sha" ]; then
  echo "fetch-acp-adapter: checksum mismatch for $pkg: $got" >&2
  rm -f "$pkg"
  exit 1
fi
if [ "$ext" = zip ]; then unzip -p "$pkg" claude-agent-acp > "$out.tmp"; else tar -xzOf "$pkg" claude-agent-acp > "$out.tmp"; fi
chmod 755 "$out.tmp"
mv "$out.tmp" "$out"
echo "$VERSION" > "$stamp"
echo "claude-agent-acp $VERSION -> $out"
