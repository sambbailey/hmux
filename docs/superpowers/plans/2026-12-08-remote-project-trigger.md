# Remote Project Trigger Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The project switcher in the title bar shows a connection dot and the machine name when the current project lives on a remote.

**Architecture:** One computed signal in `ProjectMenuComponent` resolves the current workspace's remote from `remotes()`; the trigger template renders `.hmx-conn-dot` and a `.machine` span from it. App wiring already passes `remoteChips()` in, so no other file changes.

**Tech Stack:** Angular (signals, standalone components), Karma/Jasmine via `npm test` in `ui/`.

**Spec:** `docs/superpowers/specs/2026-12-08-remote-project-trigger-design.md`

## Global Constraints

- Theme tokens only (`var(--text-3)`), no raw hex; `npm test` pretest lints this.
- No accent, no tint on a resting state.
- Local projects render exactly as today.
- Component styles stay within the ~7 kB budget; reuse `.hmx-conn-dot` from `ui/src/styles.css`.
- Text sizes, if any are set, use `calc(<n>px * var(--text-scale, 1))`.

## Review Focus

- A workspace whose `connectionId` names a remote no longer in `remotes()` (removed in settings): trigger renders as local, no dot, no machine name.
- No project selected (`selectedId` null): "No project", no dot.
- Remote state changes while the menu is closed (connected → reconnecting): dot `data-state` and label update without reopening.
- Remote renamed: machine name in trigger follows.
- Long project and machine names: both ellipsize; chevron never pushed out.

---

### Task 1: Remote marker on the project trigger

**Files:**
- Modify: `ui/src/app/project-menu.component.ts` (trigger template ~L51-67, styles ~L174-186, class body near `current` ~L258)
- Test: `ui/src/app/project-menu.component.spec.ts` (inside `describe('remotes and folders')`)

**Interfaces:**
- Consumes: existing `RemoteChip { id; name; state: ConnState }`, `WorkspaceDto.connectionId?`.
- Produces: `protected readonly currentRemote = computed<RemoteChip | null>(...)` in `ProjectMenuComponent`.

- [ ] **Step 1: Write the failing tests** in `describe('remotes and folders')`:

```ts
it('marks a remote current project with its machine and link state', async () => {
  const { f, trigger, host } = await setup();
  host.remotes.set([{ id: 'r1', name: 'devbox', state: 'connected' }]);
  host.wss.set([{ ...ws('w1', 'Home', []), connectionId: 'r1' }]);
  host.sel.set('w1');
  f.detectChanges(); await f.whenStable();
  expect(trigger().querySelector('.hmx-conn-dot')!.getAttribute('data-state')).toBe('connected');
  expect(trigger().querySelector('.machine')!.textContent!.trim()).toBe('devbox');
  expect(trigger().getAttribute('aria-label')).toBe('Switch project, current Home on devbox (connected)');

  host.remotes.set([{ id: 'r1', name: 'devbox2', state: 'reconnecting' }]);
  f.detectChanges(); await f.whenStable();
  expect(trigger().querySelector('.hmx-conn-dot')!.getAttribute('data-state')).toBe('reconnecting');
  expect(trigger().querySelector('.machine')!.textContent!.trim()).toBe('devbox2');
  expect(trigger().getAttribute('aria-label')).toBe('Switch project, current Home on devbox2 (reconnecting)');
});

it('leaves a local current project unmarked', async () => {
  const { f, trigger, host } = await setup();
  host.remotes.set([{ id: 'r1', name: 'devbox', state: 'connected' }]);
  host.wss.set([ws('w1', 'Home', []), { ...ws('w2', 'Far', []), connectionId: 'r1' }]);
  host.sel.set('w1');
  f.detectChanges(); await f.whenStable();
  expect(trigger().querySelector('.hmx-conn-dot')).toBeNull();
  expect(trigger().querySelector('.machine')).toBeNull();
  expect(trigger().getAttribute('aria-label')).toBe('Switch project, current Home');
});

it('treats a project on a removed remote as unmarked', async () => {
  const { f, trigger, host } = await setup();
  host.wss.set([{ ...ws('w1', 'Home', []), connectionId: 'gone' }]);
  host.sel.set('w1');
  f.detectChanges(); await f.whenStable();
  expect(trigger().querySelector('.hmx-conn-dot')).toBeNull();
  expect(trigger().querySelector('.machine')).toBeNull();
});
```

- [ ] **Step 2: Run to verify they fail**

Run: `cd ui && npx ng test --watch=false --include src/app/project-menu.component.spec.ts`
Expected: the 2 marking tests FAIL (no `.hmx-conn-dot` / `.machine`, label lacks " on devbox"); the removed-remote test may already pass.

- [ ] **Step 3: Implement**

- `currentRemote`: the `RemoteChip` whose `id === current()?.connectionId`, else `null`.
- Trigger order: `@if (currentRemote(); as r) { <span class="hmx-conn-dot" [attr.data-state]="r.state" aria-hidden="true"></span> }`, `.current`, then `@if (currentRemote(); as r) { <span class="machine">{{ r.name }}</span> }`, then the existing `.attn` and chevron.
- `aria-label`: `'Switch project, current ' + (name ?? 'none')` plus `' on ' + r.name + ' (' + r.state + ')'` when remote. Keep `title` as is.
- Add `[class.remote]="!!currentRemote()"` on the trigger.
- Styles:
  - `.trigger.remote { max-width: 260px; }`
  - `.machine { flex: 0 1000 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 400; color: var(--text-3); }` (large shrink so it gives way before the project name)
  - `.machine::before { content: '·'; margin-right: 6px; }`
  - Inside the existing `@container chrome (max-width: 800px)` block: `.trigger.remote { max-width: 150px; }`.

- [ ] **Step 4: Run tests**

Run: `cd ui && npx ng test --watch=false --include src/app/project-menu.component.spec.ts`
Expected: PASS, all specs in file.

- [ ] **Step 5: Full UI suite + build budget**

Run: `cd ui && npm test -- --watch=false && npx ng build`
Expected: theme lint passes, all specs pass, no component style budget warning for `project-menu`.

- [ ] **Step 6: Commit** (on branch `hmux/remote-project-trigger`)

```bash
git add ui/src/app/project-menu.component.ts ui/src/app/project-menu.component.spec.ts \
  docs/superpowers/specs/2026-12-08-remote-project-trigger-design.md \
  docs/superpowers/plans/2026-12-08-remote-project-trigger.md .impeccable/config.json
git commit -m "feat(ui): show remote machine and link state on project switcher"
```
