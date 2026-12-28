# One-page Ticket Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** New ticket opens straight into a tab that already is the ticket: write in the page, or tell Claude in the box docked under it, with one primary button that never moves.

**Architecture:** A root service holds one edit session per open ticket (typed words, autosave, conflicts), so nothing typed depends on a component staying alive. `BacklogPageComponent` becomes the single page for blank, draft, planning and queued tickets: `TicketFieldsComponent` above, and below it either `PlanBoxComponent` (no planner yet) or the existing chat pane in a new `dock` layout. The runtime learns to refuse planner edits that would overwrite the owner's words.

**Tech Stack:** Angular (signals, standalone, OnPush), `ng test`, theme lint; Rust (`hmux-runtime`, `hmux-hook`), `cargo test`.

**Spec:** `docs/superpowers/specs/2026-12-28-one-page-ticket-design.md`. Canvas: https://claude.ai/artifact/MP2oz12UwteEdaYh8bZhM7, frames A to A14 (needs the owner's sign-in; the spec carries the rules).

## Global Constraints

- Read `docs/design/DESIGN.md` before any UI. Theme tokens only, never raw hex. `--accent` for focus rings and drop targets only.
- Component styles ≤ ~7 kB; the chat pane's budget is full, so its dock rules go in `ui/src/styles.css`. Font sizes are `calc(<n>px * var(--text-scale, 1))`. Motion 120 to 160 ms.
- Exact copy. Status: `New ticket`, `Saved draft`, `Queued`. Buttons: `Start`, `Approve and start`, `Plan with Claude`, `Stop`, `Show chat`, `Hide chat`, `Try again`. Menu: `Queue for later`, `Delete ticket`. Placeholders: `What needs to happen?`, `Add detail or paste a screenshot`, `How will you know it works?`, `Or describe it to Claude`, `Add anything Claude should know`, `Message Claude`, `Or type your own answer`, `Ask for a change`. Lines: `Claude has a question`, `Plan ready`, `Claude couldn’t start. Your ticket is saved.`
- Page column 720px max. Autosave pause 600 ms. Reply and chat height limit 40% of the pane. Touch targets 44px at phone width.
- Work in `.worktrees/one-page-ticket` on branch `feat/one-page-ticket`. Run only the named tests per task, then the full suites once in Task 9.
- Never run `e2e-phase1.sh` or any script that launches or quits hmux without asking the owner.

## Differences from the spec, found while planning

- **Runtime change 3 (first message) needs no runtime work.** The page sends the message with `acpPrompt` once `ticketPlanOpen` returns, so it is an ordinary chat message: visible in the chat and included in the planning notes.
- **Runtime change 4 (Start stops the planner) already happens** when the building agent gets its first prompt (`effects.rs`, test `start_includes_planning_notes_and_stops_planner`). Nothing to add.

## Review Focus

1. **Typing while the ticket is being created:** words typed between the create request and its answer are saved to the same ticket; no second ticket. Task 3.
2. **Tab or workspace switched mid-word:** the pending save still happens, to the right workspace. Task 3.
3. **Planner starts while the owner is typing in the page:** the chat box must not take the keyboard. Task 6.
4. **An older board list arriving just after create** lacks the new ticket: its tab must not be pruned. Task 3.
5. **Input method (Japanese, Chinese) confirming a word with ↵:** must not leave the title, send, or start. Tasks 4 and 5.

---

### Task 1: The owner's words win (runtime)

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/{plan,tools,engine}.rs`, `crates/hmux-runtime/src/tickets/prompts/plan_chat.md`
- Test: `crates/hmux-runtime/src/tickets/commands_tests.rs` (planner module), `prompt.rs` tests

**Interfaces:**
- Produces: `TicketEngine.inner.plan_seen: Mutex<HashMap<(String, u32), TicketText>>`; `#[derive(Clone, PartialEq)] pub struct TicketText { title, description, acceptance: String }` in `plan.rs`; `pub fn plan_ticket_edit(eng, project, id, seen: Option<&TicketText>, title: Option<String>, description: Option<String>, acceptance: Option<String>) -> Result<i64>`.

- [ ] **Step 1: Write failing tests**, all through `plan_call`:
  - `planner_edit_refused_after_owner_edit`: `plan_ticket_get`; owner `ticket_update` description `"mine"`; `plan_ticket_update {description:"theirs"}` is `Err` containing `"The owner changed the description"` and `"mine"`; ticket still `"mine"`; the same call again is `Ok`.
  - `planner_edit_of_other_field_allowed`: same start, `plan_ticket_update {acceptance:"- a"}` is `Ok` and description stays `"mine"`.
  - `planner_edit_without_a_read_is_refused_once`: with no prior get, the first update is `Err` containing the current text, the second is `Ok`.
  - `planner_may_edit_its_own_text_twice`: get, update, update: both `Ok`.
  - `ticket_get_says_who_titled_it`: output contains `Title: stopgap, replace it` while `is_naming`, else `Title: the owner's, keep it unless they ask`.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime planner_ ticket_get_says` one filter at a time. Expected: FAIL.
- [ ] **Step 3: Implement.** `plan_ticket_edit` compares inside `db.transition`: for each supplied field, refuse when `seen` is `None` or its value differs from the ticket's now. The error names the changed fields and carries the full current text. `plan_call` records `plan_seen` after a get, a successful update, and a refusal. `plan_ticket_update` stays as the unchecked inner function. A planner's title event must keep clearing `naming` as today. Forget the entry when the ticket is deleted.
- [ ] **Step 4: Edit `plan_chat.md`.** First-reply step 2 becomes: "If `plan_ticket_get` says the title is a stopgap, call `plan_ticket_update` to give the ticket a clear title within this first reply. Otherwise keep the owner's title unless they ask you to change it." Add to The conversation: "The owner can edit the ticket while you talk, and their words win. If an edit is refused because they changed the text, read what it says now and work from that." Add a prompt test asserting both sentences.
- [ ] **Step 5: Fix `plan_call_ignores_other_ticket_ids`** to call `plan_ticket_get` first. Run `cargo test -p hmux-runtime tickets::`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(tickets): Claude never overwrites what the owner wrote`.

### Task 2: Screenshots on saved tickets, unqueue, and design without steps (runtime and API)

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/{commands,effects,prompt,screenshots}.rs`, `crates/hmux-runtime/src/api/{mod,tickets}.rs`, `src-tauri/src/{ticket_cmds,lib}.rs`, `ui/src/app/{api.service,mock-api}.ts`
- Test: `commands_tests.rs`, `tests/tools_tests.rs`, `api/tests.rs`

**Interfaces:**
- Produces (Rust): `ticket_set_screenshots(eng, project, id, paths: &[String]) -> Result<()>`; `ticket_park(eng, project, id) -> Result<()>`; `prompt::agreed_design_block(design: &str, mock: Option<&Path>) -> String`; `TicketUpdateArgs.screenshots: Option<Vec<String>>`.
- Produces (TS): `ticketUpdate(ws, id, { title?, description?, acceptance?, screenshots? })`; `ticketPark(ws, id): Promise<void>` calling `ticket_park`.

- [ ] **Step 1: Write failing tests**
  - `set_screenshots_keeps_stored_and_copies_new`: create with one image, set `[stored, new]`: two paths, both under `screenshots_root`, the first unchanged.
  - `set_screenshots_removes_dropped_files`: set `[]`: list empty and the stored file gone.
  - `set_screenshots_refuses_six_and_changes_nothing`, `set_screenshots_refused_outside_backlog`.
  - `park_takes_a_queued_ticket_out_of_the_queue`: after `ticket_ready`, `ticket_park` sets `proposed`, and a schedule pass with `auto_start` leaves it in Backlog. Parking a parked ticket is `Ok`; an In progress or approved one is `Err`.
  - `start_without_steps_passes_the_agreed_design`: planner open, `plan_save_design("Use a timer")` and a saved mock, no steps, `ticket_start`: the building agent's first prompt contains `Use a timer` and the mock path. A second case uses a `prompt_template` with no `{{planning_block}}`.
- [ ] **Step 2: Run** each by name with `cargo test -p hmux-runtime <name>`. Expected: FAIL.
- [ ] **Step 3: Implement.** Copy new files before the database write and delete them if it fails; delete dropped files after it succeeds. In `effects.rs`'s unapproved branch, put `agreed_design_block` (reuses `design_text`; mock line reads `Agreed mock (build it as drawn): <path>`) in front of the notes in `planning_block`, appended to the prompt when the template lacks the slot, as `plan_block` already is.
- [ ] **Step 4: Register `ticket_park`** beside every `ticket_ready` registration (`api/mod.rs`, `ticket_cmds.rs`, `lib.rs`), add an `api/tests.rs` dispatch test, and implement both calls in `mock-api.ts`.
- [ ] **Step 5: Run** `cargo test -p hmux-runtime tickets:: && cargo test -p hmux-runtime api:: && cargo check --workspace`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(tickets): edit screenshots, unqueue, and keep an agreed design on Start`.

### Task 3: Edit sessions and the blank tab (UI core)

**Files:**
- Create: `ui/src/app/board/ticket-editor.service.ts` (+ spec), `ui/src/app/board/ticket-title.ts` (move `ticketTitle` here)
- Modify: `ui/src/app/board/board.service.ts` (+ spec), `ui/src/app/board/ticket-tabs.service.ts` (+ spec)

**Interfaces:**
- `BoardDraft = { title: string; description: string; acceptance: string; screenshots: string[] }`. An old stored draft loads with the missing fields empty.
- `TicketTabsService`: `NEW_TICKET = 0`; `openNew(ws, opts?: { plan?: boolean })`; `restoreNew(ws)` (adds the blank tab without showing it); `promote(ws, id)` (the blank tab becomes `id`, same position, still active, pending `plan` carried over); `keyOf(ws, id): string` (unchanged by `promote`; the next blank tab gets a new key). `0` is never written to storage.
- `TicketEditorService` (root): `session(ws, id): TicketEditSession`; `closeBlank(ws, message: string): Promise<void>`.
- `TicketEditSession`: signals `id: number | null`, `text: { title, description, acceptance }`, `screenshots: string[]`, `state: 'blank' | 'saving' | 'saved' | 'failed'`, `error: string`; methods `set(field, value)`, `focus(field | null)`, `setScreenshots(paths)`, `sync(ticket: TicketDto)`, `flush(): Promise<number | null>`, `createForPlan(message, files): Promise<number>`.

- [ ] **Step 1: Write failing session tests** (fake timers, stub API):
  - blank session with no words: `flush()` resolves null, no `ticketCreate`.
  - `set('title','Snooze')`: nothing at 599 ms, one `ticketCreate(ws,'Snooze','','',[],true)` at 600 ms, then `promote(ws, id)` and `clearDraft(ws)`.
  - words set while create is pending go out as one `ticketUpdate` afterwards; `ticketCreate` called once.
  - description only: created with `ticketTitle(description)`, and `text().title` shows it.
  - clearing the title then `focus(null)` restores the last saved title; `ticketUpdate` never gets an empty title.
  - failed create: `state` is `failed`, text and stored draft kept; `flush()` retries.
  - `sync` updates untouched fields, leaves the focused or unsaved field alone, and applies the held value on `focus(null)` if the owner typed nothing.
  - queued ticket (`proposed: false`): the first edit calls `ticketPark` before `ticketUpdate`.
  - `ticketUpdate` rejected with `only backlog tickets can be edited`: the unsaved fields go to `patchDraft(ws, …)` and `restoreNew(ws)` is called.
  - switching to another workspace mid-pause still saves with the original `ws`.
  - `closeBlank(ws, 'an idea')` with empty fields creates a ticket with `an idea` as its description.
  - `createForPlan('Let me snooze it', shots)` on a blank session calls `ticketCreate(ws, ticketTitle(msg), msg, '', shots, true, 'task', undefined, true)`.
- [ ] **Step 2: Write failing tabs tests**: `openNew` twice gives one `0`; `promote` keeps position, active tab, `keyOf` and `wantsPlan`; storage never holds `0`; `prune` with a set lacking a just-promoted id keeps it until that id has been seen once.
- [ ] **Step 3: Run** `cd ui && npx ng test --watch=false --include='**/board/ticket-{editor,tabs}.service.spec.ts' --include='**/board/board.service.spec.ts'`. Expected: FAIL.
- [ ] **Step 4: Implement.** One request in flight per session; later edits coalesce into the next one. The service, not a component, owns timers. A session is dropped once it is saved and its tab is closed.
- [ ] **Step 5: Run the same command.** Expected: PASS.
- [ ] **Step 6: Commit** `feat(board): ticket edit sessions that save themselves`.

### Task 4: The page's fields

**Files:**
- Create: `ui/src/app/board/ticket-fields.component.ts` (+ spec), selector `hmx-ticket-fields`

**Interfaces:**
- Inputs: `text`, `screenshots`, `naming: boolean`, `ticket: TicketDto | null`, `subtasks: TicketDto[]`. Outputs: `changed: { field, value }`, `focused: field | null`, `screenshotsChange: string[]`, `openMock`. Method `focusTitle()` puts the caret at the end of the title.

- [ ] **Step 1: Write failing tests:** three textareas labelled `Title`, `Detail`, `Done when` with the exact placeholders; `Naming…` as the title placeholder when `naming`; no Design or Plan heading until `ticket.design` / `ticket.plan` has content; ↵ in the title moves focus to Detail and adds no newline; ↵ with `isComposing` does neither; a pasted two-line title becomes one line with a space; an image pasted in Detail reaches `screenshotsChange`; the screenshot strip shows only with at least one screenshot; Open mock appears with `mockPath`.
- [ ] **Step 2: Run** `npx ng test --watch=false --include='**/ticket-fields.component.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.** Textareas grow with their content (`field-sizing: content`, one row minimum). Sizes from frame A2: title 22px/600, body 14px, section labels 12px/500 in `--text-3`. Reuse `renderMarkdown`, `hmx-plan-steps mode="review"` and `hmx-screenshot-strip`.
- [ ] **Step 4: Run again.** Expected: PASS. **Commit** `feat(board): the ticket page's fields`.

### Task 5: The box before planning

**Files:**
- Create: `ui/src/app/board/plan-box.component.ts` (+ spec), selector `hmx-plan-box`; move the dictation and file-drop code and their tests from `new-ticket.component.ts`

**Interfaces:**
- Inputs: `ownerKey: string` (dictation and `ChatDrafts` key), `hasTitle: boolean`, `busy: boolean`, `line: { text: string; retry: boolean } | null`. Outputs: `plan: { message: string; files: string[] }`, `retry`, `hasTextChange: boolean`.

- [ ] **Step 1: Write failing tests:** button disabled with no message and no title, enabled with either; ↵ emits `plan` once even when pressed twice while `busy`; ⇧↵ and a composing ↵ don't emit; ⌘↵ with text neither emits nor bubbles; placeholder `Or describe it to Claude`, or `Add anything Claude should know` when `hasTitle`; the unsent message survives destroy and re-create; Try again emits `retry`; the moved dictation tests pass.
- [ ] **Step 2: Run** with `--include='**/plan-box.component.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement** using the frame A layout: Claude mark, message, image button, `hmx-voice-pill`, `Plan with Claude`. Move the chat box's surface look into a shared `.hmx-msgbox` class in `styles.css` rather than copying it.
- [ ] **Step 4: Run again.** Expected: PASS. **Commit** `feat(board): describe a ticket to Claude from the page`.

### Task 6: The chat pane, docked

**Files:**
- Modify: `ui/src/app/chat-pane.component.ts` (+ spec), `ui/src/app/question-card.component.ts` (+ spec), `ui/src/styles.css`

**Interfaces:**
- New `ChatPaneComponent` inputs: `layout: 'pane' | 'dock' = 'pane'` (reflected as `data-layout`), `readyLine: string` (shown when Claude is idle), `foldReply: boolean`. New outputs: `sent: void`, `draftChange: boolean`.
- `export function latestReply(blocks: ChatBlock[]): string` in `chat-pane.component.ts`: Claude's `text` blocks with no `parent` after the last `prompt` block, joined by blank lines.
- `QuestionCardComponent` input `joined: boolean`.

- [ ] **Step 1: Write failing tests:**
  - `latestReply`: ignores thinking, tools, notes and subagent text; empty right after a new prompt.
  - dock hides the conversation and shows the latest reply as rendered markdown; `Show chat` shows the conversation instead, `Hide chat` returns; `foldReply` hides the reply until a new one arrives.
  - line text: `Reading toasts.service.ts` from a last `Read` block with that file; `Working` with no known tool; `Claude has a question`; `readyLine` when idle; `Stop` calls `acpCancel`.
  - permission and board-confirm cards still show with the chat folded.
  - a question renders joined to the box with numbered rows; picking a single choice answers; multi-select, several questions and Skip behave as in `question-card.component.spec.ts`.
  - mounting while a page field has focus leaves focus there; mounting with focus on `body` focuses the box.
  - layout `pane` renders exactly as before (existing spec untouched and green).
- [ ] **Step 2: Run** with `--include='**/{chat-pane,question-card}.component.spec.ts'`. Expected: FAIL on the new tests only.
- [ ] **Step 3: Implement.** Dock CSS in `styles.css` under `hmx-chat-pane[data-layout='dock']`: `flex: none; container-type: inline-size` (the pane's `size` containment would collapse it), reply and conversation `max-height: 40cqh` measured from the page, which sets `container-type: size`. The permission card moves out of the scroller in dock. Tool verbs: Read → Reading, Grep/Glob → Searching, Bash → Running, others → Working, with the file's base name.
- [ ] **Step 4: Run again, then** `node scripts/check-themes.mjs` from the repo root (`npm test` runs it first). Expected: PASS. **Commit** `feat(chat): a docked layout for a ticket's planning chat`.

### Task 7: One page

**Files:**
- Rewrite: `ui/src/app/board/backlog-page.component.ts` (+ spec)
- Modify: `ui/src/app/board/{ticket-page,ticket-bar}.component.ts` (+ specs)
- Delete: `ui/src/app/board/ticket-doc.component.ts` and its spec

**Interfaces:**
- `BacklogPageComponent` inputs: `workspaceId: string`, `ticketId: number` (0 = blank), `ticket: TicketDto | null`; output `closed`.
- `TicketBarComponent.title` becomes optional; empty hides it. The drawers keep passing it.

- [ ] **Step 1: Write failing page tests:**
  - `ticketId` 0 shows `New ticket`, `Start` disabled, no `⋯`, caret in the title.
  - blank to saved keeps the same textarea element, its focus and its caret, and reads `T-42` and `Saved draft`, even before the board list includes T-42.
  - the primary button: `Start`; `Approve and start` once `plan` has steps; disabled with no title, while Claude works, and once queued; there is exactly one `.primary` in every state.
  - ⌘↵ flushes the session first, then starts or approves; it does nothing while the message box holds text; two quick presses act once.
  - Plan on a blank page: `createForPlan`, then `ticketPlanOpen`, and no `acpPrompt`. On a saved ticket: `flush`, `ticketPlanOpen`, then `acpPrompt(planner, message, files)`; with no message, no `acpPrompt`.
  - `ticketPlanOpen` rejects: line reads `Claude couldn’t start. Your ticket is saved.`, the message is back in the box, Try again retries.
  - planning or messaging Claude on a queued ticket parks it first.
  - the line above the box: a `Start` that had to wait shows the returned queue message; a failed save shows the session's error with `Try again`, which calls `flush`. Both show with either box below.
  - `⋯`: `Queue for later` only when parked with no plan, calls `ticketReady`; `Delete ticket` confirms.
  - fields stay editable while Claude works; typing in one sets `foldReply`.
  - a ticket approved or started elsewhere falls through to the drawer view.
- [ ] **Step 2: Run** with `--include='**/{backlog-page,ticket-page,ticket-bar}.component.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.** One scrolling 720px column, dock below at the same width. `TicketPageComponent` uses a single template branch for blank, just-created and unapproved Backlog tickets so Angular never rebuilds the page. The menu is `.hmx-pop`; the primary button is `.hmx-gbtn.primary`. The page takes file drops only while the chat pane isn't mounted.
- [ ] **Step 4: Run again.** Expected: PASS. **Commit** `feat(board): one page from blank ticket to approved plan`.

### Task 8: ⌘K, the board and the tab strip

**Files:**
- Modify: `ui/src/app/{palette,palette-entries}.ts`, `ui/src/app/command-palette.component.ts`, `ui/src/app/app.component.{ts,html}`, `ui/src/app/board/ticket-tab-icon.component.ts` (+ their specs)
- Delete: `ui/src/app/board/new-ticket.component.ts` and its spec

**Interfaces:**
- `PaletteGroup` gains `'New ticket'`, last in `GROUP_ORDER`. `PaletteItem` gains `cmdEnter?: boolean`.
- `export function withTicketRows<T extends PaletteItem>(results: T[], query: string, make: (text: string) => T[]): T[]` in `palette.ts`: appends `make(query.trim())` unless the query is empty or any result's label starts with it, ignoring case.
- `CommandPaletteComponent` input `ticketRows: ((text: string) => PaletteEntry[]) | null`.
- `AppComponent.newTicket(opts?: { title?: string; plan?: string }): void`.

- [ ] **Step 1: Write failing tests:**
  - `withTicketRows`: rows added for `snooze needs-you toast`; none for `new`, `NEW T` or spaces; a detail-only match doesn't hide them.
  - palette: rows read `Write “snooze”` and `Plan “snooze” with Claude`; ↵ runs the highlighted result, ⌘↵ runs the Plan row wherever the highlight is, and does nothing when there is no Plan row; no rows without a board.
  - app: ⌘K New ticket and the board's button and `+` all open the blank tab and close the palette; Write sets the title and focuses it; Plan opens it already planning; New ticket when the blank tab holds words saves those as a ticket first; Esc leaves the screen as it was; Add command… still works.
  - tab strip: the blank tab reads `New ticket` with no `T-0`; closing it with no words calls nothing; closing it with only an unsent message calls `closeBlank`; the `@for` key is `keyOf`, so becoming T-42 keeps the page element.
  - on load, a workspace whose stored draft has words gets its blank tab back without switching to it.
- [ ] **Step 2: Run** with `--include='**/{palette,palette-entries,command-palette.component,app.component}.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.** Capture mode stays for Add command only; remove `ticketCreated` and the New ticket branch. Scroll the active tab into view when it opens (in the mock app a new ticket's tab could land off the strip).
- [ ] **Step 4: Run again**, then `grep -rn "hmx-new-ticket\|hmx-ticket-doc\|NewTicketComponent" ui/src` prints nothing. **Commit** `feat(ui): ⌘K and the board open the ticket page`.

### Task 9: Small windows, a real look, and the full suites

**Files:**
- Modify: styles from Tasks 4 to 8 as needed, `docs/design/DESIGN.md`, `docs/superpowers/specs/2026-12-21-planning-tab-design.md` (status line: superseded parts)

- [ ] **Step 1: Phone width.** At ≤ 640px of page width: 44px targets, box buttons on a second row, `kbd` hints hidden, the status word truncates before any button moves.
- [ ] **Step 2: Look at it** in the `ui-mock` preview at `http://localhost:4200/?mock=1&still=1`, at 1280×800 and 390×844, dark and light: blank, written by hand, Claude reading, asking, long prose reply, Show chat, plan ready, queued, Claude couldn't start, and both ⌘K rows. Compare each with its canvas frame and fix differences.
- [ ] **Step 3: Look at it in the real app.** Ask the owner before launching or restarting any hmux build. Check: focus lands in the title from ⌘K, dictation, paste and drop of an image, planning a real ticket through to Approve, and editing a field while Claude writes.
- [ ] **Step 4: Show the owner the long-reply state**, which the canvas never drew.
- [ ] **Step 5: Docs.** Add the ticket page and `.hmx-msgbox` to `DESIGN.md`; mark the replaced parts of the 2026-12-21 spec.
- [ ] **Step 6: Full suites, once:** `cargo test --workspace` and `cd ui && npm test -- --watch=false && npm run build`. Expected: all pass, no style budget errors.
- [ ] **Step 7: Commit** `docs: the one-page ticket`. Don't merge or push without the owner's go-ahead.
