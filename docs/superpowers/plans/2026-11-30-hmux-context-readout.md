# Context Readout Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A read-only `ctx 6%` readout in the pane footer, left of the model pill, showing how much of the agent's context window is used, amber from 70% and red from 90%.

**Architecture:** Same path as effort. `hmux-hook usage` forwards `context_window.used_percentage` from the statusLine JSON with the model; the app keeps it as a live, non-persisted value on the agent, emits it on `agent-model`, and the UI shows it while present. No new store field on disk, no restart behaviour.

**Tech Stack:** Rust (hmux-core, hmux-hook, src-tauri), Angular (ui/).

**Spec:** the approved design in the conversation (no separate spec): label `ctx N%`; order `ctx`, model pill, effort pill; muted normally, amber ≥ 70, red ≥ 90; tooltip "Context window: N% used"; hidden when unreported or `null` (after `/clear`, before the first message, after an app relaunch until the next push); not persisted; no click action.

## Global Constraints

- Source: statusLine `context_window.used_percentage` (number 0–100, or `null`). A line from an agent that carries a model but a `null`/missing/non-number percentage clears the value; values are clamped to 0–100 and rounded to a whole percent for display; NaN/inf/negative are treated as missing.
- Pill is for Claude tabs only (`showsModel`), shown only while a value is present.
- Thresholds: `warn` at ≥ 70, `danger` at ≥ 90 (exact boundaries tested).
- Look: same `.hmx-pill` styling as its neighbours but not interactive (no hover border, default cursor, not focusable, no button role); `role="status"`-free plain text with a `title`; aria-label `Context window: N% used`.
- Not persisted (`#[serde(skip)]`), not part of restart args.
- Build/test in hmux Dev or hmux QA only; ask before launching any app; never run `scripts/e2e-phase1.sh`.

## Review Focus

- `null`, absent, string, NaN, negative, > 100 values in the payload.
- A statusline push without `context_window` at all (older Claude) → readout hidden, nothing stored.
- 69/70/89/90/100 percent boundaries; 0% shows "ctx 0%".
- Repeated identical pushes → no store write, no event.
- App relaunch → readout hidden until the next push (not persisted).

---

### Task 1: Hook forwards the context percentage

**Files:** Modify `crates/hmux-core/src/ipc.rs` (`UsageMessage`), `crates/hmux-hook/src/usage.rs`; tests in both.

**Interfaces — Produces:** `UsageMessage.context_pct: Option<f64>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`); `UsageMessage::agent_context(&self) -> Option<(&str, Option<f64>)>` — `Some((agent_id, pct))` when the message has a non-empty agent id AND carries model fields or a context value, `pct` = the value if finite, else `None` (meaning "clear"); `None` for a usage-only line. `usage::message` sets `context_pct` from `v["context_window"]["used_percentage"]` (finite number → clamped 0..=100) when `agent_id` is set; the existing "agent_id is set when model/effort present" rule also holds when only a context value is present.

- [ ] **Step 1: Failing tests** — `ipc`: `usage_wire_with_context_round_trips`, `agent_context_needs_agent_and_a_model_or_context_line`. `usage.rs`: `context_percentage_is_forwarded_with_agent_id`, `context_without_agent_id_is_dropped`, `context_null_string_nan_negative_over_100` (null/"x" → `None` but the line still carries the model; `-5` → treated as missing; `140` → 100), `payload_without_context_window_leaves_it_unset`.
- [ ] **Step 2:** `cargo test -p hmux-core ipc && cargo test -p hmux-hook usage` — FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** both commands — PASS.
- [ ] **Step 5: Commit** `feat(hook): forward the context percentage from the statusline`.

### Task 2: App tracks and emits it

**Files:** Modify `crates/hmux-core/src/store.rs`, `src-tauri/src/agent_model.rs`, `src-tauri/src/commands.rs`; tests in each.

**Interfaces — Produces:** `Agent.context_pct: Option<f64>` (`#[serde(skip)]`); `Store::set_agent_context(&mut self, id: &AgentId, pct: Option<f64>) -> bool` (true only when the rounded value changes; rounds to a whole percent); `AgentModelEvent.context_pct: Option<f64>` (camelCase `contextPct`, null when none); `AgentDto.context_pct` (`contextPct`, skipped when none). `apply_model` applies `msg.agent_context()` and returns an event when the model, the effort or the context changed.

- [ ] **Step 1: Failing tests** — `store`: `set_agent_context_rounds_and_reports_change_only`, `context_is_not_persisted`. `agent_model`: `context_report_is_stored_and_emitted_once`, `model_line_with_null_context_clears_it`, `usage_only_line_does_not_touch_context`, `unknown_agent_context_ignored`. `commands`: `agent_dto_includes_context_pct`. Update the existing event JSON expectations to include `"contextPct": null`.
- [ ] **Step 2:** `cargo test -p hmux-core store && cargo test -p hmux --features dev agent_model agent_dto` — FAIL.
- [ ] **Step 3:** Implement; fix `Agent {…}` literals in tests.
- [ ] **Step 4:** `cargo test --workspace --features hmux/dev` — PASS.
- [ ] **Step 5: Commit** `feat(app): track the agent's context usage`.

### Task 3: The readout in the footer

**Files:** Create `ui/src/app/ctx.ts`, `ui/src/app/ctx.spec.ts`, `ui/src/app/ctx-meter.component.ts`, `ui/src/app/ctx-meter.component.spec.ts`; modify `api.service.ts` (`AgentDto.contextPct?: number | null`, `AgentModelEvent.contextPct?: number | null`), `app.component.ts` (patch + footer), `app.component.spec.ts`.

**Interfaces — Produces:** `ctxLevel(pct: number): 'ok' | 'warn' | 'danger'` (≥ 90 danger, ≥ 70 warn); `showsCtx(agent: AgentDto): boolean` (`showsModel(agent)` and `contextPct` is a finite number); `hmx-ctx-meter` with `agent = input.required<AgentDto>()` rendering `<span class="hmx-pill ctx" [class.warn] [class.danger] [attr.title] [attr.aria-label]>ctx {{ rounded }}%</span>`; footer renders it first inside `.pf-right`, before the model picker, when `showsCtx(a)`; `onAgentModel` patches `contextPct` when the event carries it (including `null`).

- [ ] **Step 1: Failing tests** — `ctx.spec`: `levels_at_the_boundaries` (0/69/69.9→ok, 70/89→warn, 90/100→danger), `shows_ctx_only_for_claude_tabs_with_a_number`. component: `renders_rounded_percent_and_tooltip`, `zero_percent_is_shown`, `warn_and_danger_classes`, `is_not_interactive` (no button, no tabindex, not focusable), `aria_label`. app: `agent_model_event_patches_context`, `footer_shows_ctx_left_of_the_model_pill_only_when_reported`, `ctx_disappears_when_the_event_carries_null`.
- [ ] **Step 2:** `cd ui && npx ng test --watch=false --include='**/ctx*.spec.ts' --include='**/app.component.spec.ts'` — FAIL.
- [ ] **Step 3:** Implement (amber `#e0a030`-family and red from the existing palette variables; neighbours' size and font).
- [ ] **Step 4:** same command, then the model/effort picker specs — PASS.
- [ ] **Step 5: Commit** `feat(ui): context readout beside the model and effort pills`.

### Task 4: Check in the QA app (ask before launching)

- [ ] **Step 1:** Ask the owner, then `scripts/build-qa.sh --open`.
- [ ] **Step 2:** With the QA driver: add a project, `new-agent --kind shell`, simulate a statusline push with `hmux-hook usage` (`HMUX_AGENT_ID`, `HMUX_SOCKET` of the QA app) carrying model, effort and `context_window.used_percentage` 6, 72, 95, null; read it back with `hmux qa text '.pf-right .ctx'` (text, classes, title) and check the order of `.pf-right` children.
- [ ] **Step 3:** Record in `docs/phase4-notes.md`; commit `docs: context readout manual QA`.

---

## Self-review

Spec coverage: label/order/thresholds/tooltip (T3), hidden when unknown and after `/clear` (T1 null handling + T2 clear + T3 `showsCtx`), not persisted (T2), hook source (T1). Types: `context_pct`/`agent_context` (T1) used in T2; `contextPct` on event/DTO (T2) mirrored in T3.
