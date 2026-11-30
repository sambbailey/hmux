# Agent teams spike: findings

*Date: 2026-11-30 · Claude Code 2.1.332 · tmux 3.5a · hmux QA flavour (debug build of master @ 118ff1f) · macOS*

Answers the "Open questions for the spike" in `docs/superpowers/specs/2026-11-29-hmux-agent-teams-design.md`.
Run in the **hmux QA** flavour (socket `hmux-qa`, data dir `hmux-qa`), not Dev, as agreed with the owner. Prod and Dev were never touched.

## TL;DR

1. **Yes, tmux split panes work inside the hmux lead's own tmux session.** Each teammate is a `split-window` in the lead's window (`hmx-<ws>-<agent>:0`), on the same private tmux server (`hmux-qa`). Needs `teammateMode: "tmux"` (or `"auto"`) **and** `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`.
2. **Every teammate inherits the lead's hmux env verbatim**: same `HMUX_AGENT_ID`, `HMUX_SOCKET`, `HMUX_SPOOL`, `HMUX_APP_ID`, same `TMUX`; only `TMUX_PANE` differs (`%1`, `%2`).
3. **Teammates fire the full hook set with distinct `session_id`s** (SessionStart, PreToolUse, PostToolUse, Stop, SessionEnd, plus `TeammateIdle`). Only `TeammateIdle` names the teammate (`teammate_name`, `team_name`). Other hook payloads carry only `agent_type` (e.g. `general-purpose`), not the name.
4. **Permission prompts are relayed to the lead's pane.** The teammate pane shows "Waiting for team lead approval"; the lead's pane shows the dialog "Create file · from the beta agent". The `Notification(permission_prompt)` hook fires from the **lead** pane/session. No `PermissionRequest` hook fired anywhere.
5. **Today hmux mis-attributes teammate hooks to the lead** (confirmed in the QA `events.log`). The lead flips running/idle on teammate tool calls, and a teammate `SessionEnd` drops the lead to `idle` while it is still working. The lead's stored `claude_session_id` is overwritten by teammate session ids. No crash and no duplicate agent.
6. **Panes close themselves** when a teammate is shut down. The lead is `team-lead`, `tmuxPaneId: "leader"`; teammate entries are removed from `~/.claude/teams/<team>/config.json`.
7. **`~/.claude/teams/<team>/config.json` is the clean source of truth** for names and panes: `members[].name`, `tmuxPaneId` (`%1`), `backendType: "tmux"`, `isActive`, `color`, `agentType`, `model`. The tmux pane title is NOT the name.

## Environment and method

- Built and opened QA with `scripts/build-qa.sh --open`, driven with `target/debug/hmux-cli qa …`. tmux inspected with `tmux -L hmux-qa …`.
- Throwaway project `/private/tmp/hmux-spike-proj.XXXX` (`git init`, `Cargo.toml` (3 lines), `README.md`) added via `hmux qa add-project`, a Claude tab via `hmux qa new-agent <ws> --kind claude`.
- Per-project `.claude/settings.local.json` in the throwaway dir (not `~/.claude/settings.json`):
  - `env.CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS = "1"`
  - `teammateMode = "tmux"`
  - a logging hook on 12 events (SessionStart, SessionEnd, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Notification, Stop, SubagentStop, TeammateIdle, TaskCreated, TaskCompleted) that records the event name, `TMUX_PANE`, `HMUX_*`/`CLAUDE*` env and the raw stdin payload. It runs **in addition to** the user-level hmux hook, so hmux received the same events (see `events.log`).
- The lead was switched to Manual permission mode (shift+tab) because the owner's default is `auto`, which would not prompt. Teammates started with `--permission-mode default`.
- Prompt to the lead: 2 teammates `alpha` (list repo root) and `beta` (count lines in Cargo.toml, write `count.txt` with the Write tool). Total run about 2 minutes, tiny.

### Gotcha found while setting up (affects QA scripting)
The first QA launch inherited **the launching Claude session's `CLAUDE_*` env** (`CLAUDE_CODE_SESSION_ID`, `CLAUDE_CODE_MESSAGING_SOCKET`, ...) because `open` passes the caller's environment to the app, and the app puts it in the tmux global env. A QA agent tab then runs with the parent's session id and messaging socket. I quit QA, killed the tmux server and relaunched with all `CLAUDE*`/`ANTHROPIC*` vars unset (`bash -c 'for v in …; do unset $v; done; open …'`); everything below is from the clean relaunch. Worth a line in `docs/qa/AGENT.md` (and hmux itself could scrub `CLAUDE_*` from the env it gives agents).

## Q1. Panes: split-window in the lead's session?

Yes. Before:
```
hmx-w1eed7d-a4cec53:0.0 %0 pid=37068 title=[✳ Claude Code] cmd=2.1.332 200x50 layout ac9d,200x50,0,0,0
```
During (about 15 s after the prompt; stable until shutdown):
```
hmx-w1eed7d-a4cec53:0.0 %0 pid=37068 title=[✳ Agent team alpha and beta] cmd=2.1.332 60x49
hmx-w1eed7d-a4cec53:0.1 %1 pid=37982 title=[✳ general-purpose]           cmd=2.1.332 139x24
hmx-w1eed7d-a4cec53:0.2 %2 pid=38178 title=[✳ general-purpose]           cmd=2.1.332 139x24
@0 layout=d471,200x50,0,0{60x50,0,0,0,139x50,61,0[139x25,61,0,1,139x24,61,26,2]} panes=3
```
- Layout is "main-vertical": lead left at 60 columns, teammates stacked on the right. The lead pane is **resized to 60 columns** (hmux's terminal view of the session now shows three panes; the lead's TUI is narrow).
- Same window `:0`, same session, same server. No new session or server (`tmux -L hmux-qa ls` shows one session before, during and after).
- All teammate processes are children of the tmux server (ppid 37067), not of the lead:
  ```
  37982 37067 …/versions/2.1.332 --agent-id alpha@session-8914c97b --agent-name alpha --team-name session-8914c97b --agent-color blue --parent-session-id 8914c97b-… --lead-verify-key … --agent-type general-purpose --permission-mode default --effort medium --model claude-sonnet-5-5
  ```
  So the **teammate name is on the process command line** (`--agent-name`) and `--parent-session-id` is the lead's session id.
- Pane **titles are not names**: `✳ general-purpose` for both. The name is shown only inside the teammate TUI (a `@alpha` rule above the prompt). The lead's pane title becomes the team description (`✳ Agent team alpha and beta`).
- **Setting needed**: Agent teams are off by default. `teammateMode` defaults to in-process. I set `"teammateMode": "tmux"` (project-local settings file honoured) plus `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`. Docs: `"auto"` also uses panes when the lead is *inside tmux*, which is always true for hmux; CLI flag `--teammate-mode tmux|auto|iterm2` (undocumented in `--help`). Not tested: `auto`, the flag, and the env var from the QA agent extra-flags setting (see "Could not verify").

## Q2. Environment of teammate panes

`ps eww` on the three claude processes (identical for lead and teammates except `TMUX_PANE`):
```
pid 37068 (lead)  HMUX_AGENT_ID=a4cec53 HMUX_APP_ID=com.hmux.app.qa HMUX_SOCKET=…/hmux-qa/hmux.sock TMUX=/private/tmp/tmux-501/hmux-qa,37067,0 TMUX_PANE=%0
pid 37982 (alpha) HMUX_AGENT_ID=a4cec53 HMUX_APP_ID=com.hmux.app.qa HMUX_SOCKET=…            TMUX=…,37067,0 TMUX_PANE=%1  CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1
pid 38178 (beta)  HMUX_AGENT_ID=a4cec53 …                                                        TMUX_PANE=%2  CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1
```
(`HMUX_SPOOL` too.) The hook-side env (from the logging hook running under a teammate) shows `CLAUDE_CODE_SESSION_ID=<teammate's own session>`, `CLAUDE_CODE_SESSION_ATTENDED=0`, and `CLAUDE_CODE_MESSAGING_SOCKET=/tmp/cc-socks/<teammate pid>.sock` (own socket). **`HMUX_AGENT_ID` is the lead's id** because the pane is created by tmux with the session environment. There is no env var naming the teammate; use the process args or `config.json`.

## Q3. Hooks per teammate

Raw hook log (my logger, fields trimmed). Pane is `$TMUX_PANE` in the hook's env:
```
12:17:04 SessionStart       %0 lead   session_id=8914c97b…
12:17:39 PreToolUse(Agent)  %0 lead   (spawn alpha)   12:17:40 PreToolUse(Agent) %0 (spawn beta)
12:17:39 SessionStart       %1 alpha  session_id=46b203da…  agent_type=general-purpose
12:17:40 SessionStart       %2 beta   session_id=52356acf…  agent_type=general-purpose
12:17:41 PreToolUse(Bash)   %1 alpha  session_id=46b203da…  agent_type=general-purpose
12:17:43 Stop               %1 alpha
12:17:43 TeammateIdle       %1 alpha  … "teammate_name":"alpha","team_name":"session-8914c97b"
12:17:44 PreToolUse(Write)  %2 beta   (then blocks on the lead's approval)
12:17:51 Notification       %0 LEAD   notification_type=permission_prompt message="Claude needs your permission"
12:19:03 Stop + TeammateIdle %2 beta   teammate_name=beta
12:19:06 PostToolUse(TaskStop) %0 lead   (lead stops alpha and beta)
12:19:06 SessionEnd         %1 alpha   12:19:06 SessionEnd %2 beta  reason=other
```
- **Distinct `session_id` per teammate**, and each hook process has its own `TMUX_PANE`. The lead's id is the team's `leadSessionId`; teammates' ids are not linked to the lead in payloads (only `--parent-session-id` on the process).
- Payload extras for teammate events: `agent_type: "general-purpose"`. Lead events lack `agent_type`. `TeammateIdle` payload: `{"session_id":…,"agent_type":"general-purpose","hook_event_name":"TeammateIdle","teammate_name":"alpha","team_name":"session-8914c97b"}`. No other hook carries a teammate name.
- Not seen: `PermissionRequest` (0 events), `TaskCreated`/`TaskCompleted` (the tiny task list was not used; teammates coordinated by messages), `SubagentStop`. `TeammateIdle` is **not parsed by `hmux_core::hook_event::parse_hook`** (it returns `None` for unknown events), and it only reaches hmux if the user-level hook is registered for it (the installed hmux hook set is SessionStart/UserPromptSubmit/PreToolUse/PostToolUse/PermissionRequest/Notification/Stop/SessionEnd).
- What hmux receives (`crates/hmux-hook/src/main.rs`): `HookMessage { agent_id, event, ts_ms }`. **No `TMUX_PANE`, no `session_id` (except inside `SessionStart`), no agent_type.** From the pane id alone hmux cannot tell the lead from a teammate today.

## Q4. Permission prompts

Relayed to the lead. Teammate beta's pane while waiting:
```
│ ✽ Waiting for team lead approval
│ ⏺ @beta   Tool: Write   Action: Write a file to the local filesystem.
│ Permission request sent to team "session-8914c97b" leader
```
Lead pane (`%0`) at the same moment:
```
 Create file · from the beta agent
 count.txt
  1 3
 Do you want to create count.txt?
 ❯ 1. Yes   2. Yes, and switch to accept edits …   3. No
```
Pressing Enter in `%0` approved it and beta's write went through. The hook that fires is `Notification(permission_prompt)` with the **lead's** `session_id`/pane, so hmux already shows "needs you" on the **lead**. The dialog says "from the beta agent", so the message text carries the teammate name; the hook `message` does not ("Claude needs your permission"). Docs say the same ("Teammate permission prompts appear in the lead session"). The spec's "if Claude routes teammate prompts through the lead" is the real behaviour, so the amber `!` belongs to the lead and hmux can only guess which teammate from the lead pane text or the teammate pane showing "Waiting for team lead approval".

## Q5. What hmux does today (QA window)

No crash, no duplicate agent, no extra tab (`hmux qa state` shows one agent `a4cec53` throughout, final status `idle`). But attribution is wrong in four ways (`events.log`):
1. **Status flaps.** Teammate hooks arrive with the lead's `HMUX_AGENT_ID`. E.g. while the lead was idle waiting, `12:17:44.979 hook a4cec53 ToolStarting { tool_name: "Write" }` → `idle → running` (that was beta's Write).
2. **Teammate SessionEnd idles the lead.** `12:19:06.529 hook a4cec53 SessionEnded { reason: "other" }` → `running → idle` while the lead was still running; it then flipped back (`12:19:06.573 idle → running`, `12:19:06.656 SessionEnded … running → idle`, `…675 idle → running`).
3. **Lead's `claude_session_id` is overwritten** by teammate SessionStarts (`SessionStart { claude_session_id: "46b203da…" }` then `"52356acf…"`).
4. **Context %/model/effort** shown for the lead come from the shared statusLine; the teammates' statusline calls (if the hmux statusline is on) also carry the lead's `HMUX_AGENT_ID`, so they would overwrite each other. Not exercised (statusline is off in QA).
The permission case worked: `needs_you` for the lead is correct.
Also: attaching the hmux terminal to the session now shows all three panes in one terminal, and the lead pane shrinks to 60 columns.

## Q6. Pane lifecycle

- Lead asks shutdown via `TaskStop` (tool_input `{"task_id":"alpha"}`, response `task_type":"in_process_teammate"` even for tmux backend). The teammates' `SessionEnd` fires and **the pane closes** (process exit; `remain-on-exit` is off in hmux's tmux conf). `list-panes` after the approval: `%1` gone first, `%2` gone ~12 s later (after `count.txt` approval and finish); the lead pane returned to `200x49` full width.
- `~/.claude/teams/session-8914c97b/config.json` after shutdown: only `team-lead` remains (`tmuxPaneId: "leader"`, `backendType: "in-process"`), `inboxes/*.json` emptied (`[]`). The tasks dir `~/.claude/tasks/session-8914c97b/` stays on disk (empty here).
- Detection options for hmux: (a) `list-panes -s -t <lead session> -F '#{pane_id} #{pane_pid} #{pane_dead}'` polling, (b) tmux hooks `after-split-window` / `pane-exited` / `after-kill-pane` (not tested, standard tmux 3.5 hooks, per-session via `set-hook -t`), (c) teammate `SessionEnd` hook (arrives, but attributed to the lead agent id, so needs pane/session id), (d) fsevents/kqueue watch of `config.json` (`members` shrinks, `isActive` toggles per teammate: alpha `false` when idle, beta `true` while working).

## Q7. Surprises and design-relevant facts

- **Team config on disk is the best source** (`~/.claude/teams/session-<first 8 of lead session id>/config.json`): full example (trimmed):
  ```json
  {"name":"session-8914c97b","leadAgentId":"team-lead@session-8914c97b","leadSessionId":"8914c97b-693a-41a1-8872-672f75721ebf",
   "leadProcess":{"pid":37068,…},
   "members":[
    {"agentId":"team-lead@…","name":"team-lead","agentType":"team-lead","tmuxPaneId":"leader","cwd":"…","backendType":"in-process"},
    {"agentId":"alpha@session-8914c97b","name":"alpha","color":"blue","tmuxPaneId":"%1","agentType":"general-purpose","model":"claude-sonnet-5-5","cwd":"…","backendType":"tmux","isActive":false},
    {"agentId":"beta@…","name":"beta","color":"green","tmuxPaneId":"%2",…,"backendType":"tmux","isActive":true}]}
  ```
  It maps **tmux pane id → teammate name**, gives colour (blue/green … usable for the tab dot), activity, and `leadSessionId`/`leadProcess.pid` for tying the team to an hmux agent (the lead pid equals the pane's `pane_pid` / child of the shell). Docs say not to edit it; reading it is fine. It is deleted when the lead session ends. The `pane_id` stays valid only while the pane lives (tmux ids are unique per server).
- **In-process mode also writes the same file** (older teams on disk have `tmuxPaneId: "in-process"`, `backendType: "in-process"`). Those teammates have no pane, so hmux can't show them as tabs; only tmux-backed ones.
- Mailboxes: `~/.claude/teams/<team>/inboxes/{name}.json` (messages; drained on read).
- Teammates are **separate OS processes with their own session ids and transcripts** (`~/.claude/projects/<proj>/<session>.jsonl`); the team name derives from the lead's session id, so it changes when the lead restarts/`/resume`s.
- The `SessionEnd` hook for a teammate can race the pane teardown (my logger missed the payload of one of the two SessionEnds, though hmux got both).
- Teammate permission mode: spawned `--permission-mode default` while the lead was Manual; docs say they inherit the lead's mode (so auto-mode leads give auto-mode teammates). The owner's default is `auto`, so prompts will be rarer than in this test.
- Teammate TUI shows "Waiting for team lead approval": a teammate blocked this way produces **no hook of its own** (no Notification from the teammate), only the lead's Notification.
- Nothing ran in a separate tmux session in this configuration. Docs: outside tmux, `"tmux"` mode would use a separate session ("View teammates" command); inside hmux's tmux this does not apply. iTerm2 mode is irrelevant here.

## Design implications (changes to the spec)

1. **Discovery: read the team config, not pane titles.** Watch `~/.claude/teams/*/config.json` for the lead's team: match `leadSessionId` (or `leadProcess.pid` == the agent's claude pid) to the hmux agent. `members[]` with `backendType == "tmux"` → teammate children `{name, color, pane_id: tmuxPaneId, agentType, model, isActive}`. Cross-check against `tmux list-panes -s -t <agent session>` (pane exists). Pane title is useless (`✳ general-purpose`). Fallback when the file is unreadable: `ps` args `--agent-name/--team-name/--parent-session-id` of the pane's process.
2. **Attribution: hook must send pane and session.** Extend `HookMessage`/the hook to include `TMUX_PANE` and the payload `session_id` (all events, not just SessionStart) and `agent_type`; add `teammate_name`/`team_name` when present. hmux then routes: event pane == lead pane → lead; pane in a teammate's `pane_id` → teammate child; unknown pane + `agent_type` set → provisional teammate (pane not yet in config). Spec text "the hook adds `TMUX_PANE` and `session_id`" is confirmed necessary: `HMUX_AGENT_ID` is the **lead's** for all teammates, so it cannot be the identity.
3. **Fix today's lead mis-attribution first (small, independent of the tray UI):** ignore `SessionStart`/`SessionEnd` and tool/stop events from a pane ≠ the agent's own pane for the *lead's* status, or at minimum do not let teammate `SessionEnd`/`SessionStart` touch the lead's status/`claude_session_id`. Otherwise the lead shows running/idle incorrectly the moment a team starts. The lead's own pane is known (`TMUX_PANE` at launch = first pane of the agent's session, `%0`).
4. **Permission/needs-you stays on the lead.** The hook `Notification(permission_prompt)` comes from the lead's session. To point at the teammate, parse the lead pane screen ("… · from the <name> agent") or check which teammate pane shows "Waiting for team lead approval" (capture-pane), or use `isActive` plus idle info. Treat teammate attribution of the amber `!` as best-effort; always set it on the lead tab.
5. **Store fields:** `Agent { parent_id: Option<AgentId>, pane_id: Option<String> (e.g. "%1"), team_name, member_name, color, kind: Teammate }`. Teammates are children without their own tmux session (same session as the lead). Also store the lead `leadSessionId`.
6. **Lifecycle:** drop the teammate child when the pane id disappears from `list-panes` *or* the member leaves `members` (poll on the config watcher plus a tmux `pane-exited`/`after-kill-pane` hook, or poll on the existing capture tick). Show ✓ when `TeammateIdle` (payload `teammate_name`) is seen, or `isActive:false` with a finished last message. Add `TeammateIdle` to `parse_hook` and to the registered hook events (prod installer) if we want the ✓ immediately; otherwise `isActive` in the config is enough.
7. **Viewing a teammate:** since the pane lives in the lead's window, "view teammate X" = `select-pane -t %N` + `resize-pane -Z` (zoom) in the lead's window, or a linked/second window on the same session. The lead's pane is shrunk to 60 columns while teammates exist, so zoom/relayout (or `select-layout` + hmux's size) is needed to avoid a squashed lead. Zoom hides the other panes from the lead's own pane view, so hmux must track which pane is focused; attaching to the session shows the tmux client's active pane. Typing goes to the active pane, so the focus change is itself the "send keys to teammate" mechanism.
8. **Settings to surface:** hmux must make sure teammates are tmux panes. Needs `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` and `teammateMode` `auto|tmux`. Do not edit `~/.claude/settings.json`; options: a Settings toggle in hmux that appends `--teammate-mode tmux` plus env `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1` to the agent launch (we already control launch args/env), or a note telling the owner to set it.
9. **Environment hygiene:** scrub `CLAUDE_*`/`ANTHROPIC_*` from the env the app passes to the tmux server when launched from inside a Claude session (QA/dev launches by agents inherit them; found here).
10. **Spec's wording to change:** "Teammates are discovered from tmux (`list-panes` / `after-split-window` hook)": discoverable from tmux for existence, but the **name** needs `config.json` (or process args). "Notifications come from the teammate" becomes "from the lead, labelled best-effort with the teammate".

## What I could not verify / not covered

- `teammateMode: "auto"` and the `--teammate-mode` flag were not tried; only `"tmux"` via project `settings.local.json`. I did not test the default (in-process) fallback or what happens without `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS`.
- A lead in auto mode (the owner's default): prompts probably never relay; not tested.
- tmux hooks (`after-split-window`, `pane-exited`) were not exercised; they are standard tmux, claimed from tmux docs, not seen working here.
- Teammate pane being **killed by the owner** (not graceful shutdown), a crashed teammate, or a lead restart/`/resume` with an existing team: not tested.
- `TaskCreated`/`TaskCompleted`/`SubagentStop` hooks did not fire in this tiny run (no tasks created).
- Statusline/usage/context-percent flow for teammates (hmux statusline is off in QA).
- How the hmux terminal view behaves while the session has 3 panes (rendering, scroll, size negotiation): I only inspected via tmux, I took no screenshot of the QA window.
- Whether `tmuxPaneId` is reliably written for every backend; only `tmux` and `in-process` seen (plus legacy in-process teams on disk).
- Only 2 teammates, ~2 minutes, one model (Sonnet 5.5).

## Verification after fix (commit 746d04f, 2026-11-30)

Re-ran the same 2-teammate team (alpha: `ls`, beta: Write a file; Manual mode; QA flavour, debug build from `scripts/build-qa.sh`, relaunched with `CLAUDE*`/`ANTHROPIC*` unset). Prod and Dev untouched, `~/.claude/settings.json` not edited.

**Setup.** `~/.claude/settings.json` hooks all point at the prod binary `/Applications/hmux.app/Contents/MacOS/hmux-hook`, which does not send `pane`, and QA has no hook installer of its own. So the throwaway project's `.claude/settings.local.json` got a second hook set calling `target/debug/hmux-hook` (SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Notification, Stop, SessionEnd), plus `teammateMode: tmux` and the agent-teams env var.

**Run 1: prod + debug hooks both firing.** Every event reached hmux twice (the pane-less prod copy, then the debug copy). Only the debug copy was filtered (`hook for ae11ae6 from teammate pane %1 (lead pane %0) ignored`). The unfiltered prod copy still did the old damage: teammate SessionStart changed the lead `running -> idle`, a teammate Write flipped `done -> running`, and `claude_session_id` ended up as beta's session id (a later `restart-agent` then `--resume`d beta's session). So until the installed prod hook sends `pane`, the fix has no effect for real use.

**Run 2: isolating the new hook.** The project settings `env` blanks `HMUX_AGENT_ID` (the prod hook then exits at once) and each debug hook command sets `HMUX_AGENT_ID=<lead id>` itself. New lead agent, same prompt. Evidence from `events.log`:
- `lead_pane` recorded: `%0` in `store.json`.
- 25+ lines `hook … from teammate pane %1|%2 (lead pane %0) ignored`: teammate SessionStart (x2), PreToolUse/PostToolUse (Bash, Write, ToolSearch, SendMessage), Stop (x4), SessionEnd (x2, `reason: other`).
- No status flapping from teammates: after the lead's own `Stopped` (`running -> done`) the teammate `ToolStarting Bash/Write` events produced no `transition` line. The two teammate `SessionEnded` produced no transition either (the lead stayed `done`).
- `claude_session_id` in `store.json` = `410584cf…` = the lead's session (matches the `~/.claude/teams/session-410584cf` team name), never a teammate's.
- Permission: lead pane showed "Create file · from the beta agent"; `Notification(permission_prompt)` from `%0` gave `done -> needs_you`, banner "Needs permission". After Enter in `%0` it went `needs_you -> running` on the lead's own next hook. PASS.

**Still unfiltered.**
- The prod-installed hook (no `pane`) until the app/hook is rebuilt and reinstalled: unfiltered, same bugs as before the fix.
- A new lead-pane Notification `worker_permission_prompt` ("beta needs permission for Write", fired from `%0` just before the real `permission_prompt`). It is parsed as `Other("worker_permission_prompt")` and caused no transition, so harmless today, but it is a ready-made teammate-name signal for the "which teammate needs me" label.
- Lead's own events during teammate activity are, correctly, not filtered. Hooks without `TMUX_PANE` (pane `None`) are not filtered by design.
- Not verified: statusline (context/model) updates from teammates (statusline off in QA).

Cleanup: QA quit via driver, `hmux-qa` tmux server killed, temp project, its `~/.claude/projects` transcripts, and the new `~/.claude/tasks/session-*` dirs removed; the throwaway workspace was dropped from the QA `store.json`. (The spike's own workspace `spike` is left in the QA store.)

## Verification of the tray UI (d181e74, 2026-11-30)

Real 2-teammate team in the QA flavour with the new Settings toggle on (`claude --teammate-mode tmux` launch confirmed): tray, click-to-zoom with typing, ⌥⌘←/→, collapse persistence across relaunch, teardown and lead status/needs_you all behaved as designed. Details, setup (project-local hook with the tmux-derived agent id, blank `HMUX_AGENT_ID`) and observations: `docs/qa/2026-11-30-agent-teams-qa-report.md`.
