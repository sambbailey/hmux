# @ folders and files Implementation Plan

> **For agentic workers:** Use superpowers:executing-plans, task by task.

**Goal:** Typing `@` in a chat tab's message box finds folders and files and adds them as chips.

**Architecture:** A new runtime call, `files_search`, ranks names in the agent's working folder. The chat pane shows the rows in `hmx-command-menu` and adds a pick through its existing attached files. A folder is an attached path ending in `/`, so no other state is needed.

**Tech Stack:** Rust (`hmux-runtime`), Tauri command, Angular signals, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-29-at-mention-design.md`. One change: browsing `@~/` and `@../` is also done by `files_search`, not `fs_list`, so a remote needs no separate path handling.

## Global Constraints

- At most 50 rows; folders ahead of files on a tie; ignored files left out.
- Git runs only in a trusted workspace; elsewhere a capped walk that skips `.git` and `node_modules`.
- Theme tokens only. Shared CSS in `ui/src/styles.css`; the chat pane's style budget is full.
- Copy: `Nothing matches “x”`; hints `↵ add`, `⇥ look inside`, `esc close`.

## Review Focus

- An email address or `@` inside a word: no list (Task 2).
- A slow reply for older text arriving late: ignored (Task 3).
- Enter while the list is still loading or empty: sends the message as before (Task 3).
- Names with spaces or accents: found and attached whole (Task 1).
- An older remote without `files_search`: no list, typing unaffected (Task 3).

### Task 1: `files_search`

**Files:** create `crates/hmux-runtime/src/api/files_search.rs`; modify `api/mod.rs`, `acp_runtime/mod.rs` (`agent_cwd` visible in the crate), `acp_runtime/content.rs`, `src-tauri/src/{commands,lib}.rs`; tests beside the code.

**Produces:** `files_search {agentId, query} -> [{path, name, dir, detail}]`: `path` absolute (a folder's ends in `/`), `name` the last part (a folder's ends in `/`), `detail` the parent as shown.

- [ ] Failing tests: `board` ranks the folder `board/` before `board.ts` and both before `x-board.md`; empty query lists the top, folders first; `src/` lists inside `src`; ignored files absent; a non-git folder works and skips `node_modules`; `My Notes é.md` found; `../` lists sibling folders only; an unknown agent errors; `file_name("/a/board/") == "board/"`.
- [ ] Implement, register the command, run `cargo test -p hmux-runtime files_search content`, commit.

### Task 2: `ui/src/app/at-mention.ts`

**Produces:** `atQuery(draft, caret): {start: number; query: string} | null`; `chipNames(paths): Record<string, string>` (parent added when names repeat, folders end in `/`).

- [ ] Failing tests: `@` at the start, after a space and after a newline; `sam@x` is null; caret before the `@` is null; a space ends it; `chipNames(['/a/x/board/', '/a/y/board/'])` gives `x/board/` and `y/board/`.
- [ ] Implement, run, commit.

### Task 3: The list in the chat pane

**Files:** modify `api.service.ts`, `mock-api.ts` (`filesSearch(agentId, query)`), `command-menu.component.ts` (row `icon`, `detail`, `match`; input `hints`; input `empty`), `chat-pane.component.ts`, `styles.css`, their specs, `docs/design/DESIGN.md`.

- [ ] Failing tests: `@bo` shows rows after the 80 ms pause; Enter adds a chip, removes `@bo` and keeps the text around it; Tab on a folder makes the draft `@src/board/`; Esc closes and keeps the text; no match shows the message and Enter sends; a late reply is ignored; a rejected call shows nothing; works in a Cursor tab.
- [ ] Implement, run the pane, menu and at-mention specs, commit.

### Task 4: Check and finish

- [ ] Look at it in the running UI, wide and narrow, dark and light, against the mock.
- [ ] Full Rust and UI suites once, then the owner tries Claude, Cursor, Codex and Grok in hmux Dev.
