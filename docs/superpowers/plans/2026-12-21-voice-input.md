# Voice Input Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Hold ⌥Space (or click a mic pill) in an SDK Claude tab or a non-Claude-Code terminal tab to dictate; live text streams into the composer (SDK) or a bottom bar (terminal), never auto-sent.

**Architecture:** A Swift sidecar `hmux-voice` does mic capture + on-device Apple speech recognition and speaks JSONL on stdio. `src-tauri/src/voice/` wraps it behind a `VoiceEngine` trait, exposes four Tauri commands and re-emits sidecar lines as the `voice:event` Tauri event. An Angular `VoiceService` owns the session state machine; the chat footer gets a mic pill, the terminal pane gets a live-text bar.

**Tech Stack:** Rust (Tauri 2), Swift 5.9+ (Speech, AVFoundation), Angular (signals, OnPush), vitest.

**Spec:** `docs/superpowers/specs/2026-12-21-voice-input-design.md` · Mock: `docs/design/voice-input-mock.html` (option B)

## Global Constraints

- Hotkey: hold ⌥Space (`e.code === 'Space' && e.altKey`, no ⌘/⌃). `preventDefault` on keydown; ignore `e.repeat`; keyup of Space or Alt stops.
- Never send: no Enter to a pane, no composer submit, ever.
- Partials never reach a pty; terminals get one `writePane(id, finalText)` with no newline.
- Max session 120 s; auto-stop on tab switch / window blur (keep text); Esc cancels (discard).
- A press < 300 ms that produced no text leaves no trace.
- Leading space inserted only when the char before the insert point is non-whitespace and text is non-empty.
- Eligible tabs: `kind === 'acp'` (SDK) and terminal tabs where `!(kind === 'shell' && claudeActive)`. Local Claude Code tabs: no pill, hotkey no-op.
- Engine runs only in the desktop app (src-tauri), never in the daemon. `voice:event` is a local-only event.
- UI: tokens only (`npm test` theme lint), `.hmx-pill` for the pill, only colour = `danger` recording dot, no accent at rest, animation off under `prefers-reduced-motion`. Component styles stay under ~7 kB.
- Sidecar JSONL protocol (refines the spec's Partial/Final into one cumulative message):
  - in: `{"cmd":"start","lang":"en-US"}` · `{"cmd":"stop"}` · `{"cmd":"cancel"}`
  - out: `{"t":"text","settled":"…","volatile":"…"}` (whole session so far) · `{"t":"level","rms":0.0–1.0}` (~20 Hz) · `{"t":"error","code":"denied"|"unsupported"|"engine","msg":"…"}` · `{"t":"ended"}` (after stop/cancel/error; after stop, the last `text` before it has `volatile: ""`)

## Review Focus

1. **Sidecar dies mid-recording** (crash, killed): UI returns to idle within one event, text so far stays in the composer; next press respawns. → Task 2 test `sidecar_exit_emits_error_then_ended`, Task 4 test `engine error ends session keeping text`.
2. **Keyup never arrives** (⌘Tab away while holding): window blur stops the session. → Task 4 test `blur stops recording`.
3. **User types in the composer mid-dictation:** the session stops (keeping text) rather than splicing over their edit. → Task 5 test `typing during dictation stops session`.
4. **Final text arrives after the user switched tabs** (terminal): it is written to the pane that started it, not the focused one. → Task 6 test `final goes to owner pane after tab switch`.
5. **Silence / empty result:** no stray leading space, no `writePane('')`. → Task 4 test `spliceDraft empty text is a no-op`, Task 6 test `empty final writes nothing`.

---

### Task 1: Rust voice core (trait, protocol, commands)

**Files:**
- Create: `src-tauri/src/voice/mod.rs` (state, commands, emit), `src-tauri/src/voice/protocol.rs` (types + parse)
- Modify: `src-tauri/src/lib.rs` (`pub mod voice;`, `.manage(voice::VoiceState::new())`, register 4 commands in `generate_handler!`)

**Interfaces:**
- Produces:
  - `protocol::VoiceEvent` — `#[serde(tag = "t", rename_all = "lowercase")] enum { Text{settled:String, volatile:String}, Level{rms:f32}, Error{code:String, msg:String}, Ended }`, `Serialize + Deserialize + Clone + PartialEq`.
  - `protocol::parse_line(line: &str) -> Option<VoiceEvent>` (None on blank/garbage).
  - `protocol::command_line(cmd: &VoiceCmd) -> String` where `enum VoiceCmd { Start{lang:String}, Stop, Cancel }` serialises as `{"cmd":"start","lang":…}` + `\n`.
  - `trait VoiceEngine: Send { fn start(&mut self, lang: &str, sink: Box<dyn Fn(VoiceEvent) + Send + Sync>) -> Result<(), String>; fn stop(&mut self) -> Result<(), String>; fn cancel(&mut self) -> Result<(), String>; }`
  - `VoiceState(Mutex<Option<Box<dyn VoiceEngine>>>)`; engine created lazily by `fn make_engine() -> Option<Box<dyn VoiceEngine>>` (None when unsupported; Task 2 fills the macOS branch).
  - Tauri commands: `voice_status() -> VoiceStatus { supported: bool }`, `voice_start(lang: Option<String>) -> Result<(), String>`, `voice_stop()`, `voice_cancel()`. Events emitted as `"voice:event"` with the `VoiceEvent` JSON as payload.

- [ ] **Step 1: Write failing tests** in `protocol.rs`:
  - `parse_text`: `parse_line(r#"{"t":"text","settled":"a b","volatile":"c"}"#) == Some(Text{settled:"a b",volatile:"c"})`
  - `parse_level_error_ended`: level `rms 0.5`, error `code "denied"`, `{"t":"ended"}` → `Ended`
  - `parse_garbage_is_none`: `""`, `"nope"`, `r#"{"t":"zzz"}"#` → `None`
  - `command_lines`: `command_line(&Start{lang:"en-US"}) == "{\"cmd\":\"start\",\"lang\":\"en-US\"}\n"`, stop → `"{\"cmd\":\"stop\"}\n"`
  - in `mod.rs`: `start_without_engine_errors_unsupported` — `VoiceState` with no engine: `start` returns `Err("unsupported")`.
- [ ] **Step 2:** `cargo test -p hmux voice::` (package name per `src-tauri/Cargo.toml`) → FAIL (not defined).
- [ ] **Step 3:** Implement the types, parse, commands. `make_engine` returns `None` for now.
- [ ] **Step 4:** Tests pass; `cargo clippy --workspace --all-targets -- -D warnings` clean.
- [ ] **Step 5:** Commit `feat(voice): rust voice core, protocol and commands`.

### Task 2: Sidecar engine (spawn + stdio bridge)

**Files:**
- Create: `src-tauri/src/voice/sidecar.rs`
- Modify: `src-tauri/src/voice/mod.rs` (`make_engine`: `#[cfg(target_os = "macos")]` → `SidecarEngine::new(sidecar_path()?)`, else `None`)

**Interfaces:**
- Consumes: `VoiceEvent`, `VoiceCmd`, `parse_line`, `command_line`, `VoiceEngine` (Task 1).
- Produces: `SidecarEngine::new(path: PathBuf) -> SidecarEngine` implementing `VoiceEngine`; `fn sidecar_path() -> Option<PathBuf>` = `current_exe()?.parent()?.join("hmux-voice")`, `None` if missing or a placeholder (file < 1 KiB — `build.rs` writes a 20-byte stub).

Behaviour: spawn lazily on first `start`, keep the child for the app run; a reader thread parses stdout lines and calls the sink; on EOF/exit while a session is live, emit `Error{code:"engine",msg}` then `Ended` and drop the child so the next `start` respawns. stderr → `log::warn!`.

- [ ] **Step 1: Write failing tests** (unix, not macOS-gated, using a temp shell script as the sidecar):
  - `echoes_events_from_sidecar`: script reads a line, prints `{"t":"text","settled":"hi","volatile":""}` then `{"t":"ended"}`; after `start("en-US")` the sink receives exactly `[Text{settled:"hi",..}, Ended]` (collect via `Arc<Mutex<Vec>>`, wait ≤ 2 s).
  - `sidecar_exit_emits_error_then_ended`: script reads one line then `exit 3`; sink gets `Error{code:"engine",..}` then `Ended`.
  - `respawns_after_exit`: after the above, a second `start` succeeds and gets events.
  - `placeholder_is_not_a_sidecar`: `sidecar_path_in(dir)` with a 20-byte file → `None`.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement (std `Command` + threads; no tokio needed).
- [ ] **Step 4:** Tests pass on macOS and in `cargo test --workspace` on Linux.
- [ ] **Step 5:** Commit `feat(voice): sidecar engine bridge`.

### Task 3: Swift sidecar `hmux-voice` + bundling

**Files:**
- Create: `tools/hmux-voice/Package.swift`, `tools/hmux-voice/Sources/hmux-voice/main.swift`
- Create: `src-tauri/Info.plist` (merged by Tauri) with `NSMicrophoneUsageDescription` = "hmux uses the microphone for dictation." and `NSSpeechRecognitionUsageDescription` = "hmux transcribes your dictation on this Mac."
- Modify: `src-tauri/entitlements.plist` (+ `com.apple.security.device.audio-input` = true), `src-tauri/tauri.conf.json` (`externalBin` + `"binaries/hmux-voice"`), `src-tauri/build.rs` (add `"hmux-voice"` to the placeholder list), `scripts/copy-hook.sh` (on Darwin: `swift build -c release --package-path tools/hmux-voice` and copy to `src-tauri/binaries/hmux-voice-$triple`)

**Interfaces:**
- Consumes: the JSONL protocol in Global Constraints (exact).
- Produces: executable `hmux-voice` speaking that protocol.

Behaviour: on `start`, request mic (`AVCaptureDevice.requestAccess`) and speech (`SFSpeechRecognizer.requestAuthorization`); denied → `error denied` + `ended`. macOS 26+: `SpeechAnalyzer` + `SpeechTranscriber` (volatile results → `volatile`, finalized → appended to `settled`); else `SFSpeechRecognizer(locale:)` with `requiresOnDeviceRecognition = true`, `shouldReportPartialResults = true` (best transcription text → `volatile`, `isFinal` → `settled`). Locale: `lang` if on-device supported, else `en-US`; no on-device support at all → `error unsupported`. `AVAudioEngine` input tap feeds the recognizer and emits RMS `level` throttled to 20 Hz. `stop` → finish audio, flush last result into `settled` with `volatile:""`, then `ended`. `cancel` → tear down, `ended` with no further `text`. Flush stdout after every line.

- [ ] **Step 1:** Build: `swift build -c release --package-path tools/hmux-voice` → succeeds.
- [ ] **Step 2: Manual check** (from Terminal, which will own the permission): `printf '{"cmd":"start","lang":"en-US"}\n' | (cat; sleep 4; echo '{"cmd":"stop"}') | tools/hmux-voice/.build/release/hmux-voice` while speaking → `level` lines, growing `text` lines, final `text` with `volatile:""`, then `ended`.
- [ ] **Step 3:** `npm run build` (or `scripts/build-dev.sh`) bundles `hmux-voice` into `hmux.app/Contents/MacOS/`; `codesign -d --entitlements - <app>` shows `audio-input`.
- [ ] **Step 4:** Linux path unaffected: `cargo build --workspace` with no Swift works (placeholder).
- [ ] **Step 5:** Commit `feat(voice): hmux-voice swift sidecar and bundling`.

### Task 4: `VoiceService` (UI state machine) + API plumbing

**Files:**
- Create: `ui/src/app/voice.ts` (pure helpers), `ui/src/app/voice.service.ts`, `ui/src/app/voice.spec.ts`, `ui/src/app/voice.service.spec.ts`
- Modify: `ui/src/app/api.service.ts` (+ `voiceStatus()`, `voiceStart(lang?)`, `voiceStop()`, `voiceCancel()`, `onVoiceEvent(cb)`), `ui/src/app/transport-routing.ts` (add `'voice:event'` to `LOCAL_ONLY_EVENTS`; voice commands carry no agent id so already route local — assert in test), `ui/src/app/mock-api.ts` (scripted fake: emits a few `text` events then `ended` on stop)

**Interfaces:**
- Consumes: Tauri commands/event from Task 1.
- Produces:
  - `type VoiceEvent = {t:'text';settled:string;volatile:string} | {t:'level';rms:number} | {t:'error';code:'denied'|'unsupported'|'engine';msg:string} | {t:'ended'}`
  - `isVoiceHotkey(e: KeyLike): boolean`; `isVoiceEligible(a: {kind:string; claudeActive?:boolean}): boolean`
  - `spliceDraft(draft: string, at: number, prevLen: number, text: string): { draft: string; len: number }` — replaces `prevLen` chars at `at` with `text`, prefixing a space per the Global Constraint; `len` is what it inserted.
  - `VoiceService` (root): signals `phase: 'idle'|'recording'|'stopping'`, `ownerId: string|null`, `settled`, `volatile`, `level: number`, `elapsedMs`, `blocked: boolean`, `supported: boolean`; methods `start(ownerId: string): Promise<void>`, `stop(): void`, `cancel(): void`; `onFinal(cb: (ownerId: string, text: string) => void)` and `onCancel(cb: (ownerId: string) => void)` hooks. `start` passes `navigator.language` as `lang` (no settings UI in v1; the sidecar falls back to `en-US`). Starts a 120 000 ms timer → `stop()`. Window `blur` → `stop()`. Second `start` while not idle → ignored.

- [ ] **Step 1: Write failing tests:**
  - `voice.spec.ts`: hotkey (⌥Space true; Space false; ⌘⌥Space false); eligibility (`acp` true, `shell`+`claudeActive` false, `shell` true, `codex` true); `spliceDraft('fix', 3, 0, 'the bug')` → `{draft:'fix the bug', len:8}`; `spliceDraft('fix ', 4, 0, 'it')` → `'fix it'`; replacing a previous span `spliceDraft('a xy', 1, 3, 'xyz')` → `'a xyz'`; **`spliceDraft empty text is a no-op`**: `spliceDraft('abc', 3, 0, '')` → `{draft:'abc', len:0}`.
  - `voice.service.spec.ts` (fake api, fake timers): start → `phase 'recording'`, `voiceStart` called once; `text` events update `settled`/`volatile`; stop → `voiceStop`, `ended` → `onFinal(owner, settled)` once and phase idle; cancel → `voiceCancel`, `onCancel(owner)`, no `onFinal`; **`blur stops recording`**; 120 s timer stops; **`engine error ends session keeping text`** (`error engine` then `ended` → `onFinal` with text so far, phase idle); `error denied` → `blocked true`, idle; short press: start+stop within 300 ms with empty text → no `onFinal`; `voice:event` from a remote connection is not delivered (routing test).
- [ ] **Step 2:** `npm test -- --watch=false voice` (in `ui/`) → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Pass.
- [ ] **Step 5:** Commit `feat(voice): ui voice service and api`.

### Task 5: SDK tab — mic pill + composer dictation

**Files:**
- Create: `ui/src/app/voice-pill.component.ts` (+ `.spec.ts`)
- Modify: `ui/src/app/chat-footer.component.ts` (render `<hmx-voice-pill [agentId]>` at the right, before the context pill), `ui/src/app/chat-pane.component.ts` (hotkey on textarea `keydown`/`keyup`, splice partials into `draft`, Esc cancel, stop on user input), `ui/src/styles.css` (shared `.hmx-rec-dot` and `.hmx-wave` used by both pill and bar), `docs/design/DESIGN.md` (add a "Voice" pattern line pointing at the mock)

**Interfaces:**
- Consumes: `VoiceService`, `spliceDraft`, `isVoiceHotkey` (Task 4).
- Produces: `<hmx-voice-pill [agentId]="…">` — hidden when `!supported`; resting `.hmx-pill` with a 12 px stroke mic SVG, `title="Dictate (hold ⌥Space)"`; recording when `ownerId === agentId`: `hover-strong` fill, `field-border`, `.hmx-rec-dot`, `.hmx-wave` (5 bars, heights from `level`), mono `m:ss`; `blocked` → `text-3` "Mic blocked" with `title` "Allow hmux in System Settings › Privacy & Security › Microphone" and click opens `x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone`. Click toggles start/stop.

Composer rule: on start remember `at = textarea.selectionStart`, `len = 0`; each `text` event → `spliceDraft(draft, at, len, settled + volatile)` (volatile shown via the same text; styling of the volatile tail is not possible inside a textarea — the pill shows state, that's enough), save via existing `drafts` map; on cancel → splice back `len` chars to `''`; on final keep text, caret to `at + len`.

- [ ] **Step 1: Write failing tests:**
  - pill: hidden when unsupported; title text; click calls `start(agentId)` then `stop()`; shows timer `0:04` at 4000 ms; blocked label.
  - chat-pane: ⌥Space keydown on textarea → `start(id)` and `preventDefault` called; repeat keydown ignored; keyup → `stop()`; `text` events produce draft `'hello there'` from `''`; Esc while recording → draft restored, `cancel()` called; **`typing during dictation stops session`** (an `input` event not caused by the splice → `stop()`, text kept); Claude Code shell tab renders no pill.
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement; keep `chat-footer` styles within budget (shared bits in `styles.css`).
- [ ] **Step 4:** Pass; `npm test` theme lint clean.
- [ ] **Step 5: Look at it:** run the UI against the mock API (`npm start` in `ui/`), open an SDK tab, hold ⌥Space, screenshot resting + recording pill; compare to mock option B left panel. Fix drift.
- [ ] **Step 6:** Commit `feat(voice): mic pill and composer dictation in claude tabs`.

### Task 6: Terminal tabs — live-text bar

**Files:**
- Create: `ui/src/app/voice-bar.component.ts` (+ `.spec.ts`)
- Modify: `ui/src/app/terminal-pane.component.ts` (in `onKey`: if `isVoiceHotkey(e)` and the agent is eligible → start/stop, return `false` so xterm ignores it; render `<hmx-voice-bar>` when `voice.ownerId() === agentId()`; register `onFinal` → `api.writePane(ownerId, text)`), `ui/src/app/app.component.ts` only if tab-switch needs to call `voice.stop()` (prefer an effect in `VoiceService` on the selected agent id if one is exposed)

**Interfaces:**
- Consumes: `VoiceService`, `isVoiceHotkey`, `isVoiceEligible`, `HmuxApi.writePane(agentId, data)`.
- Produces: `<hmx-voice-bar>` — absolute bar at pane bottom (left/right/bottom 12 px, `pop-bg`, `border`, radius 10, `shadow-pop`), `.hmx-rec-dot`, text (`settled` in `text`, `volatile` in `text-3`), `.hmx-wave`, mono timer. Not shown for Claude Code tabs.

- [ ] **Step 1: Write failing tests:**
  - ⌥Space keydown in an eligible terminal → `start(id)`, handler returns `false`; in a Claude Code tab → handler returns `true`, no start.
  - bar renders settled/volatile spans with the right classes.
  - final → `writePane(id, 'ls the dir')` once, no `\n`; partial events never call `writePane`.
  - **`empty final writes nothing`**.
  - **`final goes to owner pane after tab switch`**: owner `a`, switch selection to `b` (auto-stop), `ended` → `writePane('a', …)`.
  - leading space: not added for terminals (pane input is whatever's at the prompt; spec rule applies to the composer only).
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Pass.
- [ ] **Step 5: Look at it:** mock API, a Codex/shell tab, hold ⌥Space, screenshot; compare to mock option B right panel.
- [ ] **Step 6:** Commit `feat(voice): live-text bar and dictation in terminal tabs`.

### Task 7: End-to-end on a real build

- [ ] **Step 1:** Full local suite: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`, then in `ui/`: `npx tsc --noEmit -p tsconfig.app.json && npm test -- --watch=false`. All green.
- [ ] **Step 2:** Ask the owner before launching a bundled build (it may quit their running hmux). Then: first ⌥Space prompts for mic + speech; dictate into an SDK tab (live text, nothing sent); dictate into a shell tab (bar, text typed on release, no Enter); dictate into a remote tab; deny mic in System Settings → pill shows "Mic blocked"; kill `hmux-voice` mid-dictation → idle, text kept, next press works.
- [ ] **Step 3:** Commit any fixes; report results with what was and wasn't verified.
