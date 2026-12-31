# Linked terminal: checks

Stage 1 of `docs/superpowers/specs/2026-12-30-linked-terminal-design.md`.

## Done

- Automatic checks: see the end of this file.
- The UI in a headless browser with sample data (`?mock=1&scenario=linked&as=using|taken|guide|secret`), pane 910 and 350 px wide, dark and light, next to option A of the mock: status line in all five states, the mode menu, ⋯, the link menu, the sidebar mark, the switch in Settings.
  - Found and fixed: the folder in the status line pushed the password notice off a narrow pane.

## Not run: these need the real app (hmux QA) and a Linux machine over SSH

1. Link the SSH terminal; the agent installs a small package with `sudo` in Drive. You type only the password; the agent goes on by itself.
2. The same in Guide.
3. A `wake` wait over an install longer than two minutes, with the agent's turn ended.
4. Take over mid-command, Hand back, and an agent's attempt in between.
5. `htop` and `vim`: look, keys, quit.
6. Restart hmux: the link is there, in Guide.
7. The password is in no log and no chat record: search the data folder for a throwaway one.
8. A narrow window, dark and light, with a Claude chat and a Claude Code tab.
9. A linked terminal on a remote, and one on a remote that has an older hmux (no "Link to agent…").
10. Open the data in the previous version (QA build of `master`): tabs and splits load.
11. Drag a terminal beside a Claude chat: it is linked, in Drive. Unlink it and move it inside the split: it stays unlinked.

## Automatic checks

- Passed on 2026-12-31: the tests for the parts that changed. After the review's fixes, 207 runtime tests on terminals, waits and restarts, and 20 UI specs in `term-link`. Before that, on this branch, the specs for the pane, the ⋯ menu, the sidebar, Settings, simulators and remotes.
- After the last merge of `master` only a compile check of everything was run, no tests.
- **Not run:** the full checks (`scripts/ticket-checks.sh`), cancelled by the owner before the merge. Run `scripts/ticket-checks.sh --all` before a push.
