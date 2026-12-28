# Find in Pane (⌘F) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ⌘F finds text in the focused Claude chat or terminal, from a bar in the pane's status line.

**Architecture:** `hmx-agent-cell` swaps its status line for `hmx-find-bar`. The bar talks to a `Findable`, which the terminal pane implements with `TerminalFind` (xterm buffer + decorations) and the chat pane by delegating to `hmx-transcript-blocks` (search the data, reveal the block, paint with CSS highlights).

**Tech Stack:** Angular signals, xterm 6, vitest. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-28-find-in-pane-design.md`; look: `docs/design/find-in-pane-mock.html`, option B.

## Global Constraints

- Tokens only, no raw hex in CSS; no accent or amber in the bar or matches, except the shared accent focus ring.
- The bar is exactly as tall as the status line (34px): the terminal must not resize.
- Plain text, ignoring case. Enter and ↑ go older, ⇧Enter and ↓ newer, both wrap; the first match is the newest.
- Count copy: "3 of 4", "3 of 4 on screen", "No matches"; empty when the field is.
- Work in the main checkout, uncommitted: other work is uncommitted there too, and commits wait for the owner.

## Review Focus

- A match across a wrapped terminal line is found and painted on both rows (Task 1).
- Wide characters before a match (CJK, emoji) do not shift its highlight (Task 1).
- Text split by markdown (`time**out**`) is found as it reads (Task 2).
- A character whose lower case is longer (`İ`) does not shift later matches (Task 1).
- Two split panes finding at once do not clear each other's highlights (Task 2).

### Task 1: Terminal search

**Files:** create `ui/src/app/find.ts`, `terminal-find.ts` and specs; modify `terminal-pane.component.ts`.

**Produces:** in `find.ts`: `FindState { index: number; total: number; screenOnly?: boolean }`, `NO_MATCH`, `Findable { findState: Signal<FindState>; find(q: string): void; findStep(dir: 1 | -1): void; findClear(): void; focus(): void }`, `fold(s): string` (lower case, same length), `matchesIn(text, foldedQuery): number[]`, `nearest(all, at, max)`; service `PaneFind { request: Signal<number>; open(): void }`. In `terminal-find.ts`: `findInBuffer(buffer, query): TermMatch[]`, `mix(bg, fg, share): string`, `class TerminalFind`.

- [x] Tests, on a real `Terminal`: ignores case and counts; newest first, steps wrap both ways; wrapped line; wide characters; `İ`; new output keeps the current match and does not scroll; alternate screen is `screenOnly`; `mix` gives #rrggbb for every theme.
- [x] Run them, see them fail; implement; run, see them pass.

### Task 2: Chat search

**Files:** create `transcript-find.ts` and spec; modify `transcript-blocks.component.ts`, `chat-pane.component.ts`, `ui/src/styles.css`.

**Produces:** `segments(items, opts): Segment[]` with `Segment { key, text, at: { item, group?, call? } }`; `hmx-transcript-blocks` gains `findState`, `find`, `findStep`, `findClear`; the chat pane implements `Findable`.

- [x] Tests: finds text in a prompt, message, collapsed thinking, collapsed command, result and diff; `time**out**`; a match past the 600-character preview; the block opens for a match and folds on stepping away; on clear the last one stays open; painting one pane leaves another's ranges.
- [x] Run them, see them fail; implement; run, see them pass.

### Task 3: Bar, shortcut and docs

**Files:** create `find-bar.component.ts` and spec; modify `agent-cell.component.ts`, `shortcuts.ts`, `app.component.ts`, `app.component.html`, their specs, `README.md`, `docs/design/DESIGN.md`.

**Consumes:** `Findable`, `PaneFind`.

- [x] Tests: ⌘F opens the bar in the focused cell only, in place of the status line; count copy; Enter / ⇧Enter / arrows / Esc / ×; ⌘F again selects the text; another agent in the cell closes it; focus goes back; ⌘F with the board open does nothing; ⌘1–9 work from the field.
- [x] Run them, see them fail; implement; run, see them pass.
- [x] Full UI suite and production build; render in the browser mock, dark and light, and compare with option B.
