#!/bin/sh
# Install hmux-daemon on this machine from the newest GitHub release that has a
# build for it, then set it up as a per-user service (scripts/install-daemon.sh).
#
#   curl -fsSL https://raw.githubusercontent.com/sambbailey/hmux/master/scripts/get-daemon.sh | sh
#   ... | sh -s -- --port 7777        # arguments go to install-daemon.sh
#
# Environment: HMUX_VERSION=0.4.8 pins a release; HMUX_REPO=owner/name picks a
# fork. Nothing is opened to the network: the daemon binds 127.0.0.1 only.
set -eu

repo="${HMUX_REPO:-sambbailey/hmux}"
api="${HMUX_RELEASES_URL:-https://api.github.com/repos/$repo/releases?per_page=20}"
want="${HMUX_VERSION:-}"

die() { echo "get-daemon: $*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "$1 is required"; }
need curl
need tar
need tmux

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  *) die "no hmux-daemon build for $(uname -s) $(uname -m)" ;;
esac

# Newest release first; take the first tarball built for this target.
ver_re="${want:-[0-9][0-9.]*}"
url="$(curl -fsSL "$api" \
  | grep -o "\"browser_download_url\": *\"[^\"]*/hmux-daemon-$ver_re-$target\\.tar\\.gz\"" \
  | head -n 1 | sed 's/^"browser_download_url": *"//; s/"$//')" || true
[ -n "$url" ] || die "no hmux-daemon build for $target${want:+ $want} in $repo's releases"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM
name="${url##*/}"
echo "downloading $url"
curl -fsSL "$url" -o "$tmp/$name"
curl -fsSL "$url.sha256" -o "$tmp/$name.sha256"

# The .sha256 file holds "<hash>  <name>"; check it where the tarball is.
if command -v sha256sum >/dev/null 2>&1; then
  (cd "$tmp" && sha256sum -c "$name.sha256" >/dev/null) || die "checksum mismatch for $name"
else
  (cd "$tmp" && shasum -a 256 -c "$name.sha256" >/dev/null) || die "checksum mismatch for $name"
fi

tar -C "$tmp" -xzf "$tmp/$name"
dir="$tmp/${name%.tar.gz}"
[ -x "$dir/scripts/install-daemon.sh" ] || die "$name has no installer"
"$dir/scripts/install-daemon.sh" "$@"
