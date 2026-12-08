# Claude Tab Picker Shortcuts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Change a Claude (ACP) tab's Model, Effort and Mode from the keyboard: ⇧Tab cycles mode, ⌥E cycles effort, ⌥P / ⌥M open the Model / Mode pickers, ⌘K entries open any of the three.

**Architecture:** The chat pane handles keys on its host and calls two new public methods on its footer, `cycle(category)` and `open(category)`. They reuse the footer's existing pick paths (`choose` / `chooseAtStart`). A cycle sends `remember: false` so the backend's `save_pick` leaves the saved defaults alone. ⌘K entries reach the active pane through a small root service.

**Tech Stack:** Rust (`hmux-runtime`, Tauri commands), Angular 20 signals, Vitest via `ng test`.

**Spec:** `docs/superpowers/specs/2026-12-08-claude-tab-picker-shortcuts-design.md`

## Global Constraints

- The ⇧Tab mode cycle covers only `default`, `acceptEdits` and `plan`, in that order, skipping any the pill doesn't offer. It never lands on `auto` or `bypassPermissions`.
- Cycles use the choices the pill offers: the adapter's options once the tab has started, `START_CHOICES` before. Never hardcoded lists.
- A cycle doesn't change the saved defaults. A picker click (including one opened by ⌥P, ⌥M or ⌘K) keeps today's behaviour and does save.
- Match ⌥ keys on `e.code` (`KeyP`, `KeyE`, `KeyM`), never `e.key`.
- Use theme tokens only, and show focus and selection by fill or contrast, never outlines. The flash CSS goes in `ui/src/styles.css`, because the chat pane's style budget is full.
- Read `docs/design/DESIGN.md` before the UI tasks.
- Claude Code terminal tabs are out of scope. Add no global (window-level) key handling.

## Review Focus

1. **⇧Tab with focus outside the composer** (transcript, footer pill, a picker's open list). It must keep normal reverse focus movement. Test in Task 3.
2. **Shortcuts while the tab is starting.** Pickers are disabled, so the key does nothing and sends no API call. Test in Task 2.
3. **The current mode is Auto or Bypass, and the user presses ⇧Tab.** The current value isn't in the cycle set. Expected: go to `default`. Test in Task 2.
4. **A cycle mid-turn.** The backend holds the pick until the turn ends, and the held pick must still not save. Test in Task 1.
5. **A Cursor tab whose adapter offers modes with other ids.** If none of `default`, `acceptEdits` or `plan` is offered, ⇧Tab does nothing. Test in Task 2.

---

### Task 1: `remember` flag on set_config (backend + API)

**Files:**
- Modify: `crates/hmux-runtime/src/acp_runtime/mod.rs` (`set_config` ~980, `send_pick` ~1035, `flush_held_picks` ~1058, `held_picks` field ~541, `set_model` call ~1026)
- Modify: `crates/hmux-runtime/src/api/acp.rs:285-297` (`SetConfigArgs`)
- Modify: `src-tauri/src/commands.rs:1061` (`acp_set_config`)
- Modify: `ui/src/app/api.service.ts:1002`, `ui/src/app/mock-api.ts:970`
- Test: `crates/hmux-runtime/src/acp_runtime/tests.rs` (next to `picking_a_mode_saves_it_for_the_next_session_and_announces_settings`)

**Interfaces:**
- Produces (Rust): `pub fn set_config(&self, agent_id: &str, config_id: &str, value: &str, remember: bool) -> Result<(), AcpError>`. `held_picks: Vec<(String, String, bool)>`. `SetConfigArgs { agent_id, config_id, value, #[serde(default = "...true")] remember: bool }`.
- Produces (TS): `acpSetConfig(agentId: string, configId: string, value: string, remember = true): Promise<void>`, which sends `{ agentId, configId, value, remember }`.

- [ ] **Step 1: Write failing tests**

```rust
#[test]
fn a_cycled_mode_is_not_saved_as_the_default() {
    let f = fx(mode_script());
    ready(&f);
    f.rt.set_config(&f.id, "mode", "plan", false).unwrap();
    wait_for("mode plan", || f.rt.config(&f.id).iter().any(|o| o.id == "mode" && o.current == "plan"));
    assert_eq!(f.core.settings().claude_mode, "default");
}

#[test]
fn a_cycled_mode_held_mid_turn_is_not_saved_either() {
    // Start a turn (as the existing held-pick tests do), set_config(.., "plan", false),
    // finish the turn; wait for config current == "plan";
    assert_eq!(f.core.settings().claude_mode, "default");
}
```

Update every existing `set_config(..)` call in `tests.rs` to pass `true`.

- [ ] **Step 2: Run them and check they fail**

Run: `cargo test -p hmux-runtime a_cycled_mode`
Expected: compile error (arity), then FAIL once the signature compiles.

- [ ] **Step 3: Implement**

Thread `remember` through `set_config` → `held_picks` → `send_pick(tab, sid, id, value, remember)`. In `send_pick`, push `None` onto `tab.picks` when `!remember`, so `save_pick` is skipped. `set_model` passes `true`. In the API, add the serde default `true` so the remote daemon and older callers keep working. The Tauri command takes `remember: Option<bool>` and passes `unwrap_or(true)`. `mock-api.ts` accepts the extra argument and ignores it.

- [ ] **Step 4: Run tests and check they pass**

Run: `cargo test -p hmux-runtime acp_runtime && cargo build -p hmux` (or the src-tauri crate name)
Expected: PASS, and the build compiles.

- [ ] **Step 5: Commit**

```bash
git add crates/hmux-runtime src-tauri/src/commands.rs ui/src/app/api.service.ts ui/src/app/mock-api.ts
git commit -m "feat(claude): let a config pick skip saving the default"
```

---

### Task 2: Footer `cycle` / `open`, key hints, flash

**Files:**
- Create: `ui/src/app/picker-cycle.ts`, `ui/src/app/picker-cycle.spec.ts`
- Modify: `ui/src/app/chat-footer.component.ts`, `ui/src/app/option-picker.component.ts`, `ui/src/styles.css`
- Test: `ui/src/app/chat-footer.component.spec.ts`, `ui/src/app/option-picker.component.spec.ts`

**Interfaces:**
- Consumes: `acpSetConfig(..., remember)` from Task 1.
- Produces:
  - `export type PickerCategory = 'model' | 'thought_level' | 'mode'`
  - `export const MODE_CYCLE = ['default', 'acceptEdits', 'plan'] as const`
  - `export function nextChoice(category: PickerCategory, choices: OptionChoice[], current: string): string | null`. For `mode`: the next entry of `MODE_CYCLE` that is offered, starting after `current`'s position, or the first offered entry if `current` isn't in the cycle. For other categories: the next choice in offered order, wrapping. Returns `null` when there's nothing to move to.
  - `ChatFooterComponent.cycle(category: PickerCategory): void`. It does nothing if the picker is missing or `disabled`. Otherwise it picks through `choose(opt, v, false)` after start or `chooseAtStart(category, v)` before, then flashes that pill.
  - `ChatFooterComponent.open(category: PickerCategory): void`. It calls `toggle()` on that picker if it's closed and not disabled.
  - `OptionPickerComponent` gets new inputs `keyHint = input('')` and `flash = input(0)`. The pill title becomes `` `${label} (${keyHint})` `` when a hint is set. Each change to a non-zero `flash` re-adds the class `flash` to the pill.
  - Key hints: Model `⌥P`, Effort `⌥E`, Mode `⇧Tab, ⌥M`.

- [ ] **Step 1: Write failing tests**

In `picker-cycle.spec.ts`:
- `nextChoice('mode', [default, acceptEdits, plan, auto, bypassPermissions], 'plan')` → `'default'`
- `nextChoice('mode', all5, 'bypassPermissions')` → `'default'`
- `nextChoice('mode', [default, bypassPermissions], 'default')` → `null` (the only offered cycle mode is already current)
- `nextChoice('mode', [{value:'agent'},{value:'ask'}], 'agent')` → `null` (Cursor)
- `nextChoice('thought_level', [low, medium, high], 'high')` → `'low'`
- `nextChoice('thought_level', [low, medium], 'x')` → `'low'`

In `chat-footer.component.spec.ts`:
- `cycle('mode')` after start, with the CFG mode extended to include `plan`, calls `acpSetConfig('a1', 'mode', <next>, false)`.
- `cycle('thought_level')` after start calls `acpSetConfig('a1', 'effort', 'low', false)` when current is `medium` in a two-option list.
- `cycle('mode')` before start calls `acpSetStartPick('a1', 'mode', 'acceptEdits')`.
- `cycle('mode')` while `starting` is true makes no API call.
- A click pick still calls `acpSetConfig(..., true)` (or no 4th argument, matching the default).
- `open('model')` opens the Model picker (its `.panel` renders).
- After `cycle`, the Mode pill has class `flash`.

In `option-picker.component.spec.ts`:
- With `keyHint='⌥P'` and `label='Model'`, the button title is `Model (⌥P)`.

- [ ] **Step 2: Run them and check they fail**

Run: `cd ui && npx ng test --include='src/app/{picker-cycle,chat-footer.component,option-picker.component}.spec.ts'`
Expected: FAIL (missing module and methods).

- [ ] **Step 3: Implement**

`choose` gets a third parameter, `remember = true`. The footer holds `flashes = signal<Record<string, number>>({})`, bumped per category on each cycle. Pass `[keyHint]` and `[flash]` per picker from `pickers()`. Get the picker instances with `viewChildren(OptionPickerComponent)`, matched by index to `pickers()`. In `styles.css`, add `.hmx-pill.flash` with a short fill pulse using `--hover` or `--surface-2`, never `--accent`, and set `animation: none` under `prefers-reduced-motion`.

- [ ] **Step 4: Run tests and check they pass**

Run: the same command as Step 2.
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add ui/src/app/picker-cycle.ts ui/src/app/picker-cycle.spec.ts ui/src/app/chat-footer.component.ts ui/src/app/chat-footer.component.spec.ts ui/src/app/option-picker.component.ts ui/src/app/option-picker.component.spec.ts ui/src/styles.css
git commit -m "feat(claude): cycle and open footer pickers by method, with key hints"
```

---

### Task 3: Chat pane key routing

**Files:**
- Modify: `ui/src/app/chat-pane.component.ts` (host listener, `onKeydown` ~875, `viewChild` for the footer)
- Test: `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: `ChatFooterComponent.cycle` / `open` and `PickerCategory` from Task 2.
- Produces: `ChatPaneComponent.openPicker(category: PickerCategory): void`, which Task 4 calls. It forwards to `footer.open`.

- [ ] **Step 1: Write failing tests** (spy on the footer instance's `cycle` and `open`)

- ⇧Tab in the composer textarea calls `cycle('mode')` and calls `preventDefault`.
- ⇧Tab dispatched on a transcript element doesn't call `cycle` and isn't `defaultPrevented`.
- ⇧Tab while the slash menu is shown doesn't call `cycle`.
- `{altKey:true, code:'KeyE', key:'´'}` on the pane host calls `cycle('thought_level')`.
- `{altKey:true, code:'KeyP', key:'π'}` calls `open('model')`, and `{altKey:true, code:'KeyM', key:'µ'}` calls `open('mode')`.
- ⌥E with the actions menu (`actionsOpen`) open does nothing.
- ⌥P with ⌘ or ⌃ also held does nothing (only ⌥ may be held).

- [ ] **Step 2: Run them and check they fail**

Run: `cd ui && npx ng test --include='src/app/chat-pane.component.spec.ts'`
Expected: FAIL.

- [ ] **Step 3: Implement**

Put ⇧Tab in the existing `onKeydown`, which only runs on the textarea, ahead of the send logic and gated by `!menuShown()`. Put the ⌥ keys in a `host: { '(keydown)': 'onPaneKey($event)' }` handler. That handler ignores events from inside an open picker list and acts only when `e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey`, nothing is composing, and neither the slash menu nor the actions menu is open.

- [ ] **Step 4: Run tests and check they pass**

Run: the same command as Step 2.
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add ui/src/app/chat-pane.component.ts ui/src/app/chat-pane.component.spec.ts
git commit -m "feat(claude): ⇧Tab, ⌥E, ⌥P and ⌥M in a Claude tab's chat pane"
```

---

### Task 4: ⌘K palette entries

**Files:**
- Create: `ui/src/app/picker-shortcuts.service.ts`
- Modify: `ui/src/app/app.component.ts` (palette `actions` ~1003), `ui/src/app/chat-pane.component.ts`
- Test: `ui/src/app/app.component.spec.ts`, `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:**
- Consumes: `ChatPaneComponent.openPicker` from Task 3.
- Produces: `@Injectable({ providedIn: 'root' }) PickerShortcuts` with `readonly request = signal<{ agentId: string; category: PickerCategory; seq: number } | null>(null)` and `ask(agentId: string, category: PickerCategory): void`, which bumps `seq`.

- [ ] **Step 1: Write failing tests**

- In `app.component.spec.ts`: with a Claude ACP tab selected, the palette lists `Model…` (hint `⌥P`), `Effort…` (hint `⌥E`) and `Mode…` (hint `⌥M`). Running `Mode…` calls `PickerShortcuts.ask(<selected id>, 'mode')`. With a terminal or Claude Code tab selected, none of the three entries appear.
- In `chat-pane.component.spec.ts`: `ask('a1', 'model')` opens the footer's Model picker for pane `a1`, and `ask('other', 'model')` doesn't.

- [ ] **Step 2: Run them and check they fail**

Run: `cd ui && npx ng test --include='src/app/{app,chat-pane}.component.spec.ts'`
Expected: FAIL.

- [ ] **Step 3: Implement**

Show the palette entries only when `selectedAgent()?.kind === 'acp'`, in group `'Actions'`. The chat pane uses an `effect` on `request()` and calls `openPicker` when `agentId` matches its agent. It opens the picker after the palette closes (next render), so the list takes focus.

- [ ] **Step 4: Run tests and check they pass**

Run: the same command as Step 2.
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add ui/src/app/picker-shortcuts.service.ts ui/src/app/app.component.ts ui/src/app/app.component.spec.ts ui/src/app/chat-pane.component.ts ui/src/app/chat-pane.component.spec.ts
git commit -m "feat(claude): Model, Effort and Mode entries in the command palette"
```

---

### Task 5: Full suite

- [ ] Run: `cargo test --workspace && (cd ui && npm test)`
  Expected: everything passes, including the theme lint and the component style budgets.
