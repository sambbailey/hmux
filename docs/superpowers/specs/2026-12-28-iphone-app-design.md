# hmux for iPhone: answer what agents ask

Status: approved by the owner 2026-12-28; layout A (list, then open).
Mock: `docs/design/iphone-questions-mock.html` (A1–A3 and S1–S4).

Replaces the larger design of the same day (chat, terminals, board and idea box on the phone, its own TLS listener, QR pairing).

## Intent

Agents run 24/7 on the Mac and on servers. When one stops to ask something and the owner is away, it sits idle. The phone's only job is to say so and take the answer.

## Goals

- One list of every open question, from every connected machine.
- Answer in a few seconds: tap a choice, approve, or type a line.
- The phone buzzes when an agent needs the owner, but not while they are working at the Mac.

## Non-goals

- Chats, terminals, tabs, the board, files, git, usage, starting work. Those stay on the Mac.
- Finished tickets waiting for review.
- Agents in terminal tabs: they have no question card to answer.
- App Store, Android, iPad.

## Anti-goals (a failure even if it "works")

- Buzzing while the owner is at the Mac.
- A question nobody is told about, because the Mac looked busy when it came.
- An answer that reaches the wrong question, or is sent twice.
- An old list that looks live.
- Anything new reachable from the internet.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (picked)** | Small app with a question list and iPhone alerts | An alert when it matters. Needs an Apple push key on each machine. |
| B | The same app without alerts | Smallest. Agents wait until the owner happens to look. |
| C | A Telegram bot, no app | Quick, alerts for free. Questions and answers pass through Telegram. |

## Proved already (branch `spike/iphone-app`)

On the owner's iPhone: a Tauri iOS app holding hmux's UI connects to hmux Dev over SSH, from inside the app, and the owner used it with an agent. The connection code and its tests are reusable. The phone version of the full interface is dropped.

## Design

### The list

A list, longest-waiting first. A tap opens the question on its own screen; answering goes back to the list. Each entry shows who asks (ticket or agent), the workspace, and the machine if there is more than one. Three kinds:

| Kind | Answered with |
|---|---|
| Ticket question | A line of text, or Approve / Request changes. Details fold open. |
| Agent question (chat tabs) | Its choices, and Other when offered. Skip. |
| Agent permission (chat tabs) | The options the agent gave, such as Allow and Reject. |

- It uses hmux's own cards (`hmx-needs-you`, the question card), tokens and type, with 44 px touch targets and 16 px fields.
- An answered entry leaves the list. One answered on the Mac leaves it too.
- If a question is already gone when the answer arrives, the app says so and sends nothing else.
- A file a ticket question names is shown by name only. Opening it stays on the Mac.
- Empty: "Nothing needs you."
- No connection: which machine, why, and Try again. Its last questions stay, dimmed, and cannot be answered.

### Machines

The gear opens Remotes: add, edit and remove machines, and the phone's key to copy. SSH as in the proof: address, token, name. Suggest an `authorized_keys` line that only allows forwarding to hmux's port.

The token still gives full control of that hmux, whatever the app shows. A lost phone means removing its line from `authorized_keys`.

### Alerts

- The server raises them from the same place that opens the Mac app today when an agent needs the owner (`attention.rs`), and sends them to Apple's push service itself with the owner's key.
- The text is only "An agent needs you" and a count. No question, ticket or workspace name goes through Apple.
- A tap opens the list. The badge shows how many are waiting when the alert was sent.
- Alerts arrive with WireGuard off. Answering needs it on.

### Not while you are at the Mac

"At the Mac" means the screen is unlocked and the keyboard, mouse or trackpad was used in the last 2 minutes, in any app, not only hmux.

- At the Mac: no phone alert. The Mac shows its own, as today.
- **The question is held, not dropped.** Once the owner has been away for 2 minutes and it is still unanswered, the phone buzzes. One alert covers everything waiting.
- Answered in the meantime: no alert.
- The Mac app reads this and tells every server it is connected to, so an agent on a Linux server follows the same rule. It sends only "here" or "away".
- If the Mac is asleep, off or disconnected, that counts as away.
- An agent keeping the Mac awake does not count as the owner being there. Nor does input an agent makes: if the system cannot tell that apart, this is a known limit.

### Setup on the Mac

Settings › Notifications gets an iPhone group (mock: `docs/design/iphone-alerts-mock.html`, picked 2026-12-28): Alert my iPhone, the phones that get alerts with Send test and Remove, and why the last alert failed. A phone adds itself when its owner opens the app and allows alerts.

The Apple push key is not in Settings. The owner stores it once with a command, on the Mac and on each server that should alert while the Mac is asleep. It only works with the iPhone app signed by the same Apple account, so alerts are for the owner's own app. Other people's phones would need a relay that holds the key; it is never shipped inside hmux.

## Stages

1. **The list.** One server call that returns every open question, the phone screen, Remotes. Usable by opening the app.
2. **Alerts.** Push key, phone registration, at-the-Mac rule, the Settings section.
3. **TestFlight,** so installing does not need the Mac.

Built on a fresh branch from master. The proof branch is not merged; its SSH code is brought over with its tests.

## Needed from the owner

- For stage 2: signing in to Xcode or the Apple developer site again. Push needs its own app id and key, which the existing wildcard profile does not cover.

## Calls I made (owner to check)

- Permission requests are in the list as well: they stop an agent just like a question.
- 2 minutes for "away".
- Any use of the Mac counts, not only hmux.
- Alert text never includes the question.

## Left to the builder

Names, the push and signing libraries, and how a phone's registration is stored. The push key is a file only the owner's account can read, in hmux's data folder, on the Mac as on Linux: the server runs in the background, where a Keychain prompt would go unseen.

## Tests

- The list: all three kinds from two machines; a question answered elsewhere disappears; a late answer is refused and never lands on the agent's next question; a lost reply does not answer twice.
- The at-the-Mac rule, with a fake clock: here, away, held then sent, answered while held, Mac link lost, two questions giving one alert, back at the Mac before the 2 minutes are up.
- Alerts: the payload holds no question, ticket or workspace name; a removed phone gets none; a failed send is retried without repeating.
- SSH: the proof's tests.
- By hand on the iPhone: mobile data with WireGuard, locked phone, tapping an alert, keyboard over the answer box, large text.
