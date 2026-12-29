# Voice input (push-to-talk dictation)

Status: design, approved approach A + layout B (2026-12-21)

## Why

Claude Code has `/voice` (hold Space, live transcript into the prompt), but it
needs Claude Code's own terminal UI, a Claude.ai login and a local mic. hmux's
SDK-backed Claude tabs (`kind: 'acp'`, the `claude-agent-acp` adapter) run on
the Agent SDK, where `/voice` reports "isn't available in this environment".
The owner wants Wispr-style dictation in hmux, starting with those tabs.

Because hmux owns the mic on the Mac and already sends text to panes over its
transport, the same feature also gives voice to Codex, Cursor, plain shell and
remote (Linux daemon) tabs, which Claude Code's `/voice` cannot reach.

## Goals

- Hold a key (or click a pill) in an SDK Claude tab, speak, see the words
  stream into the message box live, release to stop. Text is never auto-sent.
- Same in terminal tabs, with the live text shown in a bar and typed into the
  pane on release (no Enter).
- On-device on macOS, no model download, no API key.
- Engine behind an interface so a Linux engine can be added without touching
  UI, hotkey or delivery.

## Non-goals (v1)

- Linux engine (sherpa-onnx / whisper-rs) — interface only.
- LLM cleanup pass (filler removal, self-corrections, Haiku). Later setting.
- Voice commands ("send it", "new tab"), wake words, global hotkey outside the
  hmux window, spoken replies (TTS).
- Voice in local Claude Code terminal tabs: they have `/voice`; hmux shows no
  mic there.

## Anti-goals

- Audio or transcripts leaving the machine.
- Anything that sends a message the user didn't confirm with Enter/Send.
- Partial (still-changing) text typed into a terminal: a pty can't un-type.
- A recording state that can get stuck on (lost keyup, tab switch, window blur).

## Approaches considered

| | Approach | Trade-off | Verdict |
|---|---|---|---|
| A | Engine trait; macOS engine = Swift sidecar using Apple Speech | No download, best live partials on Mac, native permission prompts. Two engines eventually; Swift build step. | **Picked** |
| B | One Rust engine everywhere (cpal + sherpa-onnx/whisper-rs) | One path, Linux nearly free. 100–600 MB model download, onnxruntime bundling/signing, likely worse on Mac. | Later, as the Linux engine |
| C | Cloud STT (Deepgram, OpenAI Realtime) | Best quality, little code. API key, cost, audio leaves machine. | Dropped |

Wispr Flow (reference): cloud ASR + fine-tuned LLM cleanup, ~700 ms target. Its
polish is the cleanup step; that's the deferred non-goal above.

## UI (layout B, picked from mocks)

Mock: `docs/design/voice-input-mock.html` (option B).

- **SDK Claude tab:** a mic `.hmx-pill` at the right end of `hmx-chat-footer`,
  after the pickers (left of the context pill if present). Resting: mic icon,
  `text-3`, title "Dictate (hold ⌥Space)". Recording: `hover-strong` fill,
  `field-border` hairline, `danger` dot, small waveform driven by input level,
  mono timer. Words stream into the composer textarea at the caret: settled
  text in `text`, the trailing partial in `text-3`. On stop the partial becomes
  final text; the textarea keeps focus.
- **Terminal tabs (shell not running Claude Code, Codex, Cursor, remote):** a
  full-width bar inside the pane bottom (`pop-bg`, `border`, radius 10,
  `shadow-pop`) with dot, live text (final `text`, partial `text-3`), waveform,
  timer. On release it hides and the final text goes to the pane via
  `api.writePane(id, text)` (no newline).
- **Local Claude Code tabs** (`shell` + `claudeActive`): no pill, hotkey no-op.
- Colour: only the recording dot (`danger`). No accent at rest. Motion off
  under `prefers-reduced-motion` (waveform becomes static bars).

## Interaction

- **Hotkey:** hold ⌥Space while an eligible tab is focused (owner confirmed
  ⌥Space is free on their Mac). Keydown starts,
  keyup stops. Intercepted before xterm sees it.
- **Click:** clicking the pill toggles (start / stop).
- **Esc while recording:** cancel; discard this utterance (SDK tab: remove the
  text inserted during this session; terminal: nothing was typed).
- **Auto-stop:** tab switch, window blur (held ⌥Space only; a clicked mic keeps
  going in other apps), or 20 min max → stop and keep text.
- **One session at a time**, owned by the tab it started in.
- **Permissions:** first use triggers macOS mic + speech recognition prompts.
  Denied → pill shows a muted "Mic blocked" hint linking to System Settings
  (`x-apple.systempreferences:` URL). Unsupported (no engine on this OS) →
  pill hidden.

## Architecture

```
Angular                    Tauri (src-tauri)               Sidecar
voice.service.ts  ──cmd──▶ voice.rs: VoiceEngine trait ──▶ hmux-voice (Swift)
  (state signal)  ◀─event─  MacSpeechEngine                 AVAudioEngine +
                            (spawn, stdin/stdout JSONL)      SpeechAnalyzer /
                                                             SFSpeechRecognizer
```

- **Rust trait** (`src-tauri/src/voice.rs`): `start(lang) / stop() / cancel()`,
  emits `VoiceEvent { Partial{text}, Final{text}, Level{rms}, Error{code,msg},
  Ended }`. Tauri commands `voice_start`, `voice_stop`, `voice_cancel`,
  `voice_status` (supported / permission). Events emitted as `voice:event`.
  Lives in src-tauri (client side), never in the daemon: the mic is where the
  user sits.
- **Sidecar `hmux-voice`** (Swift, `tools/hmux-voice/` or similar, built in CI
  like the other `externalBin`s, added to `tauri.conf.json` `externalBin`):
  long-lived per app run, spawned on first use. Protocol JSONL on stdio:
  in `{"cmd":"start","lang":"en-US"}` / `stop` / `cancel`;
  out `{"t":"partial","text":…}`, `{"t":"final","text":…}`,
  `{"t":"level","rms":0.0-1.0}` (~20 Hz), `{"t":"error",…}`, `{"t":"ended"}`.
  Uses `SpeechAnalyzer` on macOS 26+, `SFSpeechRecognizer` with
  `requiresOnDeviceRecognition = true` on older systems. Partials are the
  whole current utterance text, not deltas.
- **Bundle:** add `NSMicrophoneUsageDescription` and
  `NSSpeechRecognitionUsageDescription` to Info.plist; add
  `com.apple.security.device.audio-input` to `src-tauri/entitlements.plist`.
  Sidecar is signed with the app like the others.
- **Language:** from a new setting, default the system locale; fall back to
  `en-US` if the locale has no on-device model.

## Delivery

- **SDK tab:** `voice.service` holds `insertAt` (caret on start) and the
  inserted span; each partial replaces that span in the `draft` signal of
  `chat-pane.component.ts`, so drafts/tab-switch persistence keep working.
- **Terminal tab:** bar shows partials; on `final`, `api.writePane(id, text)`.
  This goes through the existing transport, so remote tabs work unchanged.
- Text is inserted with a leading space if the char before the caret isn't
  whitespace.

## Testing

- Rust: trait with a fake engine; JSONL parsing; sidecar crash → `Error` +
  `Ended`, state resets.
- UI (vitest): voice.service state machine (idle → recording → idle, cancel,
  blur, max-duration); partial-span replacement in the draft; terminal path
  calls `writePane` once with final text and never with partials; eligibility
  by tab kind; pill hidden when unsupported.
- Manual on macOS: permission prompts first run and denied path; live partials
  latency; remote tab delivery.
- Theme lint passes (tokens only).

## Calls made in review (assistant's, owner to check)

- ⌥Space: `preventDefault` on keydown (macOS otherwise types a non-breaking
  space); ignore `repeat` keydowns; keyup of either Space or ⌥ stops. No
  existing hmux shortcut uses ⌥Space (`shortcuts.ts` checked).
- A press shorter than 300 ms that produced no text is treated as a miss and
  leaves no trace (no toggle-on). Hands-free = click the pill.
- Dev builds: macOS attributes mic/speech permission to the launching
  terminal, not hmux; manual permission testing needs a bundled build.
- Hotkey pressed in another tab while recording: ignored.

## Left to the builder

- Swift project location and CI build wiring (follow how other sidecars are
  built and named per target triple).
- Waveform drawing details (CSS bars vs canvas) within the component budget.
- Mic icon SVG (stroke 1.6–1.8, `currentColor`, per DESIGN.md).
- Exact eligible-tab test (reuse `status.ts` kind helpers).

## Later

- Linux engine behind the same trait (sherpa-onnx streaming Zipformer, model
  downloaded on first use).
- Optional Haiku cleanup pass on `final`, off by default.
- Settings: hotkey rebind, language picker.
