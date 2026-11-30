# hmux QA driver — control the real app from a script — Design

*Date: 2026-11-30 · Status: for approval · Owner: "qa needs gui control… 3 yes"*

## Intent
A QA agent (or a human with a shell) can operate and inspect the real `hmux QA` window deterministically: click buttons, type, read what the UI shows, and do app-level actions (add a project, create or restart an agent, quit and relaunch), with no OS accessibility grants and without touching the owner's Dev or prod apps.

## Decided
- **QA flavour only.** Everything below is compiled only with cargo feature `qa` (`#[cfg(feature = "qa")]`). Prod and dev builds have none of it. Over the existing 0600 request socket of the QA app (`<hmux-qa data dir>/hmux.sock`).
- **Caller:** ops named `qa.*` need no agent id (any `agent_id` is accepted, e.g. `"qa"`); other ops are unchanged.
- **Ops** (request `op`, JSON `args` → `data`):
  - `qa.eval {js}` → runs `js` in the main webview and returns its JSON-serialisable result (promises awaited); 10 s timeout; page errors come back as an error. This is the foundation for the next three.
  - `qa.click {selector}`, `qa.text {selector}`, `qa.key {key, ctrl?, alt?, shift?, meta?, selector?}` — thin wrappers over `qa.eval`; `click`/`key` fail with `not_found` when nothing matches; `text` returns the matched elements' text and attributes (`title`, `aria-label`, `aria-selected`, `class`).
  - `qa.state {}` → the same state the UI loads (`get_state`): projects, agents, statuses, model, effort (plan usage is not included; read it from the title-bar card with `qa.text`).
  - `qa.add_project {path}`, `qa.new_agent {workspace_id, kind}`, `qa.restart_agent {agent_id}`, `qa.select_agent {agent_id}`, `qa.quit {}` — call the same code paths as the commands/UI.
- **Result path for `qa.eval`:** the app injects JS that calls a QA-only Tauri command `qa_result(id, ok, value)`; the request thread waits for it. No new network surface.
- **CLI:** `hmux qa eval '<js>'`, `click`, `text`, `key`, `state`, `add-project`, `new-agent`, `restart-agent`, `select-agent`, `quit` (all `--json`). Exit codes as for `hmux term`; against a non-QA app the ops reply `unknown_op` (exit 1). The CLI only ever targets a QA socket (`--socket`, `HMUX_QA_SOCKET`, `HMUX_SOCKET` when it names a hmux-qa path, else the QA default).
- **Screenshots** stay with the shell (`screencapture -l <window id>`), which QA already does; no driver op.
- **Isolation for testers:** the QA app already has its own bundle id, data dir and tmux socket (`scripts/build-qa.sh --open`), so a tester can run it beside Dev and prod; `HMUX_DATA_DIR` / `HMUX_TMUX_SOCKET` give each run a throwaway state.
- **Docs:** `docs/dev-vs-prod.md` gets a QA-driver section with a copy-paste smoke script.

## Non-goals
Pixel-diffing, recording video, driving prod or dev builds, a general remote-control API, OS-level input (mouse/keyboard events outside the webview), native menus and file dialogs (use `qa.add_project` instead of the folder picker).

## Anti-goals
Anything reachable in a shipped build; running JS in prod or dev; weakening the socket's 0600 protection.

## Approaches considered
A) Webview JS driver over the request socket — chosen. B) OS accessibility scripting — needs broad desktop permissions and cannot see webview content reliably. C) A WebDriver stack — not available for WKWebView on macOS.

## Left to the builder
Exact JS wrapper bodies (event dispatch details), selector/result size limits, where the pending-result map lives, naming of CLI flags.
