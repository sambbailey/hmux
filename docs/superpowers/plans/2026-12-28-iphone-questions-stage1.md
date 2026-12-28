# iPhone Questions, Stage 1 (the list) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An iPhone app that lists every open agent and ticket question from every connected machine, and answers them.

**Architecture:** Two new server calls: `open_questions` returns everything waiting on the owner, each with a key that names that one question; `answer_open_question` answers by key and refuses if it is no longer open. A small Angular entry point (`ui/src/phone`) draws the list, a question screen and Remotes. A Tauri iOS app (`phone/`) holds it and carries SSH in-process, using the Mac app's own remotes code from a shared crate.

**Tech Stack:** Rust 2021, Tauri 2.12, russh 0.67, Angular 22, Vitest through `ng test`.

**Spec:** `docs/superpowers/specs/2026-12-28-iphone-app-design.md`. Mock: `docs/design/iphone-questions-mock.html`, screens A1–A3 and S2–S4 (S1 is stage 2).

## Global Constraints

- New branch `feat/iphone-questions` from master, in `.worktrees/iphone-questions`. `spike/iphone-app` is never merged; files are copied from it.
- Alerts, the at-the-Mac rule, Settings on the Mac and TestFlight are stage 2 and 3. Nothing here prepares for them.
- Touch targets 44 px or more, fields 16 px. Theme tokens only, no raw hex. Read `docs/design/DESIGN.md` before UI work.
- Match the mock as drawn. Look at every screen in the simulator before calling it done.
- The phone never sends `set_focused_agent`, `set_overlay_open`, `select_workspace` or `set_usage_card_open`: what is on screen is the Mac's to say.
- Tokens and private keys are never printed, logged or committed. The signing team id is never committed.
- Never start, stop or restart hmux, hmux Dev, hmux QA or their servers. Manual tests use hmux Dev (47601) with agents made for the test.
- `PROTOCOL_VERSION` stays 1. An older server answers `not_found`; the app then says "Update hmux on <machine>".

## Review Focus

- A late answer when the agent has already asked something else: refused, never delivered to the new question. (Tasks 2, 3)
- The reply to an answer is lost: the app refetches; if the question is gone it counts as answered and is not sent again. (Task 5)
- A sub-task's question that its lead answers: not shown to the owner. (Task 2)
- One machine down while another works: its questions stay dimmed, the other's can be answered. (Task 5)
- The question on screen is answered on the Mac meanwhile: the screen says so and goes back, and typed text is not sent. (Task 6)

---

### Task 1: The remotes code in a crate of its own

**Files:**
- Create: `crates/hmux-remotes/Cargo.toml`, `crates/hmux-remotes/src/lib.rs`
- Move: `src-tauri/src/remotes.rs`, `src-tauri/src/ssh_tunnel.rs` → `crates/hmux-remotes/src/`
- Modify: root `Cargo.toml` (member and workspace dependency), `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs`

**Interfaces:**
- Produces: crate `hmux_remotes` with `pub mod remotes; pub mod ssh_tunnel;`, everything in them as public as today. `src-tauri` re-exports both (`pub use hmux_remotes::{remotes, ssh_tunnel};`), so its other files do not change.

- [ ] **Step 1:** `git mv` both files, write the crate, re-export. `default_secrets()` stays usable on macOS; anything macOS-only is behind `cfg(target_os = "macos")` so the crate builds for iOS.
- [ ] **Step 2:** Run `cargo test -p hmux-remotes` and `cargo test -p hmux --lib` (the name in `src-tauri/Cargo.toml` if it differs). Expected: the moved tests pass in the new crate, none lost (compare the count with master's).
- [ ] **Step 3:** Run `cargo check -p hmux-remotes --target aarch64-apple-ios`. Expected: builds.
- [ ] **Step 4:** Commit `refactor: remotes and SSH tunnels in their own crate`.

### Task 2: Ticket questions that can be told apart

**Files:**
- Modify: `crates/hmux-runtime/src/tickets/machine.rs` (`Input::Ask`), `tools.rs` (`answer`), `commands.rs`
- Test: `crates/hmux-runtime/src/tickets/tests/tools_tests.rs`

**Interfaces:**
- Produces, in `tickets::commands`:

```rust
pub struct OwnerAsk { pub project: String, pub ticket: u32, pub ask_id: i64, pub asked_ms: u64,
    pub question: String, pub detail: Option<String>, pub file: Option<String>,
    pub approval: bool, pub plan_change: bool }
pub fn owner_asks(eng: &TicketEngine, project: &str) -> Result<Vec<OwnerAsk>>;
pub enum AskReply { Text(String), Approve, Changes(String) }
/// Ok(false): that question is no longer open; nothing was sent.
pub fn answer_owner_ask(eng: &TicketEngine, project: &str, ticket: u32, ask_id: i64, reply: AskReply) -> Result<bool>;
```

- `ask_id` and `asked_ms` are the `id` and `ms` of the ticket's latest `ask` event.
- The `ask` event's payload gains `"lead": bool`, the value of `sub_asks_lead`. `owner_asks` leaves out those with `true`; a missing field counts as `false`.
- A plan change is an approval: `approval` and `plan_change` are both true, and Approve goes through what `ticket_plan_change_approve` does today.
- Otherwise Approve sends `Approved. Go ahead.` and Changes sends `Changes requested: <text>`, the same words as the Mac.

- [ ] **Step 1: Write the failing tests** (helpers `env`, `wait_until`, `ticket` are in the file)
  - `owner_asks_lists_the_open_question`: question, detail, file and approval as asked; empty again once answered.
  - `a_question_for_the_lead_is_not_the_owners`: a sub-task's ask under the default config is left out; with `epic_questions_to: owner` it is listed.
  - `a_late_answer_does_not_reach_the_next_question`: ask "one?", keep its `ask_id`, answer it, ask "two?", then `answer_owner_ask(P, 1, first_id, Text("late"))` is `Ok(false)`, the ticket is still Blocked, and "two?" can still be answered.
  - `approving_a_plan_change_updates_the_step`: `Approve` marks the step changed and the agent's call returns.
  - `approve_and_changes_use_the_macs_words`.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime tickets::tests::tools_tests`. Expected: the new tests do not compile or fail.
- [ ] **Step 3: Implement.** No gap between check and answer: claim the run's slot (`Open` → `Answering`) first, then compare the latest `ask` event's id, and put the slot back to `Open` if it differs. While a slot is claimed the agent cannot open another question. An ask whose call has timed out has no slot; compare the id, then answer as `answer` does today.
- [ ] **Step 4:** Run the same command, then `cargo test -p hmux-runtime tickets`. Expected: PASS.
- [ ] **Step 5:** Commit `feat(tickets): list the owner's open questions and answer one by its id`.

### Task 3: `open_questions` and `answer_open_question`

**Files:**
- Create: `crates/hmux-runtime/src/api/questions.rs`
- Modify: `crates/hmux-runtime/src/api/mod.rs` (two table entries), `crates/hmux-runtime/src/acp_runtime/{mod,messages,turn}.rs`
- Test: `crates/hmux-runtime/src/api/tests.rs`, `crates/hmux-runtime/src/acp_runtime/tests.rs`

**Interfaces:**
- Consumes: Task 2's `owner_asks`, `answer_owner_ask`, `AskReply`.
- Produces, on `AcpRuntime`:

```rust
pub struct OpenCard { pub agent_id: String, pub card_id: String, pub opened_ms: u64, pub card: AcpTabState }
pub fn open_cards(&self) -> Vec<OpenCard>;
pub enum CardReply { Option(String), Fields(serde_json::Value), Skip }
/// Ok(false): that card is no longer the open one.
pub fn answer_card(&self, agent_id: &str, card_id: &str, reply: CardReply) -> Result<bool, AcpError>;
```

- `card_id` is made by hmux when the card opens and never repeats, also across server restarts (the adapter's own request ids start over). A card replayed after a reconnect gets a new one.
- `open_cards` gives the shown card of each tab with a live connection; subagents included.
- Produces, over the wire (camelCase):

```ts
type OpenQuestion = {
  key: string; askedMs: number; workspaceId: string; workspaceName: string;
  from: string;            // "T-87", an agent's tab name, or "<subagent> · <lead>"
} & ({ kind: 'ticket'; question: string; detail: string | null; file: string | null; approval: boolean }
  | { kind: 'question'; message: string; fields: QuestionField[] }
  | { kind: 'permission'; title: string; options: PermissionOption[] });
// open_questions {} -> OpenQuestion[], longest-waiting first
// answer_open_question { key, reply } -> { answered: boolean }   false = no longer open
type Reply = { type: 'text' | 'changes'; text: string } | { type: 'approve' } | { type: 'skip' }
  | { type: 'fields'; content: QuestionContent } | { type: 'option'; optionId: string };
```

- A ticket agent's own card counts as an agent question, with its ticket label as `from`. A host without a ticket engine lists agent cards only.
- A reply that does not fit the kind, or an unreadable key, is an error, not `answered: false`.

- [ ] **Step 1: Write the failing tests**
  - acp: `open_cards_lists_a_question_and_a_permission`; `a_card_id_is_not_reused` (same adapter request id twice, two ids; answering with the first gives `Ok(false)` and writes nothing to the adapter); `the_second_card_shows_once_the_first_is_answered`.
  - api: `open_questions_puts_the_longest_waiting_first` across two workspaces and both sources; `answering_twice_says_not_open`; `a_reply_of_the_wrong_kind_is_an_error`; `both_calls_are_in_the_dispatch_table`.
- [ ] **Step 2:** Run `cargo test -p hmux-runtime`. Expected: the new tests fail.
- [ ] **Step 3: Implement.** Take no ticket or tab lock while holding the other.
- [ ] **Step 4:** Run `cargo test -p hmux-runtime` and `cargo clippy -p hmux-runtime --all-targets -- -D warnings`. Expected: PASS, no warnings.
- [ ] **Step 5:** Commit `feat: one call for every question waiting on the owner`.

### Task 4: The question form without its card

**Files:**
- Create: `ui/src/app/question-form.ts`, `ui/src/app/question-form.spec.ts`
- Modify: `ui/src/app/question-card.component.ts`

**Interfaces:**
- Produces:

```ts
export class QuestionForm {
  constructor(fields: Signal<QuestionField[]>);
  readonly groups: Signal<QuestionField[][]>;   // an "Other" box joins the question above it
  isOther(f: QuestionField): boolean;
  isPicked(f: QuestionField, value: string): boolean;
  toggle(f: QuestionField, value: string): void;
  text(key: string): string;
  setText(key: string, value: string): void;
  answered(group: QuestionField[]): boolean;
  content(): QuestionContent;                   // the filled fields only
  reset(): void;
}
```

- [ ] **Step 1:** Write `question-form.spec.ts`: single replaces, multi adds and removes, Other joins the group above, `content()` leaves out what is empty, `reset()` clears. Expected on run: fails, no such module.
- [ ] **Step 2:** Move the logic out of the card into the class; the card uses it. No change in how the card looks or behaves.
- [ ] **Step 3:** Run `cd ui && npx ng test --watch=false --include='src/app/question-*.spec.ts'`. Expected: PASS, the card's own spec unedited.
- [ ] **Step 4:** Commit `refactor(ui): the question form apart from its card`.

### Task 5: Questions from every machine

**Files:**
- Modify: `ui/src/app/transport-routing.ts`, `ui/src/app/api.service.ts` (the types above)
- Create in `ui/src/phone/`: `questions.service.ts` and its spec
- Copy from the spike: `phone-local.ts`, `phone-transport.ts`, `phone-link.ts`, `resume.ts` and their specs

**Interfaces:**
- Consumes: Task 3's wire types; `RemotesService`; `QuestionForm` is not needed here.
- Produces: `RoutingTransport.callOn<T>(connection: string, method: string, args?: object): Promise<T>`, and

```ts
export interface Machine { id: string; name: string; up: boolean; lastSeen: number | null; error: string | null }
export interface Waiting { machine: Machine; q: OpenQuestion }
@Injectable({ providedIn: 'root' })
export class QuestionsService {
  readonly waiting: Signal<Waiting[]>;      // every machine, longest-waiting first
  readonly machines: Signal<Machine[]>;
  refresh(): Promise<void>;
  /** 'gone': it had already been answered. Rejects when it was not sent or nobody knows. */
  answer(w: Waiting, reply: Reply): Promise<'answered' | 'gone'>;
}
```

- Refetches one machine on its `board-changed` event, its tab-state event (the name `onAcpState` listens to in `api.service.ts`), its resync, and when it comes up; bursts within 100 ms become one fetch, and an older reply that lands late is dropped.
- `lastSeen` is the last successful fetch. A machine that is down keeps its last questions.

- [ ] **Step 1: Write the failing tests** with fake transports: two machines merged in order; an event refetches only that machine; machine down keeps its questions with `up: false`; `answer` on a down machine rejects without sending; answered leaves the list at once; lost reply then refetch without that key gives `'answered'` and one send in total; lost reply with the key still there rejects and keeps it; `not_found` sets the error `Update hmux on <name>`.
- [ ] **Step 2:** Run `npx ng test --watch=false --include='src/phone/**/*.spec.ts'`. Expected: fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run the same, with `src/app/transport-routing*.spec.ts`. Expected: PASS.
- [ ] **Step 5:** Commit `feat(phone): the questions of every machine in one list`.

### Task 6: The screens

**Files:**
- Create in `ui/src/phone/`: `phone.component.ts` (which screen is open), `question-list.component.ts`, `question-screen.component.ts`, `remotes-screen.component.ts`, a spec for each, `main.ts`, `index.html`, `phone.css`
- Modify: `ui/angular.json` (the spike's `phone` configuration, without the terminal font and xterm styles), `docs/design/DESIGN.md` (one pattern entry for the phone list, naming the mock)

**Interfaces:**
- Consumes: `QuestionsService`, `Waiting`, `Reply`, `QuestionForm`, `RemotesService`; Tauri commands from Task 7 by name: `remotes_list`, `remote_add`, `remote_update`, `remote_remove`, `remote_connect`, `remote_disconnect`, `phone_key`.

Behaviour the mock does not show:

- The machine's name is on a row only when there are two or more.
- Permission: title, then one button per option in the agent's order, the first `allow_once` as the primary. No Skip.
- Several questions in one card: one at a time, "1 of 3" above, Next and Back, Answer on the last.
- Other opens the text box under it.
- A ticket's file is its name in mono with "Open it on your Mac".
- While sending, buttons are disabled. If it fails, the text stays and the reason is above the buttons in `danger`.
- Already answered elsewhere: "Already answered." with one Back button.
- Remotes form: Name, Address (`user@host:port`), Token. The key shown and copied is the whole line `restrict,port-forwarding,permitopen="127.0.0.1:<port>" <key>`, with the port of the machine being added or edited, and 47600 on the Remotes screen itself. Remove asks first through `hmx-confirm-dialog`.
- With no remotes yet the app opens on the Remotes form.
- Connecting for more than 10 seconds shows the reason, never an endless "Connecting".

- [ ] **Step 1: Write the failing tests:** each behaviour above; a row opens its question and answering returns to the list; rows of a down machine are dimmed and do not open; "Nothing needs you" only when every machine is up; the question vanishing while typing shows "Already answered." and sends nothing.
- [ ] **Step 2:** Run the phone specs. Expected: fails.
- [ ] **Step 3:** Implement to the mock. The page follows the keyboard with the spike's `visualViewport` code in `main.ts`.
- [ ] **Step 4:** Run the phone specs, `node ../scripts/check-themes.mjs` and `npx ng build --configuration production,phone`. Expected: PASS and a build in `ui/dist/phone`.
- [ ] **Step 5:** Commit `feat(phone): the list, a question, and Remotes`.

### Task 7: The iOS app

**Files:**
- Create: `phone/` as its own Cargo workspace and npm package: `src/lib.rs`, `src/ssh.rs`, `src/keys.rs`, `tauri.conf.json`, `package.json`, `icons/`, `gen/apple/` (made with `tauri ios init`, not copied)
- Modify: `.github/workflows/ci-macos.yml` (test `phone/`)

**Interfaces:**
- Consumes: `hmux_remotes` by path; the spike's `ssh.rs` and `keys.rs` with their tests.
- Produces: the commands Task 6 names. App name `hmux`, id `com.hmux.phone`. Its own workspace, so the desktop builds and `cargo test --workspace` do not pull in iOS code.

- [ ] **Step 1:** Copy `ssh.rs` and `keys.rs` with their tests, and write `lib.rs` without the spike's `#[path]` includes and debug hooks. The tests' SSH port is a parameter of `Ssh::new`, as now. The CSP lists only the forwarded ports 47610–47625.
- [ ] **Step 2:** Add the tests `an_unreachable_host_says_so_within_ten_seconds` (an address that never answers) and `a_refused_connection_says_ssh_is_off` (a closed port). Run `cargo test` in `phone/`. Expected: these two fail, the copied ones pass.
- [ ] **Step 3:** Implement: reasons in plain words. "<host> did not answer. Check that WireGuard is on and the machine is awake." and "<host> refused SSH. On a Mac, turn on Remote Login."
- [ ] **Step 4:** Run `cargo test` and `cargo clippy --all-targets -- -D warnings` in `phone/`. Expected: PASS.
- [ ] **Step 5:** Build for the simulator: `LANG=en_US.UTF-8 npm run -s tauri -- ios build --debug --target aarch64-sim --ci`. Expected: an app in `gen/apple/build/arm64-sim/`.
- [ ] **Step 6:** `git grep` the signing team id: no match. Commit `feat(phone): the iPhone app`.

### Task 8: Seen working

- [ ] **Step 1:** End to end without a phone: in `crates/hmux-daemon/tests/server.rs`, over a real socket, open a ticket question, list it, answer it, and see the second answer refused. Run `cargo test -p hmux-daemon --test server`. Expected: PASS.
- [ ] **Step 2:** Simulator: every screen beside the mock, dark and light, and at the largest accessibility text size. Fix what differs.
- [ ] **Step 3:** Full checks once, side by side: `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace`; `npm test -- --watch=false` in `ui`. Expected: all pass.
- [ ] **Step 4 (owner):** hmux Dev has to run this branch's server for the new calls to exist. Ask the owner to update and restart it, then to allow signing and installing on their iPhone.
- [ ] **Step 5 (owner's phone):** On mobile data with WireGuard: a ticket question typed; an approval; a choice question with Other; a permission; one answered on the Mac while open on the phone; phone locked for a minute, then used; WireGuard off, then on; two machines if a server is available. Record results in `docs/qa/2026-12-28-iphone-questions.md`, failures included.
- [ ] **Step 6:** Commit the record.
