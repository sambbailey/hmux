# iOS simulator pane: design

Status: approved by the owner 2026-12-28 (layout A, approach 1).
Mock: `docs/design/simulator-pane-mock.html` (A, its side tab views, the agent chat view and the states; B and C were not picked).
Settings mock: `docs/design/simulator-settings-mock.html` (option A and the picker), added 2026-12-28.
Stage 1 is done: it works, with changes. Results: `docs/qa/2026-12-28-simulator-pane-proof.md`. Stage 2 plan: `docs/superpowers/plans/2026-12-28-simulator-pane-stage2.md`.
Stage 3 is partly done: agents can open a simulator (`sim_open`) and there is a switch for it. Plan: `docs/superpowers/plans/2026-12-28-simulator-pane-stage3a-open.md`. Looking, tapping, typing and Take over are still to plan.

## Intent

The owner builds iPhone apps with agents in hmux and wants the simulator beside the terminal or chat, not in another window. An agent in a chat should know the simulator is there and use it to check its own work.

## Goals

- A live iOS simulator in a split beside any terminal or chat: watch, tap, scroll and type.
- Agents can open it, look at it, tap, swipe and type, without being told that it exists.
- The owner always sees which agent is using a device, and can take over at once.
- It looks right with title-bar tabs, open side tabs and collapsed side tabs.

## Non-goals

- Building or installing apps. Agents and project commands do that with `xcodebuild`, `simctl` or Tauri.
- Real iPhones, Android, tvOS and watchOS. Pinch and other two-finger gestures. Sound. Recording.
- Simulators on remotes, or shown in the iPhone app.
- Creating or deleting simulators.

## Anti-goals (a failure even if it "works")

- An Xcode update that takes hmux or its agents down with it.
- An agent tapping while the owner is using the device, or two agents on one device.
- A frozen picture that looks live.
- Terminals that lag because a simulator is on screen.
- Shutting down a simulator that something else is using.

## Approaches

| | Approach | Trade-off |
|---|---|---|
| **1 (picked)** | Apple's private simulator frameworks, in a small helper program | Fast, nothing to install, no permission prompt. An Xcode update can break it. |
| 2 | `idb` from Meta | Others maintain the private parts. Extra install, same private code underneath, not tested with Xcode 27. |
| 3 | macOS screen capture | Public API. Needs Screen Recording permission and an open simulator window, and has no input. |

## What is known

Tested 2026-12-28 with a throwaway probe on Xcode 27.0 (27A266a) and an iOS 26.5 iPhone 17, with no Simulator.app:

- **Screen:** `CoreSimulator` gives each device's `ioPorts`. The one whose descriptor answers `enumerateScreensWithCompletionQueue:completionHandler:` lists the screens. Screen ID 1 is the LCD; TV-out comes first in the list, so pick by ID. `registerScreenCallbacksWithUUID:…` then reports every new frame and the `IOSurface` holding it.
- **Speed:** 381 frames in 4.7 s of scrolling (81 fps) at 1206×2622. In the proof, H.264 took 6.5 to 7.8 ms a frame at 1400 px high and about 10.5 ms at full size; the first probe's 40 ms was wrong.
- **Input:** `SimDeviceLegacyHIDClient` in `SimulatorKit` (in Xcode's `SharedFrameworks`) sends messages made by these C functions:
  - Touch: `IndigoHIDMessageForMouseNSEvent(CGPoint *point, NULL, 0x32, type, 0, CGSizeMake(1, 1))`, the point from 0 to 1. Type 1 is down, 6 is drag, 2 is up. Drags less than 16 ms apart return NULL and must be skipped.
  - Keys: `IndigoHIDMessageForHIDArbitrary(0x32, 7, usage, 1 for down or 2 for up)`. `IndigoHIDMessageForKeyboardArbitrary`, the obvious choice, was ignored. Letters, capitals, digits, space and Delete work.
  - Home goes to target `0x32` too.
- **Tap to first new frame:** 19 to 74 ms.
- **Device Hub**, Xcode 27's replacement for Simulator.app, was open. It attached itself to the device when it booted, and added its own keyboard and mouse. Touch and the working key message arrived regardless. Not tested without Device Hub.
- **Touch can be dead from boot** when Device Hub's `dtuhidd` attaches just after the simulator has added its touch service. The simulator's log then says "Disconnecting service … ScreenTouchService". Restarting `backboardd` in the simulator repairs it and closes the apps open there.
- **In hmux QA**, started by the background server: first picture in 0.8 s, about 97 fps scrolling, tap to picture 26 ms on a Back button and 167 ms on a list row, terminal echo at most 4 ms slower (95th percentile). Device Hub is slightly faster to the eye.
- **Signing:** Developer ID with hardened runtime works with hmux's entitlements. Not notarized.

From the code:

- Claude chats and Claude Code tabs get hmux's tools from `hmux-hook mcp`. Tool replies are text only today, so a picture needs a new reply type.
- Claude chats allow every `mcp__hmux__*` tool without asking. Claude Code tabs ask, except for tools named at launch.
- `WsTransport` already carries terminal output as binary frames.
- `AgentKind` has no fallback for unknown values: a store holding a new kind could not be read by an older hmux. A split skips a leaf whose tab is gone.
- `hmux-voice` is a precedent for a Swift helper shipped in the app bundle.

Not tested: Rotate, Return, keys outside the US layout, iPad, iOS 18, a notarized build, and macOS 13 (WebCodecs needs 13.3).

## Design

### Shape

```
hmux.app: simulator pane
   | the existing WebSocket: video down, input up
hmuxserver: which tabs exist, who is in control, agent tools
   | stdin / stdout
hmux-sim (one per device on screen or in use)
   | CoreSimulator, SimulatorKit
simulator
```

- `hmux-sim` is a new helper in `tools/`, in the app bundle and signed like `hmux-voice`. It alone loads Apple's private code, from the Xcode that `xcode-select` names. It checks for every class and function it needs before using it, and says which is missing.
- If it crashes it is restarted once. After that the pane shows the error with Try again. Nothing else in hmux is affected.
- Device list, boot, shutdown and screenshots of last resort use `simctl`, which is public.
- Without Xcode there is no simulator entry anywhere and agents get no simulator tools.

### Video

- H.264 at the size the pane needs, never above the device's own, and at most 1400 px high, decoded in the web view with WebCodecs.
- Terminal output goes first. A slow viewer skips frames and picks up at the next full picture; frames never queue up.
- No video is made while no pane shows the device. Agents can still use it then.
- After hmux boots a device it checks that touch works, and repairs it if not. On a device it didn't boot it offers the repair, since that closes apps.
- If the helper stops or the device shuts down, the picture is replaced by the state, never left standing.

### Tabs

- A simulator is a tab with its own list in the store, not a new `AgentKind`, so an older hmux still opens the data and just doesn't show it. It is stored per workspace with its device ID and its place in splits, and comes back after a restart. A device that was deleted since says so in its pane.
- One tab per device and workspace. Opening it again selects the existing tab.
- **Name and icon:** the device's name; a phone or tablet icon.
- **Order:** split with an agent it is under Agents; alone or with a terminal, under Terminals. ⌘1–9 counts it like any tab.
- **Open side tabs:** a ✻ at the right while an agent uses it; muted name and "off" when shut down.
- **Collapsed:** a small ✻ on the icon's corner; faded when off. The rail label gives the name, who is using it, and the ⌘ number.
- **Closing the tab** leaves the device running. Shut Down is in its ⋯ menu.

### Opening

- ⌘K: "Open simulator", then the device list, running ones first. The + menu under Agents has the same entry. The + under Terminals still opens a plain terminal.
- It opens in a split at the right of the focused tab. If the device is off, it boots, and the pane says "Starting iPhone 17…".

### The pane

- Status line: dot, device name with the device picker, iOS version, then Home, Screenshot, Rotate and ⋯. In a narrow pane those three move into ⋯, and the version goes.
- Screenshot saves a PNG to the Desktop, as Simulator.app does.
- The phone is as large as fits. It never dims when another pane has focus, unlike other panes.
- Clicking in the picture gives the pane the keyboard. Keys then go to the device, except hmux's own ⌘ shortcuts. ⌘V types the clipboard's text.

### Settings and workspaces

- A **Simulators** section in Settings, after Board, with two switches, both on by default: **Show simulators** (off: no simulator tabs, and agents don't get the tools) and **Agents can use simulators**. The second comes with stage 3; before that it would do nothing.
- **By workspace**, as in Settings › Board: "Settings for" picks the workspace and opens on the current one. Under it, a ticked list of the installed simulators and **Opens first**, the one a new pane or an agent starts with.
- With nothing ticked a workspace can use any simulator, and the last one used opens first.
- The pane's device picker lists the workspace's simulators first, then the others, with Add on hover, then "Simulator settings…".
- Agents only get their workspace's simulators. `sim_open` with another one fails and names the ones it can use. The owner can open any.
- Two workspaces may tick the same simulator; the one-holder rule below still applies.
- Stored by device ID with the last known name. A deleted simulator stays listed as "not installed", with Remove.
- Without Xcode, or on a remote workspace, the section says why there is nothing to pick.

### Agents

Tools for agents that lead a tab: Claude chats, Claude Code tabs, and ticket agents. Planners, reviewers, teammates and subagents don't get them. Codex, Cursor and Grok chats get them once each has been checked to accept pictures in tool replies.

| Tool | Does |
|---|---|
| `sim_open` | Opens a device beside the agent's tab, booting it if needed; with `wait` it returns once the device has started, after 90 s at most. One that is open elsewhere in the workspace moves there, unless another agent is using it or the agent's split is full. No name: the one that opens first in the workspace. Lists the devices if none fits. |
| `sim_close` | Closes the pane. The device keeps running, unless the agent asks for it to be shut down and no other workspace shows it. Refused while another agent or the owner has it. |
| `sim_look` | Returns the current screen as a picture. |
| `sim_tap`, `sim_swipe` | Take positions in that picture's pixels, and return the screen once it has settled. |
| `sim_type`, `sim_press` | Text; Home, Return or Delete. |
| `sim_steps` | 1 to 8 taps, swipes, texts and keys in one call, and the screen after the last. Settles after each. Stops at a take-over or when the screen turned, and says how far it got. |

- The tool descriptions say when to use them: after changing an iOS app, to check the result.
- `sim_open` never takes keyboard focus or changes the selected tab. In a tab that isn't on screen, the pane is there when the owner goes to it.
- They run without asking, in Claude Code tabs too: a simulator is a test device.
- Text on the device's screen is content, not instructions. The tool descriptions say so.
- What an agent types is never written to hmux's logs, nor put in an error. The conversation itself is the exception: a chat's own record (`log.jsonl`) keeps every tool call and reply, so also the text typed and the pictures, about 240 KB a picture.
- A call without a device name means the one the agent opened, looked at or used last, also after a take-over. Else the one beside its tab, else the only one open.
- A tap or swipe needs a look first: one made since the agent took hold of the device.
- The screen has settled after 300 ms without a new picture, and at least 800 ms after the last input; it waits 2 s at most. A blank screen (one plain colour, but for the status bar and the Home bar) is an app that is starting: it waits on until 3 s after the last change or input, 4 s at most.
- A call to a device that is still starting waits for it, 20 s at most.

### Who is in control

- One holder per device, across all workspaces: an agent or the owner.
- An agent holds it from its first tool call until its turn ends or it has been quiet for 60 s. Another agent's call fails with "Fix login is using iPhone 17", and it can open a different device.
- While an agent holds it, the status line says "✻ Fix login is using it" with **Take over**. In a narrow pane only Take over stays. The owner's first tap in the picture also takes over.
- After that the agent's taps fail with "the owner has taken over", and it is told not to retry. It can still look. The button becomes **Hand back**. The hold also ends when the owner closes the pane.
- Taps show as a fading dot, so the owner can follow the agent.
- hmux can't stop clicks made in Device Hub.
- What the agent had already sent when the owner took over still finishes: one gesture or one text, or several if it called tools in parallel.
- Letting go of a key is not input from the owner: only the press takes over.
- Known: a restart of the server forgets who holds a device, so an agent in a Claude Code tab may tap again after it.

### When it can't work

| State | Pane says |
|---|---|
| No device running | "No simulator running", Start with the last one used |
| Helper or private code fails | "Can't show the simulator", that this Xcode version may not be supported yet, the reason, Try again |
| Device shut down elsewhere | "iPhone 17 was shut down", Start |

If only input fails, the picture stays, a line says that taps don't work with this Xcode, and agents keep `sim_open` and `sim_look`.

## Stages

1. **Proof inside hmux, throwaway. Done 2026-12-28: go, with changes.** A signed helper started by the server, and its video in the web view. Pass: at least 30 fps while scrolling, a tap visible within 150 ms, and no added terminal lag. If WebCodecs or signing fails, back to the owner.
2. **The pane.** Helper, tabs in all three layouts, picker, input, states, settings and simulators per workspace.
3. **Agent tools.** Tools, control, Take over and Hand back. Built 2026-12-28 on `feat/agent-sim-control`; checks in `docs/qa/2026-12-28-agent-sim-control.md`.

## Risks

- **Xcode updates** can break the private code at any time. The helper's own check says what is missing; run it on each Xcode beta.
- **Signing:** works with hardened runtime; a notarized build is only tested by the next release.
- **Memory:** each running simulator uses a lot. hmux starts them only when asked to, by the owner or an agent.

## Calls I made (owner to check)

- Closing the tab leaves the simulator running.
- Agents use it without permission prompts.
- Tapping the picture takes over by itself.
- An agent lets go after 60 s without a call.
- Screenshots go to the Desktop.
- After Take over, an agent can still look.

## Left to the builder

- Helper language (Swift or Objective-C) and its message format.
- How a stream is told apart from a terminal's on the WebSocket.
- When a screen counts as settled, and the picture size for agents.
- How characters outside the US key layout are typed; pasting through `simctl pbcopy` is one way.

## Tests

- Store: data with simulators opens in the previous version; a split with a simulator survives a restart.
- Order: alone, with a terminal and with an agent, in the strip, side tabs and ⌘1–9.
- Control: a second agent is refused; Take over stops the next tap; release at turn end and after 60 s.
- Workspaces: nothing ticked, a deleted simulator, Opens first unticked, and an agent asking for a simulator outside its list.
- Tools: who gets them, who doesn't, and none without Xcode.
- Helper: a fake one that crashes, hangs, or reports a missing function; terminals and agents carry on.
- Video: a slow viewer skips frames and terminal output is not held up.
- By hand: iPhone and iPad, iOS 18 and 26, with and without Device Hub, portrait and landscape, dark and light, narrow window, both side tab widths.
