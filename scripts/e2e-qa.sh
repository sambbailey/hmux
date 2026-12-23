#!/usr/bin/env bash
# UI end-to-end test (macOS): drives the real hmux QA window through the QA
# driver (`hmux qa …`, see docs/dev-vs-prod.md) and checks what the window
# shows, not just what the backend logged.
#
# It only ever touches the QA flavour (com.hmux.app.qa), and gives it a
# throwaway data dir and tmux socket, so prod hmux, hmux Dev, their tmux
# servers and ~/.claude are never read or written. It refuses to start while a
# hmux QA is already running (one copy per bundle id) unless
# E2E_QUIT_RUNNING_QA=1, which quits that one first.
#
# The Claude Code agent is tests/fixtures/fake-claude.sh (no quota spent).
#
# Env knobs:
#   SKIP_BUILD=1            use the existing bundle instead of scripts/build-qa.sh
#   E2E_QUIT_RUNNING_QA=1   quit a running hmux QA instead of refusing
#   E2E_KEEP=1              keep the data dir afterwards (it is kept on failure anyway)
#   FIRST_LAUNCH_WAIT=<s>   seconds to wait for the first launch (default 45)
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

BUNDLE="$root/target/debug/bundle/macos/hmux QA.app"
CLI="$root/target/debug/hmux-cli"
FAKE="$root/tests/fixtures/fake-claude.sh"
QA_ID="com.hmux.app.qa"
TMUX_SOCK="hmux-qa-e2e-$$"
FIRST_LAUNCH_WAIT="${FIRST_LAUNCH_WAIT:-45}"

# "hmux-qa" in the path: the same marker scripts/qa-smoke.sh insists on.
DIR="$(mktemp -d "${TMPDIR:-/tmp}/hmux-qa-e2e.XXXXXX")"
# The app stores real paths (/private/var/…), so compare against those.
DIR="$(cd "$DIR" && pwd -P)"
DATA="$DIR/data"
WS="$DIR/autotest"
WS2="$DIR/second"
SOCK="$DATA/hmux.sock"
LOG="$DATA/events.log"
mkdir -p "$DATA" "$WS" "$WS2"

failed=0
launched=0
pass() { printf '  \033[32mPASS\033[0m %s\n' "$*"; }
step() { printf '\n== %s\n' "$*"; }
fail() {
  printf '  \033[31mFAIL\033[0m %s\n' "$*"
  failed=1
  if [ -f "$LOG" ]; then
    echo "---- last events ($LOG) ----"
    tail -40 "$LOG" || true
  fi
  exit 1
}

qa_running() { [ "$(osascript -e "application id \"$QA_ID\" is running" 2>/dev/null)" = "true" ]; }

quit_qa() {
  qa_running || return 0
  "$CLI" qa quit --socket "$SOCK" >/dev/null 2>&1 ||
    osascript -e "tell application id \"$QA_ID\" to quit" >/dev/null 2>&1 || true
  for _ in $(seq 1 50); do qa_running || return 0; sleep 0.2; done
  return 1
}

cleanup() {
  local rc=$?
  if [ "$launched" = 1 ]; then quit_qa || true; fi
  # The throwaway server only: never `hmux`, `hmux-dev` or the tester's `hmux-qa`.
  case "$TMUX_SOCK" in
    hmux-qa-e2e-*)
      # Short on purpose: hmux's tmux config refuses the full `kill-server`.
      tmux -L "$TMUX_SOCK" kill-serv 2>/dev/null || true
      # The dead server's socket file.
      rm -f "${TMUX_TMPDIR:-/tmp}/tmux-$(id -u)/$TMUX_SOCK"
      ;;
  esac
  if [ "$rc" = 0 ] && [ "$failed" = 0 ] && [ "${E2E_KEEP:-0}" != 1 ]; then
    # Only ever the directory mktemp made above.
    case "$DIR" in */hmux-qa-e2e.??????) rm -rf "$DIR" ;; esac
  else
    echo
    echo "data dir left at: $DIR"
  fi
  exit "$rc"
}
trap cleanup EXIT

# q <subcommand> [args…]. The socket goes first: everything after a bare `--`
# is data for the subcommand.
q() {
  local sub="$1"
  shift
  "$CLI" qa "$sub" --socket "$SOCK" "$@"
}
# js <expression>: its JSON value from the window ("" when the app does not answer).
js() { q eval --json -- "$1" 2>/dev/null || true; }

# wait_js <seconds> <what> <expression> <expected JSON>
wait_js() {
  local secs="$1" what="$2" expr="$3" want="$4" got=""
  for _ in $(seq 1 $((secs * 5))); do
    got="$(js "$expr")"
    if [ "$got" = "$want" ]; then pass "$what"; return 0; fi
    sleep 0.2
  done
  fail "$what: wanted $want, got ${got:-nothing} from: $expr"
}

# wait_for <seconds> <what> <command…>
wait_for() {
  local secs="$1" what="$2"
  shift 2
  for _ in $(seq 1 $((secs * 5))); do
    if "$@" >/dev/null 2>&1; then pass "$what"; return 0; fi
    sleep 0.2
  done
  fail "$what"
}

# wait_out <seconds> <what> <command…>: passes once the command prints something.
wait_out() {
  local secs="$1" what="$2" out=""
  shift 2
  for _ in $(seq 1 $((secs * 5))); do
    out="$("$@" 2>/dev/null || true)"
    if [ -n "$out" ] && [ "$out" != null ]; then pass "$what"; return 0; fi
    sleep 0.2
  done
  fail "$what"
}

state() { q state --json; }
# The reply may or may not be wrapped in {"data": …}.
sq() { state | jq -r "(.data // .) | $1"; }

launch() {
  open -g -n "$BUNDLE" \
    --env "HMUX_DATA_DIR=$DATA" \
    --env "HMUX_TMUX_SOCKET=$TMUX_SOCK" \
    --env "HMUX_AUTOTEST_WORKSPACE=$WS" \
    --env "HMUX_AUTOTEST_AGENT_CMD=$AGENT_CMD"
  launched=1
}

qa_tag='((document.querySelector(".chrome .hmx-tag[data-tone=qa]") || {}).textContent || "").trim()'
tabs='document.querySelectorAll(".chrome .tab[data-tab]").length'
selected_tab='(document.querySelector(".chrome .tab.selected[data-tab]") || {dataset: {}}).dataset.tab || null'
tab_status() { echo "(document.querySelector('.chrome .tab[data-tab=\"$1\"]') || {dataset: {}}).dataset.status || null"; }
present() { echo "!!document.querySelector('$1')"; }

# ---------------------------------------------------------------------------
step "0. preconditions"
[ "$(uname)" = Darwin ] || fail "macOS only"
for tool in tmux jq git osascript; do
  command -v "$tool" >/dev/null 2>&1 || fail "$tool not found"
done
if [ "${SKIP_BUILD:-0}" != 1 ]; then
  scripts/build-qa.sh >"$DIR/build.log" 2>&1 || { tail -40 "$DIR/build.log"; fail "scripts/build-qa.sh"; }
  cargo build -p hmux-hook >>"$DIR/build.log" 2>&1 || { tail -40 "$DIR/build.log"; fail "cargo build -p hmux-hook"; }
fi
[ -d "$BUNDLE" ] || fail "bundle missing: $BUNDLE (run scripts/build-qa.sh)"
[ -x "$CLI" ] || fail "CLI missing: $CLI (run cargo build -p hmux-hook)"
id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$BUNDLE/Contents/Info.plist")"
[ "$id" = "$QA_ID" ] || fail "not a QA bundle: $id"
HOOK="$BUNDLE/Contents/MacOS/hmux-hook"
[ -x "$HOOK" ] || fail "sidecar missing: $HOOK"
if qa_running; then
  [ "${E2E_QUIT_RUNNING_QA:-0}" = 1 ] || fail "hmux QA is already running; quit it or set E2E_QUIT_RUNNING_QA=1"
  osascript -e "tell application id \"$QA_ID\" to quit" >/dev/null 2>&1 || true
  for _ in $(seq 1 50); do qa_running || break; sleep 0.2; done
  qa_running && fail "could not quit the running hmux QA"
fi
# A repo with one commit, so the project gets the board.
git -C "$WS" init -q
git -C "$WS" -c user.name=e2e -c user.email=e2e@example.invalid commit -q --allow-empty -m init
pass "QA bundle, CLI, throwaway data dir $DIR"

# ---------------------------------------------------------------------------
step "1. launch; the window answers"
# Keep the session alive well past the fake turn so later steps can see it.
AGENT_CMD="'$FAKE' '$HOOK'; exec sleep 600"
launch
# A freshly built, ad-hoc signed bundle can be slow to start, and `open -n`
# occasionally returns without starting it: retry once.
for _ in $(seq 1 75); do [ -S "$SOCK" ] && break; sleep 0.2; done
if [ ! -S "$SOCK" ] && ! qa_running; then
  echo "  app did not start within 15s; retrying open"
  launch
fi
wait_for "$FIRST_LAUNCH_WAIT" "app answers on its socket" state
wait_js 20 "the window runs scripts" '1 + 1' '2'
# Never drive anything but the QA flavour.
wait_js 10 "title bar shows the QA tag" "$qa_tag" '"QA"'

# ---------------------------------------------------------------------------
step "2. the autotest project and its agent are on screen"
autotest_id() { sq '.workspaces[] | select(.path == "'"$WS"'") | .id'; }
wait_out 20 "state lists the autotest project" autotest_id
WS_ID="$(autotest_id)"
AGENT_ID="$(sq '.workspaces[] | select(.id == "'"$WS_ID"'") | .agents[0].id')"
[ -n "$AGENT_ID" ] && [ "$AGENT_ID" != null ] || fail "the autotest project has no agent"
# A fresh data dir opens on Home; go to the agent as a banner click would.
q select-agent "$AGENT_ID" >/dev/null || fail "select-agent"
wait_js 10 "one tab, and it is selected" "[$tabs, $selected_tab]" "[1,\"$AGENT_ID\"]"

# ---------------------------------------------------------------------------
step "3. hook events reach the tab"
# fake-claude: prompt → permission request → tool done → stop.
for t in "idle → running" "running → needs_you" "needs_you → running" "running → done"; do
  wait_for 15 "transition $t" grep -qF "transition $AGENT_ID $t" "$LOG"
done
wait_js 10 "the tab shows Done" "$(tab_status "$AGENT_ID")" '"done"'

# ---------------------------------------------------------------------------
step "4. a new terminal tab"
TERM_ID="$(q new-agent "$WS_ID" --kind shell --name e2e-term --json | jq -r '(.data // .) | .id')"
[ -n "$TERM_ID" ] && [ "$TERM_ID" != null ] || fail "new-agent returned no id"
wait_js 10 "two tabs" "$tabs" '2'
SESSION="hmx-$WS_ID-$TERM_ID"
wait_for 10 "its tmux session exists" tmux -L "$TMUX_SOCK" has-session -t "=$SESSION"
tmux -L "$TMUX_SOCK" send-keys -t "=$SESSION:" 'echo "e2e-$((40 + 2))"' Enter
wait_for 10 "the shell in it runs commands" sh -c "tmux -L '$TMUX_SOCK' capture-pane -p -t '=$SESSION:' | grep -qx 'e2e-42'"

# ---------------------------------------------------------------------------
step "5. clicking a tab shows it"
q click ".chrome .tab[data-tab=\"$AGENT_ID\"]" >/dev/null || fail "could not click the first tab"
wait_js 5 "first tab selected" "$selected_tab" "\"$AGENT_ID\""
q click ".chrome .tab[data-tab=\"$TERM_ID\"]" >/dev/null || fail "could not click the terminal tab"
wait_js 5 "terminal tab selected" "$selected_tab" "\"$TERM_ID\""

# ---------------------------------------------------------------------------
step "6. keyboard: palette, settings, board"
q key k --meta >/dev/null || fail "could not send ⌘K"
wait_js 5 "⌘K opens the palette" "$(present hmx-command-palette)" 'true'
q key Escape >/dev/null || fail "could not send Esc"
wait_js 5 "Esc closes it" "$(present hmx-command-palette)" 'false'
q key , --meta >/dev/null || fail "could not send ⌘,"
wait_js 5 "⌘, opens Settings" "$(present hmx-settings-panel)" 'true'
q key Escape >/dev/null || fail "could not send Esc"
wait_js 5 "Esc closes it" "$(present hmx-settings-panel)" 'false'
q key b --meta >/dev/null || fail "could not send ⌘B"
wait_js 5 "⌘B opens the board (a git project)" "$(present hmx-board)" 'true'
wait_js 5 "no tab is selected under the board" "$selected_tab" 'null'
q key b --meta >/dev/null || fail "could not send ⌘B"
wait_js 5 "⌘B goes back to the tabs" "[$(present hmx-board), $selected_tab]" "[false,\"$TERM_ID\"]"

# ---------------------------------------------------------------------------
step "7. a second project"
before="$(sq '.workspaces | length')"
q add-project "$WS2" --name second >/dev/null || fail "add-project"
one_more() { [ "$(sq '.workspaces | length')" = "$((before + 1))" ]; }
wait_for 10 "state has one more project" one_more
# add-project selects it in the backend only; the window keeps the project it
# shows. Go there as the owner would: ⌥⌘N, N = its place in the list (the last).
q key "$((before + 1))" --meta --alt >/dev/null || fail "could not send ⌥⌘$((before + 1))"
wait_js 10 "⌥⌘$((before + 1)) shows it, with no tabs" "$tabs" '0'
wait_js 5 "a plain folder has no board" "$(present hmx-board)" 'false'

# ---------------------------------------------------------------------------
step "8. quit and reopen: tabs and sessions come back"
quit_qa || fail "the app did not quit"
pass "app process gone"
tmux -L "$TMUX_SOCK" has-session -t "=$SESSION" 2>/dev/null || fail "the terminal's session died with the app"
pass "session $SESSION survived the quit"
launch
wait_for "$FIRST_LAUNCH_WAIT" "app answers again" state
wait_js 20 "the window runs scripts" '1 + 1' '2'
[ "$(sq '.workspaces | length')" = "$((before + 1))" ] || fail "a project was lost over the restart"
[ "$(sq '[.workspaces[] | select(.id == "'"$WS_ID"'") | .agents[].id] | sort | join(",")')" = "$(printf '%s\n' "$AGENT_ID" "$TERM_ID" | sort | paste -sd, -)" ] ||
  fail "the autotest project's tabs changed over the restart"
pass "projects and tabs restored"
# The tag appears once the window listens for events: a select sent before
# that would be lost.
wait_js 20 "the window has loaded" "$qa_tag" '"QA"'
q select-agent "$TERM_ID" >/dev/null || fail "select-agent"
wait_js 10 "the terminal tab is shown again" "[$tabs, $selected_tab]" "[2,\"$TERM_ID\"]"
tmux -L "$TMUX_SOCK" capture-pane -p -t "=$SESSION:" | grep -qx 'e2e-42' || fail "the terminal lost its screen"
pass "the terminal kept its screen"

echo
echo "E2E (QA, UI) PASSED"
