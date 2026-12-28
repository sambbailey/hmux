# iPhone Alerts (Stage 2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The owner's iPhone buzzes when an agent needs them, but not while they are working at the Mac.

**Architecture:** Every server (Mac and Linux) checks its own `open_questions` list every 5 seconds. When something in it is new to a phone and the owner has been away for 2 minutes, it sends one push straight to Apple. The Mac's own server reads keyboard, mouse and lock state; the Mac app passes "here" on to the other servers. The phone registers itself with each machine it connects to.

**Tech Stack:** Rust (`reqwest` 0.13 with HTTP/2 and rustls, `ring` for ES256), `objc2` 0.6 with `objc2-ui-kit` and `objc2-user-notifications` 0.3 on iOS, Angular 22.

**Spec:** `docs/superpowers/specs/2026-12-28-iphone-app-design.md` (Alerts, Not while you are at the Mac, Setup on the Mac). Mock: `docs/design/iphone-alerts-mock.html`.

## Global Constraints

- Work continues on `feat/iphone-questions` in `.worktrees/iphone-questions`.
- Through Apple goes only "An agent needs you" and a count. Never a question, ticket, workspace, agent or machine name.
- "At the Mac": screen unlocked and keyboard, mouse or trackpad used in the last 2 minutes, in any app. A held question is sent later, never dropped.
- Tokens, device tokens and private keys are never printed, logged or committed. The signing team id is never committed.
- The push key is never shown in Settings and never shipped in hmux.
- Never start, stop or restart hmux, hmux Dev, hmux QA or their servers without asking the owner each time.
- The phone never sends `set_focused_agent`, `set_overlay_open`, `select_workspace` or `set_usage_card_open`.
- `PROTOCOL_VERSION` stays 1. An older server answers `not_found`; phone and Mac app then carry on without alerts for that machine.
- Theme tokens only, no raw hex. Match the mock as drawn, and look at it in the running app before calling it done.
- Nothing listens on a new port.

## Review Focus

- A question asked while the owner is at the Mac, who then walks off: sent once, 2 minutes after their last input. (Task 3)
- The server restarts with questions open: the phone is not alerted again for the same ones. (Task 3)
- The Mac sleeps or loses the network while a Linux agent asks: that server alerts by itself. (Tasks 3, 5)
- A phone removed on the Mac while a server was offline: that server stops alerting it once it is back. (Tasks 2, 6)
- Apple cannot be reached, then can: one alert, and none if the question was answered meanwhile. (Task 3)

## Calls made in this plan (owner to check)

- **Key in a private file, not the Keychain** (0600, in hmux's data folder). The server runs in the background, where a Keychain prompt would go unseen.
- **The phone's name.** iOS gives apps only "iPhone", not "Sam's iPhone". The row shows "iPhone", where the mock says "Sam's iPhone".
- **Remove sticks.** To add a removed phone again: turn hmux's notifications off in the iPhone's Settings, open hmux, turn them on, open hmux. The Remove dialog says so.
- **Opening the phone app counts as having seen what is open then.** Those questions do not buzz later.
- **Each server counts its own questions.** Two servers with questions give two alerts; the badge shows the latest one's count until the app is opened.
- **Send test** goes out from every connected machine, because each has its own copy of the key. They replace each other on the phone.

## Files

| File | Job |
|---|---|
| `phone/src/push.rs` | Permission, device token, badge, tapped alert, phone id |
| `phone/gen/apple/project.yml` | Push entitlement |
| `crates/hmux-runtime/src/phone_alerts/mod.rs` | State, `Push` trait, the 5-second thread |
| `crates/hmux-runtime/src/phone_alerts/store.rs` | `phones.json`: registered and removed phones, what each was told |
| `crates/hmux-runtime/src/phone_alerts/rule.rs` | Pure decision: whom to alert now |
| `crates/hmux-runtime/src/phone_alerts/presence.rs` | Input and lock state on macOS |
| `crates/hmux-runtime/src/api/phone_alerts.rs` | The server calls |
| `crates/hmux-daemon/src/apns.rs` | Key file, signing, sending |
| `ui/src/app/phone-alerts.service.ts` | One view over all servers; passes "here" on |
| `ui/src/app/phone-alerts-group.component.ts` | The iPhone group in Settings |
| `ui/src/phone/alerts.ts` | Registers the phone with each machine |

---

### Task 1: The phone gets a push token (riskiest, so first)

If this fails, stop and tell the owner before building the rest.

**Files:** Create `phone/src/push.rs`; modify `phone/src/lib.rs`, `phone/Cargo.toml`, `phone/gen/apple/project.yml`, `phone/gen/apple/hmux-phone_iOS/hmux-phone_iOS.entitlements`.

**Interfaces — Produces:**
- Tauri command `alerts_info() -> Option<AlertsInfo>`; `None` when alerts are not allowed. Asks for permission the first time.
- `AlertsInfo { phone_id: String, name: String, token: String, sandbox: bool }` (camelCase JSON)
- Tauri command `alerts_seen(count: u32)`: sets the badge and clears delivered alerts.
- Tauri event `alert-tapped`, no payload.

- [ ] **Step 1: Owner:** sign in to Xcode with the paid Apple account. Check that `com.hmux.phone` can be registered as an explicit App ID with Push Notifications; if another team has it, ask the owner for another id.
- [ ] **Step 2: Write failing tests** in `push.rs`:
  - `sandbox_of(Some(profile))` is `true` for `aps-environment` = `development`, `false` for `production`; `sandbox_of(None)` is `false` (TestFlight installs carry no `embedded.mobileprovision`).
  - `hex_token(&[0x0a, 0xff]) == "0aff"`.
  - `phone_id(dir, allowed: true)` returns the same 32 hex characters twice; after a call with `allowed: false` the next allowed call returns a different one.
- [ ] **Step 3: Run** `cd phone && cargo test push`. Expected: FAIL, functions missing.
- [ ] **Step 4: Implement** the three functions. The id is kept in `phone-id` in the app's data folder.
- [ ] **Step 5: Run** `cd phone && cargo test push`. Expected: PASS.
- [ ] **Step 6: Implement the iOS side.** Add `application:didRegisterForRemoteNotificationsWithDeviceToken:` and `application:didFailToRegisterForRemoteNotificationsWithError:` to Tao's existing `AppDelegate` class with `class_addMethod` in Tauri's `setup`, then set the application's delegate again so UIKit sees them. A `UNUserNotificationCenterDelegate` made with `define_class!` emits `alert-tapped`. Wait at most 10 s for the token. Entitlement `aps-environment: development`.
- [ ] **Step 7: Prove it.** In the simulator: allow alerts, a token arrives; `xcrun simctl push` shows an alert with the app closed, and a tap opens hmux. Then on the owner's iPhone: a token arrives (log only its length).
- [ ] **Step 8: Commit** `feat(phone): ask for alerts and get a push token`. Check that no team id is in the diff.

### Task 2: Phones a server knows

**Files:** Create `phone_alerts/mod.rs`, `phone_alerts/store.rs`, `api/phone_alerts.rs`; modify `api/mod.rs`, `app_state.rs` (`CoreState::phone_alerts`), `src-tauri/src/api_coverage.rs`. Test: `phone_alerts/store.rs`, `api/tests.rs`.

**Interfaces — Produces:**

```rust
pub struct Phone { pub id: String, pub name: String, pub token: String, pub sandbox: bool,
                   pub told: BTreeSet<String>, pub last_alert_ms: Option<u64>, pub error: Option<String> }
pub trait Push: Send + Sync { fn send(&self, to: &Target, msg: &Message) -> Result<(), PushError>; }
pub struct Target { pub token: String, pub sandbox: bool }
pub enum Message { Waiting(u32), Test }
pub enum PushError { Gone, Refused(String), Retry(String) }
```

Server calls (all but `phone_register` used by the Mac app):

| Call | Args | Returns |
|---|---|---|
| `phone_register` | `phoneId, name, token, sandbox` | `{ registered: bool }`, `false` if removed |
| `phone_alerts` | none | `{ on: bool, phones: [{ id, name, lastAlertMs, error }], removed: string[] }`, never the token |
| `phone_alerts_sync` | `on: bool, removed: string[]` | nothing |
| `phone_test` | `phoneId` | nothing; the result comes with the event |
| `owner_here` | none | nothing |

Event `phone_alerts_changed` (no payload) after any change to what `phone_alerts` returns.

- [ ] **Step 1: Write failing tests:**
  - `registering_marks_what_is_open_as_told`: two open keys, register, `told` holds both.
  - `registering_again_updates_the_token_and_keeps_one_entry`.
  - `a_removed_phone_stays_removed`: sync with `removed: ["a"]`, register "a" gives `registered: false`; "b" gives `true`.
  - `sync_adds_to_the_removed_list_and_never_shortens_it`.
  - `phones_survive_a_reload_and_the_file_is_private`: mode `0o600`.
  - `a_broken_file_starts_empty_and_is_kept_aside` as `phones.json.bad`.
  - `phone_alerts_never_returns_a_token`: the JSON text lacks it.
  - `register_refuses_a_token_that_is_not_hex` and one over 200 characters.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime phone_alerts`. Expected: FAIL.
- [ ] **Step 3: Implement.** Alerts are on by default. `phones.json` is written to a temporary file and renamed. Add `phone_register` to `PHONE_ONLY`.
- [ ] **Step 4: Run** `cargo test -p hmux-runtime phone_alerts && cargo test -p hmux api_coverage`. Expected: PASS once Task 6's callers exist; until then list the other four in the coverage test's exceptions with a comment naming Task 6.
- [ ] **Step 5: Commit** `feat: servers remember the phones to alert`.

### Task 3: When to alert

**Files:** Create `phone_alerts/rule.rs`; modify `phone_alerts/mod.rs`.

**Interfaces — Consumes:** `Phone`, `Push`, `PushError`, `Message` (Task 2); `open_questions` keys.
**Produces:** `PhoneAlerts::owner_here(&self)`, `PhoneAlerts::tick(&self, open: &[String], quiet: bool)`, `phone_alerts::start<H: Host>(host: H, push: Arc<dyn Push>)`.

Constants: `AWAY = 120 s`, `TICK = 5 s`, retry after 30 s, doubling to at most 5 min. The clock is passed in. The server's start counts as "here", so a restart gives the Mac app time to reconnect.

A phone is alerted when alerts are on, not `quiet`, the owner was last here 120 s ago or more, and `open` has a key the phone was not told about. `Waiting(n)` counts every open question. On success all open keys are told; keys no longer open are forgotten.

- [ ] **Step 1: Write failing tests** with a fake clock and a recording `Push`:
  - `at_the_mac_nothing_is_sent`
  - `a_held_question_is_sent_once_the_owner_is_away`: asked at 0 s, last here at 60 s; nothing at 179 s, one `Waiting(1)` at 180 s, nothing after.
  - `back_before_two_minutes_starts_the_wait_again`
  - `answered_while_held_sends_nothing`
  - `two_questions_give_one_alert`: `Waiting(2)`.
  - `a_new_question_while_away_alerts_again`: `Waiting(1)`, then `Waiting(2)`.
  - `coming_back_and_leaving_does_not_repeat_a_told_question`
  - `a_restart_does_not_repeat`: reload from disk, wait 120 s, nothing.
  - `a_restart_counts_as_here_for_two_minutes`
  - `no_word_from_the_mac_counts_as_away`
  - `a_failed_send_is_tried_again_and_sent_once`: `Retry` twice, then success; sends at 0, 30 and 90 s.
  - `answered_before_the_retry_sends_nothing`
  - `a_refused_send_waits_for_the_next_question`: `Refused` sets `error`; the same question is not tried again, a new one is.
  - `gone_forgets_the_phone_without_marking_it_removed`
  - `off_sends_nothing_and_switching_on_does_not_flood`: questions open while off count as told.
  - `a_slow_send_does_not_block_registering`: no lock is held during `send`.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime phone_alerts::rule`. Expected: FAIL.
- [ ] **Step 3: Implement** the decision as a pure function in `rule.rs`; `tick` applies it. A failing `open_questions` skips the tick and forgets nothing.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Commit** `feat: alert the phone once the owner is away`.

### Task 4: Sending through Apple

**Files:** Create `crates/hmux-daemon/src/apns.rs`; modify `main.rs`, `run.rs`, `Cargo.toml`, `docs/remote-daemon.md`.

**Interfaces — Consumes:** `Push`, `Target`, `Message`, `PushError`, `phone_alerts::start`.
**Produces:** command `hmux-daemon push-key <AuthKey_XXXXXXXXXX.p8> --team <TEAMID> [--key-id <ID>] [--data-dir PATH]`; `Apns::new(data_dir: PathBuf)` implementing `Push`.

- [ ] **Step 1: Confirm Apple's rules** from the current docs (token age, hosts, headers, error reasons); the pages need a browser. Values below are from general knowledge: HTTP/2; `api.sandbox.push.apple.com` or `api.push.apple.com`; `POST /3/device/<token>`; ES256 token with `kid`, `iss`, `iat`, reused for 20 to 60 minutes. Correct them here if the docs differ.
- [ ] **Step 2: Write failing tests:**
  - `the_payload_is_exactly`: `Waiting(1)` gives `{"aps":{"alert":{"body":"An agent needs you"},"badge":1,"sound":"default"}}`; `Waiting(3)` has body `An agent needs you · 3 waiting` and badge 3; `Test` has body `Test alert from hmux` and no badge.
  - `the_signing_token_verifies_and_is_reused_for_50_minutes` with a key made in the test.
  - `reasons_map_to_errors`:

    | Answer | Result |
    |---|---|
    | 410 | `Gone` |
    | 403 `InvalidProviderToken` | `Refused("Apple refused the last alert: the push key was revoked or does not match.")` |
    | 403 `ExpiredProviderToken` | signs anew and tries once more |
    | 400 `BadDeviceToken`, `DeviceTokenNotForTopic` | `Refused("Apple refused the last alert: this iPhone's hmux was signed by another account.")` |
    | 429, 5xx, no connection | `Retry("Could not reach Apple.")` |
    | anything else | `Refused("Apple refused the last alert: <reason>.")` |

  - `no_key_is_refused_with_a_reason`: `No push key on this machine.`
  - `push_key_stores_a_private_file`: `push-key.json`, mode `0o600`; key id taken from the file name.
  - `push_key_refuses_a_file_that_is_not_a_key` and stores nothing.
  - `errors_never_contain_the_device_token`.
- [ ] **Step 3: Run** `cargo test -p hmux-daemon --lib apns`. Expected: FAIL.
- [ ] **Step 4: Implement.** `reqwest` with `default-features = false` and `http2`, `rustls-no-provider`, `blocking`; `ring` as the crypto provider, so the Linux builds need no C toolchain for aws-lc. Timeout 15 s. Headers: `apns-topic` `com.hmux.phone`, `apns-push-type` `alert`, `apns-priority` `10`, `apns-expiration` one day on, `apns-collapse-id` one random id per server (`hmux-test` for tests). The key file is read at each new signing, so storing a key needs no restart.
- [ ] **Step 5: Start it** in `run.rs` for every server, local or not: `phone_alerts::start(host.clone(), Arc::new(Apns::new(data_dir)))`.
- [ ] **Step 6: Run** `cargo test -p hmux-daemon --lib && cargo test -p hmux-daemon --test server`. Expected: PASS.
- [ ] **Step 7: Owner makes the key** (Account Holder or Admin): Certificates, Identifiers & Profiles → Keys → + → name it → tick Apple Push Notification service → Continue → Configure → environment Sandbox (new keys cover Sandbox or Production, not both; TestFlight in stage 3 needs a second key, stored with `--testflight`), Team Scoped → Confirm → Download → Done. It downloads only once. They run `push-key` themselves; the file is never pasted into a chat.
- [ ] **Step 8: Document** `push-key` in `docs/remote-daemon.md`. **Commit** `feat(daemon): send iPhone alerts through Apple`.

### Task 5: Reading whether the owner is at the Mac

**Files:** Create `phone_alerts/presence.rs`; modify `phone_alerts/mod.rs`, `crates/hmux-daemon/src/run.rs`.

**Interfaces — Consumes:** `PhoneAlerts::owner_here`.
**Produces:** `presence::start<H: Host>(host: H)`, only when `o.local`; event `owner_here` (no payload), at most every 15 s.

- [ ] **Step 1: Write failing tests** for the pure part, `used(idle: Duration, locked: bool, since_last: Duration) -> bool`: input since the last look and unlocked is `true`; no input since is `false`; input on a locked screen is `false`.
- [ ] **Step 2: Run** `cargo test -p hmux-runtime presence`. Expected: FAIL.
- [ ] **Step 3: Implement.** Every 15 s read `CGEventSourceSecondsSinceLastEventType` (hardware state, any input) and `CGSSessionScreenIsLocked` from `CGSessionCopyCurrentDictionary`. If `used`, call `owner_here` and emit the event. No session (signed out) counts as locked. On Linux the module does nothing.
- [ ] **Step 4: Run** the same command. Expected: PASS.
- [ ] **Step 5: Check on the real Mac** with a small example program started the way the server is (launchd): typing gives "here", hands off gives nothing, a locked screen gives nothing, and no permission prompt appears. Then let an agent drive the mouse and record in the spec whether that counts.
- [ ] **Step 6: Commit** `feat(mac): know when the owner is at the Mac`.

### Task 6: Settings on the Mac

**Files:** Create `ui/src/app/phone-alerts.service.ts`, `ui/src/app/phone-alerts-group.component.ts` and their specs; modify `settings-panel.component.ts`, `src-tauri/src/api_coverage.rs`, and wherever new server calls are declared for the app.

**Interfaces — Consumes:** the calls and events of Tasks 2 and 5.
**Produces:** `PhoneAlertsService { on: Signal<boolean>; phones: Signal<PhoneRow[]>; setOn(on); remove(id); test(id) }`, `PhoneRow { id, name, lastAlertMs?, error? }`.

- [ ] **Step 1: Write failing service tests:**
  - `merges the same phone from two servers into one row`: latest `lastAlertMs`; an error is prefixed with the machine's name when more than one is connected.
  - `passes owner_here from the local server to every connected remote, and never back to the local one`.
  - `sends phone_alerts_sync to a remote when it connects`: the Mac's own switch and removed list.
  - `remove and setOn go to every connected server`.
  - `test goes to every connected server that has the phone`.
  - `a server without these calls is left out quietly`.
- [ ] **Step 2: Write failing component tests** for the mock's three states, exact copy: `Alert my iPhone`; `Open hmux on your iPhone and allow alerts.`; `Only when you've been away from this Mac for 2 minutes.`; `Last alert 14:20`; `Send test`; `Remove`. Remove opens `hmx-confirm-dialog` with "It gets no more alerts. To add it again, turn hmux's notifications off in the iPhone's Settings, open hmux, then turn them on and open it again."
- [ ] **Step 3: Run** the two specs with `npx ng test --include` in `ui`. Expected: FAIL.
- [ ] **Step 4: Implement.** The sync sends the `removed` list that the Mac's own `phone_alerts` returns. Reuse the section's `.group`, `.row` and `.switch`. Remove Task 2's temporary coverage exceptions.
- [ ] **Step 5: Run** the two specs and `cargo test -p hmux api_coverage`. Expected: PASS.
- [ ] **Step 6: Look** at all three states next to the mock, light and dark, and in a narrow window. **Commit** `feat(ui): iPhone alerts in Settings`.

### Task 7: The phone registers itself

**Files:** Create `ui/src/phone/alerts.ts`, `ui/src/phone/alerts.spec.ts`; modify `ui/src/phone/main.ts`, `phone.component.ts`.

**Interfaces — Consumes:** `alerts_info`, `alerts_seen`, `alert-tapped` (Task 1); `phone_register` (Task 2).

- [ ] **Step 1: Write failing tests:**
  - `asks for alerts only once a machine is connected`.
  - `registers with each machine when it connects and when the app comes back to the front`.
  - `does nothing when alerts are not allowed`.
  - `an older server does not show an error`.
  - `the badge follows the list while the app is open`: `alerts_seen` with the list's length.
  - `a tapped alert goes back to the list, and keeps typed text`.
- [ ] **Step 2: Run** the spec. Expected: FAIL.
- [ ] **Step 3: Implement** `startAlerts(deps)` in the style of `resume.ts`.
- [ ] **Step 4: Run** the spec and the other phone specs. Expected: PASS.
- [ ] **Step 5: Commit** `feat(phone): register for alerts`.

### Task 8: Prove it on the iPhone

- [ ] **Step 1: Full checks, once:** the workspace tests, daemon e2e by itself, the UI suite, phone tests, clippy, fmt, and `hmux-daemon` compiled for Linux in CI.
- [ ] **Step 2: Ask the owner** before restarting hmux Dev on this build, then install the app on the iPhone.
- [ ] **Step 3: With the owner,** in `docs/qa/2026-12-28-iphone-alerts.md`: Send test arrives; at the Mac nothing arrives; 2 minutes away one alert arrives; WireGuard off it still arrives; phone locked; tap opens the list; badge clears; answered on the Mac while held gives nothing; Remove stops alerts; a Linux server alerts while the Mac sleeps (needs the new server and the key there).
- [ ] **Step 4: Final review** of the whole branch, fixes with tests, then hand back to the owner for the merge.
