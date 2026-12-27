#!/usr/bin/env bash
# Drives the hands-on hmuxserver checks (docs/qa/2026-12-27-hmuxserver-proof.md).
# hmux QA only (com.hmux.app.qa): prod and dev are never named or touched.
set -euo pipefail

APP_ID="com.hmux.app.qa"
LABEL="$APP_ID.server"
TMUX_SOCK="hmux-qa"
DATA="$HOME/Library/Application Support/hmux-qa"
APP="$HOME/Applications/hmux QA.app"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
root="$(cd "$(dirname "$0")/.." && pwd)"
BUILT="$root/target/debug/bundle/macos/hmux QA.app"

usage() {
  cat <<USAGE
usage: scripts/qa-server.sh <command>

  install [--in-place]  copy the built hmux QA.app to ~/Applications
                        (--in-place: also while the app is open, for the update check)
  open smapp|plist      open that copy as a client of its server
  status                server, launchd, tmux, agents, app (read only)
  restart               restart the server (launchctl kickstart -k)
  remove                uninstall the server and check that it is gone
  kill-server           SIGKILL the server process only (crash check)
USAGE
}

die() {
  echo "qa-server: $*" >&2
  exit 1
}

# Refuses any bundle that is not hmux QA.
check_id() {
  local id
  id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$1/Contents/Info.plist" 2>/dev/null)" ||
    die "cannot read the bundle id of $1"
  [ "$id" = "$APP_ID" ] || die "$1 is $id, not $APP_ID"
}

# Pids of the hmux QA app, from any copy of it. The server is not the app.
app_pids() {
  ps -axo pid=,comm= | awk '/\/hmux QA\.app\/Contents\/MacOS\/hmux$/ { print $1 }'
}

# Runs a command without HMUX_* variables: from a terminal inside hmux they
# would point the app somewhere else.
clean_env() {
  local v args=()
  for v in $(compgen -e); do
    case "$v" in HMUX_*) args+=(-u "$v") ;; esac
  done
  env ${args[@]+"${args[@]}"} "$@"
}

service() { launchctl print "gui/$(id -u)/$LABEL" 2>/dev/null; }

# One top-level field of `launchctl print`; empty when there is none.
service_field() {
  service | awk -F' = ' -v key="$(printf '\t%s' "$1")" '$1 == key { print $2; exit }' || true
}

installed_app() {
  [ -d "$APP" ] || die "$APP is not there: run scripts/qa-server.sh install"
  check_id "$APP"
}

cmd_install() {
  local in_place="${1:-}" staging
  case "$in_place" in "" | --in-place) ;; *) die "unknown option $in_place" ;; esac
  [ -d "$BUILT" ] || die "no build at $BUILT: run scripts/build-qa.sh"
  check_id "$BUILT"
  if [ -e "$APP" ]; then check_id "$APP"; fi
  if [ "$in_place" != --in-place ] && [ -n "$(app_pids)" ]; then
    die "hmux QA is running: quit it first (or --in-place for the update check)"
  fi
  mkdir -p "$HOME/Applications"
  # Copy beside it, then swap, as the updater does: a running server keeps the
  # old file instead of having its code rewritten under it.
  staging="$(mktemp -d "$HOME/Applications/.hmux-qa-install.XXXXXX")"
  ditto "$BUILT" "$staging/hmux QA.app"
  if [ -e "$APP" ]; then mv "$APP" "$staging/old.app"; fi
  mv "$staging/hmux QA.app" "$APP"
  rm -rf "$staging"
  echo "installed: $APP"
}

cmd_open() {
  local mode="${1:-}"
  case "$mode" in smapp | plist) ;; *) die "open needs smapp or plist" ;; esac
  installed_app
  [ -z "$(app_pids)" ] || die "hmux QA is already running: quit it first"
  clean_env open --env "HMUX_QA_SERVER=$mode" "$APP"
  echo "opened $APP with HMUX_QA_SERVER=$mode"
}

# The programs under a pid: "pid name", one per line, indented by depth.
tree() {
  ps -axo pid=,ppid=,comm= | awk -v root="$1" '
    { pid = $1; ppid = $2; $1 = ""; $2 = ""; sub(/^ +/, ""); sub(/.*\//, "")
      name[pid] = $0; kids[ppid] = kids[ppid] " " pid }
    function walk(p, depth,   list, n, i) {
      printf "    %*s%s %s\n", depth * 2, "", p, name[p]
      n = split(kids[p], list, " ")
      for (i = 1; i <= n; i++) walk(list[i], depth + 1)
    }
    END { if (root in name) walk(root, 0) }'
}

# Whether the running server's program is the file now in its bundle.
server_binary() {
  local info inode path
  info="$(lsof -a -p "$1" -d txt -Fin 2>/dev/null || true)"
  inode="$(awk '/^i/ { print substr($0, 2); exit }' <<<"$info")"
  path="$(awk '/^n/ { print substr($0, 2); exit }' <<<"$info")"
  if [ -z "$path" ]; then
    echo "  binary:  unknown"
    return
  fi
  echo "  binary:  $path"
  if [ "$(stat -f %i "$path" 2>/dev/null)" = "$inode" ]; then
    echo "           running the file on disk"
  else
    echo "           running an OLDER file: replaced since the server started"
  fi
}

cmd_status() {
  local pid version pids panes session pane command
  date '+%Y-%m-%d %H:%M:%S %Z'
  echo "macOS $(sw_vers -productVersion)"

  echo "server ($LABEL):"
  if service >/dev/null; then
    pid="$(service_field pid)"
    echo "  launchd: loaded, $(service_field state), last exit: $(service_field 'last exit code')"
    if [ -n "$pid" ]; then
      echo "  pid:     $pid"
      echo "  started: $(ps -o lstart= -p "$pid")"
      server_binary "$pid"
    fi
  else
    echo "  not installed (launchd does not have it)"
  fi
  if [ -e "$PLIST" ]; then echo "  plist:   $PLIST"; else echo "  plist:   none in ~/Library/LaunchAgents"; fi
  version="$(grep 'server up, version' "$DATA/app.log" 2>/dev/null | tail -1 || true)"
  echo "  version: ${version:-unknown (no 'server up' line in app.log)}"
  echo "  mode:    $(cat "$DATA/server-mode" 2>/dev/null || echo 'none remembered')"

  echo "app:"
  pids="$(app_pids | tr '\n' ' ')"
  if [ -n "$pids" ]; then echo "  running, pid $pids"; else echo "  not running"; fi

  echo "tmux (socket $TMUX_SOCK):"
  panes="$(tmux -L "$TMUX_SOCK" list-panes -a -F '#{pid}|#{session_name}|#{pane_pid}|#{pane_current_command}' 2>/dev/null || true)"
  if [ -z "$panes" ]; then
    echo "  no server"
    return
  fi
  echo "  server pid ${panes%%|*}"
  echo "agents (session, pane pid, then what runs in it):"
  while IFS='|' read -r _ session pane command; do
    case "$session" in
      hmx-* | hmc-*)
        echo "  $session pane $pane ($command)"
        tree "$pane"
        ;;
    esac
  done <<<"$panes"
}

cmd_restart() {
  service >/dev/null || die "the server is not installed"
  launchctl kickstart -k "gui/$(id -u)/$LABEL"
  echo "restarted $LABEL"
}

cmd_remove() {
  local result=0 i
  installed_app
  [ -z "$(app_pids)" ] || die "hmux QA is running: quit it first"
  clean_env HMUX_QA_SERVER=remove "$APP/Contents/MacOS/hmux" || result=$?
  for i in $(seq 1 25); do
    service >/dev/null || break
    sleep 0.2
  done
  if service >/dev/null; then
    echo "launchd STILL has $LABEL (after $i tries)" >&2
    result=1
  else
    echo "launchd no longer has $LABEL"
  fi
  if [ -e "$PLIST" ]; then
    echo "the plist is STILL there: $PLIST" >&2
    result=1
  else
    echo "no plist at $PLIST"
  fi
  [ "$result" = 0 ] || die "removal failed: see $DATA/app.log"
  echo "removed. Left alone: the QA data, its tmux server and the app copy."
  echo "To delete the app copy: rm -rf \"$APP\""
}

cmd_kill_server() {
  local pid
  pid="$(service_field pid)"
  [ -n "$pid" ] || die "the server is not running"
  case "$(ps -o comm= -p "$pid")" in
    */hmux-daemon | hmux-daemon) ;;
    *) die "pid $pid is not hmux-daemon" ;;
  esac
  kill -KILL "$pid"
  echo "killed server pid $pid"
}

case "${1:-}" in
  install) cmd_install "${2:-}" ;;
  open) cmd_open "${2:-}" ;;
  status) cmd_status ;;
  restart) cmd_restart ;;
  remove) cmd_remove ;;
  kill-server) cmd_kill_server ;;
  "" | -h | --help | help) usage ;;
  *)
    usage >&2
    exit 2
    ;;
esac
