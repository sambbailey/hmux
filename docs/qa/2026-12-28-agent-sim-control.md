# Agents use the simulator: checks in the real app

2026-12-28, hmux QA (debug build of `80f5d6b`) as a test run with its own data, server and tmux, macOS 27.0, on `hmux-sim-test` (iPhone 17, iOS 26.5). The fixes made after the final review came later and are covered by tests only.

Where no chat is named, the calls went through a Claude Code tab's own tool bridge, and the owner's touches were sent to the server as a pane sends them. Nobody looked at the window itself.

## Results

| # | Check | Result |
|---|---|---|
| 24.1 | A Claude chat opens the simulator and turns on Reduce Motion | PASS: four taps, all landed, no permission prompt; let go at the end of the turn |
| 24.2 | The same in a Claude Code tab | PARTLY: done by `claude -p` with a tab's own tool config. The tab itself waited at "Trust this folder?", so letting go at the end of its turn was not seen |
| 24.3 | Turned to landscape, a tap on a list row | PASS |
| 24.4 | The owner touches the screen while a chat works | PASS: it stopped, said so and didn't retry; after Hand back it looked first, then finished |
| 24.5 | The pane loses focus, or the owner touches, during a swipe | PASS: the swipe finishes; after a touch the answer says "The user has taken over since" and the next call is refused |
| 24.6 | A second agent asks for the same device | PASS: refused with the first one's name |
| 24.7 | No pane showing the device, and 33 s of quiet | PASS. hmux itself in the background: not checked |
| 24.8 | "Café Zürich 🎉" typed into Search | PASS, and it is in none of the event, server and app logs |
| 24.9 | Typing in a terminal while an agent swipes | PASS: median 1.8 ms, against 2.2 ms without (240 keys each) |
| 24.10 | The window against the mock | NOT CHECKED in the app; compared in the browser mock only |
| | Turn stopped during a swipe | PASS: free at once, and still free 8 s later |
| | Three swipes at once, then a touch by the owner | The two already sent finish, the third is refused |

## Speed and size

- A look at a still screen takes about 0.5 s; a tap with its picture 1.2 to 1.7 s; a swipe 1.7 to 2.3 s.
- A chat's record grows by about 240 KB a picture: 4.9 MB after some 20.

## Found and fixed

- After `sim_open` of a second device, calls without a name still went to the first.
- A key release alone (Tab into the picture, Enter on Hand back) took the device from the agent.
- Right after `bootstatus` returned, a look still said "still starting", and the agent retried. Calls now wait up to 20 s.
- Take over and Hand back had no command in the desktop app.

## Not checked in the app

- Those fixes, among them two devices at once.
- A server restart with a pane open.
- Reduced motion, and the dot on a turned device.
- Simulators on iOS 18, and an iPad.

## Known

- A server restart forgets who holds a device.
- Gestures already sent when the owner takes over still finish.
- A device that something other than hmux is starting can make a call wait the whole 20 s.
- "Done" may be wrong after a failed paste; the picture shows the truth.
