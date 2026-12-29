# @ folders and files in the message box

Mock: `docs/design/at-mention-mock.html`, option A (one search list) with 2 (chips). Size: a small change.

## Why

Pointing an agent at a folder means typing its path or dragging it in. Chat tabs have no `@` menu today; dropped files already become chips.

## Behaviour

- `@` at the start of the draft or after a space opens the list above the box. An `@` inside a word (an email address) does not.
- Just `@`: the top of the agent's folder, folders first. With text: folders and files from anywhere under it, best match first, folders ahead on a tie, up to 50.
- ↑ ↓ move. Enter or a click adds the row. Tab on a folder looks inside it (`@ui/src/app/`), and further typing searches there; Tab on a file adds it. Esc closes the list and leaves the text.
- Adding takes the `@…` text out of the draft and adds a chip; the caret stays where it was. The same item is never added twice. The chip's × removes it.
- A folder's chip has a folder icon and a trailing slash (`board/`). Two chips with the same name show their parent too (`app/board/`). Hovering shows the full path.
- `@~/` and `@../` list folders outside the agent's folder, one level at a time. These show folders only.
- Nothing found: "Nothing matches “bord2”"; Enter then sends as usual.
- In the sent message, chips show after the text as `@board/`, as dropped files do today.

## Where

- Claude, Cursor, Codex and Grok chat tabs, and Claude's box on a ticket. Terminal tabs keep their own `@`. The iPhone app is out of scope.
- The search runs in the folder the agent works in (a ticket's worktree, not the main checkout), on the agent's machine, so remotes work.

## Approaches

- **Search in the daemon (chosen):** a new `files_search` call returns ranked rows. One small reply per pause in typing, and the same for remotes.
- **Send the whole file list to the UI:** instant filtering, but a large first load, worst over a remote, and it goes stale.
- **Reuse `files_list` one folder at a time:** no new call, but it cannot find a folder by name alone, which is the point of option A.

## Build notes

- `files_search`: names from `git ls-files --cached --others --exclude-standard`, folders derived from the paths, so ignored files stay out. Outside git: a walk with a cap on entries, skipping `.git` and `node_modules`. The same call lists folders for `@~/` and `@../`, so remotes need nothing extra.
- Picking calls the existing `attach()`; drafts, the queue and restore already carry attached paths. Folders go to the agent as the same `resource_link` files use: a path, never the contents.
- Rows extend `hmx-command-menu` (icon, path, match in bold). Shared CSS goes in `styles.css`; the chat pane's style budget is full.
- Late replies for older text are dropped.

## Checks

- Rust: ranking, ignored files, non-git folders, worktree folder, a folder in a prompt.
- UI: when `@` opens, keys, chip added and text removed, same-name chips, no match, Esc.
- By eye in the real app at normal and narrow window widths, and one real folder sent to each of Claude, Cursor, Codex and Grok to confirm it reads the folder link.
- Add the pattern to `DESIGN.md`.

## Not doing

Sending folder contents, mentioning agents or tickets with `@`, line ranges.
