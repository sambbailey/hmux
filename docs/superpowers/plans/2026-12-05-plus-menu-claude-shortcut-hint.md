# "+" menu Claude shortcut hint Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Show the existing ⌥⌘T shortcut on the Claude row of the title-bar "+" menu.

**Architecture:** `ENTRIES` in the menu component already carries a `hint` per row. The Claude (`acp`) row's hint is `''`; set it to `'⌥⌘T'`. The shortcut itself (`shortcuts.ts`) and the command palette already handle ⌥⌘T.

**Tech Stack:** Angular, Vitest/Jasmine-style specs in `ui/`.

**Spec:** approved in conversation (small change, no separate doc).

## Global Constraints

- Hint glyph order matches the palette: `⌥⌘T` (`app.component.ts:934`).
- No behavior change to key handling.

## Review Focus

- Hint column order must stay Claude, Claude Code, Terminal (spec at `new-agent-menu.component.spec.ts:46`).

---

### Task 1: Show ⌥⌘T on the Claude row

**Files:**
- Modify: `ui/src/app/new-agent-menu.component.ts:21`
- Test: `ui/src/app/new-agent-menu.component.spec.ts:46`

- [ ] **Step 1: Update the failing test.** Line 46 expectation becomes `['⌥⌘T', '⌘T', '⇧⌘T']`.
- [ ] **Step 2: Run it, expect FAIL** (received `''` for first row): `cd ui && npx ng test --include src/app/new-agent-menu.component.spec.ts --watch=false`
- [ ] **Step 3: Implement.** In `ENTRIES`, change the `acp` entry to `hint: '⌥⌘T'`.
- [ ] **Step 4: Run the same command, expect PASS.**
- [ ] **Step 5: Commit**

```bash
git add ui/src/app/new-agent-menu.component.ts ui/src/app/new-agent-menu.component.spec.ts docs/superpowers/plans/2026-12-05-plus-menu-claude-shortcut-hint.md
git commit -m "feat(ui): show ⌥⌘T hint on Claude row of + menu"
```
