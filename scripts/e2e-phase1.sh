#!/usr/bin/env bash
# Phase 1 end-to-end verification (macOS).
#
# Builds the debug bundle, launches it against a throwaway data dir with a
# fake Claude agent, and asserts the whole hook -> status -> banner pipeline,
# quit-leaves-agents-running, hook-relaunches-app, reattach, and (unless
# SKIP_REAL_CLAUDE=1) a real Claude Code SessionStart hook.
#
# No step touches the real ~/.claude/settings.json: HOOTTY_CLAUDE_SETTINGS
# points the installer at a temp file, and step 8 starts real `claude` with
# `--settings <that file>` so it loads Hootty's hooks from there.
#
# No step touches the real `hootty` tmux server either: HOOTTY_TMUX_SOCKET puts
# every launched instance on a throwaway socket, whose server is killed at the
# end. (Quitting Hootty does quit a running copy of this bundle; reopen it.)
#
# Env knobs:
#   SKIP_REAL_CLAUDE=1     skip step 8
#   SKIP_TESTS=1           skip step 1 (npm test)
#   SKIP_BUILD=1           skip step 2 (npm run build); bundle must exist
#   E2E_CLAUDE_DIR=<dir>   workspace dir for the real-Claude smoke (default:
#                          repo root, which is normally already trusted)
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

BUNDLE="$root/target/debug/bundle/macos/Hootty.app"
HOOK="$BUNDLE/Contents/MacOS/hootty-hook"
FAKE="$root/tests/fixtures/fake-claude.sh"
TMUX_SOCK="hootty-e2e-$$"

DIR="$(mktemp -d "${TMPDIR:-/tmp}/hootty-e2e.XXXXXX")"
WS="$DIR/workspace"
SETTINGS="$DIR/claude-settings.json"
LOG="$DIR/events.log"
mkdir -p "$WS"

warns=0
pass() { printf '  \033[32mPASS\033[0m %s\n' "$*"; }
warn() { printf '  \033[33mWARN\033[0m %s\n' "$*"; warns=$((warns + 1)); }
fail() {
  printf '  \033[31mFAIL\033[0m %s\n' "$*"
  echo "---- events.log ($LOG) ----"
  cat "$LOG" 2>/dev/null || true
  echo "---- data dir: $DIR ----"
  exit 1
}
step() { printf '\n== %s\n' "$*"; }

# Anchored: the tmux server's argv contains ".../MacOS/hootty-hook", so an
# unanchored match would find (and pkill) the tmux server.
APP_RE="^$BUNDLE/Contents/MacOS/hootty( |\$)"
app_running() { pgrep -f "$APP_RE" >/dev/null 2>&1; }

quit_app() {
  osascript -e 'quit app "Hootty"' >/dev/null 2>&1 || true
  for _ in $(seq 1 50); do app_running || return 0; sleep 0.2; done
  pkill -f "$APP_RE" 2>/dev/null || true
  sleep 0.5
  ! app_running
}

# wait_log <seconds> <fixed-string> [<min-count>]
wait_log() {
  local secs="$1" pat="$2" n="${3:-1}" i
  for i in $(seq 1 $((secs * 5))); do
    if [ -f "$LOG" ] && [ "$(grep -cF -- "$pat" "$LOG" || true)" -ge "$n" ]; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

# wait_log_re <seconds> <extended-regex> [<min-count>]
wait_log_re() {
  local secs="$1" pat="$2" n="${3:-1}" i
  for i in $(seq 1 $((secs * 5))); do
    if [ -f "$LOG" ] && [ "$(grep -cE -- "$pat" "$LOG" || true)" -ge "$n" ]; then
      return 0
    fi
    sleep 0.2
  done
  return 1
}

session_for() { echo "hty-$1-$2"; }

kill_autotest_sessions() {
  local s
  for s in $(tmux -L "$TMUX_SOCK" ls -F '#{session_name}' 2>/dev/null || true); do
    case " ${CREATED_SESSIONS:-} " in
      *" $s "*) tmux -L "$TMUX_SOCK" kill-session -t "=$s" 2>/dev/null || true ;;
    esac
  done
}

cleanup() {
  local rc=$?
  quit_app || true
  kill_autotest_sessions
  # Throwaway server only (never the real `hootty` socket).
  case "$TMUX_SOCK" in hootty-e2e-*) tmux -L "$TMUX_SOCK" kill-server 2>/dev/null || true ;; esac
  echo
  echo "data dir left at: $DIR"
  exit "$rc"
}
trap cleanup EXIT

if app_running; then
  echo "Hootty ($BUNDLE) is already running; quitting it first"
  quit_app || fail "could not quit running Hootty"
fi

# ---------------------------------------------------------------------------
step "1. npm test"
if [ "${SKIP_TESTS:-0}" = 1 ]; then
  warn "skipped (SKIP_TESTS=1)"
else
  npm test >"$DIR/npm-test.log" 2>&1 || { tail -40 "$DIR/npm-test.log"; fail "npm test"; }
  pass "npm test"
fi

# ---------------------------------------------------------------------------
step "2. npm run build"
if [ "${SKIP_BUILD:-0}" = 1 ]; then
  warn "skipped (SKIP_BUILD=1)"
else
  npm run build >"$DIR/build.log" 2>&1 || { tail -40 "$DIR/build.log"; fail "npm run build"; }
fi
[ -d "$BUNDLE" ] || fail "bundle missing: $BUNDLE"
[ -x "$HOOK" ] || fail "sidecar missing: $HOOK"
pass "bundle $BUNDLE (with hootty-hook)"

# ---------------------------------------------------------------------------
step "3. launch with fake agent; hook pipeline"
# Keep the session alive well past the fake turn so later steps can see it.
AGENT_CMD="'$FAKE' '$HOOK'; exec sleep 600"
launch_fake() {
  open -n "$BUNDLE" \
    --env "HOOTTY_DATA_DIR=$DIR" \
    --env "HOOTTY_CLAUDE_SETTINGS=$SETTINGS" \
    --env "HOOTTY_TMUX_SOCKET=$TMUX_SOCK" \
    --env "HOOTTY_AUTOTEST_WORKSPACE=$WS" \
    --env "HOOTTY_AUTOTEST_AGENT_CMD=$AGENT_CMD" \
    --args --background
}
launch_fake

# First launch of a freshly built, ad-hoc signed bundle can be slow
# (Gatekeeper/LaunchServices registration + login-shell PATH query), and
# `open -n` occasionally returns without starting it: retry once.
FIRST_LAUNCH_WAIT="${FIRST_LAUNCH_WAIT:-45}"
if ! wait_log 15 "startup data_dir" && ! app_running; then
  echo "  app did not start within 15s; retrying open"
  launch_fake
fi
wait_log "$FIRST_LAUNCH_WAIT" "hooks installed" || fail "no 'hooks installed' in events.log after ${FIRST_LAUNCH_WAIT}s"
pass "hooks installed (into temp settings $SETTINGS)"
grep -qF "hootty-hook" "$SETTINGS" || fail "temp settings has no hootty-hook entries"
wait_log 10 "hook server listening" || fail "no 'hook server listening'"
pass "hook server listening"
wait_log_re 10 "autotest agent a[0-9a-f]{6}" || fail "autotest agent not created"
AGENT_ID="$(grep -oE 'autotest agent a[0-9a-f]{6}' "$LOG" | head -1 | awk '{print $3}')"
WS_ID="$(grep -oE 'autotest workspace w[0-9a-f]{6}' "$LOG" | head -1 | awk '{print $3}')"
SESSION="$(session_for "$WS_ID" "$AGENT_ID")"
CREATED_SESSIONS="$SESSION"
pass "autotest agent $AGENT_ID (session $SESSION)"

expect_transitions=("idle → running" "running → needs_you" "needs_you → running" "running → done")
for t in "${expect_transitions[@]}"; do
  wait_log 10 "transition $AGENT_ID $t" || fail "missing transition: $t"
done
# Order check: line numbers must be increasing.
prev=0
for t in "${expect_transitions[@]}"; do
  ln="$(grep -nF "transition $AGENT_ID $t" "$LOG" | head -1 | cut -d: -f1)"
  [ "$ln" -gt "$prev" ] || fail "transition out of order: $t"
  prev="$ln"
done
pass "transitions idle → running → needs_you → running → done"

if wait_log_re 10 "banner (posted|failed)" 2; then
  if [ "$(grep -cF "banner posted" "$LOG" || true)" -ge 2 ]; then
    pass "two banners posted"
  else
    warn "banner(s) failed (notification authorization not granted?) — see manual checklist"
  fi
elif grep -qF "notifications unavailable" "$LOG"; then
  fail "notifications unavailable: app not running from bundle"
else
  # Authorization prompt may still be pending; requested is the best we get.
  if [ "$(grep -cF "banner requested $AGENT_ID" "$LOG" || true)" -ge 2 ]; then
    warn "2 banners requested but no posted/failed result (authorization prompt unanswered?)"
  else
    fail "expected two banners"
  fi
fi
grep -F "authorization" "$LOG" | tail -1 | sed 's/^/  info: /' || true
if grep -qF "granted=false" "$LOG"; then
  warn "notification authorization granted=false — click Allow (manual checklist)"
fi

# ---------------------------------------------------------------------------
step "4. tmux session exists"
tmux -L "$TMUX_SOCK" has-session -t "=$SESSION" 2>/dev/null || fail "session $SESSION not listed"
pass "tmux -L $TMUX_SOCK has $SESSION"

# ---------------------------------------------------------------------------
step "5. quit app; agent keeps running"
quit_app || fail "app did not quit"
pass "app process gone"
tmux -L "$TMUX_SOCK" has-session -t "=$SESSION" 2>/dev/null || fail "session died with the app"
pass "session $SESSION survived quit"

# ---------------------------------------------------------------------------
step "6. hook while app is down → spool + relaunch"
RELAUNCH="open -g '$BUNDLE' --env 'HOOTTY_DATA_DIR=$DIR' --env 'HOOTTY_CLAUDE_SETTINGS=$SETTINGS' --env 'HOOTTY_TMUX_SOCKET=$TMUX_SOCK' --args --background"
log_lines_before="$(wc -l <"$LOG")"
relaunch_line="$log_lines_before"
printf '%s' '{"tool_name":"Bash"}' |
  HOOTTY_AGENT_ID="$AGENT_ID" \
  HOOTTY_SOCKET="$DIR/hootty.sock" \
  HOOTTY_SPOOL="$DIR/spool.jsonl" \
  HOOTTY_RELAUNCH_CMD="$RELAUNCH" \
  HOOTTY_RELAUNCH_ATTEMPTS=6 \
  "$HOOK" PermissionRequest
for _ in $(seq 1 100); do app_running && break; sleep 0.2; done
app_running || fail "app not relaunched within 20 s"
pass "app relaunched by hook"
relaunched_ok=0
for _ in $(seq 1 50); do
  if tail -n +"$((log_lines_before + 1))" "$LOG" | grep -qF "spool drained 1 message"; then
    relaunched_ok=1
    break
  fi
  sleep 0.2
done
[ "$relaunched_ok" = 1 ] || fail "spooled PermissionRequest not drained after relaunch"
tail -n +"$((log_lines_before + 1))" "$LOG" | grep -qF "transition $AGENT_ID done → needs_you" ||
  fail "spooled PermissionRequest did not move agent to needs_you"
pass "spooled PermissionRequest processed (done → needs_you)"

# ---------------------------------------------------------------------------
step "7. open window → pane reattaches"
log_lines_before="$(wc -l <"$LOG")"
open "$BUNDLE"
ok=0
for _ in $(seq 1 75); do
  if tail -n +"$((log_lines_before + 1))" "$LOG" | grep -qF "attach $AGENT_ID"; then ok=1; break; fi
  sleep 0.2
done
if [ "$ok" != 1 ]; then
  # The relaunched (hidden) webview may already have attached before the
  # window was opened; that still counts as a reattach by the new instance.
  tail -n +"$((relaunch_line + 1))" "$LOG" | grep -qF "attach $AGENT_ID" ||
    fail "no 'attach $AGENT_ID' after relaunch"
fi
pass "pane attached to $AGENT_ID after relaunch"

# ---------------------------------------------------------------------------
step "7b. session killed externally → agent stopped while app runs"
tmux -L "$TMUX_SOCK" kill-session -t "=$SESSION" 2>/dev/null || fail "could not kill $SESSION"
wait_log 10 "transition $AGENT_ID needs_you → stopped" ||
  fail "agent not marked stopped after its session was killed"
grep -qF '"status": "stopped"' "$DIR/store.json" || fail "store.json does not record stopped"
pass "killed session → $AGENT_ID stopped (needs-you count recomputed)"
quit_app || fail "app did not quit after step 7"

# ---------------------------------------------------------------------------
step "8. real Claude smoke"
if [ "${SKIP_REAL_CLAUDE:-0}" = 1 ]; then
  warn "skipped (SKIP_REAL_CLAUDE=1)"
else
  command -v claude >/dev/null 2>&1 || bash -lc 'command -v claude' >/dev/null 2>&1 ||
    fail "claude not found on login PATH"
  CLAUDE_DIR="${E2E_CLAUDE_DIR:-$root}"
  DIR2="$DIR/real"
  mkdir -p "$DIR2"
  LOG="$DIR2/events.log"
  SETTINGS2="$DIR2/claude-settings.json"
  # The app installs its hooks into a temp settings file; real claude loads
  # it via --settings (merged on top of the user's own settings). Print mode
  # (-p) skips the folder-trust prompt, which would otherwise block hooks (and
  # whose default answer is "No, exit"); a one-word prompt on haiku is cheap.
  open -n "$BUNDLE" \
    --env "HOOTTY_DATA_DIR=$DIR2" \
    --env "HOOTTY_CLAUDE_SETTINGS=$SETTINGS2" \
    --env "HOOTTY_TMUX_SOCKET=$TMUX_SOCK" \
    --env "HOOTTY_AUTOTEST_WORKSPACE=$CLAUDE_DIR" \
    --env "HOOTTY_AUTOTEST_AGENT_CMD=exec claude --settings '$SETTINGS2' --model haiku -p 'Reply with just: OK'" \
    --args --background
  wait_log "$FIRST_LAUNCH_WAIT" "hooks installed" || fail "real: hooks not installed"
  grep -F "hooks installed" "$LOG" | tail -1 | sed 's/^/  info: /'
  wait_log_re 10 "autotest agent a[0-9a-f]{6}" || fail "real: autotest agent not created"
  RA="$(grep -oE 'autotest agent a[0-9a-f]{6}' "$LOG" | head -1 | awk '{print $3}')"
  RW="$(grep -oE 'autotest workspace w[0-9a-f]{6}' "$LOG" | head -1 | awk '{print $3}')"
  RS="$(session_for "$RW" "$RA")"
  CREATED_SESSIONS="$CREATED_SESSIONS $RS"
  wait_log 20 "hook $RA SessionStart" || {
    echo "---- pane $RS ----"
    tmux -L "$TMUX_SOCK" capture-pane -p -t "$RS:" 2>/dev/null | grep -v '^$' | tail -30 || true
    fail "real: no SessionStart hook within 20 s"
  }
  pass "real Claude SessionStart hook reached Hootty ($RA)"
  # Bonus: the one-shot prompt should also drive running → done.
  if wait_log 40 "transition $RA running → done"; then
    pass "real Claude prompt drove status running → done"
  else
    warn "real Claude did not reach done within 40 s (API slow/unavailable?)"
  fi
  quit_app || fail "app did not quit after step 8"
fi

# ---------------------------------------------------------------------------
step "9. cleanup"
kill_autotest_sessions
pass "autotest tmux sessions killed"

echo
if [ "$warns" -gt 0 ]; then
  echo "E2E PASSED with $warns warning(s)"
else
  echo "E2E PASSED"
fi
