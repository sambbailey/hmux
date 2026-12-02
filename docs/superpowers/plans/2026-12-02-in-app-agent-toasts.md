# In-app agent toasts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When hmux is the active app and an agent the owner is not looking at finishes or needs them, show a clickable in-app toast instead of a macOS banner (which macOS never shows for the frontmost app).

**Architecture:** One decision point in `hooks_runtime::handle_msg_with` picks a surface per alert (banner, toast, none) from a pure function in `hmux-core`. A toast is a new `agent-toast` Tauri event carrying agent id, title, body and kind; both terminal Claude Code tabs and SDK Claude tabs already reach that point (the SDK path via `StatusSink` → `AcpSink`). The UI keeps a stack of up to 3 toasts next to the existing single update toast.

**Tech Stack:** Rust (hmux-core, src-tauri), Tauri events, Angular signals (ui), vitest.

**Spec:** `docs/superpowers/specs/2026-12-01-in-app-agent-toasts-design.md`

## Global Constraints

- Up to 3 toasts visible, newest last; each auto-hides after 6 s (6000 ms) or on dismiss/click.
- Toast title/body are exactly the banner's (`banner_for`), e.g. "Remux · backend" / "Finished".
- Click jumps to the agent (switching workspace), via the existing `focusAgent`.
- Needs-you toast uses the amber status colour (`--st-needs`), finished uses done (`--st-done`). Check the actual CSS variable names in `ui/src/styles.css` before use.
- App inactive: macOS banner exactly as today, no toast. Never both a banner and a toast for one alert.
- Governed by the existing Banners setting (off: neither). Toasts are silent; Sound applies to banners only.
- The existing update toast (`toast` signal, `showToast`) keeps working and its tests stay green.
- `app.component.ts` style budget is nearly full: put the new toast-stack styles in `ui/src/styles.css`.

## Review Focus

- Alert for the agent the owner is looking at, app active: no toast, no banner (pane focused).
- Banners setting off: no toast.
- Four alerts in a row: only the 3 newest show, oldest dropped.
- Toast for an agent deleted before click: click is a no-op, not an error.
- Update toast and agent toasts shown together: dismissing one leaves the other.
- Same agent alerts twice (Needs you, then Finished): both are shown, each with its own timer.

---

### Task 1: Pick a surface per alert (core + backend)

**Files:**
- Modify: `crates/hmux-core/src/status.rs` (replace `should_banner` and its test)
- Modify: `src-tauri/src/hooks_runtime.rs` (`EventSink`, `AppSink`, `AgentToastEvent`, the alert block ~line 405-428, RecSink tests)
- Modify: `src-tauri/src/acp_runtime/mod.rs` (`AcpSink`, `StatusSink`), `src-tauri/src/acp_runtime/app.rs` (`AppAcpSink`)

**Interfaces:**
- Produces: `hmux_core::status::AlertSurface { Banner, Toast, None }` and `pub fn alert_surface(view: ViewCtx) -> AlertSurface`.
- Produces: `EventSink::agent_toast(&mut self, _event: AgentToastEvent) {}` (default no-op) and `AcpSink::agent_toast(&self, _event: AgentToastEvent) {}` (default no-op), where `pub struct AgentToastEvent { agent_id: String, title: String, body: String, kind: String }`, serde camelCase, `kind` is `"needs-you"` or `"done"`.
- Produces: Tauri event `agent-toast` with that payload.

- [ ] **Step 1: Write failing tests**
  - `status.rs`: `alert_surface_toast_only_when_active_and_not_focused` asserts over all four `(pane_focused, app_active)` pairs: `(_, false)` → `Banner`; `(false, true)` → `Toast`; `(true, true)` → `None`.
  - `hooks_runtime.rs` tests (use the existing `RecSink`/fixture style; extend `RecSink` to record `agent_toast`): `active_unfocused_alert_toasts_and_does_not_banner` (app active, pane not focused, Needs-you hook → one toast with `kind == "needs-you"`, title/body equal `banner_for` output, zero banners); `inactive_alert_banners_and_does_not_toast`; `focused_alert_does_neither`; `banners_off_suppresses_toast`; `done_alert_toast_kind_is_done`.
- [ ] **Step 2: Run to verify failure**
  Run: `cargo test -p hmux-core status && cargo test -p hmux hooks_runtime`
  Expected: FAIL (`alert_surface`, `agent_toast` not defined).
- [ ] **Step 3: Implement**
  - `alert_surface` in `status.rs`; remove `should_banner` and update its test and the import in `hooks_runtime.rs`.
  - In `handle_msg_with`: after the `banners` check, `match alert_surface(view)`: `Banner` → current notify code; `Toast` → `sink.agent_toast(AgentToastEvent{..})` with `banner_for` title/body and kind from the `Alert` variant, plus an `eventlog::log("toast requested …")` line (ids only, as the banner log does); `None` → existing "pane focused" log.
  - `AppSink::agent_toast` emits `agent-toast`. `StatusSink` forwards to `self.0.agent_toast(e)`. `AppAcpSink::agent_toast` delegates to `AppSink(self.0.clone())`.
- [ ] **Step 4: Run to verify pass**
  Run: `cargo test -p hmux-core && cargo test -p hmux`
  Expected: PASS (all existing banner tests still pass; fix any that relied on `should_banner` semantics for the active-unfocused case: that case now toasts).
- [ ] **Step 5: Add one SDK-path test** in `acp_runtime/tests.rs`: a Claude (SDK) tab alert with app active and tab unfocused reaches `AcpSink::agent_toast` (extend its `RecSink`) and produces no banner in `RecNotify`.
- [ ] **Step 6: Commit**
  ```bash
  git add crates/hmux-core/src/status.rs src-tauri/src
  git commit -m "feat(notify): toast instead of banner while hmux is the active app"
  ```

### Task 2: Toast stack in the UI

**Files:**
- Modify: `ui/src/app/api.service.ts` (`AgentToastEvent`, `onAgentToast`), `ui/src/app/mock-api.ts` (`onAgentToast` stub), `ui/src/app/app.component.ts` (signal, listener, template, handlers), `ui/src/styles.css` (stack styles)
- Test: `ui/src/app/app.component.spec.ts` (add `onAgentToast` to the shared api mock, register `handlers['toast']`)

**Interfaces:**
- Consumes: Tauri event `agent-toast` `{agentId, title, body, kind: 'needs-you' | 'done'}` from Task 1.
- Produces: `readonly agentToasts = signal<AgentToast[]>([])` on `AppComponent`, where `AgentToast = AgentToastEvent & { id: number }`; `dismissAgentToast(id: number)`; `openAgentToast(t: AgentToast)`.

- [ ] **Step 1: Write failing tests** (in the existing `describe('updated toast')` neighbourhood, new `describe('agent toasts')`):
  - `shows_a_toast_with_title_and_body_for_an_agent_alert`
  - `keeps_only_the_three_newest` (4 events → 3 toasts, first dropped)
  - `auto_hides_after_six_seconds` (fake timers, 5999 ms still there, 6000 gone)
  - `click_focuses_the_agent_and_removes_the_toast` (assert `focusAgent` path used by `onFocusAgent`, same as the banner click)
  - `dismiss_button_removes_only_that_toast_and_does_not_focus`
  - `needs_you_toast_has_needs_class_and_done_toast_has_done_class`
  - `update_toast_and_agent_toast_coexist` (`updatedTo` returns a version plus one agent toast; dismiss the agent toast, update toast stays)
  - `click_on_a_deleted_agent_does_not_throw`
- [ ] **Step 2: Run to verify failure**
  Run: `cd ui && npx vitest run src/app/app.component.spec.ts`
  Expected: FAIL (`onAgentToast`/`agentToasts` missing).
- [ ] **Step 3: Implement**
  - `api.service.ts`: `onAgentToast(cb): Promise<Unlisten>` on event `agent-toast`; `mock-api.ts`: no-op stub like its other `on*` methods.
  - `app.component.ts`: register the listener with the others (~line 872); on event, append `{...e, id: ++seq}`, `slice(-3)`, set a 6000 ms timer that removes that id (keep a `Map<number, timeout>`; clear all in `ngOnDestroy`). `openAgentToast` calls the existing `focusAgent(t.agentId)` then removes the toast. Template: a `.toast-stack` container rendering one `.toast.agent-toast` per entry (role `status`, a clickable body, a close button with `aria-label="Dismiss"` that stops propagation), placed with the existing update toast so they stack at the bottom. Reuse `.toast` markup/classes; the update toast block stays as is.
  - `styles.css`: `.toast-stack` (fixed bottom, column, gap) and kind colouring of `.toast-mark` (`.toast.needs .toast-mark` amber, done keeps `--st-done`). Move nothing else.
- [ ] **Step 4: Run to verify pass**
  Run: `cd ui && npx vitest run && npx ng build`
  Expected: all specs PASS; build succeeds (existing budget warnings unchanged, no new ones for `app.component.ts`).
- [ ] **Step 5: Commit**
  ```bash
  git add ui/src
  git commit -m "feat(ui): clickable in-app toasts when an agent finishes or needs you"
  ```

### Task 3: Verify and document

**Files:**
- Modify: `docs/qa/QA.md` (new test-plan row 13.x), `docs/superpowers/specs/2026-12-01-in-app-agent-toasts-design.md` (status: built)

- [ ] **Step 1: QA row.** Add row 13.1-13.6 (UNTESTED, owner decides when to run): 13.1 two workspaces, agent in B finishes while viewing A → toast "B · agent — Finished", click switches to it; 13.2 Needs-you toast is amber; 13.3 same for an SDK Claude tab; 13.4 background hmux → macOS banner, no toast; 13.5 Banners off → nothing; 13.6 four alerts → 3 toasts, each gone after 6 s.
- [ ] **Step 2: Full suite once** (per the owner's rule): `cargo test --workspace` and `cd ui && npx vitest run`. Expected: all PASS.
- [ ] **Step 3: Commit**
  ```bash
  git add docs
  git commit -m "docs: toasts QA rows, spec status"
  ```
  Do not push or launch the app without asking (the e2e/launch scripts quit the running prod hmux).
