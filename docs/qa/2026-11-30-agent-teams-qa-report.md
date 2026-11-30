# Agent teams UI: real-team QA report (2026-11-30)

Target: hmux QA debug build of master at `d181e74` (agent teams tray, opt-in setting), Claude Code 2.1.332, tmux 3.5a, Sonnet 5.5. Driven with `target/debug/hmux-cli qa …`, tmux inspected with `tmux -L hmux-qa`, screenshots with read-only `screencapture -l` (stored in the session scratchpad, not the repo). Prod and Dev never touched; `~/.claude/settings.json` and source not edited.

## Setup
- QA app launched with all `CLAUDE*`/`ANTHROPIC*` env unset (spike gotcha).
- Settings -> Agents -> Claude Code -> "Show agent teams as tabs" turned on via the driver BEFORE creating the agent (`settings.json: agentTeams: true`). The agent's tmux start command was `exec claude --teammate-mode tmux`: the launch flag works.
- Throwaway project `/private/tmp/hmux-teamqa-proj.XXXX` (git init, 3-line Cargo.toml, README). Its `.claude/settings.local.json` (the installed prod hook has no `pane` field and cannot be redirected without editing `~/.claude/settings.json`):
  - `env`: `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` and `HMUX_AGENT_ID=""` (blanked so the prod hook exits at once and no pane-less duplicate event reaches hmux)
  - `teammateMode: tmux`
  - hooks for SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Notification, Stop, SessionEnd running `HMUX_AGENT_ID=$(tmux -L hmux-qa display -p -t "$TMUX_PANE" '#{session_name}' | sed 's/.*-//') target/debug/hmux-hook <Event>` (agent id recovered from the tmux session name `hmx-<ws>-<agent>`, since the blanked env no longer carries it). The first version forgot the event-name argument; the hook needs it.
- Claude showed the "trust this folder / hooks" dialog on first start; accepted it (my own throwaway dir) with tmux send-keys.
- Lead set to Manual permission mode (shift+tab once from auto). One prompt to the lead: 2 teammates, alpha (`ls`), beta (count lines in Cargo.toml, Write count.txt), then shut them down. Total about 3 minutes.

## Results

| Case | Result | Evidence |
|---|---|---|
| a. Tray with alpha + beta, names, colour dots, status follows activity | PASS | DOM: `.grp.tray` containing lead tab, `tray-toggle`, `.tab.mate` alpha (`--c:#5b8def`, blue) and beta (`#4cc38a`, green). alpha went `idle`/"finished" (check) while beta was `running`; both matched the pane contents. Screenshot a1/a2/a3. |
| b. Click teammate tab zooms its pane; typing reaches it; lead tab returns and unzooms | PASS | Click alpha: `window_zoomed_flag=1`, `%1` active and 210 cols wide. Click beta (from alpha): `%2` active, zoomed. Typing `zq` (xterm helper textarea input event) appeared on beta's prompt `❯ zq` and not in the lead pane. Click lead: `z=0`, `%0` active. One single sighting where a beta click right after alpha landed on the lead tab (not reproduced in 3 more tries, see U-1). |
| c. ⌥⌘→/← cycles lead -> alpha -> beta | PASS | Right x3: alpha, beta, lead; Left x3: beta, alpha, lead; zoom flag followed each step. Needed dispatching `KeyboardEvent` with `code` via `eval` (see O-20). |
| d. Collapse hides teammate tabs, shows mini dots, survives relaunch | PASS | After click: `tray-toggle` aria "Show teammates of lead" and two `mini-dot`s; `localStorage hmux.teamCollapsed=["<agent id>"]`. After `qa quit` + relaunch the tray was still collapsed. Most-urgent badge on mini dots not separately exercised (lead itself carried the `!`). |
| e. Teammates disappear when done; view returns to lead unzoomed | PARTIAL | After the lead's shutdown requests both panes closed (pane count 3 -> 1); the tray went to just `lead`, `z=0`, `%0` active, team config dir removed. Not tested: a teammate tab selected (zoomed) at the moment it disappears. |
| f. Lead status does not flap; permission prompt shows needs_you on lead | PASS | events.log: lead transitions only `idle->running->done->needs_you->running->done->idle(viewed)`. 30+ teammate hook lines logged as "from teammate pane %1/%2 (lead pane %0) not the lead's" with no transition. `worker_permission_prompt` ("beta needs permission for Write") parsed as Other, no transition; `permission_prompt` from `%0` gave `needs_you`, tab `!` and "Needs permission" banner. See O-19. |
| g. Layout, truncation, console errors | PARTIAL | Lead pane is 43 cols (of 144) while unzoomed with the team (known tmux main-vertical layout, lead TUI readable but narrow, prompt wraps heavily). Tray renders cleanly, no truncation with 2 short names; long/emoji names not tested (no way to name teammates without more quota). Console errors: UNTESTED (the driver `eval` cannot read the console history). |

## Bugs
No confirmed bugs. Unconfirmed:
- **U-1 (Minor, unconfirmed)** Clicking beta's tab 2 s after clicking alpha's selected the lead tab and unzoomed (events at 12:47:37/42 also show the window being activated at that moment). Not reproduced in 4 later attempts, one of which was fast alpha->beta. Possibly my `osascript activate` raced the click.

## Observations
- **O-19** The lead tab shows Done with a green check right after it spawns the team (its own Stop fires) while teammates are still running; the tab strip then reads "lead done, alpha done, beta running". Truthful for the lead's turn, but may confuse. Also alpha showed "finished" first then "idle" after the lead messaged it.
- **O-20** `hmux qa key` sets `key` but not `code`, and shortcuts (`matchShortcut`) read `e.code`, so `hmux qa key ArrowRight --alt --meta` does nothing. It also does not feed xterm input. Workarounds: `eval` a `KeyboardEvent` with `code`, and an `input` event on `.xterm-helper-textarea` for typing.
- **O-21** A window screenshot of QA taken while it is not frontmost shows a blank terminal (WebView not painting, like O-18). Activating it (`osascript -e 'tell application id "com.hmux.app.qa" to activate'`) fixes it.
- **O-22** Claude's folder-trust dialog blocks a fresh throwaway project that has project-level hooks; a QA script must answer it.
- **O-23** "Image in clipboard · ctrl+v to paste" appeared in several panes (Claude TUI reacting to the macOS clipboard); unrelated to hmux.
- A new hook event `worker_permission_prompt` is a ready-made "which teammate needs me" signal (already noted in the spike).
- Working tree had uncommitted edits in `src-tauri/src/{commands,hooks_runtime,teams_runtime}.rs` and `ui/src/app/app.component{,.spec}.ts` made by someone else during this run; the build under test was made before I started from that working tree state (QA built right after `git status` showed clean, so the edits landed later and are NOT in the tested binary).

## Not tested
Long/emoji teammate names, teammate killed by hand, lead restart or `/resume` with a team, 3+ teammates, mini-dot urgent badge, dark/light differences, console errors, teammate disappearing while zoomed, auto permission mode, statusline pushes from teammates.

## Cleanup
QA quit via driver/osascript; `tmux -L hmux-qa` server killed (none running); temp project `/private/tmp/hmux-teamqa-proj.20QR` removed; its `~/.claude/projects/-private-tmp-hmux-teamqa-proj-20QR` transcripts removed; `~/.claude/tasks/session-4c53c71e` removed (`~/.claude/teams/session-4c53c71e` had already removed itself); the `teamqa` workspace removed from the QA `store.json`. Left alone: `~/.claude/tasks/session-ca7ebeea` (created at the same minute, but I cannot show it is mine).
