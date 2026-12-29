# hmux for iPhone, stage 1: the proof. Implementation Plan

> Finished as a proof on 2026-12-28; replaced by `2026-12-28-iphone-questions-stage1.md`.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Learn on the owner's iPhone whether hmux's chat and terminal work well enough in a Tauri iOS app over WireGuard, before anything lasting is built.

**Architecture:** A throwaway relay on the Mac accepts TLS on one private address and passes the bytes to hmux Dev's server on 127.0.0.1, so the server is not touched. A bare Tauri iOS app holds the connection in Rust, checks the relay's certificate by fingerprint, and hands the frames to the existing `WsTransport`. Its page is a second Angular entry point: a list, one chat, one terminal.

**Tech Stack:** Rust, Tauri 2.12 (iOS), rustls, rcgen, tungstenite 0.26, Angular 22, xterm.

**Spec:** `docs/superpowers/specs/2026-12-28-iphone-app-design.md`, stage 1.

## Global Constraints

- Throwaway: branch `spike/iphone-app` in `.worktrees/iphone-app`, never merged to master. Only the results document goes to master.
- No change to `crates/`, `src-tauri/` or existing files in `ui/src/app/`. A change that turns out to be needed there is a finding: write it down, and make it on the branch only.
- Only hmux Dev's server (port 47601), with agents made for the test. Never prod (47600) or QA (47602).
- The relay listens on one private address given on the command line. It refuses all-interface, loopback and public addresses. It runs only while testing.
- The server's token is never printed, logged, committed or put in a build. The team id is never committed.
- Never start, stop or restart hmux, hmux Dev, hmux QA or their servers, and never use their tmux sockets.
- UI uses theme tokens only. 15 px body, 16 px fields, 44 px touch targets.
- Steps marked **(owner)** need the owner: installs, signing, the phone.

## Review Focus

- Wrong or changed certificate: refused before the token is sent (Task 2).
- The app returns from the background with a dead socket that still looks open: it reconnects and refetches by itself (Tasks 2 and 3).
- Tunnel off: an error within 10 s, not an endless wait (Task 2).
- A large conversation or a burst of terminal output: frames stay whole and in order (Task 2).
- The phone opens an agent while hmux Dev is in front on the Mac: the Mac's selection does not change (Task 3).

## Files

```
spikes/iphone/
  Cargo.toml            own [workspace]: relay, link, app
  relay/src/main.rs     TLS in, 127.0.0.1:47601 out
  link/src/lib.rs       pinned TLS + WebSocket client, no Tauri
  app/                  Tauri iOS app: commands around `link`
ui/angular.json         new project "phone", output ui/dist/phone
ui/src/phone/           main.ts, rust-socket.ts, phone-transport.ts, agent-groups.ts, phone.component.ts, index.html
docs/qa/2026-12-28-iphone-proof.md   results
```

---

### Task 1: The relay

**Files:** Create `spikes/iphone/Cargo.toml`, `spikes/iphone/relay/{Cargo.toml,src/main.rs,src/lib.rs}`. Tests in `relay/tests/relay.rs`.

**Interfaces, produces:**
- `relay::check_addr(ip: IpAddr) -> Result<(), String>`: accepts RFC 1918, 100.64.0.0/10 and fc00::/7.
- `relay::Identity { cert_der, key_der }`, `Identity::load_or_create(dir: &Path) -> anyhow::Result<Identity>` (key file 0600), `Identity::fingerprint(&self) -> String` (SHA-256 of the DER, lowercase hex).
- `relay::serve(listener: TcpListener, id: &Identity, upstream: SocketAddr) -> anyhow::Result<()>`.
- Binary: `relay --listen <ip>:47631`. It copies `{"addr","fingerprint","token"}` to the clipboard with `pbcopy` and prints only the address and the fingerprint.

- [ ] **Step 1: Write the failing tests.** `check_addr` accepts `10.0.0.2`, `192.168.1.5`, `100.64.0.1`, `fd00::1`; refuses `0.0.0.0`, `::`, `127.0.0.1`, `8.8.8.8`. `identity_is_stable_and_private`: two loads give one fingerprint, key mode is 0600. `bytes_pass_both_ways`: a TLS client through `serve` to an echo server gets back 5 MB unchanged. `one_side_closing_ends_the_other`.
- [ ] **Step 2: Run** `cargo test --manifest-path spikes/iphone/Cargo.toml -p relay`. Expected: does not compile.
- [ ] **Step 3: Implement.** Tests call `serve` with a loopback listener; only the binary calls `check_addr`. One connection must be able to send while it waits to receive. Token read from `~/Library/Application Support/hmux-dev/daemon-token`; identity in `~/Library/Application Support/hmux-iphone-proof/`.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `spike(iphone): TLS relay to the dev server`.

### Task 2: The link

**Files:** Create `spikes/iphone/link/{Cargo.toml,src/lib.rs}`. Tests in `link/tests/link.rs`, against `relay` in front of a tungstenite server.

**Interfaces:**
- Consumes: `relay::{Identity, serve}` (dev-dependency).
- Produces:
```rust
pub enum LinkEvent { Open, Text(String), Binary(Vec<u8>), Closed { reason: String } }
pub struct Link;
impl Link {
    pub fn open(addr: SocketAddr, fingerprint: &str, on: impl Fn(LinkEvent) + Send + 'static) -> Link; // returns at once
    pub fn send(&self, text: String) -> bool; // false once closed
    pub fn close(&self);
}
```

- [ ] **Step 1: Write the failing tests.**
  - `right_certificate_opens_and_echoes`.
  - `wrong_certificate_is_refused`: one `Closed` whose reason contains `certificate`, no `Open`, and the server behind the relay saw no connection.
  - `dead_address_gives_up`: `10.255.255.1` gives `Closed` in under 11 s.
  - `order_and_size_hold`: 2,000 binary frames of mixed size and one 8 MB text arrive whole and in order.
  - `silent_peer_is_noticed`: a server that stops answering gives `Closed` in under 25 s.
  - `closed_comes_once`: `close()` twice gives one `Closed`, and `send` is then false.
- [ ] **Step 2: Run** `cargo test --manifest-path spikes/iphone/Cargo.toml -p link`. Expected: does not compile.
- [ ] **Step 3: Implement.** One thread per link. The certificate check compares only the fingerprint, and still verifies the handshake signature. Connect timeout 10 s; ping every 10 s, closed after 20 s without anything received.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `spike(iphone): connection with a pinned certificate`.

### Task 3: The phone page

**Files:** Create `ui/src/phone/*` as listed above, with `rust-socket.spec.ts`, `phone-transport.spec.ts`, `agent-groups.spec.ts`. Modify `ui/angular.json`.

**Interfaces:**
- Consumes: `WsTransport`, `WebSocketLike`, `Transport`, `HmuxApi.over`, `ChatPaneComponent`, `TerminalPaneComponent`.
- Calls, implemented in Task 4: `link_open {addr, fingerprint, channel}`, `link_send {text}`, `link_close {}`. The channel gives `{kind: 'open' | 'text' | 'closed', data?: string}` or an `ArrayBuffer` for a binary frame.
- Produces:
```ts
class RustSocket implements WebSocketLike { constructor(target: { addr: string; fingerprint: string }) }
class PhoneTransport implements Transport { constructor(inner: Transport) }
function groupAgents(ws: WorkspaceDto[]): { title: 'Needs you' | 'Working' | 'Done' | 'Other'; rows: { agent: AgentDto; workspace: string }[] }[]
```

- [ ] **Step 1: Write the failing tests.**
  - `RustSocket`: `readyState` goes 0, 1, 3; text arrives as a string and binary as an `ArrayBuffer`; `onclose` fires once, also when `link_open` rejects.
  - `PhoneTransport`: `set_focused_agent`, `set_overlay_open`, `select_workspace` and `set_usage_card_open` resolve to null and never reach `inner`; everything in `APP_METHODS` rejects with `not on the phone`; other calls, events and `openPty` pass through.
  - `groupAgents`: `needs_you`, `running`, `done`, then the rest; newest `statusChangedMs` first; empty groups and agents with `planOf` left out.
- [ ] **Step 2: Run** `npm --prefix ui test -- --watch=false --include='src/phone/**/*.spec.ts'`. Expected: FAIL, files missing.
- [ ] **Step 3: Implement the three, and `phone.component.ts`.**
  - First screen: one field for the pasted JSON and Connect. It is kept in memory only.
  - Then the grouped list (mock A1, without the idea box), and a tap opens `hmx-chat-pane` or `hmx-terminal-pane` full screen with Back.
  - State line at the top from `state$`: Connected, Reconnecting, or the failure text.
  - On `visibilitychange` to visible: `relink()` with the same address and token.
  - `viewport-fit=cover` with safe-area insets, and the page follows `visualViewport` so the keyboard never covers the message box.
  - Client name `hmux-phone-proof`.
- [ ] **Step 4: Run** the tests again, then `npm --prefix ui run build -- phone`. Expected: PASS, and `ui/dist/phone/browser/index.html` exists.
- [ ] **Step 5: Commit** `spike(iphone): list, chat and terminal page`.

### Task 4: The iOS app, in the simulator

**Files:** Create `spikes/iphone/app/` (`Cargo.toml`, `build.rs`, `tauri.conf.json`, `src/lib.rs`, `capabilities/default.json`), and the generated `gen/apple`.

**Interfaces:** Consumes `link::Link` and the three commands and channel format of Task 3.

- [ ] **Step 1 (owner): agree to the installs.** `rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios` and `brew install cocoapods`.
- [ ] **Step 2: Create the app.** Identifier `com.hmux.phone.proof`, name `hmux Proof`, `frontendDist` `ui/dist/phone/browser`, version `0.0.1`. CSP as in `src-tauri/tauri.conf.json` without the `ws://` entries. Then `npx tauri ios init --ci` in `spikes/iphone/app`.
- [ ] **Step 3: Implement the commands.** A new `link_open` closes the link before it. Binary frames go through the channel as raw bytes, not JSON.
- [ ] **Step 4: Run it** in an iPhone simulator with `npx tauri ios dev "<simulator name>"`, the relay on this Mac's own private address. Expected: the list shows hmux Dev's agents. If no address is suitable, say so and go on to Task 5.
- [ ] **Step 5: Look at it.** `xcrun simctl io booted screenshot` of the list, a chat and a terminal, with the keyboard up and down. Fix what is broken; note what is only ugly.
- [ ] **Step 6: Commit** `spike(iphone): iOS app`, without a team id in the diff.

### Task 5: On the owner's iPhone

**Files:** Create `docs/qa/2026-12-28-iphone-proof.md`.

- [ ] **Step 1 (owner): prepare.** Phone on a cable with Developer Mode on; the Apple account in Xcode; which of the two signing teams to use; WireGuard working from the phone; which address the Mac has through it; three test agents in hmux Dev (a long chat, one waiting with a question, a terminal).
- [ ] **Step 2: Install a release build** with `npx tauri ios run "<phone name>" --release`, the team given through the environment. Check in Tauri's docs how, first.
- [ ] **Step 3 (owner): connect.** Start the relay, copy its JSON to the phone (Universal Clipboard), paste, Connect. Phone on mobile data, Wi-Fi off.
- [ ] **Step 4 (owner, with the lead): go through the checks** and write each result down.

| # | Check | Passes when |
|---|---|---|
| 1 | Connect over WireGuard on mobile data | List within 3 s |
| 2 | Long chat | Opens within 3 s, scrolls without stutter |
| 3 | Send a message, answer a question | The agent acts, the reply streams in |
| 4 | Keyboard in a chat | Message box visible, nothing jumps |
| 5 | Terminal | Readable, typing keeps up, scrolling works |
| 6 | Terminal open on the phone and the Mac | Write down the size on each, also after the phone leaves |
| 7 | Background for 10 s, 5 min, 30 min | Back and current within 3 s, no tap |
| 8 | WireGuard off, then on | Says so within 10 s, recovers by itself |
| 9 | Wi-Fi to mobile data while a reply streams | Recovers, nothing missing |
| 10 | hmux Dev on the Mac meanwhile | Selection and alerts unaffected |
| 11 | Ten minutes of ordinary use | The owner would use this |

- [ ] **Step 5: Write the verdict.** Go, go with changes, or stop. Stop if 2, 3, 4, 7 or 11 fails with no clear fix. Name what stage 2 or 3 must do differently, tmux sizing above all.
- [ ] **Step 6: Clean up.** Relay stopped, its folder removed, the app deleted from the phone **(owner)**. Offer the owner a new token for hmux Dev, as the old one was on the phone.
- [ ] **Step 7: Bring** the results document, and nothing else, to master once the owner has seen it.

## Not in this plan

QR pairing, phone tokens, the server's own listener, the idea box, board, push, TestFlight. They get their own plans after the verdict.
