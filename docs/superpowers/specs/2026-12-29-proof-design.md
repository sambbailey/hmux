# Proof: a ticket is shown working before it merges

Superseded where it differs by the design on T-34; critics are left for later.

Status: draft for the owner's approval, 2026-12-29. Size: project. Builds on `2026-12-29-unattended-board-design.md` (T-14) and starts after T-14 is merged.

## Intent

Tickets run 24/7 with nobody watching. Checks say the code passes its tests and the reviewer says the change reads well, but nobody has seen it work. Before a ticket merges, hmux should run what was built, try each acceptance criterion, and keep evidence the owner can look through in the morning.

The owner asked for this to be strict (2026-12-29): functions really work, tests are real and not written to always pass, nothing spills out of its container, layouts hold at different sizes, and styles fit the workspace.

It must work on a server with no screen, and must not take over the Mac's screen, mouse or keyboard.

## What is known

A spike on 2026-12-29 (this Mac, existing debug builds, no repo changes) ran the real UI and a real `hmux-daemon` in headless Chromium.

- Typing in the UI's terminal reached a real shell. A ticket made by clicking was saved by the daemon, was on the board, and survived a reload. Two runs in a row passed, about 10 s each.
- **UI connection:** no product code was needed. A script stood in for the Tauri app and answered `server_connection` with the test daemon's port and token.
- **Isolation:** the daemon had its own `HOME`, data folder, tmux socket and port. The owner's Claude settings were unchanged.
- **Claude:** the board does not open until Claude is installed and signed in. A stand-in `claude` that answers `auth status` was enough.
- **Clean-up:** tmux outlived the daemon. hmux's guard refuses `kill-server`, and hmux's tmux config sets `exit-empty off`, so an empty server stayed behind.

**Not known:**

- Whether it works on Linux. This is the first step of the work.
- Whether WebKit works. Mismatched cached versions hung.
- What a run with an agent costs.

## Goals

- Each acceptance criterion ends as proved, failed, or not proved with a reason.
- Evidence comes from a run hmux did itself, not from an agent's word.
- It works the same in the background on a Mac and on a Linux server with no display.
- It works for any project on the board, not only hmux.
- What was proved is what merges.
- A layout, style or test problem fails the ticket, just as a broken function does.

## Non-goals

- Proving Mac-only behaviour (window, Dock, menu bar, banners, updater) or the iPhone app. These are marked, not tested.
- Comparing screenshots pixel by pixel. Layout is measured from the page instead.
- Undoing merges by itself (see "After the merge").
- Replacing the check command or the reviewer.
- Uploading evidence anywhere.

## Anti-goals

- "Proved" on something that was not run.
- A test or script that passes whatever the code does.
- "Minor visual issue" written in a summary and merged anyway.
- A test run that touches the owner's hmux, agents, Claude settings or quota.
- Leftover processes, ports or tmux servers.
- Tickets stuck because the test setup is broken, with nobody told.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **A (recommended)** | A separate Proof agent writes a script per criterion; hmux runs the scripts itself in a clean environment | Independent, and the scripts can be run again for free. One more agent per ticket. |
| B | The ticket's own agent provides the evidence before it submits | Cheapest, but it marks its own work. |
| C | The reviewer also runs the app | No extra tab. It mixes reading code with driving an app, and today's reviewer is meant to be read-only. |
| D | Only end-to-end tests in the check command | No tokens. Covers only what someone thought to write a test for, and gives nothing to look at. |

The owner has not picked yet. The rest of this document describes A.

## Behaviour

### Where it sits

```
submit → checks → reviewer → Proof → merge
                      ↑         │
                      └─ agent ←┘ failed
```

- Proof is a step inside Review, with the sub-status "proving". It starts when the reviewer passes, or when checks pass if there is no reviewer.
- Reviewer first, because reading a diff costs less than building and running the app.
- **Reviewer with auto-merge on:** a Proof pass merges. **Auto-merge off, or no reviewer:** the ticket waits for the owner, as today, with the evidence on it.
- **Owner approves by hand:** allowed at any point. If Proof has not passed, the ticket's history says so.
- **Epics:** the whole epic is proved once, after its review. Sub-tasks are not.
- **Scheduled tickets that end with "nothing to do":** no Proof.

### A run

1. **Preflight.** hmux checks that the browser, Node and the project's commands are there.
2. **Build and start.** hmux builds in the ticket's worktree, starts the app and waits for it to be ready.
3. **Try.** The Proof agent reads the ticket and the diff, uses the app, and writes one script per criterion.
4. **Critics.** Three small models look for what the Proof agent missed (see below).
5. **Replay.** hmux stops everything, starts a clean environment, and runs every script itself. **Only this run counts**, and its screenshots and logs are the evidence.
6. **Stop.** hmux stops the environment and confirms that nothing is left.

The Proof agent must not change the ticket's code. If the worktree's commit or tracked files differ at the end, the run doesn't count.

### Strict rules

These apply to every ticket, on top of its own criteria. Any failure sends the ticket back.

| Decided by hmux, from what it measures | Decided by the Proof agent, and just as binding |
|---|---|
| Layout; values the workspace doesn't use; before and after; whether tests fail when the code is broken; the list of weakened tests; console errors | Whether it fits the design guide, neighbouring screens and the mock; whether the reason for a weakened test holds |

**Which screens:** the Proof agent matches every changed UI file to a screen, or says why it has none. hmux refuses the result if a file is missing from that list, and also measures every screen the scripts visit.

**1. Layout, at every size and in light and dark**

hmux opens each screen the ticket touches at the workspace's sizes and checks the page for:

- content outside its container, or cut off by it
- the page scrolling sideways
- controls or text overlapping each other
- controls that are off the screen, covered, or too small to click
- text cut off with no ellipsis

Areas meant to scroll, and text meant to shorten with an ellipsis, are fine. The same screens are measured on the base version, so a ticket fails for problems it adds or makes worse, not for old ones. Old ones are listed.

It also tries hard content: long names, empty lists and many items.

**2. Styles that fit the workspace**

- Colours, fonts, text sizes and corner sizes on the touched screens must be ones the workspace already uses: its theme tokens, or values already on the base version.
- The Proof agent compares the screenshots with the workspace's design guide (`docs/design/DESIGN.md` here), its neighbouring screens, and the approved mock if there is one. Each mismatch names the rule or the part of the mock it breaks.
- A project with no design guide is compared with its neighbouring screens only, and the ticket says so.

**3. Tests that can fail**

- **Before and after:** every Proof script also runs on the base version. A script for new behaviour must fail there and pass on the ticket. If it passes on both, it proves nothing and doesn't count, unless the criterion is that something stays the same.
- **Break it:** for each behaviour the ticket adds or changes, the Proof agent writes a small change that breaks it. hmux applies that to a separate copy, never the ticket's worktree, and runs the ticket's tests. If they still pass, the tests are not real and the ticket goes back. The agent names the narrowest command that runs those tests. hmux runs it twice: it must pass on the ticket's code and fail on the broken code, and a build error doesn't count as failing. At most 5 behaviours per ticket, the most important first; any left out are listed.
- **Weakened tests:** hmux lists removed tests and assertions, and new skip markers, from the diff. Each needs a reason that follows from the ticket, or the ticket goes back.
- **No tests:** a behaviour change with no test goes back.

**4. Functions**

- Each criterion is tried as a user would: real clicks and typing, then a check that the result was saved, and that it is still there after a reload where that applies.
- At least one wrong or empty input is tried for each new input or action.
- A new console error or failed request is a failure.

### The three critics

The owner asked for these on 2026-12-29: three smaller models that find issues or suggest areas to look at, within limits. Each has one job and doesn't see what the others said.

| Critic | Looks for |
|---|---|
| **Looks** | Spacing, alignment, hierarchy, wording, and anything that doesn't belong in this workspace |
| **Works** | Missing states, odd input, steps a user would take that nobody tried |
| **Tests** | Behaviour no test covers, tests that check the wrong thing, criteria read too loosely |

They get the ticket, the diff, the screenshots, the scripts and their output. They only read: they don't use the app, change code or talk to the ticket's agent.

**What a critic can say**

- **Issue:** what is wrong, where, and how to see it. The Proof agent must try it. If it's real, it is a failure like any other, with a script to show it. If not, it is dismissed with a reason.
- **Suggestion:** an idea outside the ticket. It never sends the ticket back. It is listed on the ticket, with a button to make a ticket from it.

**Limits**

- At most 3 issues and 1 suggestion each. "Nothing found" is a good answer, and their instructions say so.
- An issue with no place and no way to see it is dropped. So is taste with no rule, neighbouring screen or mock behind it.
- They run once per ticket. After a send-back, only their confirmed issues are checked again.
- They can't fail a ticket or hold it up by themselves. If one crashes or takes over 3 minutes, the run goes on without it and the ticket says so.
- They are skipped when there is nothing to run, such as a docs change.

Confirmed and dismissed issues are counted per critic. One that is mostly dismissed needs better instructions or should be turned off.

### Results per criterion

| Result | Meaning |
|---|---|
| Proved | Its script passed in hmux's replay |
| Failed | The app did something else; expected and seen are both recorded |
| Needs a Mac | Can only be seen in the Mac or iPhone app |
| Needs you | A judgement, such as "feels fast" |

- A criterion can be proved in the browser or by a command and its output, for backend and CLI work.
- A ticket with no acceptance criteria: the agent takes them from the description, and they are marked as its own reading.
- A ticket with nothing to run, such as a docs change: the agent says so with a reason, which is shown on the ticket. It never shows as "Proved".

### What happens next

| Outcome | Then |
|---|---|
| Nothing failed, everything proved | Merge |
| Nothing failed, some need a Mac or the owner | Merge, marked "Not fully proved", and listed for the owner. A setting holds these instead. |
| Something failed | Back to the ticket's agent with what was expected, what was seen and the script. It then goes through checks, review and Proof again. |
| Failed after 2 rounds | A stop: alert, and the ticket waits. In unattended mode, one more round on the stronger model first, as T-14 does for review. |
| The app doesn't start | Tried once more, then sent back to the agent with the log, as a failure |
| Preflight fails, or the Proof agent dies twice | A stop: "Proof couldn't run", alert, and the ticket waits. Never counted as a pass. |
| A script passes for the agent and fails in the replay | Replayed once more. If it fails again, the agent fixes the script or reports a failure, at most twice. |

Stops are recorded in T-14's log, with a new kind: proof.

### What may merge

hmux stores the commit that passed Proof. With Proof on, the merge only accepts that commit, or that commit plus a clean catch-up with the base that passed the replay below.

- **Any other change to the branch** needs checks, review and a full Proof again. That includes a conflict settled by T-14's merger agent, and commits made after submitting, which today need only checks and an approval (`refuse_changed` in `merge.rs`).
- **The owner** can still approve by hand. The history says it merged without Proof.

### When the base moves

`merge_run` already merges the base into the ticket's branch and only merges when the branch holds the base's latest commit. So the code that lands is the code that was last tested.

When that catch-up brings in new commits, hmux replays the saved scripts and layout rules after the checks and before the merge. This needs no agent and no tokens. A failure goes back to the ticket's agent, saying that it broke when combined with the base.

### After the merge

The earlier diagram showed Proof running after the merge and undoing bad merges. This design proves the combined code before the merge instead, so master doesn't break in the first place, and an automatic undo isn't needed. An undo would also get riskier with each ticket built on top.

### The project's side

Three commands in board settings, next to the check command:

- **Build command.** Runs like the check command, with the owner's normal toolchains and caches. A temporary `HOME` would lose them and make each build start from nothing.
- **Start command.** Isolated. hmux gives it an empty folder and a free port, through environment variables. It starts what was built, then writes a small file with the URL to open and, optionally, a script to load in the page first.
- **Stop command.** Optional, for anything that outlives the start command's process group.

The base version is built with the same build command, once per base commit, and kept until the base moves on.

The start command gets a clean environment: a temporary `HOME`, and none of hmux's own variables. A project with no start command can still prove criteria by running commands.

### hmux's own setup

Scripts in `scripts/proof/`:

- **Build:** `hmux-daemon` with the `qa` feature, and the UI.
- **Start:** starts the daemon with its own data folder, tmux socket and port, and serves the UI.
- **Page script:** stands in for the Tauri app, as in the spike. A test compares it with `APP_METHODS` in `transport-server.ts`, so a new app command can't be missed.
- **Claude:** a stand-in `claude` for the login check, and a scripted adapter through `HMUX_ACP_ADAPTER`, which only dev and QA builds accept. No request reaches Anthropic.
- **Stop:** ends the daemon and its tmux server, which must be told to exit when empty. It only ever names its own socket.

### The browser

- hmux keeps its own copy of Playwright and a matching Chromium in its data folder, so projects need no new dependency. It is downloaded once, when the owner turns Proof on and agrees to it.
- It is never the owner's installed Chrome.
- On Linux, Chromium needs system libraries. Settings says which are missing and shows the command to install them. hmux never runs `sudo`.
- Scripts run at the workspace's largest size. The layout rules then run at all of them.

### Load on the machine

- Building and replaying use T-14's one-at-a-time slot for checks. The slot is not held while the agent is thinking.
- One Proof runs at a time per machine, at low priority.
- Limits: 30 minutes for a run and 2 minutes per script, not counting builds. Builds have the check command's time limit.
- hmux restarts mid-run: the old environment is stopped and the run starts over.

### Evidence

- **Strict rules:** each group's result, with a screenshot marking the element that broke a layout rule.
- **Per criterion:** result, a sentence on what was seen, screenshots, command output, and the script.
- Kept in hmux's data folder on the machine that ran the ticket, never in the repo.
- Screenshots are deleted after 30 days. The text results stay in the ticket's history.
- **On the ticket:** a Proof section with one row per criterion. **On the card:** proved, or not fully proved.
- **Needs a Mac or you:** one list across tickets, each with a "Looks right" button and a follow-up.

The look is not decided here. Mock options come first, and the owner picks one before any UI is written.

### Settings

A Proof section after Reviewer, with a global default and a workspace override like the rest.

| Setting | Default |
|---|---|
| Proof | Off |
| Build, start and stop commands | Empty |
| Sizes to check | 375, 768 and 1280 px wide. hmux's own board: 700, 1000 and 1440, since phone layouts belong to the iPhone app |
| Design guide | Found by itself (`DESIGN.md`), or a path |
| Model and effort | Sonnet, medium |
| Critics | All three on, each can be turned off |
| Critics' model and effort | Haiku, low |
| Rounds before alerting | 2 |
| When something needs a Mac or you | Merge and list it (or: wait for me) |
| Proof instructions | Built in, editable |

Unattended mode doesn't turn Proof on, but its settings say when it is off.

## Order of work

1. **Linux trial.** The spike's four checks on a Linux machine with no display. If it can't be made to work, stop and come back to the owner.
2. **The runner:** start, replay, stop, evidence. Usable from the command line, with hmux's own scripts.
3. **The strict rules**, measured on hmux's own screens first to see how many false alarms they raise.
4. **The board:** the "proving" step, the agent, the critics, results, sending back, stops, settings.
5. **Evidence on the ticket**, after mocks.
6. **Replay when the base moves.**

## Where it touches

- `crates/hmux-runtime/src/tickets/`: `machine.rs` (`ReviewPass`, `ChecksPassed`, a new sub-status and inputs), a new `proof.rs` built like `review.rs`, `merge.rs` (`merge_run`), `checks.rs`, `tools.rs`, `config.rs`, `db.rs`, `stops.rs` (T-14), `prompts/`.
- `crates/hmux-hook/src/mcp.rs`: the Proof agent's tools.
- `ui/src/app/board/`: settings, card, ticket.
- `scripts/proof/`.

## Testing

- **It catches real bugs.** T-10 (the Git toolbar cut off Push in a 700 px window) and T-12 (Git columns unreadable at 700 px) are merged. Test each both ways. As a criterion: the script fails on the commit before the fix and passes on the fix. As a layout rule: with the fixed version as the base, a ticket that undoes the fix is sent back. Do the first with two backend tickets as well.
- **The strict rules catch planted faults:** one ticket each with overflow, sideways scroll, overlap, an off-theme colour, a test that always passes, a skipped test and a broken button. All must be sent back.
- **They don't cry wolf:** ten good merged tickets must pass. A rule that fails a good ticket is fixed before Proof is turned on for real work.
- **The critics earn their cost:** on the planted faults and the ten good tickets, record what each critic finds that the Proof agent and the strict rules missed, how much is dismissed, and the tokens used. The owner decides from that whether all three stay.
- **It doesn't cheat:** an agent that claims a pass with a failing script, or edits the code, does not get a pass.
- **Each row of the "What happens next" table**, with the fake host.
- **Nothing left behind:** after a pass, a failure, a timeout and a killed hmux, no process, port or tmux server from the run remains.
- **Isolation:** the owner's `~/.claude`, hmux data folders and tmux servers are the same before and after.
- **Off means off:** with Proof off, tickets move exactly as they do now.
- **Cost:** time and tokens for five real tickets, recorded in `docs/qa/`.

## Left to the builder

- Names of the environment variables, the ready file and the tools.
- How evidence reaches the app from a remote.
- Whether WebKit is worth adding as a second browser.

## Later

- Proving Mac-only criteria with the hmux QA app while the Mac is idle, and iPhone ones in the Simulator.
- Running saved scripts from past tickets every night, to catch old features breaking.
- Goals, which would use Proof to measure whether a goal is met.

## Calls made while writing this

These were not discussed with the owner:

- Proof runs before the merge, with no automatic undo.
- The reviewer goes first.
- Only hmux's own replay counts.
- "Needs a Mac" merges by default and is listed.
- How each strict rule is measured, the sizes, and that old problems don't fail a ticket.
- Off by default, also in unattended mode.
- hmux keeps its own Playwright and Chromium.
- The critics' three jobs, their limits, and that only a confirmed issue counts.
- With Proof on, a branch that changes after passing needs a full Proof again.
- The limits: 5 behaviours to break, 2 rounds, 30 minutes, 2 minutes per script, 30 days.
