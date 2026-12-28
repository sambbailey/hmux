# Live Terminal Dictation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Dictated words are typed into a terminal pane as they are spoken.

**Architecture:** `VoiceService` remembers what it has typed and sends only the change (DELs plus new tail) on each engine update. `TerminalPaneComponent` tells it to stop writing when the user touches the pane.

**Tech Stack:** Angular signals, Vitest (`npm test` in `ui/`). No Rust or Swift changes.

**Spec:** `docs/superpowers/specs/2026-12-28-live-terminal-dictation-design.md`

## Global Constraints

- Never send Enter or any control character from dictated text.
- One `\x7f` per code point removed; one `writePane` per update; writes in order.
- Claude tab message box and Claude Code `/voice` behave as before.
- The floating bar is unchanged (visual change needs a canvas pick first).
- Work in `.worktrees/live-dictation` on `feat/live-dictation`; copy the spec and this plan into it. The main checkout has other uncommitted work, including `terminal-pane.component.spec.ts`: leave it alone and expect a merge there.

## Review Focus

- Engine text containing a newline: typed as a space, never submits (Task 1).
- ⌥ released before Space: auto-repeated spaces must not reach the pane or stop live typing (Task 2).
- A pane write fails mid-session: no further writes, so no stray backspaces (Task 1).
- Final text arrives empty after words were typed: keep what is on screen (Task 1).
- Codex and Cursor TUIs receiving a burst of DELs plus text: manual check, not unit-testable (Task 2).

---

### Task 1: Live typing in VoiceService

**Files:**
- Modify: `ui/src/app/voice.ts`, `ui/src/app/voice.service.ts`, `ui/src/app/voice-bar.component.ts` (doc comment only)
- Test: `ui/src/app/voice.service.spec.ts`

**Interfaces:**
- Produces: `typingDelta(typed: string, next: string): string` in `voice.ts`; `VoiceService.detach(): void` (stop writing to the pane until the next `start`).

- [ ] **Step 1: Write the failing tests** (`flush` = `await vi.advanceTimersByTimeAsync(0)`; each starts with `await v.start('t1', 'pane')`; `sent` = `api.writes.map((w) => w[1])`)

```ts
it('types each update, rewriting only the revised tail', async () => {
  // text('ran','the') then text('', 'run the')
  expect(sent).toEqual(['ran the', '\x7f'.repeat(6) + 'un the']);
});
it('an unchanged update writes nothing', ...);          // text('hi') twice -> ['hi']
it('counts one DEL per code point', () => expect(typingDelta('a 🎉', 'a ')).toBe('\x7f'));
it('control characters are typed as spaces', ...);      // text('ls\nrm') -> ['ls rm']
it('ended applies the final text', ...);                // text('', 'ls'), stop, text('ls -a'), ended -> ['ls', ' -a']
it('an empty final keeps what was typed', ...);         // text('ls'), text(''), ended -> ['ls']
it('cancel erases what was typed', ...);                // text('oops'), cancel -> ['oops', '\x7f'.repeat(4)]
it('after detach nothing more is written, cancel included', ...); // text('a'), detach, text('a b'), cancel -> ['a']
it('a failed write detaches', ...);                     // writePane rejects once; later updates write nothing
it('a new session starts from nothing', ...);           // two sessions of text('x') -> ['x', 'x']
```

Also update the existing "types the final text ... once" test to expect live writes; in "empty final writes nothing" and the composer test, keep the assertions.

- [ ] **Step 2:** `cd ui && npm test -- --include='**/voice.service.spec.ts' --watch=false`. Expected: FAIL.
- [ ] **Step 3: Implement.** `typingDelta` compares `[...typed]` and `[...next]` by common prefix. In the service: fields `typed`, `detached`, `writes: Promise<void>`; a private `type(next: string)` that sanitizes (`/[\x00-\x1f\x7f-\x9f]+/g` → space), skips when detached or the delta is empty, and chains onto `writes`. Call it on `text` events (pane target only, not cancelled), in `end()` (only for non-empty text, replacing the current single write) and in `cancel()` with `''` before clearing state. `start` resets `typed` and `detached`. Update the doc comments that say text arrives only at the end.
- [ ] **Step 4:** Same command. Expected: PASS.
- [ ] **Step 5:** `git commit -m "feat(voice): type dictation into terminals as you speak"`

### Task 2: Stop writing when the user touches the pane

**Files:**
- Modify: `ui/src/app/terminal-pane.component.ts` (`onVoiceKey`, paste listener near line 260, host `mousedown`)
- Test: `ui/src/app/terminal-pane.component.spec.ts`

**Interfaces:**
- Consumes: `VoiceService.detach()`.

Detect user input from DOM events, not `term.onData`: xterm also emits focus and cursor reports there.

- [ ] **Step 1: Write the failing tests** in `describe('dictation')`

```ts
it('a typed key mid-dictation detaches and still reaches the terminal', ...); // 'x' keydown returns true; later text not written
it('paste detaches', ...);
it('mousedown in the pane detaches', ...);
it('modifier keydowns do not detach', ...);             // Alt, Shift, Meta, Control
it('a repeating Space after ⌥ is released is swallowed and does not detach', ...); // keyHandler returns false
```

Replace "never types partials" with "types partials live" (`api.writes` = `[['a1', 'refactor the parser to return']]`); "Esc cancels" now expects `[['a1', 'oops'], ['a1', '\x7f\x7f\x7f\x7f']]`.

- [ ] **Step 2:** `npm test -- --include='**/terminal-pane.component.spec.ts' --watch=false`. Expected: FAIL.
- [ ] **Step 3: Implement** in the component: while `dictating()`, swallow `code === 'Space' && repeat` keydowns; call `detach()` for other non-modifier keydowns (Esc keeps cancelling), paste and mousedown.
- [ ] **Step 4:** Same command, expected PASS; then full `npm test -- --watch=false`.
- [ ] **Step 5:** `git commit -m "feat(voice): stop live typing when the user touches the pane"`
- [ ] **Step 6: Manual check** (ask before launching the app): dictate into a shell, Codex and Cursor tabs; words appear live, revisions clean, Esc erases, nothing submits.
