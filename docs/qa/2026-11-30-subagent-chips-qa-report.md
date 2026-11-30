# QA report: subagent chips (2026-11-30)

Target: hmux QA, debug build of master 5bbf7eb (`scripts/build-qa.sh`, launched with `CLAUDE*`/`ANTHROPIC*` unset), driven with `target/debug/hmux-cli qa …`, tmux `-L hmux-qa`, a 1 s DOM sampler (chips, badge, status, QA app CPU) and read-only `screencapture -l`. One real Claude run (Sonnet 5.5, auto mode), two background subagents.

## Setup
Throwaway project `/private/tmp/hmux-subqa-proj.aiJM` with project-local `.claude/settings.local.json`: `target/debug/hmux-hook` registered for SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, PermissionRequest, Notification, Stop, SessionEnd, SubagentStart, SubagentStop (agent id derived from the tmux session name), `env.HMUX_AGENT_ID=""` (blanks the prod hook so no duplicate events), and a second raw-stdin logging hook. Trust dialog accepted by hand (O-22).
Run 1 was wasted: `~/.claude/settings.json` has `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`, so two **named** agents became tmux teammates and no Subagent hooks fired (O-23). Run 2 set the project env to `…TEAMS=0` and launched unnamed agents ("List repo files" about 4 s, "Slow counter" about 45 s). Raw payloads are in the research doc, Verification section.

## Results
| Case | Result | Evidence |
|---|---|---|
| (a) chips within ~3 s, Claude's descriptions as labels, running timer | PARTIAL | SubagentStart 13:45:04.96, chips in the DOM at 13:45:07 (2 s rule + tick), labels "List repo files" / "Slow counter". Timer shows but **freezes** (B-7) |
| (b) lead idle + "◯ N" badge, no status flap on subagent tool calls | PASS | badge "◯ 2" then "◯ 1"; events.log: every subagent Pre/PostToolUse and SubagentStop logged "not the lead's", no transition. Lead shows **Done** (not Idle) after its own Stop, Idle once viewed (O-27) |
| (c) done chip stays, clears on the lead's next own prompt/tool | PASS | "List repo files [done]" stayed; last chip "Slow counter [done]" stayed until I typed a prompt, cleared at the next sample. See O-26 |
| (d) click opens read-only panel with live rows, no input | PASS | rows prompt, tool, then result, handback appended live; meta flips running to finished; 0 inputs/textareas |
| (d) "Message via lead" returns to lead and types prefix (no Enter) | FAIL (B-6) | error "Could not type into the lead: pane a282be1 not attached"; pane prompt empty, reproduced twice |
| (e) panel closes when the lead tab is clicked | PASS | `.sub-body` gone, terminal pane back |
| (f) console errors, ugliness, CPU | PARTIAL | QA app CPU 0.0-2.3 % while polling and with the panel open; no console access via the driver (UNTESTED); see B-7, O-24..O-26 |
Not tested: overflow (+N), killed subagent liveness (120 s), nested agents, permission inside a subagent (E3), foreground agents (E1 foreground variant), screenshots of the terminal (window not frontmost shows blank terminal, O-21; the chips/panel screenshots are fine).

## Bugs
- **B-6 Major** "Message via lead" never types. Repro: lead with a chip, click chip, click "Message via lead". Expected: `Tell the "<label>" agent: ` typed in the lead prompt, no Enter. Actual: red error banner "Could not type into the lead: pane <id> not attached", nothing typed, panel closes. Cause (code reading): the terminal pane is unmounted while the panel is open (`@if (openSubFor(a))` replaces `hmx-terminal-pane`), so `writePane` finds the pane detached (events.log shows `detach` when the panel opens). Fix idea: close the panel and wait for re-attach before `writePane`, or write via tmux send-keys. Frequency 2/2. Plan decision 3 is unmet until fixed. The error banner also lingers.
- **B-7 Minor** Chip timer freezes while the lead is not running. `app.component.ts` ticks `now` only when an agent has `status === 'running'`; with the lead Done/Idle and subagents running, the chip stays at e.g. `0:05` for 40 s (sampler: constant from 13:45:10 to the end; tab title and aria say running). Frequency: always when lead idle. Fix: also tick while any chip is running.

## Observations
- **O-23** With the owner's global `CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS=1`, background agents launched with a `name` become teammates (panes), not subagents, and fire no SubagentStart/Stop. Chips therefore only cover unnamed agents; the tray shows them as teammates instead. Worth documenting.
- **O-24** Panel shows a second "prompt" row that is Claude's injected `<system-reminder>` block (noise).
- **O-25** Every lead turn end while subagents run posts a "Finished" banner with sound ("Both launched. Waiting.", "First agent done…", "done"): three banners for one job.
- **O-26** Subagent completion wakes the lead with a synthetic UserPromptSubmit, which counts as the lead's "own" prompt: the first done chip vanished when the second agent finished (about 40 s), not on something the owner did. Probably acceptable; confirm intent.
- **O-27** Lead status while subagents run is "Done" (its own Stop) until the owner views it, then "Idle"; decision 2 says idle.
- **O-28** `SubagentStop` has no `last_assistant_message`, so chip tooltip `last_message` is empty in practice.

## Cleanup done
QA quit via driver; `tmux -L hmux-qa` server killed (no process left); removed `/private/tmp/hmux-subqa-proj.aiJM`, `~/.claude/projects/-private-tmp-hmux-subqa-proj-aiJM` (transcripts), `~/.claude/teams/session-55fba114`, `~/.claude/tasks/session-55fba114`; dropped workspace `subqa` from the QA `store.json`. Scratch logs and screenshots stay in the scratchpad. Prod, Dev, `~/.claude/settings.json` and source untouched.
