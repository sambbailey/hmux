#!/usr/bin/env bash
# Builds hmux-acp for this machine into src-tauri/binaries/hmux-acp-<triple>,
# where Tauri bundles it as a sidecar next to the hmux executable. It holds the
# Claude and Codex ACP adapters (both Apache-2.0) and one Bun runtime; see
# scripts/acp/entry.js. Neither `claude` nor `codex` is included: the adapters
# run the user's own, through CLAUDE_CODE_EXECUTABLE and CODEX_PATH.
#
# Raising an adapter's version: edit scripts/acp/package.json, then run this
# with --update-lock and commit scripts/acp/bun.lock. For Codex, also check
# minimumCodexVersion in its package.json against MIN_VERSION in
# crates/hmux-runtime/src/acp_runtime/codex.rs. Keep BUN at the version
# upstream compiles claude-agent-acp with.
#
# Bun is checked against a pinned SHA-256 and the packages against the hashes in
# bun.lock. Downloads are cached (~/Library/Caches/hmux-build on macOS,
# ~/.cache/hmux-build on Linux). Does nothing when the build is up to date.
set -euo pipefail
BUN=1.4.5
die() { echo "build-acp-adapters: $*" >&2; exit 1; }
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) triple=aarch64-apple-darwin; bun=bun-darwin-aarch64; bun_sha=b5d6bc2e13caf14e57c89661e89efd073ff16165b41bfe43882616410609cd10 ;;
  Darwin-x86_64) triple=x86_64-apple-darwin; bun=bun-darwin-x64-baseline; bun_sha=fb0121739a7e80e7511b6bfe4d2116422b48ba18a013acadef0c425348e95891 ;;
  Linux-x86_64) triple=x86_64-unknown-linux-gnu; bun=bun-linux-x64-baseline; bun_sha=dcb23a18a1c2fff12d57bcef696dbbb42eb67fde29f43816ecb595459a24c463 ;;
  Linux-aarch64|Linux-arm64) triple=aarch64-unknown-linux-gnu; bun=bun-linux-aarch64; bun_sha=18656a3bf0ea5641f5796ae4213b75255579a70a0fded2f337933785568cdf84 ;;
  *) die "unsupported machine $(uname -s)-$(uname -m)" ;;
esac
sum256() { if command -v sha256sum >/dev/null; then sha256sum "$@" | cut -d' ' -f1; else shasum -a 256 "$@" | cut -d' ' -f1; fi; }
src="$root/scripts/acp"
out="src-tauri/binaries/hmux-acp-$triple"
stamp="$out.version"
# The script itself is an input: it holds the Bun version and the build flags.
inputs() { sum256 "$src/package.json" "$src/bun.lock" "$src/entry.js" "$root/scripts/build-acp-adapters.sh"; }
if [ "${1:-}" != --update-lock ] && [ -x "$out" ] && [ "$(cat "$stamp" 2>/dev/null)" = "$(inputs)" ]; then
  echo "hmux-acp already up to date"
  exit 0
fi
command -v curl >/dev/null || die "curl is required"
command -v unzip >/dev/null || die "unzip is required"
if [ "$(uname -s)" = Darwin ]; then cache="$HOME/Library/Caches/hmux-build"; else cache="${XDG_CACHE_HOME:-$HOME/.cache}/hmux-build"; fi
mkdir -p "$cache" src-tauri/binaries
zip="$cache/$bun-$BUN.zip"
if [ ! -f "$zip" ] || [ "$(sum256 "$zip")" != "$bun_sha" ]; then
  url="https://github.com/oven-sh/bun/releases/download/bun-v$BUN/$bun.zip"
  echo "downloading $url"
  curl -fsSL "$url" -o "$zip.part"
  mv "$zip.part" "$zip"
fi
got="$(sum256 "$zip")"
if [ "$got" != "$bun_sha" ]; then rm -f "$zip"; die "checksum mismatch for $zip: $got"; fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
unzip -q "$zip" -d "$work"
bun="$work/$bun/bun"
export BUN_INSTALL_CACHE_DIR="$cache/bun-packages"
mkdir "$work/src"
cp "$src/package.json" "$src/entry.js" "$work/src/"
if [ -f "$src/bun.lock" ]; then cp "$src/bun.lock" "$work/src/"; fi
cd "$work/src"
if [ "${1:-}" = --update-lock ]; then
  "$bun" install --lockfile-only --ignore-scripts
  cp bun.lock "$src/bun.lock"
fi
# Optional packages are the vendors' own `claude` and `codex` executables.
"$bun" install --frozen-lockfile --ignore-scripts --omit=optional
# A compiled executable reads .env and bunfig.toml from its working directory
# unless told not to, and that is the user's project.
"$bun" build entry.js --compile --minify-syntax --minify-whitespace \
  --no-compile-autoload-dotenv --no-compile-autoload-bunfig --outfile "$work/hmux-acp"
# macOS kills an executable without a valid signature; Tauri signs it again when bundling.
if [ "$(uname -s)" = Darwin ]; then codesign --force --sign - "$work/hmux-acp" 2>/dev/null; fi
for a in claude codex; do
  "$work/hmux-acp" "$a" --version >/dev/null || die "the built $a adapter does not start"
done
cd "$root"
chmod 755 "$work/hmux-acp"
# Through a temporary name: the work folder can be on another disk.
cp "$work/hmux-acp" "$out.tmp"
mv "$out.tmp" "$out"
inputs > "$stamp"
echo "hmux-acp -> $out"
