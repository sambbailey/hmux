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
                        (--in-place: over the copy, as the updater does, also
                        while the app is open; for the update check)
  open smapp            open that copy as a client of its server
  open off              open it as a normal app, for the refused-start check
  status                server, launchd, tmux, agents, app (read only)
  restart               restart the server (launchctl kickstart -k)
  remove                uninstall the server and check that it is gone
  kill-server           SIGKILL the server process only (crash check)
  close-tabs            end every hmux QA tab and the QA tmux server (after
                        remove, with hmux QA quit)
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

# The QA tmux server's pid, also with no sessions; empty when there is none.
tmux_pid() { tmux -L "$TMUX_SOCK" display-message -p '#{pid}' 2>/dev/null || true; }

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
  if [ "$in_place" = --in-place ]; then
    # What the updater does (install_in_place in src-tauri/src/updater.rs):
    # rsync into the same bundle folder, which stays the same folder to macOS.
    /usr/bin/rsync -a --delete --checksum "$BUILT/" "$APP/"
    echo "installed in place: $APP"
    return
  fi
  # Copy beside it, then swap.
  staging="$(mktemp -d "$HOME/Applications/.hmux-qa-install.XXXXXX")"
  ditto "$BUILT" "$staging/hmux QA.app"
  if [ -e "$APP" ]; then mv "$APP" "$staging/old.app"; fi
  mv "$staging/hmux QA.app" "$APP"
  rm -rf "$staging"
  echo "installed: $APP"
}

cmd_open() {
  local mode="${1:-}"
  case "$mode" in
    smapp | off) ;;
    plist) die "the plist method is for test runs only (HMUX_DATA_DIR): use open smapp" ;;
    *) die "open needs smapp or off" ;;
  esac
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
  if ! our_copy "$path"; then
    echo "           WRONG COPY, not the one in ~/Applications: this check does not count"
  fi
}

# Whether a program path is in the installed copy. A swapping install leaves
# the old file reported under its staging folder.
our_copy() {
  case "$1" in
    "$APP"/* | "$HOME/Applications/.hmux-qa-install."*) return 0 ;;
    *) return 1 ;;
  esac
}

# When a pid started, as "Sun Dec 27 17:51:00 2026".
# Empty when the process has ended.
started_at() { LC_ALL=C ps -o lstart= -p "$1" | awk '{ $1 = $1; print }' || true; }

epoch() { LC_ALL=C date -j -f '%a %b %d %T %Y' "$1" +%s; }

# tmux daemonises, so its parent says nothing: compare the start times. In
# client mode only the server starts tmux.
tmux_age() {
  local server="$1" tmux="$2"
  if [ -z "$server" ]; then
    echo "  no running server to compare with"
  elif [ -z "$tmux" ]; then
    echo "  tmux ended while it was being read: run status again"
  elif [ "$(epoch "$tmux")" -ge "$(epoch "$server")" ]; then
    echo "  LATER than the server: the server started it"
  else
    echo "  EARLIER than the server: this server did not start it. Right after a"
    echo "  server restart (check 3, extra checks e and g) or an update; in checks 1"
    echo "  and 2 the run does not count."
  fi
}

# The build id in the daemon's last startup line (HMUX_QA_BUILD).
build_id() {
  case "$1" in
    *" flavor qa build "*) echo "${1##* flavor qa build }" ;;
    *"daemon startup "*) echo "none (built without HMUX_QA_BUILD)" ;;
    *) echo "unknown (no startup line in events.log)" ;;
  esac
}

cmd_status() {
  local pid="" started="" version pids tmux tmux_started panes session pane command
  date '+%Y-%m-%d %H:%M:%S %Z'
  echo "macOS $(sw_vers -productVersion)"

  echo "server ($LABEL):"
  if service >/dev/null; then
    pid="$(service_field pid)"
    echo "  launchd: loaded, $(service_field state), last exit: $(service_field 'last exit code')"
    if [ -n "$pid" ]; then
      echo "  pid:     $pid"
      started="$(started_at "$pid")"
      echo "  started: $started"
      server_binary "$pid"
    fi
  else
    echo "  not installed (launchd does not have it)"
  fi
  if [ -e "$PLIST" ]; then echo "  plist:   $PLIST"; else echo "  plist:   none in ~/Library/LaunchAgents"; fi
  version="$(grep 'server up, version' "$DATA/app.log" 2>/dev/null | tail -1 || true)"
  echo "  version: ${version:-unknown (no 'server up' line in app.log)}"
  echo "  build:   $(build_id "$(grep 'daemon startup ' "$DATA/events.log" 2>/dev/null | tail -1 || true)")"
  echo "  mode:    $(cat "$DATA/server-mode" 2>/dev/null || echo 'none remembered')"

  echo "app:"
  pids="$(app_pids | tr '\n' ' ')"
  if [ -n "$pids" ]; then echo "  running, pid $pids"; else echo "  not running"; fi

  echo "tmux (socket $TMUX_SOCK):"
  # Asked on its own: a tmux server without sessions has no panes to list.
  tmux="$(tmux_pid)"
  if [ -z "$tmux" ]; then
    echo "  no server"
    return
  fi
  tmux_started="$(started_at "$tmux")"
  echo "  server pid $tmux, started $tmux_started"
  tmux_age "$started" "$tmux_started"
  panes="$(tmux -L "$TMUX_SOCK" list-panes -a -F '#{pid}|#{session_name}|#{pane_pid}|#{pane_current_command}' 2>/dev/null || true)"
  if [ -z "$panes" ]; then
    echo "  no sessions"
    return
  fi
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
  echo "To end the QA tmux server, and every hmux QA tab: scripts/qa-server.sh close-tabs"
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

# The tmux server refuses kill-server (crates/hmux-core/src/tmux.rs), so close
# its sessions one by one and then let the empty server exit. Left running, the
# next hmux server would adopt it.
cmd_close_tabs() {
  local sessions name i
  [ -z "$(app_pids)" ] || die "hmux QA is running: quit it first"
  if service >/dev/null; then die "launchd still has $LABEL: run remove first"; fi
  if [ -z "$(tmux_pid)" ]; then
    echo "no tmux server on socket $TMUX_SOCK: nothing to close"
    return
  fi
  sessions="$(tmux -L "$TMUX_SOCK" list-sessions -F '#{session_name}')" ||
    die "cannot list the sessions on socket $TMUX_SOCK"
  while IFS= read -r name; do
    [ -n "$name" ] || continue
    echo "closing $name"
    tmux -L "$TMUX_SOCK" kill-session -t "=$name" || die "could not close $name"
  done <<<"$sessions"
  # tmux may end with its last session.
  sessions="$(tmux -L "$TMUX_SOCK" list-sessions -F '#{session_name}' 2>/dev/null)" ||
    [ -z "$(tmux_pid)" ] || die "cannot list the sessions on socket $TMUX_SOCK"
  [ -z "$sessions" ] || die "sessions are still there: $(tr '\n' ' ' <<<"$sessions")"
  tmux -L "$TMUX_SOCK" set-option -s exit-empty on 2>/dev/null ||
    [ -z "$(tmux_pid)" ] || die "cannot end the tmux server on socket $TMUX_SOCK"
  for i in $(seq 1 25); do
    [ -n "$(tmux_pid)" ] || break
    sleep 0.2
  done
  [ -z "$(tmux_pid)" ] ||
    die "the empty tmux server on socket $TMUX_SOCK is STILL there after $i tries"
  echo "every hmux QA tab is closed and the tmux server is gone"
}

case "${1:-}" in
  install) cmd_install "${2:-}" ;;
  open) cmd_open "${2:-}" ;;
  status) cmd_status ;;
  restart) cmd_restart ;;
  remove) cmd_remove ;;
  kill-server) cmd_kill_server ;;
  close-tabs) cmd_close_tabs ;;
  "" | -h | --help | help) usage ;;
  *)
    usage >&2
    exit 2
    ;;
esac
