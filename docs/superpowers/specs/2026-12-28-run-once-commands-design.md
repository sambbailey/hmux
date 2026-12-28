# Saved commands run once: design

Status: behaviour and icon approved by the owner, 2026-12-28.

## Intent

A saved ⌘K command should run, finish and stay finished. Until now its tab dropped to a login shell afterwards, so a finished build looked like any other terminal.

## Behaviour

- No shell follows the command. Its output stays readable; the tab says Done, Failed (with the exit code) or Stopped, and how long it took.
- ⟳ stays in view once the command has ended and runs it again. While it runs, ⟳ shows on hover and restarts it.
- ⌘K on an ended command runs it again in the same tab, as the project's file now has it. On a running one it goes to the tab.
- Command tabs have their own icon: a filled bolt, no window (`docs/design/command-bolt-icon-mock.html`, option 4).
- Plain terminals and terminals that agents open (`hmux term new`) still end at a prompt.

## Approaches

1. **Let the process exit and record its exit code (chosen).** tmux keeps the output (`remain-on-exit`); the session watch, every 2 s, reads the exit status before it marks the tab Stopped.
2. "Press Enter to rerun" inside the terminal: less work, but hmux could not tell when the command ended or whether it failed.

## Calls made while building

- Ctrl-C (130) and a plain kill (143) read as Stopped, not Failed.
- ⟳ keeps its place left of the ×, also at rest, so the × never slides under the pointer.
- A command tab opened before this change sits at its old shell and shows as running until it is restarted.
