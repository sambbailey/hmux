# Subagent Model Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox syntax.

**Goal:** The read-only bar for a clicked subagent shows its model.
**Architecture:** `ChatPaneComponent` reads the viewed subagent's session config and renders the current `model` option's name.
**Spec:** `docs/superpowers/specs/2026-12-28-subagent-model-design.md`

## Global Constraints
- The subagent's own model, never the lead's; nothing when unknown. Display only.
- `--text-3`; shared CSS in `ui/src/styles.css`.
- Work in `.worktrees/subagent-model` on `feat/subagent-model`. The main checkout has uncommitted `chat-pane.component.ts` edits: expect a merge.

## Review Focus
- Switching from one subagent to another before the first config arrives: no stale model.
- A config event that lands before the `acpConfig` reply wins over the reply.

### Task 1: Model in the read-only bar

**Files:** Modify `ui/src/app/chat-pane.component.ts`, `ui/src/styles.css` (beside `.hmx-viewing`); Test `ui/src/app/chat-pane.component.spec.ts`

**Interfaces:** Consumes `acpConfig(id): Promise<AcpConfigOption[]>`, `onAcpConfig(cb)`. Produces `viewedModel: Signal<string | null>`.

- [ ] **Step 1: Failing tests**, in the block that tests `.hmx-viewing`
  - `shows the viewed subagent's model, not the lead's` (`.hmx-viewing .v-model` text is the subagent's option name)
  - `follows a config change for that subagent and ignores other tabs'`
  - `shows nothing when the model is unknown` (no `.v-model`)
  - `switching subagents never shows the previous one's model`
  - `a config event beats a slower acpConfig reply`
- [ ] **Step 2:** `npm test -- --include='**/chat-pane.component.spec.ts' --watch=false`. Expected: FAIL.
- [ ] **Step 3:** Keep `{ id, options }` for the viewed subagent: fetch when `viewing().id` changes, update from the existing `onAcpConfig` subscription. `viewedModel` is the name of the `category === 'model'` option's `current` choice, only while the stored id matches. Render `<span class="v-model">` between `.v-name` and `.v-note`; `flex: none; color: var(--text-3)`.
- [ ] **Step 4:** Same command, then `npm test -- --watch=false`. Expected: PASS.
- [ ] **Step 5:** Commit `feat(chat): show a subagent's model in its read-only bar`.
