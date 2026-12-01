# Claude Tab Context Handling Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** At >= 70% context, a Claude (ACP) tab's `ctx` pill opens a menu with **Compact** and **New session with handoff**.

**Architecture:** Compact is a normal prompt (`/compact`). Handoff is UI-driven: send a fixed "write a brief" prompt, wait for the turn to end, read the last assistant text, show it in an editable panel, then call a new `acp_rollover` command that drops the stored session id, clears the conversation and starts a fresh session seeded with the brief. Terminal tabs are untouched.

**Tech Stack:** Rust (`src-tauri/src/acp_runtime`, `commands.rs`), Angular (`ui/`).

**Spec:** `docs/superpowers/specs/2026-12-01-claude-tab-context-handling-design.md`

## Global Constraints

- Claude (`kind === 'acp'`) tabs only; terminal tab pill (`ctx-meter.component.ts`) stays read-only.
- Threshold = existing `CTX_WARN` (70) in `ui/src/app/ctx.ts`; no setting.
- Brief prompt is one fixed template (`BRIEF_PROMPT`); seed text is one fixed template (`seed_prompt`).
- The brief is never persisted. Nothing is deleted: the old Claude session file stays on disk, only hmux's pointer (`AcpAgentInfo.session_id`) is dropped.
- Rollover runs only when the tab is idle (Ready / NotStarted) with an empty queue.
- Build/test in hmux Dev or QA only; ask before launching any app; never run `scripts/e2e-phase1.sh`.

## Review Focus

- Pill at 69% not actionable; 70% and 100% actionable; hidden pill (no value) stays hidden.
- Menu items disabled while the tab is busy (`starting|running|permission`).
- Rollover refused mid-turn and with queued messages; old session untouched when refused.
- Empty or whitespace-only brief rejected.
- Brief turn errors, is cancelled, or returns no text: panel never opens, tab back to normal, note shown.
- Cancelling the review panel keeps the old session and conversation.

---

### Task 1: Backend rollover and last reply

**Files:** Modify `src-tauri/src/acp_runtime/mod.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` (register commands); tests in `src-tauri/src/acp_runtime/tests.rs` (follow its fake-adapter `launcher(script)` style).

**Interfaces — Produces:**
- `AcpRuntime::last_reply(&self, agent_id: &str) -> Option<String>`: text of the newest `Block::Text` in the tab's conversation, `None` if none or unknown tab.
- `AcpRuntime::rollover(&self, agent_id: &str, brief: &str) -> Result<(), AcpError>`: errors `AcpError::UnknownAgent` for a non-ACP agent; refuses (new variant `AcpError::Busy`) unless state is `Ready`/`NotStarted` and `queue` is empty; refuses an empty/whitespace `brief` (new variant `AcpError::Empty`). On success: kill adapter, `store.set_acp_session_id(id, None)` + save, `tab.conv = Conversation::default()`, state `NotStarted`, `sink.blocks_changed(agent_id, 0)`, then `prompt(agent_id, &seed_prompt(brief))` (no stored session, so the start path runs `session/new` and sends it).
- `pub fn seed_prompt(brief: &str) -> String`: `"This continues an earlier session that was rolled over to save context. Brief from that session:\n\n{brief}\n\nReply in one line that you're ready, then wait for my next instruction."`
- Tauri commands `acp_last_reply(agent_id) -> Option<String>` and `acp_rollover(agent_id, brief) -> ()` (map errors with the existing `err`).

- [ ] **Step 1: Failing tests** in `tests.rs`: `last_reply_is_newest_text_block` (assistant text, then tool use, then text → returns the second text), `last_reply_none_for_unknown_tab`, `rollover_clears_session_and_conversation_and_sends_seed` (fake adapter: after a turn, `rollover("agent", "B")` → store `session_id` becomes the new session's id ≠ old, the fake sees a `session/new` then a `session/prompt` whose text equals `seed_prompt("B")`, `blocks(agent, 0)` first block is not from the old turn), `rollover_refused_while_running` (state Running → `Err(Busy)`, session id unchanged), `rollover_refused_with_queued_message`, `rollover_rejects_blank_brief`, `rollover_non_acp_agent_unknown`. Unit test `seed_prompt_wraps_brief` in `mod.rs` asserts it contains the brief and the "ready" line.
- [ ] **Step 2:** `cargo test -p hmux --features dev acp_runtime` — FAIL (items not defined).
- [ ] **Step 3: Implement** the signatures above in `mod.rs`; build on `reload_inner` for kill/clear/blocks_changed, but do not call `resume` (a new session, not the stored one). Add commands in `commands.rs` beside `acp_reload` and register in `lib.rs` next to `commands::acp_reload`.
- [ ] **Step 4:** same command — PASS; also `cargo test --workspace --features hmux/dev` for compile of the whole crate.
- [ ] **Step 5: Commit** `feat(acp): roll a Claude tab over to a fresh session from a brief`.

### Task 2: Clickable ctx pill with menu

**Files:** Modify `ui/src/app/ctx.ts`, `ui/src/app/chat-footer.component.ts`, `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts`; tests `ui/src/app/ctx.spec.ts`, `ui/src/app/chat-footer.component.spec.ts`.

**Interfaces — Consumes:** `CTX_WARN`, `ctxLevel` (ctx.ts). **Produces:**
- `ctx.ts`: `canActOnCtx(pct: number | null): boolean` — true iff `pct !== null` and `pct >= CTX_WARN`.
- `api.service.ts` + `mock-api.ts`: `acpLastReply(agentId: string): Promise<string | null>` (`invoke('acp_last_reply', { agentId })`), `acpRollover(agentId: string, brief: string): Promise<void>` (`invoke('acp_rollover', { agentId, brief })`). Mock: `acpLastReply` returns a settable string, `acpRollover` records its args.
- `ChatFooterComponent` outputs `compact = output<void>()` and `handoff = output<void>()`.

- [ ] **Step 1: Failing tests.** `ctx.spec.ts`: `canActOnCtx` false for `null`, `69`, `0`; true for `70`, `100`. `chat-footer.component.spec.ts`: pill at 50% renders a `span` with no `button` role/menu; at 70% it is a `button` (`aria-haspopup="menu"`); click opens items "Compact" and "New session with handoff"; clicking Compact emits `compact` and closes; clicking handoff emits `handoff`; with `busy` input true both items are `disabled`; Esc and outside click close the menu.
- [ ] **Step 2:** `cd ui && npm test -- --watch=false --include='**/ctx.spec.ts' --include='**/chat-footer.component.spec.ts'` — FAIL.
- [ ] **Step 3: Implement.** In the footer, render the pill as a `<button class="hmx-pill ctx">` when `canActOnCtx(pct())`, else the existing `<span>`; menu is a small absolutely-positioned list above the pill, closed on Esc / outside click (reuse the pattern in `chat-pane.component.ts` actions popover). Keep amber/red colours and the `title`; add "Click for options" to the title only when actionable.
- [ ] **Step 4:** same command — PASS.
- [ ] **Step 5: Commit** `feat(ui): ctx pill on a Claude tab opens compact / handoff menu at 70%`.

### Task 3: Compact and handoff flow in the chat pane

**Files:** Create `ui/src/app/handoff.ts`, `ui/src/app/handoff.spec.ts`; modify `ui/src/app/chat-pane.component.ts`, `ui/src/app/chat-pane.component.spec.ts`.

**Interfaces — Consumes:** footer outputs `compact`, `handoff`; `api.acpPrompt`, `api.acpLastReply`, `api.acpRollover`, `api.acpCancel`. **Produces:**
- `handoff.ts`: `export const BRIEF_PROMPT: string` — asks for a brief with exactly these headings: Goal, Decisions made, Files in play, Next steps, Must not forget; and "reply with only the brief".
- Chat pane handoff state `handoff = signal<'idle' | 'writing' | 'review'>('idle')`, `brief = signal('')`.

Flow: footer `(compact)` → `api.acpPrompt(id, '/compact')`. Footer `(handoff)` → state `writing`, `api.acpPrompt(id, BRIEF_PROMPT)`; when the tab's state goes busy → ready again, read `api.acpLastReply(id)`; non-empty → `brief` set, state `review`; empty/`null` or the turn errored/was cancelled → state `idle` and `actionNote` "Couldn't get a brief. Try again." In `review` a panel above the message box shows an editable textarea with **Start new session** (calls `api.acpRollover(id, brief().trim())`, then `idle`) and **Cancel** (state `idle`, nothing changes). Start is disabled for a blank brief; rollover errors go to `actionNote`.

- [ ] **Step 1: Failing tests.** `handoff.spec.ts`: `BRIEF_PROMPT` contains all five headings. `chat-pane.component.spec.ts`: `compact_event_sends_slash_compact`; `handoff_event_sends_brief_prompt_and_enters_writing`; `brief_reply_opens_review_panel_with_the_reply_text`; `blank_reply_returns_to_idle_with_note`; `cancelled_turn_returns_to_idle_without_panel`; `start_new_session_calls_rollover_with_trimmed_brief`; `blank_brief_disables_start`; `cancel_keeps_session_and_calls_nothing`; `rollover_error_shows_note_and_keeps_panel`.
- [ ] **Step 2:** `cd ui && npm test -- --watch=false --include='**/handoff.spec.ts' --include='**/chat-pane.component.spec.ts'` — FAIL.
- [ ] **Step 3: Implement** `handoff.ts` and the pane wiring; detect "turn ended" with the existing `state()` signal (busy → not busy while `handoff() === 'writing'`), and treat a `crashed`/`not_logged_in` state as failure. Bind footer `(compact)`/`(handoff)` in the pane's `<hmx-chat-footer>`.
- [ ] **Step 4:** same command — PASS; then the full UI suite `cd ui && npm test -- --watch=false`.
- [ ] **Step 5: Commit** `feat(ui): compact and handoff from the Claude tab context pill`.

### Task 4: Full verification

- [ ] **Step 1:** `cargo test --workspace --features hmux/dev` and `cd ui && npm test -- --watch=false` — all PASS (run once here, per project rule; do not push before this).
- [ ] **Step 2:** Ask the owner before launching hmux Dev/QA to try it by hand: fill a tab to >= 70%, Compact, then Handoff, edit the brief, Start, confirm the tab keeps name/settings and the new session answers from the brief.
