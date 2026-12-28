# Live dictation into terminals

## Intent
Dictated words appear in the terminal as they are spoken, not on release.

## Goals / non-goals
- Goal: type each update into the pane live, rewriting only what the recognizer revised.
- Non-goals: Claude tab message box (already live), Claude Code `/voice`, recognizer speed.
- Anti-goals: pressing Enter; erasing anything the user typed.

## Approaches
- A. Type only finalized phrases. No backspacing, but text lags by a phrase, and macOS before 26 gets no change.
- **B. Type every update, backspace to revise (picked).** Instant on all macOS versions. In apps where keys are commands (vim normal mode, `less`, y/n prompts), words and backspaces act as commands.

## Design
- `VoiceService` owns the typing (the pane may be destroyed mid-session). It remembers what it has typed; on each `text` event it keeps the common prefix, sends one DEL (`\x7f`) per character past it, then the new tail, in a single `writePane`.
- Writes are chained so they arrive in order.
- On `ended`, the same step applies the final text.
- Esc: backspace out everything typed this session.
- User types, pastes or clicks in the pane mid-dictation: stop writing for the rest of the session; leave the text as is.
- Releasing ⌥Space, switching tab, window blur and the 2-minute limit stop as today and keep the text.

## The floating bar
Proposed: keep the recording dot, timer and level meter, drop the duplicate text. This is a visual change, so it gets canvas options and a pick before any code.

## Tests
`VoiceService`: append, revise, cancel, detach, write ordering. Terminal pane: user input detaches. Update the specs that expect text only on release.

## Left to the builder
Helper names and where the prefix diff lives (`voice.ts` fits).
