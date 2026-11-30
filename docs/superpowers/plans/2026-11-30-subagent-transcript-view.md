# Subagent Transcript View Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Opening a subagent chip shows a structured, live transcript inside the tab: pinned prompt, grouped tool calls with results, a status line with elapsed time and tokens, and a stuck indicator. View only.

**Architecture:** The Rust reader turns transcript JSONL into typed `Block`s (replacing flat `Row`s) plus `Stats`. The Angular side merges tool calls with their results and groups them in a pure function (`buildView`), then renders small components. The panel keeps its current inputs and outputs, so `app.component.ts` does not change.

**Tech Stack:** Rust (`src-tauri`, serde, tempfile tests), Angular signals + vitest (`ui`), `hmux-qa` agent for the end-to-end run.

**Spec:** `docs/superpowers/specs/2026-11-30-subagent-transcript-view-design.md`

## Global Constraints

- No inbox writes, no new input box, no teammate detection, no `messageRoute` field, no delivery state. The existing "Message via lead" button and `messageLead` output stay exactly as they are (open QA bug B-6 about it is out of scope).
- Transcript text goes to the window only and is never logged.
- Per-text clip stays 2000 characters; parsed line limit stays 64 KiB (`MAX_LINE`); read chunk stays 4 MiB (`CHUNK`); skipped record types stay `api-request*`, `data-flow*`, `attachment`.
- The view keeps the prompt block pinned plus the latest 1000 blocks; older ones collapse into "N earlier blocks hidden".
- Poll about 500 ms, only while the panel is open.
- Finished/running comes from `SubagentDto.running`, never from transcript contents. Stuck indicator only while running.
- The panel's existing test "read-only: no input field" must keep passing.
- No new crate dependency: timestamps are parsed by a small hand-written UTC ISO-8601 function.
- Commit after every task. Commit messages end with `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`.

## Review Focus

1. A tool call with no result yet (still running) renders as active, not as an error (Task 5, Task 7).
2. A `tool_result` whose `tool_use_id` matches no call (call fell off the cap or a skipped line) renders as a bare result row, not a crash (Task 5).
3. Parallel tool calls arrive as separate assistant records; a result can arrive before a later call is printed (Task 2, Task 5).
4. A transcript with zero timestamps or one record: elapsed shows nothing rather than NaN or negative (Task 3, Task 6).
5. A very long or binary-ish tool result is clipped, with "show more", and never freezes the list (Task 3, Task 7).

---

## File Structure

- `src-tauri/src/subagent_transcript.rs` (modify): `Block`, `Stats`, `Chunk`, parsing, summarizers, `read_blocks`. Keep `resolve`, `transcript_path`, `safe_name`.
- `src-tauri/src/subagent_transcript/iso.rs` (create): `parse_iso_ms`. Declared with `mod iso;` in the parent.
- `src-tauri/src/commands.rs` (modify, `subagent_transcript` command at ~line 187).
- `src-tauri/testdata/subagent/*.jsonl` (create): scrubbed real fixtures.
- `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts` (modify): `TranscriptChunk` type.
- `ui/src/app/transcript-view.ts` + `.spec.ts` (create): pure grouping/merging.
- `ui/src/app/transcript-status.ts` + `.spec.ts` (create): pure elapsed/tokens/stuck helpers.
- `ui/src/app/transcript-blocks.component.ts` (create): renders the view model (prompt, groups, calls, text).
- `ui/src/app/subagent-panel.component.ts` + `.spec.ts` (modify): container, polling, cap, status line.
- `docs/qa/QA.md` and a new report under `docs/qa/` (modify/create).

---

### Task 1: Scrubbed real fixtures

**Files:**
- Create: `src-tauri/testdata/subagent/short.jsonl`, `tool_error.jsonl`, `parallel_tools.jsonl`, `src-tauri/testdata/subagent/README.md`

**Interfaces:**
- Produces: three committed fixtures every later Rust test loads with `include_str!("../testdata/subagent/<name>.jsonl")` (path relative to `src-tauri/src/`).

- [ ] **Step 1:** Pick sources from `~/.claude/projects/*/*/subagents/agent-*.jsonl`: one short transcript (under 30 records), one containing a `tool_result` with `is_error: true`, one where a single assistant turn is followed by several `tool_use` records before their results. Use `ls -S` and `python3 -I` to find them by record shape (record shapes seen: `user` string prompt; `assistant` with exactly one of `thinking` / `text` / `tool_use`; `user` with `tool_result` plus `toolUseResult`; all with `timestamp` and `isSidechain`).
- [ ] **Step 2:** Scrub with a throwaway `python3 -I` script (not committed): drop `api-request*`, `data-flow*`, `attachment` records; replace `/Users/<name>` paths with `/Users/test`; replace tool result text longer than 200 characters with `"<scrubbed N chars>"`; replace thinking text with `"..."`; keep every structural field (`type`, `message.content[].type`, `tool_use.id`, `tool_use_id`, `timestamp`, `message.usage`, `toolUseResult` keys).
- [ ] **Step 3:** Write `README.md` listing what each fixture covers and how it was scrubbed. If no real transcript contains a message from the lead, say so there; the spec's `Message` block is dropped for this round (YAGNI) and the lead's message renders as a plain prompt-style text block.
- [ ] **Step 4:** Verify each file is valid line-delimited JSON: `python3 -I -c "import json,sys; [json.loads(l) for l in open(sys.argv[1])]" <file>` exits 0 for all three.
- [ ] **Step 5:** Commit: `test(subagents): scrubbed real transcript fixtures`.

---

### Task 2: `Block` model and parser

**Files:**
- Modify: `src-tauri/src/subagent_transcript.rs`
- Test: same file, `mod tests` (replace the old `Row` tests)

**Interfaces:**
- Produces:
```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Prompt { text: String },
    Thinking { text: String },
    Text { text: String },
    ToolUse { id: String, name: String, arg: String, ts_ms: Option<u64> },
    ToolResult { tool_use_id: String, is_error: bool, summary: String, text: String, ts_ms: Option<u64> },
}
pub fn read_blocks(path: &Path, from: u64, max_blocks: usize) -> (Vec<Block>, Stats, u64);
```
  (`Stats` is defined in Task 4; until then return `(Vec<Block>, u64)` and add `Stats` in Task 4.)
- The first `user` record whose content is a plain string, or a single `text` item, at byte offset 0 becomes `Prompt`; later user text becomes `Text`.

- [ ] **Step 1: Write failing tests** against the Task 1 fixtures, named: `short_fixture_yields_prompt_then_text_and_tools`, `tool_error_fixture_marks_the_result_as_error`, `parallel_tools_fixture_emits_each_tool_use_before_its_result`, `thinking_with_empty_text_is_dropped`, `unknown_record_types_and_shapes_are_skipped_not_fatal`. Keep the existing tests for partial last line, oversized/garbage lines, `max_blocks` resume offset, and clip, adapted to `Block`.
- [ ] **Step 2:** Run `cargo test -p hmux subagent_transcript` — expect FAIL (`read_blocks` not defined).
- [ ] **Step 3:** Implement `read_blocks`, keeping the tailing logic of `read_rows` unchanged (offset semantics, partial line, giant-line skip). Map `tool_use` items to `ToolUse` with `id` from the item, `tool_result` items to `ToolResult` with `tool_use_id`, `is_error` from the item (default false). `arg` and `summary` are empty strings until Task 3. Remove `Row`, `rows_of`, `read_rows`, `tool_summary`.
- [ ] **Step 4:** Run the tests — expect PASS.
- [ ] **Step 5:** Update `commands.rs` `subagent_transcript` to call `read_blocks(&path, from, 500)` and return `Chunk { blocks, offset }`; fix `cargo build -p hmux`.
- [ ] **Step 6:** Commit: `feat(subagents): parse transcripts into typed blocks`.

---

### Task 3: Per-tool summarizers

**Files:**
- Modify: `src-tauri/src/subagent_transcript.rs`

**Interfaces:**
- Produces: `fn arg_summary(name: &str, input: &serde_json::Value) -> String` and `fn result_summary(name: &str, tool_use_result: &serde_json::Value, content: &str, is_error: bool, ms: Option<u64>) -> String`. `ToolResult.summary` is filled by `result_summary`; `ToolUse.arg` by `arg_summary`. `ToolResult.text` is the clipped (2000 chars) full result text.

- [ ] **Step 1: Write failing tests:** `arg_summary("Bash", {"command":"ls -la"}) == "ls -la"`; `arg_summary("WebSearch", {"query":"x"}) == "\"x\""`; `arg_summary("Read", {"file_path":"/a/b.rs"}) == "/a/b.rs"`; `arg_summary("Grep", {"pattern":"foo"}) == "\"foo\""`; an unknown tool falls back to the first of `command, file_path, path, pattern, query, url, description, prompt`, else empty. `result_summary` cases: WebSearch with a duration of 5000 ms gives `Did 1 search in 5s`; Read with 120 lines gives `Read 120 lines`; Bash gives `Ran command` or the first non-empty output line, clipped to 80 chars; `is_error` gives `Error: <first line>`; empty content gives `No output`.
- [ ] **Step 2:** Run — expect FAIL.
- [ ] **Step 3:** Implement both. Derive line counts from `toolUseResult` fields when present (`stdout`, `numLines`, `filenames`), falling back to counting lines of `content`. Never panic on unexpected `toolUseResult` shapes (it may be a string, object or null).
- [ ] **Step 4:** Run — expect PASS. Add a test that an unexpected `toolUseResult` (a bare string, an array, `null`) yields a non-empty summary and no panic (Review Focus 5).
- [ ] **Step 5:** Commit: `feat(subagents): one-line summaries for tool calls and results`.

---

### Task 4: Timestamps, tokens, `Stats`

**Files:**
- Create: `src-tauri/src/subagent_transcript/iso.rs`
- Modify: `src-tauri/src/subagent_transcript.rs`, `src-tauri/src/commands.rs`

**Interfaces:**
- Produces: `pub fn parse_iso_ms(s: &str) -> Option<u64>` (UTC `YYYY-MM-DDTHH:MM:SS[.fff]Z` only; anything else `None`); `#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)] pub struct Stats { pub first_ts_ms: Option<u64>, pub last_ts_ms: Option<u64>, pub out_tokens: u64, pub tool_count: u64 }`; `Chunk { pub blocks: Vec<Block>, pub stats: Stats, pub offset: u64 }`; `read_blocks` returns `(Vec<Block>, Stats, u64)`.
- `Stats` covers only the chunk just read; the frontend accumulates.

- [ ] **Step 1: Write failing tests:** `parse_iso_ms("2026-11-30T14:52:08.685Z") == Some(1796050328685)` (verify the constant with `python3 -c` first and use the real value); a leap-day date; `parse_iso_ms("garbage") == None`; `parse_iso_ms("2026-11-30T14:52:08+01:00") == None`. Stats tests on the short fixture: `first_ts_ms <= last_ts_ms`, `out_tokens` equals the sum of `message.usage.output_tokens` over its assistant records, `tool_count` equals the number of `ToolUse` blocks; an empty or timestamp-free file gives `Stats::default()`.
- [ ] **Step 2:** Run — expect FAIL.
- [ ] **Step 3:** Implement `iso.rs` with a days-from-civil calculation (no crate). Fill `ToolUse.ts_ms` / `ToolResult.ts_ms` from the record `timestamp`, update `Stats` while parsing, and compute the duration passed to `result_summary` from the matching call's timestamp when both are in the same chunk (else `None`).
- [ ] **Step 4:** Run `cargo test -p hmux` — expect PASS. Update the `subagent_transcript` command to return the new `Chunk`.
- [ ] **Step 5:** Commit: `feat(subagents): timestamps, token counts and chunk stats`.

---

### Task 5: Frontend types and the `buildView` function

**Files:**
- Modify: `ui/src/app/api.service.ts`, `ui/src/app/mock-api.ts`
- Create: `ui/src/app/transcript-view.ts`, `ui/src/app/transcript-view.spec.ts`

**Interfaces:**
- Produces in `api.service.ts`:
```ts
export type TranscriptBlock =
  | { kind: 'prompt'; text: string }
  | { kind: 'thinking'; text: string }
  | { kind: 'text'; text: string }
  | { kind: 'tool_use'; id: string; name: string; arg: string; ts_ms: number | null }
  | { kind: 'tool_result'; tool_use_id: string; is_error: boolean; summary: string; text: string; ts_ms: number | null };
export interface TranscriptStats { first_ts_ms: number | null; last_ts_ms: number | null; out_tokens: number; tool_count: number }
export interface TranscriptChunk { blocks: TranscriptBlock[]; stats: TranscriptStats; offset: number }
```
- Produces in `transcript-view.ts`:
```ts
export type Category = 'search' | 'read' | 'shell' | 'edit' | 'web' | 'other';
export interface CallView { id: string; name: string; arg: string; category: Category; result: { isError: boolean; summary: string; text: string } | null; startedMs: number | null }
export type Item =
  | { type: 'prompt'; text: string }
  | { type: 'text'; text: string }
  | { type: 'thinking'; text: string }
  | { type: 'group'; calls: CallView[]; active: boolean }
  | { type: 'orphan_result'; summary: string; text: string; isError: boolean };
export function buildView(blocks: TranscriptBlock[]): Item[];
export function groupSummary(calls: CallView[]): string;
export function categoryOf(toolName: string): Category;
```

- [ ] **Step 1: Write failing specs:** `merges a result into its call by id`; `consecutive tool calls with no text between them form one group`; `assistant text between calls splits groups`; `a call without a result makes the last group active`; `an orphan result becomes orphan_result and does not throw`; `groupSummary` for 1 Grep + 6 Bash gives `Searched for 1 pattern, ran 6 shell commands`; for 2 Read + 1 Edit gives `Read 2 files, edited 1 file`; singular/plural both covered; `categoryOf` mapping: Grep/Glob search, Read read, Bash shell, Edit/Write/NotebookEdit edit, WebSearch/WebFetch web, everything else other (an `other` call is counted as `used N other tools` in the summary).
- [ ] **Step 2:** Run `cd ui && npx ng test --watch=false --include='src/app/transcript-view.spec.ts'` — expect FAIL.
- [ ] **Step 3:** Implement `buildView` (single pass; keep a `Map<string, CallView>` for merging) and `groupSummary`. Update `TranscriptChunk` in `api.service.ts`; `mock-api.ts` `subagentTranscript` returns `{ blocks: [], stats: { first_ts_ms: null, last_ts_ms: null, out_tokens: 0, tool_count: 0 }, offset: 0 }`.
- [ ] **Step 4:** Run — expect PASS.
- [ ] **Step 5:** Commit: `feat(ui): merge and group transcript blocks into a view model`.

---

### Task 6: Status helpers

**Files:**
- Create: `ui/src/app/transcript-status.ts`, `ui/src/app/transcript-status.spec.ts`

**Interfaces:**
- Produces:
```ts
export interface Totals { firstMs: number | null; lastMs: number | null; outTokens: number }
export function addStats(t: Totals, s: TranscriptStats): Totals;   // firstMs = min, lastMs = max, tokens summed
export function formatElapsed(ms: number): string;                  // 7s, 1m 05s, 1h 02m
export function formatTokens(n: number): string;                    // 842, 77.1k
export function statusLine(t: Totals, running: boolean, nowMs: number, verb: string): string | null;
export function stuckFor(t: Totals, running: boolean, nowMs: number, thresholdMs: number): number | null;
export const VERBS: readonly string[];
```
  `statusLine` returns `"<verb>… (<elapsed> · ↓ <tokens>)"` while running, `"Done in <elapsed> · <tokens> tokens"` when finished, `null` when `firstMs` is null. Elapsed while running is `nowMs - firstMs`, when finished `lastMs - firstMs`; never negative. `stuckFor` returns idle milliseconds (`nowMs - lastMs`) only when running and above the threshold, else `null`.

- [ ] **Step 1: Write failing specs** with the examples above: `formatElapsed(40_000) == '40s'`, `formatElapsed(65_000) == '1m 05s'`; `formatTokens(77_100) == '77.1k'`, `formatTokens(842) == '842'`; running vs finished lines; `null` with no timestamps (Review Focus 4); clock skew (`nowMs < firstMs`) clamps to `0s`; `stuckFor` null when finished or below threshold.
- [ ] **Step 2:** Run — expect FAIL. **Step 3:** Implement. **Step 4:** Run — expect PASS.
- [ ] **Step 5:** Commit: `feat(ui): elapsed, token and stuck helpers for the transcript status line`.

---

### Task 7: Components and the panel rewrite

**Files:**
- Create: `ui/src/app/transcript-blocks.component.ts`
- Modify: `ui/src/app/subagent-panel.component.ts`, `ui/src/app/subagent-panel.component.spec.ts`

**Interfaces:**
- Consumes: `buildView`, `Item`, `groupSummary`, `Totals`, `addStats`, `statusLine`, `stuckFor`, `VERBS`, `HmuxApi.subagentTranscript(agentId, subId, offset): Promise<TranscriptChunk>`.
- Produces: `TranscriptBlocksComponent` (`selector: 'hmx-transcript-blocks'`, inputs `items: Item[]`, `hiddenCount: number`); `SubagentPanelComponent` keeps its inputs `agentId`, `sub` and outputs `closed`, `messageLead`.

- [ ] **Step 1: Write failing component tests** in `subagent-panel.component.spec.ts` (keep the existing helper style and the existing tests that still apply: label shown, no input field, close and Message-via-lead outputs, scroll-stick behaviour; rewrite row-based ones for blocks):
  - `renders the prompt block, clipped to 6 lines with an expand control`.
  - `a collapsed group shows the summary text and expands to ● Name("arg") with an indented ⎿ result`.
  - `the active group is expanded and shows the running tool`.
  - `thinking is collapsed by default`.
  - `a result longer than 2000 chars shows "show more"` (Review Focus 5).
  - `status line shows "<verb>… (… · ↓ …)" while running and "Done in …" when finished`.
  - `shows "no activity for Ns" when running and the last timestamp is older than 30 s` (threshold constant `STUCK_MS = 30_000`).
  - `keeps the prompt and only the latest 1000 blocks, with "N earlier blocks hidden"`.
  - `polls every 500 ms and stops on destroy` (fake timers).
  - `header reads "From main · <label>"` and the meta line still shows running/finished.
- [ ] **Step 2:** Run `cd ui && npx ng test --watch=false --include='src/app/subagent-panel.component.spec.ts'` — expect FAIL.
- [ ] **Step 3:** Implement. The panel accumulates `blocks` (cap: pinned first prompt + latest 1000, `hiddenCount` counted), `Totals` via `addStats`, calls `buildView` in a `computed`, polls at 500 ms with the existing `busy` guard and stick-to-bottom logic, and picks the spinner verb by `Math.floor(nowMs / 4000) % VERBS.length` (tests inject a fixed clock). `TranscriptBlocksComponent` renders items; group expand state is a `Set<string>` keyed by the first call id in the group. Reuse the existing CSS variables; tool lines use the existing `#c8a86b`-style accent. Leave a spacer region at the bottom of the panel (no input) for later messaging work. No new `Message via lead` behaviour.
- [ ] **Step 4:** Run the panel and `transcript-*` specs — expect PASS. Then run the whole UI suite: `cd ui && npx ng test --watch=false` — expect PASS.
- [ ] **Step 5:** Commit: `feat(ui): structured subagent transcript view`.

---

### Task 8: Full verification, QA entry, end-to-end run

**Files:**
- Modify: `docs/qa/QA.md`; Create: `docs/qa/2026-11-30-subagent-transcript-view-qa-report.md` (written by the QA run)

- [ ] **Step 1:** Run `npm test` at the repo root (cargo workspace, `--features dev`, `--features qa`, UI) — expect all PASS.
- [ ] **Step 2:** Add test-plan rows to `docs/qa/QA.md` for the view: prompt block, grouping and summary text, active group, status line while running and after finishing, stuck indicator, long result "show more", 1000-block cap and hidden marker, still read-only, "Message via lead" unchanged.
- [ ] **Step 3:** Build the isolated QA app (`scripts/build-qa.sh --open`; it targets the QA flavour only). Never run `scripts/e2e-phase1.sh` or anything that quits the owner's running hmux.
- [ ] **Step 4:** Spawn the `hmux-qa` agent ("qa test", brief `docs/qa/AGENT.md`) with this scenario: in the QA app, have a lead spawn a background subagent that runs three foreground `sleep 25` commands one at a time, then edits nothing. Check each QA.md row above against the live panel. Any nested `claude` used for setup runs with `HMUX_*`, `TMUX` and `TMUX_PANE` unset.
- [ ] **Step 5:** The QA agent writes the report and updates the tracker; fix any FAIL it finds as separate commits, or log it as an open bug in QA.md.
- [ ] **Step 6:** Commit: `docs(qa): subagent transcript view cases and report`.
