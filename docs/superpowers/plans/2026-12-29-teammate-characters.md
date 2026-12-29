# Teammate Characters Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give every teammate a one-colour pixel character for its job, in the sidebar and in the lead's chat, where a line marks joins and messages and a party under the message box shows the whole team.

**Architecture:** The backend stores a job per teammate and sends it with the agent; the UI falls back to matching the name. Chat lines are built in `transcript-view.ts` from tool calls and notes that already exist, with the backend carrying a little more in both. The party is a new component fed by `SubagentNames`, which already receives the team.

**Tech Stack:** Rust (hmux-core, hmux-runtime, hmux-hook, src-tauri), Angular 22 signals, Vitest through `ng test`.

**Spec:** `docs/superpowers/specs/2026-12-29-teammate-characters-design.md`. Mocks: `docs/design/teammate-icons-minimal-mock.html` (C1), `docs/design/teammate-lead-chat-mock.html` (option 2).

## Global Constraints

- Read `docs/design/DESIGN.md` before UI work. Theme tokens only, no raw hex in components; the theme lint in `npm test` checks this.
- The eight jobs, spelled `frontend backend tests docs security devops design data`; the owner may also pick `plain`. No job: the plain head in `--text-2`.
- Characters are 20px in lists and lines. Hues reach 3:1 on `--sidebar-bg` and `--pane-bg` in all fifteen themes.
- Agent teams stays off by default. Teammates' lifetime does not change. Plain subagents, their burner counts and reviewers do not change.
- Component styles have a ~7 kB budget and `chat-pane.component.ts` is at it.
- Motion is off under `prefers-reduced-motion`.
- Conversation and note text is never logged.
- Saved state from before this change must load.
- Work in `.worktrees/teammate-characters`, branch `feat/teammate-characters`. Run one build or test run at a time, only the relevant tests until Task 8.
- Never start or quit the owner's hmux app, and do not run `scripts/e2e-phase1.sh`.

## Review Focus

1. A tool result that merely contains `<hmux-note>` (Claude reading hmux's own source) must not produce chat lines or lose text: only results of `mcp__hmux__*` tools are split (Task 3).
2. A plain subagent with the same name as nobody on the team: `message_agent` and `stop_agent` on it stay tool rows (Task 6).
3. A teammate renamed or removed after the message: the line still shows, with a character (Task 6).
4. A needs-you teammate in a narrow window or a team of ten: never hidden behind "+N" (Task 7).
5. A remote running an older hmux sends no `teammate` or `job`: the sidebar still shows characters, by name, and × still closes the tab (Tasks 2 and 5).

---

### Task 1: A job for each teammate (backend)

**Files:**
- Create: `crates/hmux-core/src/job.rs` (register in `lib.rs`)
- Modify: `crates/hmux-core/src/store.rs` (`AcpAgentInfo`), `crates/hmux-hook/src/mcp.rs` (`tools_for`), `crates/hmux-runtime/src/acp_runtime/{mcp,subagents}.rs`, `crates/hmux-runtime/src/dto.rs`, `crates/hmux-runtime/src/api/{mod,acp,tests}.rs`, `src-tauri/src/{commands,lib}.rs`
- Test: in the same files' test modules and `crates/hmux-runtime/src/acp_runtime/tests.rs`

**Interfaces:**
- Produces:
  - `enum Job { Frontend, Backend, Tests, Docs, Security, Devops, Design, Data, Plain }`, serde lowercase; `Job::parse_spawn(&str) -> Option<Job>` (the eight only, trimmed, any case).
  - `AcpAgentInfo { job: Option<Job>, owner_job: Option<Job> }`, both `default` and skipped when `None`; `AcpAgentInfo::shown_job(&self) -> Option<Job>` = `owner_job.or(job)`.
  - `SpawnOpts.job: Option<Job>`.
  - `AgentDto.teammate: bool` (skipped when false) and `AgentDto.job: Option<Job>` (skipped when `None`), JSON `teammate`, `job`.
  - API and Tauri command `set_agent_job { agentId, job }` returning the `AgentDto`; `job: null` clears the owner's choice. It emits `agent-updated`, as `rename_agent` does, and the lead's subagents-changed event.

- [ ] **Step 1: Write the failing tests**

- `job.rs`: `parse_spawn(" DevOps ") == Some(Devops)`; `parse_spawn("plain")`, `("wizard")`, `("")` are `None`.
- `store.rs`: an `AcpAgentInfo` JSON without the fields loads with both `None` and serialises without them; `shown_job` prefers `owner_job`, including `Plain`.
- `hmux-hook/mcp.rs`: `spawn_agent` has a `job` property with `enum` equal to the eight in the order above with the `teams` feature, and none without it.
- `acp_runtime/tests.rs`: spawning with `teammate: true, job: "tests"` stores `Some(Tests)`; `job: "wizard"` spawns with `None`; `job: "tests"` without `teammate` stores `None`.
- `api/tests.rs`: `set_agent_job` with `"docs"` gives `job == Docs` in the returned DTO, then `null` gives the lead's job back; on an agent that is not a teammate it errors.

- [ ] **Step 2: Run them, see them fail**

Run: `cargo test -p hmux-core job; cargo test -p hmux-hook spawn; cargo test -p hmux-runtime job`
Expected: FAIL (unresolved names)

- [ ] **Step 3: Implement**

`job` property description, exactly: `"With teammate=true: the teammate's main job, shown as its character. Leave it out if none fits."` Add to the teams text of `spawn_description`: `" Give each teammate its job."` The MCP handler passes `job` only when `teammate` is true.

- [ ] **Step 4: Run the tests again.** Same commands. Expected: PASS

- [ ] **Step 5: Commit** `feat(teams): a teammate has a job the owner can change`

### Task 2: Closing a teammate is remembered

**Files:**
- Modify: `crates/hmux-runtime/src/acp_runtime/subagents.rs`, `crates/hmux-runtime/src/api/{mod,workspaces,tests}.rs`, `src-tauri/src/{commands,lib}.rs`, `ui/src/app/{api.service,mock-api,app.component}.ts`
- Test: `crates/hmux-runtime/src/acp_runtime/tests.rs`, `ui/src/app/app.component.spec.ts`

**Interfaces:**
- Produces: API and Tauri command `close_teammate { agentId }`: everything `stop_agent` does, then `ended = true` in the store and subagents-changed for its lead. `ApiService.closeTeammate(agentId): Promise<void>`.

`stop_agent` itself stays as it is: Stop in a teammate's ⋯ menu keeps its tab. `prompt_from` already clears `ended` when the lead or owner speaks to it (`queue.rs:76`); a peer's message to a closed teammate is refused with "ask the lead", as after the lead's `stop_agent`.

- [ ] **Step 1: Write the failing tests**

- Rust `closed_teammate_stays_ended_until_spoken_to`: close → `subagents(lead)[0].ended` is true, also after the store is loaded again; `message_subagent` → false.
- Rust: `close_teammate` on a plain subagent or a lead errors and stops nothing.
- UI: × on a teammate tab calls `closeTeammate`, the tab becomes a chip; the first listing after a relaunch with `ended: true` gives a chip, no tab; a later listing with `ended: false` gives a tab.
- UI: when `closeTeammate` rejects (an older remote), `stopAgent` is called.

- [ ] **Step 2: Run, see them fail.** `cargo test -p hmux-runtime closed_teammate` and `cd ui && npx ng test --include='**/app.component.spec.ts'`

- [ ] **Step 3: Implement.** Set `ended` under the tabs lock, as `stop_member` does, so a prompt arriving at that moment still wins. `closeSubTab` in `app.component.ts` calls the new method.

- [ ] **Step 4: Run the tests again.** Expected: PASS

- [ ] **Step 5: Commit** `fix(teams): a closed teammate stays closed after a relaunch`

### Task 3: What the chat needs from the backend

**Files:**
- Modify: `crates/hmux-core/src/notes_model.rs`, `crates/hmux-runtime/src/acp_runtime/{notes,subagents,blocks}.rs`, `crates/hmux-runtime/src/subagent_transcript.rs` (`arg_summary`)
- Test: the same files' test modules and `acp_runtime/tests.rs`

**Interfaces (Task 6 parses exactly these):**
- `NoteKind::MateAnswered { from, text }` renders `[Teammate "x" answered: …]`; `NoteKind::MateFailed { from, text }` renders `[Teammate "x" did not finish: …]`.
- `arg_summary` for `mcp__hmux__` tools, each clipped to `ASK_MAX`:
  - `spawn_agent` with `teammate: true` → `teammate\n{name}\n{job}\n{prompt}`, with empty lines for a missing name or job. Without it: as today.
  - `message_agent` → `{agent}\n{text}`; `team_message` → `{to}\n{text}`.
  - `stop_agent` → `{agent}`.
- A finished `mcp__hmux__*` call whose result holds note markers gives a `ToolResult` block without them, followed by one `Note` block per marker, live and on replay.

- [ ] **Step 1: Write the failing tests**

- `notes.rs`: both renderings, with the marker escape and clip the other notes have.
- `acp_runtime/tests.rs`: a teammate's lead-started turn wakes the lead with `[Teammate "alpha" answered: …]`, a failed one with `did not finish`; one the owner started still queues `SubReplied`; a plain subagent's lead-started turn still reads `[Subagent "…" replied: …]`.
- `subagent_transcript.rs`: one assertion per `arg_summary` row above, plus a spawn without `teammate`.
- `blocks.rs`:
  - an `mcp__hmux__team_tasks` result `list\n\n<hmux-note>[Teammate "a" says: hi]</hmux-note>` → kinds `tool_use, tool_result, note`; the result text is `list`.
  - the same text from `Bash` → `tool_use, tool_result`, text unchanged.
  - a second `completed` update for the call adds no second note.
  - a marker past `MAX_TEXT` characters of result still becomes a note (split before clipping).

- [ ] **Step 2: Run, see them fail.** `cargo test -p hmux-runtime`, filtered to the new names

- [ ] **Step 3: Implement.** Choose the variant in `route_to_lead`: the `Mate…` ones when the sender is a teammate and `origin == Origin::Lead`. Those always go out as rendered wakes or tool results, so the new variants are never saved in `pending_notes` and an older hmux can still read the store. Report the new blocks' first index as changed, so the UI refreshes from there.

- [ ] **Step 4: Run** `cargo test -p hmux-runtime acp_runtime` and `cargo test -p hmux-runtime subagent_transcript`. Expected: PASS. Existing tests that pin a teammate's `[Subagent "…" replied` for a lead-started turn change to the new words; no others may change.

- [ ] **Step 5: Commit** `feat(teams): the chat can tell what a teammate told its lead`

### Task 4: The character

**Files:**
- Create: `ui/src/app/mate/job.ts`, `ui/src/app/mate/mate-icon.component.ts`, and a spec for each
- Modify: `ui/src/styles.css`, `scripts/check-themes.mjs`, `scripts/check-themes.test.mjs`, `ui/src/app/api.service.ts` (`AgentDto.teammate?: boolean`, `AgentDto.job?: Job`)

**Interfaces:**
- Produces:
  - `type Job = 'frontend'|'backend'|'tests'|'docs'|'security'|'devops'|'design'|'data'|'plain'`; `JOBS: readonly { job: Job; label: string }[]` in that order, labels `Frontend Backend Tests Docs Security DevOps Design Data Plain`.
  - `jobFromName(name: string): Job`, `jobOf(a: { name: string; job?: Job | null }): Job` (`a.job ?? jobFromName(a.name)`).
  - `GRIDS: Record<Job, readonly string[]>`, ten strings of ten, `#` filled.
  - `<hmx-mate-icon [job] [size]=20 [dot]="MateDot | null">`, `type MateDot = 'running'|'idle'|'needs_you'|'stopped'`. `aria-hidden`; the name beside it speaks. The dot uses `--icon-cut` as `hmx-agent-icon` does.

- [ ] **Step 1: Write the failing tests**

- `jobFromName`: `api-tests`→`tests` and `ui tests`→`tests` (a tests word wins), `api docs`→`backend` (else the first match), `ui`→`frontend`, `QA`→`tests`, `docs writer`→`docs`, `CI`→`devops`, `auth`→`security`, `UX`→`design`, `sql`→`data`, `guide`→`plain` (no match inside a word: "ui" is in "guide"), `alpha`→`plain`. camelCase splits: `frontendDev`→`frontend`.
- Every grid is 10×10; the icon draws one `rect` per run, with `shape-rendering="crispEdges"`; `[dot]="null"` draws no dot.
- `check-themes.test.mjs`: a theme whose mixed hue is under 3:1 on `--sidebar-bg` is reported by name.

- [ ] **Step 2: Run, see them fail.** `cd ui && npx ng test --include='**/mate/*.spec.ts'` and `node --test scripts/check-themes.test.mjs`

- [ ] **Step 3: Implement**

- Word list (whole words after splitting on non-letters and camelCase):
  - frontend: frontend front ui web css angular react
  - backend: backend back api server daemon rust
  - tests: tests test testing tester qa e2e
  - docs: docs doc documentation writer readme
  - security: security auth audit
  - devops: devops ops ci deploy release infra build
  - design: design designer ux
  - data: data db database sql analytics
- A tests word anywhere wins; otherwise the first word that matches.
- Grids: the `P` table in the minimal mock, copied as is. `plain` is `head` with four empty rows above.
- Tokens in `:root`, the same in every theme (add to `SAME_EVERYWHERE`): `--job-frontend: #5b9dff; --job-backend: #a78bfa; --job-tests: #3fbf9b; --job-docs: #d9a441; --job-security: #e0709a; --job-devops: #e8824f; --job-design: #c77ae0; --job-data: #58b8d8`. The icon fills with `color-mix(in srgb, var(--job-x) var(--ident-strength), var(--text))`; `plain` with `var(--text-2)`.
- `check-themes.mjs` does the same mix per theme and requires 3:1 on both grounds. Where a theme fails, override that token in its block; do not lower the bar.

- [ ] **Step 4: Run the tests again,** plus `node scripts/check-themes.mjs`. Expected: PASS, no errors

- [ ] **Step 5: Commit** `feat(ui): pixel characters for teammates' jobs`

### Task 5: Sidebar, Overview and menus

**Files:**
- Modify: `ui/src/app/side-tab.component.ts`, `side-tab.testing.ts`, `agent-icon.component.ts`, `app.component.{html,ts,css}`, `overview/overview-rail.component.ts`, `agent-menu.service.ts`, `api.service.ts`, `mock-api.ts`, `acp-subagents.ts`, `team-tray.ts`
- Test: their specs

**Interfaces:**
- Consumes: `hmx-mate-icon`, `jobOf`, `JOBS`, command `set_agent_job`.
- Produces: `ApiService.setAgentJob(agentId: string, job: Job | null): Promise<AgentDto>`; `mateDot(status: string): MateDot` in `mate/job.ts` (`needs_you`, `running` and `stopped` as they are, everything else `idle`).

- [ ] **Step 1: Write the failing tests**

- Side tab: `under` without `reviewOf` shows `hmx-mate-icon` with the agent's job and no `.mate-dot`, also when `teammate` is absent; `under` with `reviewOf` keeps `.mate-dot`; a terminal team's `mate` gets a character from its name.
- On the rail a teammate is visible, a reviewer is not; a teammate that needs you shows the `!` pill there.
- `hmx-agent-icon` draws the character for `teammate: true` and keeps the Claude mark otherwise; `still` gives no dot.
- Overview's rail lists teammates under their lead and leaves reviewers out.
- Agent menu: `jobMenuEntries(agent)` is null unless `agent.teammate`; else the nine of `JOBS`, with `jobOf(agent)` checked. Picking one calls `setAgentJob`.
- A closed teammate's chip has the character at 55% opacity and no dot.

- [ ] **Step 2: Run, see them fail.** `ng test --include` for the specs above

- [ ] **Step 3: Implement.** The Character submenu goes in `AgentMenuService.show` the way Model does, after Restart, with its items closed after the popup. Teammate rows are 36px high on the rail and get its hover label (`railState`) like any tab. Remove `subColor`, `memberColor`, both `mateColor`s, `TabHost.mateColor` and their tests; reviewers' dot falls back to `--icon-dim`, as it does today.

- [ ] **Step 4: Run the tests again.** Expected: PASS

- [ ] **Step 5: Commit** `feat(ui): teammates wear their character in the sidebar`

### Task 6: Lines in the lead's chat

**Files:**
- Create: `ui/src/app/mate/mate-line.component.ts` and its spec
- Modify: `ui/src/app/transcript-view.ts`, `transcript-blocks.component.ts`, `transcript-find.ts` (opened text is findable, as for `hmx-agent-line`), `chat-pane.component.ts`
- Test: `transcript-view.spec.ts`, `transcript-blocks.component.spec.ts`

**Interfaces:**
- Consumes: the argument and note formats of Task 3; `AgentDto.teammate`, `jobOf`.
- Produces: `interface MateItem { type: 'mate'; how: 'joined'|'to'|'from'|'failed'|'left'; members: { id: string | null; name: string; job: Job | null; text: string }[] }`, part of `Item`; `buildView(blocks, ends?, team?: readonly AgentDto[])`, where `team` is the lead's current teammates.

- [ ] **Step 1: Write the failing tests in `transcript-view.spec.ts`**

- Three teammate spawns in a row, thinking between them allowed → one `joined` item with three members, each with its brief; text between them → two items.
- A spawn's name comes from its result (`Started teammate "Tests 2" (id a1)`) once there is one, else from its argument.
- A failed spawn, message or stop is a tool call in a group, with its error.
- `message_agent` and `team_message` to a teammate, by name (any case) or id → `to`. To a plain subagent → a call whose `arg` is the name only.
- `stop_agent` on a teammate → `left`; on a plain subagent → a call.
- Notes: `says` and `answered` → `from`; `did not finish` → `failed`; `[Teammate "a" told "b": …]`, `[Subagent "a" replied: …]` and `[The user told subagent …]` → nothing. Text with `]` and newlines is kept whole.
- A teammate known only from this conversation's spawn call (since removed) still gives lines, with the job it was started with.
- `wait_agent`, `team_tasks`, `task_add`, `team_roster` and `close_agent` stay calls.

Component test: the words are `Messaged ⟨⟩ X`, `Message from ⟨⟩ X`, `⟨⟩ X did not finish`, `⟨⟩ X left`, `⟨⟩ X ⟨⟩ Y joined`; a click opens the text, with each brief under its name for `joined`; `left` is not a button; the icon has no status dot.

- [ ] **Step 2: Run, see them fail.** `ng test --include='**/transcript-*.spec.ts' --include='**/mate/*.spec.ts'`

- [ ] **Step 3: Implement.** A teammate is any name or id in `team`, or from a successful teammate spawn in `blocks`. The icon's job: the live agent's `jobOf`, else the member's `job`, else its name's. Long lines cut the name, not the words; a `joined` line wraps. Style as `hmx-agent-line` (12px, `--text-3`, centred, `--wash-5` box), names 14px apart.

- [ ] **Step 4: Run the tests again.** Expected: PASS, with every existing `ask_agent` test unchanged

- [ ] **Step 5: Commit** `feat(ui): joins and messages of teammates show in the lead's chat`

### Task 7: The party

**Files:**
- Create: `ui/src/app/mate/party.component.ts` and its spec
- Modify: `ui/src/app/subagent-names.service.ts`, `chat-pane.component.ts` (`.foot`, `.sub-head`), `app.component.ts`
- Test: `subagent-names.service.spec.ts`, `chat-pane.component.spec.ts`, `app.component.spec.ts`

**Interfaces:**
- Consumes: `AcpSubagentDto[]` as given to `SubagentNames.update`.
- Produces:
  - `interface PartyMember { id: string; name: string; job: Job; dot: MateDot }`
  - `SubagentNames.party(leadId): PartyMember[]`: teammates that are not `ended`, in listing order. `names()` and `working()` do not change.
  - `SubagentNames.openMate(id: string)` and `mateToOpen: Signal<string | null>`, cleared with `mateOpened()`.
  - `<hmx-party [members] [room] (open)>`; pure `partyFit(widths: number[], room: number): boolean` (names shown or not) and `partyShown(members): { shown: PartyMember[]; more: PartyMember[] }`.

- [ ] **Step 1: Write the failing tests**

- Service: ended teammates and plain subagents are not in the party; `needsYou` → `needs_you`, `running` → `running`, `crashed`/`not_logged_in`/`claude_not_installed` → `stopped`, else `idle`; `names()` still leaves teammates out.
- `partyShown`: eight → all, no "+N"; ten → the first eight and "+2"; ten with the tenth `needs_you` → it is shown in place of the last quiet one, order kept.
- `partyFit`: all names or none.
- Component: a button per member with `aria-label` "Tests, needs you" and the same `title`; an amber `!` after the name only for needs-you, and it stays when names are hidden; "+N" opens an `.hmx-pop` list.
- Chat pane: the party sits after the status and before `hmx-subagent-names`; it shows on an idle lead; a teammate's own chat has none, and its `.sub-head` starts with its character.
- App: `openMate` selects the teammate's tab; with Overview open it shows it there and Overview stays.

- [ ] **Step 2: Run, see them fail.** `ng test --include` for the specs above

- [ ] **Step 3: Implement.** Measure with a `ResizeObserver`, reusing `naturalWidth` from `subagent-names.component.ts`. `room` is the line's width less the status, the hint and, when there are subagent names, 34px for their "+N". 16px between members; names 12px sans, `--text-2`, `--text` for one that needs you, at most 120px wide.

- [ ] **Step 4: Run the tests again.** Expected: PASS

- [ ] **Step 5: Commit** `feat(ui): the team stands under the lead's message box`

### Task 8: Design system, full suite, a look at the real thing

**Files:**
- Modify: `docs/design/DESIGN.md`, `docs/qa/QA.md`, `ui/src/app/mock-api.ts` (a lead with four teammates, one asking, one with no job)

- [ ] **Step 1: DESIGN.md.** Add patterns **Teammate character** and **Party** in the document's style, naming both mocks. "Neutral first" lists teammate characters beside file icons. In **Team tray**, **Sidebar groups** and **Messages between agents**, replace what is no longer true.

- [ ] **Step 2: QA.md.** Add a case beside 12.1: a real two-teammate team, lines, party, × and relaunch, Character menu.

- [ ] **Step 3: Look at it.** Run the `ui-mock` server and compare with both mocks at 1280×800 and 375×812, dark and light, sidebar open and collapsed, Overview open and collapsed. Fix differences.

- [ ] **Step 4: Full suites, one at a time**

Run: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --exclude hmux-daemon`, `cargo test -p hmux-daemon --features dev`, `cargo test -p hmux-daemon --features qa`, `cd ui && npm test -- --watch=false`, `npm run build`
Expected: all pass, no style budget error. In a worktree the daemon's e2e needs real sidecars; run `--test e2e` on its own if it fails in the whole run.

- [ ] **Step 5: Commit** `docs: teammate characters in the design system`

- [ ] **Step 6: Ask the owner** before building the QA app for the check with a real team. Report that check as open until it is done.
