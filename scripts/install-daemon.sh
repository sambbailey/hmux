#!/usr/bin/env bash
# Install hmux-daemon as a per-user service (systemd on Linux, launchd on macOS)
# so agents run 24/7 and the app can connect to them over an SSH tunnel.
#
#   scripts/install-daemon.sh [--bin-dir DIR] [--port N] [--no-start] [--print-unit]
#
# Expects hmux-daemon, hmux-hook and hmux-cli next to this script's repo build
# (target/release) or in the current directory. Nothing is exposed to the
# network: the daemon binds 127.0.0.1 only.
set -euo pipefail

port=7777
bin_dir="${HOME}/.local/bin"
start=1
print_unit=0
while [ $# -gt 0 ]; do
  case "$1" in
    --port) port="${2:?--port needs a value}"; shift 2 ;;
    --bin-dir) bin_dir="${2:?--bin-dir needs a value}"; shift 2 ;;
    --no-start) start=0; shift ;;
    --print-unit) print_unit=1; shift ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) echo "install-daemon: unknown argument $1" >&2; exit 2 ;;
  esac
done
case "$port" in ''|*[!0-9]*) echo "install-daemon: bad port $port" >&2; exit 2 ;; esac

root="$(cd "$(dirname "$0")/.." && pwd)"
svc="$root/crates/hmux-daemon/src/service"
os="$(uname -s)"

render() { # template -> stdout
  sed -e "s|@BIN@|$bin_dir/hmux-daemon|g" -e "s|@PORT@|$port|g" -e "s|@LOG@|$HOME/Library/Logs/hmux-daemon.log|g" "$1"
}

if [ "$print_unit" = 1 ]; then
  case "$os" in
    Linux) render "$svc/hmux-daemon.service" ;;
    Darwin) render "$svc/com.hmux.daemon.plist" ;;
    *) echo "install-daemon: unsupported OS $os" >&2; exit 1 ;;
  esac
  exit 0
fi

src=""
for d in "$root/target/release" "$root" "$PWD"; do
  if [ -x "$d/hmux-daemon" ] && [ -x "$d/hmux-hook" ] && [ -x "$d/hmux-cli" ]; then src="$d"; break; fi
done
[ -n "$src" ] || { echo "install-daemon: build first (cargo build --release -p hmux-daemon -p hmux-hook), or run it next to the binaries" >&2; exit 1; }
command -v tmux >/dev/null || { echo "install-daemon: tmux is required (agents run in it)" >&2; exit 1; }

# hmux-hook, hmux-cli (the agents' `hmux`) and hmux-acp (the chat tabs' adapters) must sit next to hmux-daemon: the daemon looks for them there.
mkdir -p "$bin_dir"
adapter=""
case "$os-$(uname -m)" in
  Darwin-arm64) triple=aarch64-apple-darwin ;;
  Darwin-x86_64) triple=x86_64-apple-darwin ;;
  Linux-x86_64) triple=x86_64-unknown-linux-gnu ;;
  Linux-aarch64|Linux-arm64) triple=aarch64-unknown-linux-gnu ;;
  *) triple="" ;;
esac
for a in "$src/hmux-acp" "$root/src-tauri/binaries/hmux-acp-$triple"; do
  if [ -x "$a" ]; then adapter="$a"; break; fi
done
if [ -z "$adapter" ] && [ "$os" = Linux ] && command -v curl >/dev/null && [ -x "$root/scripts/build-acp-adapters.sh" ]; then
  # Claude (chat) and Codex tabs need the adapters, built here from pinned downloads.
  if "$root/scripts/build-acp-adapters.sh" >&2; then adapter="$root/src-tauri/binaries/hmux-acp-$triple"; fi
fi
for b in hmux-daemon hmux-hook hmux-cli; do
  install -m 0755 "$src/$b" "$bin_dir/$b.new"
  mv -f "$bin_dir/$b.new" "$bin_dir/$b"   # swap in place: a running daemon keeps its old inode
done
if [ -n "$adapter" ]; then
  install -m 0755 "$adapter" "$bin_dir/hmux-acp.new"
  mv -f "$bin_dir/hmux-acp.new" "$bin_dir/hmux-acp"
  echo "installed $bin_dir/hmux-daemon, hmux-hook, hmux-cli and hmux-acp"
else
  echo "installed $bin_dir/hmux-daemon, hmux-hook and hmux-cli"
  echo "note: no hmux-acp next to them, so Claude (chat) and Codex tabs cannot start on this server;" >&2
  echo "      terminal agents and Claude Code in a terminal tab work. See docs/remote-daemon.md." >&2
fi

case "$os" in
  Linux)
    unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
    mkdir -p "$unit_dir"
    render "$svc/hmux-daemon.service" > "$unit_dir/hmux-daemon.service"
    systemctl --user daemon-reload
    if [ "$start" = 1 ]; then systemctl --user enable --now hmux-daemon.service; fi
    # Without linger the user's services stop at logout and start only at login.
    if ! loginctl enable-linger "$USER" 2>/dev/null; then
      echo "install-daemon: could not enable linger; run: sudo loginctl enable-linger $USER" >&2
    fi
    ;;
  Darwin)
    agents="$HOME/Library/LaunchAgents"
    mkdir -p "$agents" "$HOME/Library/Logs"
    render "$svc/com.hmux.daemon.plist" > "$agents/com.hmux.daemon.plist"
    if [ "$start" = 1 ]; then
      launchctl bootout "gui/$(id -u)/com.hmux.daemon" 2>/dev/null || true
      launchctl bootstrap "gui/$(id -u)" "$agents/com.hmux.daemon.plist"
    fi
    ;;
  *) echo "install-daemon: unsupported OS $os" >&2; exit 1 ;;
esac

echo "token file: $("$bin_dir/hmux-daemon" token-path)"
echo "In hmux: Settings -> Remotes -> Add remote, with the SSH host, port $port and that token."
