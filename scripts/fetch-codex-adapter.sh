#!/usr/bin/env bash
# Builds the pinned codex-acp adapter (Apache-2.0) for this machine into
# src-tauri/binaries/codex-acp-<triple>, where Tauri bundles it as a sidecar
# next to the hmux executable. Upstream ships it on npm only, as one
# JavaScript file, so it is compiled into a standalone executable with a pinned
# Bun (what upstream's own `bundle:*` scripts do). OpenAI's `codex` is not
# included: the adapter runs the user's own, through CODEX_PATH.
# Raising VERSION: also check minimumCodexVersion in the package against
# MIN_VERSION in crates/hmux-runtime/src/acp_runtime/codex.rs.
# Downloads are cached (~/Library/Caches/hmux-build on macOS, ~/.cache/hmux-build
# on Linux) and checked against pinned SHA-256s.
set -euo pipefail
VERSION=2.18.0
PKG_SHA=f48fb195c509ddff3e9f881470bb96398f9decf449a87cb02f92567110aceb13
BUN=1.3.13
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) triple=aarch64-apple-darwin; bun=bun-darwin-aarch64; bun_sha=5467e3f65dba526b9fea98f0cce04efafc0c63e169733ec27b876a3ad32da190 ;;
  Darwin-x86_64) triple=x86_64-apple-darwin; bun=bun-darwin-x64-baseline; bun_sha=a98ba6a480f22fda9b343626b906a4e26aa53618bf85d2bc5928ecf2ba45f0ed ;;
  Linux-x86_64) triple=x86_64-unknown-linux-gnu; bun=bun-linux-x64-baseline; bun_sha=9d8a24292a7068090205daac0a5a223f5f69736f5287e37bf88d3b4031edc750 ;;
  Linux-aarch64|Linux-arm64) triple=aarch64-unknown-linux-gnu; bun=bun-linux-aarch64; bun_sha=70bae41b3908b0a120e1e58c5c8af30e74afae3b8d11b0d3fdd8e787ddfb4b22 ;;
  *) echo "fetch-codex-adapter: unsupported machine $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
out="src-tauri/binaries/codex-acp-$triple"
stamp="$out.version"
if [ -x "$out" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$VERSION bun-$BUN" ]; then
  echo "codex-acp $VERSION already in place"
  exit 0
fi
command -v unzip >/dev/null || { echo "fetch-codex-adapter: unzip is required" >&2; exit 1; }
sum256() { if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
if [ "$(uname -s)" = Darwin ]; then cache="$HOME/Library/Caches/hmux-build"; else cache="${XDG_CACHE_HOME:-$HOME/.cache}/hmux-build"; fi
mkdir -p "$cache" src-tauri/binaries
fetch() { # url file sha256
  if [ ! -f "$2" ] || [ "$(sum256 "$2")" != "$3" ]; then
    echo "downloading $1"
    curl -fsSL "$1" -o "$2.part"
    mv "$2.part" "$2"
  fi
  local got
  got="$(sum256 "$2")"
  if [ "$got" != "$3" ]; then
    echo "fetch-codex-adapter: checksum mismatch for $2: $got" >&2
    rm -f "$2"
    exit 1
  fi
}
pkg="$cache/codex-acp-$VERSION.tgz"
bunzip="$cache/$bun-$BUN.zip"
fetch "https://registry.npmjs.org/@agentclientprotocol/codex-acp/-/codex-acp-$VERSION.tgz" "$pkg" "$PKG_SHA"
fetch "https://github.com/oven-sh/bun/releases/download/bun-v$BUN/$bun.zip" "$bunzip" "$bun_sha"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
tar -xzf "$pkg" -C "$work"
unzip -q "$bunzip" -d "$work"
(cd "$work" && "./$bun/bun" build package/dist/index.js --compile --minify --outfile codex-acp >/dev/null)
# macOS kills an executable without a valid signature; Tauri signs it again when bundling.
if [ "$(uname -s)" = Darwin ]; then codesign --force --sign - "$work/codex-acp" 2>/dev/null; fi
"$work/codex-acp" --version >/dev/null || { echo "fetch-codex-adapter: the built adapter does not start" >&2; exit 1; }
chmod 755 "$work/codex-acp"
mv "$work/codex-acp" "$out"
echo "$VERSION bun-$BUN" > "$stamp"
echo "codex-acp $VERSION -> $out"
