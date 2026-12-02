# Claude tab question card (AskUserQuestion) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Claude tab shows Claude's questions (AskUserQuestion, and simple MCP form elicitations) as a card the owner answers, instead of an Allow/Reject permission card that cannot carry an answer.

**Architecture:** hmux advertises `elicitation.form` in `initialize`. The bundled adapter (0.113.0, checked in `src-tauri/binaries/claude-agent-acp-aarch64-apple-darwin`) then stops adding `AskUserQuestion` to its `disallowedTools` and sends `elicitation/create` instead. A new pure module parses `requestedSchema` into typed fields; the runtime puts the card in the same queue as permission cards (new `AcpTabState::Question`); a new command answers it; a new Angular component renders it.

**Tech Stack:** Rust (`src-tauri/src/acp_runtime`), Tauri commands, Angular signals (`ui`), vitest.

**Spec:** `docs/superpowers/specs/2026-12-01-claude-tab-questions-design.md`

## Global Constraints

- `initialize` `clientCapabilities` gains `"elicitation": {"form": {}}` (adapter reads `!!elicitation?.form`); `fs` and `terminal` stay as today.
- `elicitation/create` with `mode: "form"` only. `mode: "url"` or any unsupported field (boolean, number, nested object, array without `items.anyOf`/`items.enum`) → answer `{"action":"decline"}` at once, no card, and tell the owner via `sink.config_error(agent_id, "Claude asked for input hmux can't show yet")`.
- Answers: accept `{"action":"accept","content":{…}}`, skip `{"action":"decline"}`, Stop/Esc/stale `{"action":"cancel"}`. Nothing is required.
- Field keys come from the adapter: `question_<i>` (string `oneOf`, or array `items.anyOf` for multi-select) and `question_<i>_custom` (plain string, title "Other"). Option `_meta["_claude/askUserQuestionOption"].preview` is shown in a monospace block.
- A question uses the status path the terminal uses: `HookEvent::ToolStarting{tool_name:"AskUserQuestion"}` (Needs you, "Has a question for you") on open, `HookEvent::ToolFinished` when the queue empties.
- Answers are conversation text: never in `eventlog` lines, never in an error string.
- Card text is rendered with interpolation only (no `innerHTML`).
- New card styles go in the new component, not `chat-pane.component.ts` (its style budget is full).

## Review Focus

- Two questions (or a question and a permission) open at once: shown one at a time, oldest first, each answered exactly once.
- Stop/Esc with a question open: adapter gets `{"action":"cancel"}`, card closes, status leaves Needs you.
- Submit with nothing picked: accepted with empty content, no error.
- Unsupported field or `mode: "url"`: declined at once, no card, one notice, tab status unchanged.
- hmux restart with a question open: card comes back from the relay log; one already answered does not.
- Answer for a card that is gone (cancelled, tab restarted): refused, nothing written.
- Answer naming an unknown field or an option not in the schema: refused with `AcpError::BadAnswer`, card stays.
- Option title or preview containing `<b>` or `${…}`: shown as plain text.

---

### Task 1: Parse and validate elicitation forms (pure)

**Files:**
- Create: `src-tauri/src/acp_runtime/elicit.rs` (add `mod elicit;` and `pub use elicit::{QuestionField, QuestionOption, FieldKind};` in `mod.rs`)

**Interfaces:**
- Produces:
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize)] pub struct QuestionOption { pub value: String, pub title: String, pub description: Option<String>, pub preview: Option<String> }`
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize)] #[serde(tag = "kind", rename_all = "snake_case")] pub enum FieldKind { Single { options: Vec<QuestionOption> }, Multi { options: Vec<QuestionOption> }, Text }`
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize)] pub struct QuestionField { pub key: String, pub title: Option<String>, pub description: Option<String>, #[serde(flatten)] pub kind: FieldKind }`
  - `pub fn parse_form(params: &Value) -> Option<(String, Vec<QuestionField>)>` — `(message, fields)`; `None` for `mode != "form"` or any unsupported field; fields in schema property order (use `serde_json` with `preserve_order`, or order by the numeric index in `question_<i>[_custom]` keys then key).
  - `pub fn answer_content(fields: &[QuestionField], content: &Value) -> Result<Value, String>` — returns the cleaned `content` object; `Err` names the field key (never the value) for an unknown key, a `Single` value that is not an option, a `Multi` entry that is not an option, or a wrong JSON type.

- [ ] **Step 1: Failing tests** in `elicit.rs`, named `parses_single_select_with_other`, `parses_multi_select_and_previews`, `several_questions_keep_message_and_descriptions`, `url_mode_is_unsupported`, `boolean_field_is_unsupported`, `plain_string_is_text`, `answer_accepts_valid_and_empty`, `answer_rejects_unknown_key_and_non_option`. Build the inputs from the adapter's exact shapes (see Global Constraints); one test uses the single-question shape (`message` = question text, no per-field description).
- [ ] **Step 2:** `cargo test -p hmux elicit` — FAIL (module missing).
- [ ] **Step 3:** Implement the two functions and types above. Option `title` falls back to `const`; `enum` strings map to options with `title == value`.
- [ ] **Step 4:** `cargo test -p hmux elicit` — PASS.
- [ ] **Step 5:** Commit `feat(acp): parse elicitation forms into question fields`.

---

### Task 2: Runtime — capability, card, answer, cancel, replay

**Files:**
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`AcpTabState`, `AcpError`, `initialize` call ~line 918, `on_message` ~1756, `cancel_turn` ~960, `answer_permission` ~976, settled-response arm ~1604, `on_live` ~1638, every `AcpTabState::Permission { .. }` match site: `grep -n "Permission {" mod.rs`)
- Modify: `src-tauri/src/acp_runtime/tests.rs` (fake adapter: `Script.question`, `Script.question_mode_url`; `Seen.initialize: Option<Value>`, `Seen.question_answers: Vec<Value>`)
- Create: `src-tauri/tests/fixtures/acp/elicitation.jsonl` (hand-written now from the adapter source; replaced by a real recording in Task 5)

**Interfaces:**
- Consumes: Task 1 `parse_form`, `answer_content`, `QuestionField`.
- Produces:
  - `AcpTabState::Question { request_id: String, message: String, fields: Vec<QuestionField> }` (serde tag `question`).
  - `AcpError::BadAnswer(String)` (Display: `the answer doesn't match the question ({field})`).
  - `pub enum QuestionAnswer { Accept(Value), Decline }`
  - `pub fn answer_question(&self, agent_id: &str, request_id: &str, answer: QuestionAnswer) -> Result<(), AcpError>` — stale/unknown card → `NoSuchPermission`; `tab.reattaching` → `Busy`; bad content → `BadAnswer`.
- The `tab.permissions` queue holds both card kinds (update its doc comment). Cancel/stop reply per kind: permission `{"outcome":{"outcome":"cancelled"}}`, question `{"action":"cancel"}`. Treat `Question` like `Permission` in every busy/stoppable match.

- [ ] **Step 1: Failing tests** in `tests.rs`: `initialize_advertises_form_elicitation` (`seen.initialize` has `clientCapabilities.elicitation.form == {}`); `question_request_shows_card_and_needs_you`; `answer_question_accept_writes_content_and_resumes` (assert `seen.question_answers == [json!({"action":"accept","content":{"question_0":"Blue"}})]`, status leaves Needs you); `answer_question_decline_writes_decline`; `cancel_answers_open_question_as_cancelled` (`{"action":"cancel"}`); `question_after_permission_waits_its_turn` (two open, oldest first, each answered once); `unsupported_form_is_declined_with_notice_and_no_card` (url mode and a boolean field; `config_error` recorded once, state stays Running); `bad_answer_is_refused_and_card_stays`; `stale_answer_is_refused_and_nothing_written`; `replayed_question_rebuilds_card_and_answered_one_does_not` (use the host-replay helpers the existing permission replay tests use: `grep -n "replay" tests.rs`).
- [ ] **Step 2:** `cargo test -p hmux acp_runtime` — the new tests FAIL.
- [ ] **Step 3:** Add the `elicitation/create` arm in `on_message` before the generic `(Some(_), Some(rpc))` arm: `parse_form` → `Question` card pushed on `tab.permissions` (first one also `set_state` + `hook(ToolStarting{"AskUserQuestion"})`); `None` → write decline (unless `tab.quiet`) and `sink.config_error`. Add the capability to `initialize`. Implement `answer_question` on the model of `answer_permission` (hook `ToolFinished` only when the queue empties). Update `cancel_turn` and the settled-response arm.
- [ ] **Step 4:** `cargo test -p hmux acp_runtime` — all PASS, including the existing permission tests unchanged.
- [ ] **Step 5:** Commit `feat(acp): Claude tabs answer elicitation questions`.

---

### Task 3: Command and UI API

**Files:**
- Modify: `src-tauri/src/commands.rs` (after `acp_permission`), `src-tauri/src/lib.rs:371` (register), `ui/src/app/api.service.ts` (state type near line 87, method near 458), `ui/src/app/mock-api.ts` (state handling near 539–590)
- Test: `ui/src/app/api.service.spec.ts`, `ui/src/app/mock-api` usage in `chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: Task 2 `answer_question`, `QuestionAnswer`.
- Produces:
  - Rust: `#[tauri::command(async)] pub fn acp_answer_question(state, agent_id: String, request_id: String, action: String, content: Option<Value>) -> CmdResult<()>`; `action` is `"accept"` or `"decline"`, anything else is an error string.
  - TS: `export interface QuestionOption { value: string; title: string; description?: string; preview?: string }`; `export type QuestionField = { key: string; title?: string; description?: string } & ({ kind: 'single'; options: QuestionOption[] } | { kind: 'multi'; options: QuestionOption[] } | { kind: 'text' })`; `AcpTabState` gains `{ type: 'question'; request_id: string; message: string; fields: QuestionField[] }`; `AgmenApi.acpAnswerQuestion(agentId: string, requestId: string, action: 'accept' | 'decline', content?: Record<string, string | string[]>): Promise<void>`.

- [ ] **Step 1: Failing tests:** `api.service.spec.ts` `acpAnswerQuestion invokes acp_answer_question with camelCase args`; a Rust unit test `acp_answer_question_rejects_unknown_action` if the command body has a helper, otherwise cover it in Task 2's runtime tests.
- [ ] **Step 2:** `npm --prefix ui test -- --watch=false api.service` — FAIL.
- [ ] **Step 3:** Implement the command, registration, TS types and method; mock-api: a `question` state (scripted by the same trigger the mock uses for `permission`) and `acpAnswerQuestion` that returns the tab to `running`.
- [ ] **Step 4:** `npm --prefix ui test -- --watch=false` and `cargo build -p hmux` — PASS.
- [ ] **Step 5:** Commit `feat: acp_answer_question command and UI api`.

---

### Task 4: Question card component

**Files:**
- Create: `ui/src/app/question-card.component.ts`, `ui/src/app/question-card.component.spec.ts`
- Modify: `ui/src/app/chat-pane.component.ts` (render next to the permission block ~line 107; add `'question'` beside `'permission'` in `busy` ~455, `stoppable` ~465, `footStatus` ~534 ("Waiting for your answer"), the queue checks ~834 and ~966), `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: Task 3 `QuestionField`, `AcpTabState` question variant.
- Produces: `<hmx-question-card [card]="q" (submit)="answerQuestion($event)" (skip)="skipQuestion()">` where `submit` emits `Record<string, string | string[]>` containing only fields the owner filled (a `single` with no pick, an empty `multi`, a blank `text` are omitted).

- [ ] **Step 1: Failing tests** (`question-card.component.spec.ts`): `renders_single_as_radios_multi_as_checkboxes_text_as_input`; `shows_title_description_and_option_description`; `preview_shows_for_selected_option_in_monospace_pre`; `submit_emits_only_filled_fields`; `submit_with_nothing_picked_emits_empty_object`; `skip_emits_skip`; `arrow_keys_move_and_space_ticks_and_enter_submits`; `markup_in_text_is_not_rendered` (option title `<b>x</b>`, preview `${a}` appear literally). In `chat-pane.component.spec.ts`: `question_state_shows_card_and_answer_calls_api` (`acpAnswerQuestion(id, request_id, 'accept', {question_0: 'Blue'})`), `skip_calls_api_with_decline`, `question_state_disables_send_like_permission`.
- [ ] **Step 2:** `npm --prefix ui test -- --watch=false question-card chat-pane` — FAIL.
- [ ] **Step 3:** Implement the standalone component (signals; own styles incl. a `max-height` scroll for long previews; Submit primary, Skip secondary; `role="group"` `aria-label="Question from Claude"`) and wire it into the chat pane.
- [ ] **Step 4:** `npm --prefix ui test -- --watch=false` — PASS; `npx ng build --configuration development` has no style-budget warning.
- [ ] **Step 5:** Commit `feat(ui): question card for Claude tabs`.

---

### Task 5: Verify against the real adapter, QA, docs

**Files:**
- Modify: `src-tauri/tests/fixtures/acp/elicitation.jsonl` (real recording), `docs/qa/QA.md` (rows), `docs/acp-claude-spike.md` (short "Questions" section)

- [ ] **Step 1:** Record a real run with the bundled adapter (same method as the other fixtures, see their header comments): initialize with `elicitation.form`, a prompt that makes Claude call AskUserQuestion with one single-select question, then a two-question multi-select run. Replace the hand-written fixture; adjust Task 1/2 test inputs if the real shapes differ, and say so in the commit.
- [ ] **Step 2:** `cargo test --workspace && cargo test -p hmux --features dev && cargo test -p hmux --features qa && npm --prefix ui test -- --watch=false` — all PASS (run once, here, per the owner's rule).
- [ ] **Step 3:** Ask the owner before launching any app (the e2e/QA scripts quit a running prod hmux). Then brief the hmux-qa agent (`docs/qa/AGENT.md`) to cover: one question, two questions, multi-select, "Other" text, Skip, Esc mid-question, a question from a subagent (lands in its own tab), a question while a permission is open, hmux restart with a question open. Record results in `docs/qa/QA.md`.
- [ ] **Step 4:** Commit `docs: question card QA rows and fixture`.
