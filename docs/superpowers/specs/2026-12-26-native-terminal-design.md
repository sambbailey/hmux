# Native terminal: hmux keeps its own history (tmux control mode)

Status: built (2026-12-26). Approach B picked after a hands-on trial
(`spike/native-scrollback`); results are under "What was built".

## Why

The owner wants hmux to be both their daily terminal and their agent app,
replacing Ghostty. What sends them back to Ghostty is scrolling, selection and
speed. The first two have one cause: `tmux attach` redraws a screen for hmux,
so history and selection live in tmux. The wheel enters copy mode and jumps
5 lines per event, and a highlight vanishes on release.

## Goals

- Scrolling and selection happen in xterm.js, with no trip through tmux.
- A highlight stays after release and while output arrives; ⌘C copies it.
- Sessions still survive hmux quitting, crashing and updating.
- Every terminal tab gets this: Terminal, Claude Code, Command tabs, local and
  remote.
- Heavy output is no worse than today (targets below).
- The terminal can look like the owner's Ghostty: JetBrains Mono, natural line
  height, 2px padding, Cutie Pro theme.

## Non-goals

- Replacing tmux with our own session keeper. Possible later; the UI half of
  this work carries over.
- Embedding Ghostty's engine. Revisit only if scrolling still bothers the owner
  after about a week of real use.
- Find (⌘F). This design makes it possible; it is a separate change.
- Ligatures and pixel-smooth scrolling.

## Anti-goals

- Lost, repeated or reordered output, above all when a tab reopens.
- Typing that is slower than today.
- One pane's output or keys reaching another pane.
- An app update that ends running sessions.

## Approaches

| | Trade-off |
| --- | --- |
| A. Tune tmux copy mode | Smallest change; scrolling still goes through tmux and feels it |
| **B. tmux control mode (picked)** | Native history and selection; we must rebuild the screen on attach and control the flow of heavy output |
| C. Ghostty's engine | Closest to Ghostty; a native Mac view inside a web app, Mac only, most work |

The owner picked B, tried it in the QA build, and confirmed the plan after
hearing what C would cost.

## What the trial showed

Debug build, 142x38, one machine. "Classic" is today's `tmux attach`.

| | Classic | Native | Target |
| --- | --- | --- | --- |
| Key to screen, median | 8-19 ms | 6-19 ms | no worse than Classic |
| 17 MB file | 0.85 s | 1.9 s | within 20% of Classic |
| Longest stall during it | ~35 ms | ~200 ms | 50 ms |
| Ctrl-C during a flood | ~25 ms | 300-450 ms | 100 ms |

Targets are judged on a release build, both modes measured in the same run.

- Reopening, resizing and vim matched tmux's own screen, and 6 of 6 runs of
  9,000 lines arrived complete.
- xterm.js alone parsed about 80 MB/s, so it is not the bottleneck. tmux alone
  took about 1.5 s to pass the 17 MB on in control mode.
- Ghostty printed the same file in about 0.06 s without tmux. Matching that is
  not a goal.

## What was built

Release build, JetBrains Mono, median of 3 rounds
(`scripts/bench-terminal.sh`).

| | Classic | Native |
| --- | --- | --- |
| Key to screen, median (95th percentile) | 7 ms (34) | 5 ms (34) |
| 17 MB file | 866 ms | 626 ms |
| Longest stall during it | 39 ms | 50 ms |
| Ctrl-C during a flood | 50 ms | 41 ms |

All 6 runs of 9,000 lines arrived complete.

Found in review and left as they are:

- Two viewers of different sizes: the one typed in last sets the size, and the
  other can look garbled until it is typed in or the first one closes.
- Focus reporting and the cursor shape are lost when a tab is reopened, until
  the program sets them again.
- A 1 MB paste takes about 2 s, and other terminals wait for it.

## Design

### Backend (`hmux-core`)

A control client replaces the attach PTY: `tmux -C attach-session` over pipes,
behind the same write / resize / close interface. The trial's `control.rs` is a
reference, not the final code.

- **Attach:** set the size, leave copy mode, then take a snapshot (history,
  screen, cursor, modes, and the saved shell screen under a full-screen app).
  tmux orders replies and output on one stream, so output before the snapshot
  is dropped and output after it is live.
- **Input:** `send-keys -H`, in chunks.
- **One pane only:** agent-team teammates are panes in the lead's session. The
  client follows one pane id, ignores the others' output, and addresses keys to
  that id. When the active pane changes (`focus_pane`), it resets the terminal
  and takes a new snapshot of the new pane.
- **Titles:** drop `ESC k ... ESC \`, which xterm.js would print as text.
- **Heavy output:** batch what we send. In a flood, tell tmux to pause this
  pane (`refresh-client -A`), repaint only the visible screen, and take one full
  snapshot when output calms. A probe did the 17 MB file in 0.65 s this way
  (1.33 s unpaused), with a 91 ms catch-up and no missing lines. It is still
  built and measured first; if the app misses the targets, stop and come back
  to the owner.

### UI (`terminal-pane.component.ts`)

- Scrollback of 10,000 lines, matching the snapshot. tmux keeps its 50,000.
- Write output in small pieces so the window can draw between them.
- Ignore the queries tmux already answers (device attributes, cursor position,
  version, foreground/background colour), or programs would get two answers.
- Tell tmux the theme's real colours (`refresh-client -r`, to be verified on
  3.5a), because it reports black today and programs may pick wrong colours in
  light themes.
- Full-screen apps that take the mouse keep it; ⌥-drag still selects.
- A new snapshot (pane switch, resume) resets the terminal first and keeps the
  reader at the bottom.

### Remote connections

The app and a daemon can be different versions. `pty_open` asks for native
output and the reply says which kind the stream is; no answer means Classic.
Several clients may watch one agent, each with its own control client.

### Rollout

- Native becomes the default. A hidden `settings.json` switch turns Classic back
  on for one release; after that Classic stays only for older daemons.
- Existing sessions need no migration: only the client changes.
- The minimum tmux version is checked; older ones fall back to Classic.

### Look

- **Font:** bundle JetBrains Mono (`@fontsource/jetbrains-mono`, OFL) for the
  terminal only. Code elsewhere stays Geist Mono.
- **Spacing:** line height 1.0 and 2px padding, applied outside the element
  FitAddon measures.
- **Cutie Pro:** a full app theme (tokens, xterm palette, both theme tables),
  passing `check-themes.mjs`. Terminal colours come from Ghostty's file, nudged
  only where contrast fails. It is a choice in the picker, not the new default.
- The owner picks from a side-by-side mock before any of this is coded.

## Known limits

- tmux 3.5a cannot report whether bracketed paste is on, so reattaching assumes
  it is. A multi-line paste into a program that never enabled it would show
  stray markers.
- A tab opened by a second client with a different size resizes the shared
  session, as today.

## Order of work

1. Heavy-output control, measured against the targets. Stop here if it fails.
2. Attach, single-pane following, resize; then move local tabs over.
3. Remote protocol and daemon.
4. Look: mock, owner's pick, then code.
5. Clean up: remove the trial's name switch and test hook.

Steps 1-3 can ship without step 4.

## Testing

- Unit: parser, title filter, snapshot replay, pane filtering, pause and resume.
- Integration on a private tmux socket: compare the rebuilt screen, cursor and
  history with `capture-pane` after attach, resize, pane switch, vim and a
  flood; check that numbered lines arrive complete and in order.
- UI: queries ignored, selection survives output, and the existing copy, paste,
  link and dictation behaviour.
- Benchmark in the QA build: typing, 17 MB file, stall, Ctrl-C.
- By hand: a Claude Code tab, an agent team, a remote tab, a light theme, and
  the owner's own trackpad.

## Left to the builder

Module layout, batch sizes, how the client tracks how far behind the window is,
and the setting's name.
