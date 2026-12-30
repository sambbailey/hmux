# Planning Page Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Planning a ticket fills the page with the ordinary chat window, with `@` from the first message, and questions with choices arrive as an amber list.

**Architecture:** The message box comes out of `ChatPaneComponent` into `MessageBoxComponent`, keyed by a string, so it works before an agent exists. The draft ticket page picks one of three views with a pure function and keeps one chat pane mounted across Planning and Ticket. The backend gains two optional arguments: a workspace for file search, and model/effort for opening a planner.

**Tech Stack:** Angular with signals, vitest, Rust (`hmux-runtime`, Tauri wrappers).

**Spec:** `docs/superpowers/specs/2026-12-30-planning-page-design.md`. Read both. Frames 1.1 to 1.10: [canvas](https://claude.ai/artifact/Mnqh8ekWrv77th9wbLTgDz#page-detail). Frame 1.4 was not picked.

## Global Constraints

- **Before Task 1:** the uncommitted edits in `backlog-page.component.ts`, `chat-pane.component.ts`, `pane-focus.ts`, `app.component.ts` and `ticket-page.component.ts` are someone else's. They must be on master first. Never commit, stash or rewrite them yourself.
- Work in `.worktrees/planning-page`, branch `planning-page`. One commit or more per task.
- Other Claude, Codex, Grok and Local tabs must not change in look or behaviour.
- UI: read `docs/design/DESIGN.md`. Theme tokens only, no native controls, `--accent` for focus and drop only. Component styles have a ~7 kB budget; shared CSS goes in `ui/src/styles.css`.
- Column 760px. Ticket line 44px. View switch: a 160 ms fade, none with reduced motion.
- An older remote must keep working: it may reject a workspace search and ignore model/effort.
- Targeted tests while iterating, from `ui/`: `npx ng test --watch=false --include='<spec path>'`. The full suites run once, in Task 7. One build or test run at a time. Ask before opening a QA app.

## Review Focus

1. **The plan is saved while the owner is typing.** The page stays on Planning, says "Plan ready", and the text is untouched. (Task 5)
2. **The first message has an `@file` that is not an image.** It is not sent as a screenshot, which the backend would refuse. Its path goes in the detail. (Task 6)
3. **The first message mentions an agent whose chat can't be copied.** The ticket is saved, planning opens, and the chip and a reason are in the chat's box. (Task 6)
4. **Text is typed in the box while a one-choice question waits.** It answers the question; it is not queued as a message. Today only the dock layout does this. (Task 3)
5. **A blank page is saved mid-sentence and becomes T-42.** The box keeps its text, chips, picks and caret. (Task 5)

## Files

| File in `ui/src/app/` | Job |
| --- | --- |
| `message-box.component.ts` (new) | text, chips, previews, `@`, slash menu, dictation, paste, drop, expand, send button |
| `chat-pane.component.ts` | uses the box; keeps the conversation, questions, queue, sending |
| `chat-footer.component.ts` | can hold picks for a planner that doesn't exist yet; can hide Mode |
| `question-card.component.ts` | the amber list |
| `board/ticket-view.ts` (new) | which view shows, as a pure function |
| `board/backlog-page.component.ts` | the three views |
| `board/ticket-editor.service.ts` | the first message's files and paths |
| `board/plan-box.component.ts` | deleted |

Backend: `api/files_search.rs`, `api/tickets.rs`, `tickets/plan.rs`, `tickets/prompts/plan_chat.md`, all in `crates/hmux-runtime/src/`, and their wrappers in `src-tauri/src/`.

---

### Task 1: Backend: search by workspace, picks for the planner, the question rule

**Files:** Modify `files_search.rs`, `api/tickets.rs`, `api/mod.rs`, `tickets/plan.rs`, `plan_chat.md`, `src-tauri/src/commands.rs`, `src-tauri/src/ticket_cmds.rs`, `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts`. Tests in `api/tests.rs`, `tickets/tests/tools_tests.rs`, `tickets/prompt.rs`.

**Produces:**
- `FilesSearchArgs { agent_id: Option<String>, workspace_id: Option<String>, query: String }`. An agent wins when both are given.
- `TicketPlanOpenArgs { workspace_id: String, id: u32, model: Option<String>, effort: Option<String> }`
- `tickets::plan::ticket_plan_open(eng, project, id, model: Option<String>, effort: Option<String>) -> Result<String>`
- `HmuxApi.filesSearch(from: { agentId: string } | { workspaceId: string }, query: string): Promise<FoundFileDto[]>`
- `HmuxApi.ticketPlanOpen(workspaceId: string, id: number, picks?: { model?: string; effort?: string }): Promise<string>`

- [ ] **Step 1: Write the failing Rust tests**
  - `files_search_looks_in_a_workspace_without_an_agent`: set up like `files_search_looks_in_the_agents_folder`, create no agent, dispatch `{"workspaceId": ws, "query": "bo"}`, assert `v[0]["name"] == "board/"`.
  - `files_search_needs_an_agent_or_a_workspace`: `{"query": "x"}` is an error containing `agent or workspace`; an unknown workspace is an error too.
  - `planner_tab_uses_the_picks_it_was_opened_with`: `ticket_plan_open(&e.eng, P, 1, Some("claude-sonnet-5-5".into()), Some("high".into()))`; the `CreatePlannerTab` call has both values.
  - `picks_do_not_touch_a_live_planner`: open with none, open again with a model; same id, `planner_tabs(&e) == 1`.
  - `plan_prompt_asks_choices_with_the_question_tool`: the prompt contains `AskUserQuestion` and `` `## Decided` ``.
- [ ] **Step 2: Run them.** `cargo test -p hmux-runtime files_search planner_tab picks_do_not plan_prompt` one filter at a time. Expected: compile errors, then failures.
- [ ] **Step 3: Implement.** Without an agent, the root is `workspace_dir(host.state(), &workspace_id)`, as `files_list` does, and `git_allowed` takes that workspace. A pick replaces `cfg.planner_model` / `cfg.planner_effort`; the default stays when it is `None`. Existing callers pass `None, None`.
- [ ] **Step 4: Edit `plan_chat.md`.** Add to "The conversation", and drop "sketch each concretely, with what it trades off and which you would pick" from the bullet it overlaps:
  > When a question has choices you can name, ask it with AskUserQuestion: one question, your pick first with "(Recommended)" after its name, and what each choice trades off in its description. Put what you found in your reply before the question, not inside it. Open questions stay plain text.

  Add to "Size the work, then the design":
  > Start the saved design with a `## Decided` list: one line per question the owner settled, their answer first.
- [ ] **Step 5: Update the wrappers and `mock-api.ts`.** The mock ignores where the search starts. `chat-pane.component.ts` calls `filesSearch({ agentId: id }, query)`.
- [ ] **Step 6: Run** the Step 2 tests, `cargo check -p hmux` for the wrappers, and `chat-pane.component.spec.ts`. Expected: PASS.
- [ ] **Step 7: Commit** `feat: search files by workspace and open a planner with chosen model`

### Task 2: Take the message box out of the chat pane

A move, not a redesign. The existing `chat-pane.component.spec.ts` is the safety net and passes with only selector-free changes.

**Files:** Create `message-box.component.ts`, `message-box.component.spec.ts`. Modify `chat-pane.component.ts`, `styles.css`.

**Produces:** `MessageBoxComponent`, selector `hmx-message-box`:
```ts
export interface BoxMessage { text: string; files: string[]; now: boolean }

ownerKey = input.required<string>();         // draft, chips and dictation belong to it (an agent id, or tabs.keyOf(...))
workspaceId = input.required<string>();      // whose agents `@` lists
agentId = input<string | null>(null);        // null: `@` searches the workspace
placeholder = input.required<string>();
label = input('Message Claude');
active = input(true);
takesDrops = input(true);
busy = input(false);                         // Send reads "Queue"
stoppable = input(false);                    // empty box shows Stop
canSendEmpty = input(false);
commands = input<((query: string) => MenuSection[]) | null>(null);  // null: no `/` menu
sent = output<BoxMessage>();
stop = output<void>();
command = output<string>();                  // a picked `action:` row
draftChange = output<boolean>();
readonly expanded: Signal<boolean>;
focus(): void;
clear(): void;                               // also cuts dictation, folds the box
giveBack(text: string, files: string[]): void;  // under what is there now
take(): { text: string; files: string[] };   // today's `takeDraft`
insert(text: string): void;                  // today's `setDraft` for a lost queue edit
```
- `sent` does not clear the box. The parent calls `clear()` once it has taken the message.
- Content projected with the `boxTop` attribute sits inside the box, above the chips: the pane puts the queue there.
- Moves here: `draft`, `files`, `previews`, `caret`, everything named `at*`, `slashQuery`/`slashDismissed`/menu keys, the voice code, `onPaste`, `attach`, `removeFile`, `resize`, `toggleExpanded`, and their CSS.
- Stays in the pane: `slashSections` (now a function passed as `commands`), `runAction`, `withCopies`, `prompt`, `pending`, the queue, ⇧Tab and ⌥ keys, `onFileDrop`'s rule for which split cell takes a drop (passed as `takesDrops`).
- `ChatDrafts` moves to `chat-drafts.ts`; `chat-pane.component.ts` re-exports it.

- [ ] **Step 1: Write the failing spec** with a host component:
  - `keeps text and chips by its key`: type, attach, destroy, recreate with the same `ownerKey`: both are back.
  - `@ searches the workspace when there is no agent`: type `@bo`; `filesSearch` was called with `{ workspaceId: 'w' }, 'bo'`; ↵ adds the first row as a chip and removes `@bo`.
  - `@ searches from the agent when there is one`: called with `{ agentId: 'a' }, 'bo'`.
  - `lists agents even when files can't be searched`: `filesSearch` rejects; an agent named "Board" is still listed.
  - `↵ sends, ⇧↵ does not, and expanded needs ⌘↵`: check `sent` payloads.
  - `sending leaves the box as it was until the parent clears it`.
  - `changing the key swaps the draft`: no text from the old key is written to the new one.
  - `/ opens nothing without commands`.
- [ ] **Step 2: Run it.** Expected: FAIL, no such component.
- [ ] **Step 3: Move the code** and use the box in the pane, including Overview's shared draft (`readDraft` becomes the box following `ChatDrafts.rev`, skipping its own writes so the caret doesn't move). In `dock` layout the pane keeps passing its row classes until Task 5 removes them.
- [ ] **Step 4: Run** `message-box`, `chat-pane`, `agent-cell`, `chat-footer` and `overview` specs. Expected: PASS, with no assertion changed in `chat-pane.component.spec.ts`.
- [ ] **Step 5: Look** at an ordinary Claude tab with `npm start`, before and after, at rest, expanded, with chips, with a queue and with `@` open. They match.
- [ ] **Step 6: Commit** `refactor(ui): the message box is its own component`

### Task 3: The amber list, and typed answers outside the dock

**Files:** Modify `question-card.component.ts`, `chat-pane.component.ts`, `styles.css`. Tests in both specs.

**Produces:** `QuestionCardComponent.list = input(false)`: a one-choice question is the amber list. `ChatPaneComponent` sets it when `embedded()`.

- [ ] **Step 1: Write the failing tests**
  - Card, `list` with one choice: rows show `1`, `2`, `3`; each description is on its own line under the name; "(Recommended)" at the end of a title is removed and that row shows `Claude's pick`; a click emits `answer` with the original value.
  - Card, `list`: ↑↓ move, ↵ picks, `2` picks the second row, Skip emits `skip`.
  - Card, `list` with two questions or multi-select: today's card, unchanged.
  - Pane, `embedded` and layout `pane`: typing "yes, speed" and ↵ calls `acpAnswerQuestion` with the text in the "Other" field and never `acpPrompt`. The placeholder is `Or type your own answer`.
  - Pane, not embedded: typing with a question open still queues, and the card is today's.
  - Pane, `embedded`: number keys typed in the message box are text, not picks.
- [ ] **Step 2: Run both specs.** Expected: FAIL.
- [ ] **Step 3: Implement.** The list is the last item of the scrolling chat, not capped in height. Fill `--needs-you-bg`, border and row lines `--needs-you-line`, radius 10; hover and focus use `--row-active`. In `send()` and `typedKey`, the `dock()` test becomes `dock() || embedded()`.
- [ ] **Step 4: The answered line.** Once answered, the question reads as one line in the chat, question then answer. Check what the transcript shows for an answered AskUserQuestion; if it is more than a line, shorten it for `embedded` only and test it.
- [ ] **Step 5: Run both specs.** Expected: PASS.
- [ ] **Step 6: Commit** `feat(ui): a planning question is an amber list`

### Task 4: The footer, embedded and before a planner exists

**Files:** Modify `chat-footer.component.ts`, `chat-pane.component.ts`. Tests in both specs.

**Produces:**
- `ChatFooterComponent.modes = input(true)`: false hides the Mode pill, and `cycle('mode')` and `open('mode')` do nothing.
- `ChatFooterComponent.held = input<{ model: string | null; effort: string | null } | null>(null)`: no agent yet. The pills start from these defaults, Context is hidden, and a pick calls no API.
- `ChatFooterComponent.picked = output<{ category: 'model' | 'thought_level'; value: string }>()`, only while `held` is set.

- [ ] **Step 1: Write the failing tests**
  - `held` with `claude-opus-5-5`: the Model pill names Opus; picking another emits `picked` and never calls `acpSetStartPick`.
  - `modes` false: no Mode pill; ⇧Tab and ⌥M in an embedded pane do nothing.
  - An embedded pane shows Model, Effort, the mic, Context and `.foot` with its status and hints; hmux's opening brief stays hidden.
- [ ] **Step 2: Run both specs.** Expected: FAIL.
- [ ] **Step 3: Implement.** Drop `@if (!embedded())` around the footer and `.foot`; pass `[modes]="!embedded()"`. While a one-choice question waits in an embedded pane, the status reads `Waiting for your answer`.
- [ ] **Step 4: Run both specs.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): the planning chat has the chat's footer`

### Task 5: The three views

**Files:** Create `board/ticket-view.ts`, `board/ticket-view.spec.ts`. Modify `backlog-page.component.ts` and its spec, `chat-pane.component.ts`, `styles.css`. Delete `plan-box.component.ts` and its spec.

**Consumes:** `MessageBoxComponent` (Task 2), `held`/`picked` (Task 4), `ticketPlanOpen` picks (Task 1).

**Produces:**
```ts
export type TicketView = 'start' | 'planning' | 'ticket';
export interface ViewFacts {
  hasTicket: boolean; hasWords: boolean; byHand: boolean; opening: boolean;
  planner: boolean; working: boolean; hasPlan: boolean;
  unsent: boolean; scrolledUp: boolean;
  /** What the owner asked for with Open ticket (once planned) or Back to planning; null: neither. */
  asked: 'planning' | 'ticket' | null;
}
export function nextView(now: TicketView | null, f: ViewFacts): TicketView;
```
- `ChatPaneComponent.boxOnly = input(false)`: hides the conversation and keeps everything from the box down, so one pane serves both views and the draft, caret and scroll place survive.
- `ChatPaneComponent.scrolledUp = output<boolean>()`.

Rules for `nextView`, first match wins:
1. `asked` set: that view.
2. `opening`: `planning`.
3. No planner: `ticket` if `hasTicket`, `hasWords` or `byHand`, else `start`.
4. Planner, no plan: `planning`.
5. Plan and `working`: `planning`.
6. Plan, idle, `now` is `planning`, and `unsent` or `scrolledUp`: `planning`.
7. Else `ticket`.

`asked` is cleared when a message is sent or a turn ends.

- [ ] **Step 1: Write `ticket-view.spec.ts`**, one test per rule, plus: a draft reopened with a live planner and no plan is `planning`; the same with `now: null`, a plan and unsent text is `ticket`; asking for a change from `ticket` goes to `planning`, and back once idle.
- [ ] **Step 2: Write the failing page tests**
  - Blank page: "What needs to happen?", caret in the message box, Start disabled, `Write it myself` present, no title field.
  - `Write it myself`: title focused, text from the box is in the detail, box empty.
  - Planning: the ticket line shows the title, `No checks yet` or `3 checks` (non-empty lines of Done when; `1 check` for one), and `Open ticket`.
  - Open ticket, edit Done when, close with Esc: the chat pane is the same instance, and its draft is unchanged. Esc in the fields does not stop Claude.
  - Plan saved with the box empty: Ticket view, `Approve and start`, "Plan ready", `Back to planning`.
  - Plan saved with text in the box: still Planning, "Plan ready" and `Open ticket` above the box, text unchanged.
  - A blank page that becomes T-42 keeps the box's text, chips, picks and caret.
  - Model picked before the first message: `ticketPlanOpen('w', 42, { model: 'claude-sonnet-5-5' })`; nothing picked: no third argument. The defaults shown come from `boardConfigGet(ws)`: `planner_model`, `planner_effort`.
  - Still true from today: ⌘↵, queueing, delete, retry, "Claude couldn’t start. Your ticket is saved.", opened-to-plan from ⌘K. Replace the reply-folding test and the caret-in-title test.
- [ ] **Step 3: Run both specs.** Expected: FAIL.
- [ ] **Step 4: Build the views** as drawn in 1.1, 1.2, 1.5, 1.6, 1.7 and 1.9. The ticket line is `surface` with a hairline under it. Open fields take at most half the page, then scroll. Under 640px the check count goes first, then the title shortens; `Open ticket`, the primary button and close stay. Start's box is 168px tall. `BacklogPageComponent.focusTitle()` stays and focuses the message box in Start.
- [ ] **Step 5: Remove what nothing uses:** `layout`, `readyLine`, `foldReply`, `reply`, `line`, Show chat / Hide chat in the pane, `joined` on the card, `.hmx-reply`, `hmx-chat-pane[data-layout='dock']` rules, `.hmx-dock`, `.hmx-msgrow`. Keep `.hmx-dockline`, `.hmx-tb` and `.hmx-ib`: `restart-line` and `ticket-drawer` use some of them. Check each with `git grep` before deleting it. Move the dock tests that still describe wanted behaviour to `embedded`; delete the rest.
- [ ] **Step 6: Run** the `ticket-view`, `backlog-page`, `ticket-page`, `ticket-drawer`, `chat-pane`, `question-card`, `restart-line` and `app.component` specs. Expected: PASS.
- [ ] **Step 7: Commit** `feat(ui): planning takes the ticket page`

### Task 6: `@` in the first message

**Files:** Modify `board/ticket-editor.service.ts`, `board/backlog-page.component.ts`. Tests in both specs.

**Consumes:** `chipAgent`, `isScreenshot`, `chatCopy(to, of, name)`, `acpPrompt(id, text, files, mentions)`.

**Produces:** `splitChips(files: string[]): { shots: string[]; paths: string[]; agents: string[] }` in `ticket-editor.service.ts`: images up to `MAX_SCREENSHOTS`, every other real path, agent chips.

- [ ] **Step 1: Write the failing tests**
  - `splitChips(['/a.png', '/r/x.ts', '/r/docs/', 'agent:a1/Board'])` gives one shot, two paths, one agent. A sixth image (`MAX_SCREENSHOTS` is 5) goes in `paths`.
  - First message "Work on this" with `/r/x.ts` on a blank page: the ticket's description is `Work on this\n\n/r/x.ts` and `screenshots` is empty.
  - First message with an agent: the description has no agent in it; after `ticketPlanOpen`, `chatCopy('pl1', 'a1', 'Board')` runs, then `acpPrompt('pl1', '', ['/copy'], ['a1'])`.
  - Only chips and no text on a blank page: files make a ticket from their paths; an agent alone can't be sent, and Send is disabled.
  - A ticket that already has words: message, files and agent copies go to the planner in one `acpPrompt`; the description is unchanged.
  - `chatCopy` rejects: the planner is open, its draft holds the agent chip, and the page says `Couldn’t read Board’s chat`.
  - Write it myself, closing the tab, or Start with unsent chips: paths go in the detail, an agent becomes `@Board` in the text, as `takeDraft` does today.
- [ ] **Step 2: Run both specs.** Expected: FAIL.
- [ ] **Step 3: Implement** in `createForPlan`, `keepMessage` and `plan()`. A path already in the text is not added twice.
- [ ] **Step 4: Run both specs.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): @ files and agents in a ticket's first message`

### Task 7: Docs, full checks, and the real app

- [ ] **Step 1: Update `docs/design/DESIGN.md`:** the Ticket page and Message box entries (three views, shared message box, amber list, no dock) with the canvas link. Add one line at the top of `2026-12-28-one-page-ticket-design.md` pointing to the new design.
- [ ] **Step 2: Run the full suites once:** `scripts/ticket-checks.sh`. It queues itself. Expected: every step passes. If the daemon e2e fails because of placeholder binaries in the worktree, run `cargo test --test e2e` by itself.
- [ ] **Step 3: Ask the owner before opening a QA app.** Then check in it, with screenshots:
  - The T-34 reply and its three choices show in full at 1280×800 with no scrolling.
  - A real planning run asks a question with choices, and it arrives as the amber list.
  - `@` adds a file and an agent in Start, Planning and Ticket, and Claude receives both. Repeat on a remote workspace.
  - The planning chat beside an ordinary Claude tab: the only differences are the Mode pill, the 760px column and the amber list.
  - Dark and Light, a normal and a 640px window, keyboard only, reduced motion.
- [ ] **Step 4: Commit** the docs: `docs: the planning page`. Report anything in Step 3 that was not checked.
