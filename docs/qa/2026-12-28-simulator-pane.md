# Simulator pane: checks in the real app

2026-12-28, hmux QA (debug build), macOS 27.0, Xcode 27. The device was a new iPhone 17 simulator on iOS 26.5 unless a line says otherwise. The Mac was busy: other agents, builds and simulators were running.

The page was driven with a temporary test hook that is not on the branch. Taps, keys and scrolling were events sent to the page, so the trackpad and the keyboard themselves were not part of the check.

## Speed

| What | Measured | Limit |
|---|---|---|
| First picture after picking a running simulator in ⌘K | 1.35 s | 2 s |
| Scrolling | 83 pictures a second, longest gap 23 ms | at least 30 a second |
| Tap to the first changed picture | median 12–32 ms, 90% within 61 ms | 150 ms |
| Typing in a terminal, simulator still | median 2 ms, 95% within 4–6 ms | no slower beside a simulator |
| Typing in a terminal, simulator scrolling | median 2 ms, 95% within 4 ms | same |

Where a tap's time goes:

| Step | Median | 90% |
|---|---|---|
| Page to server to helper | 2.6 ms | 2.9 ms |
| The device draws something new | 2–20 ms | up to 50 ms |
| Encode, helper to server to page | 7–9 ms | 10.1 ms |
| Decode and draw | 2–4 ms | 5 ms |

## Results

| Check | Result |
|---|---|
| The whole device is inside the pane, from 240 to 786 px wide | PASS after a fix: WebKit cut off the top and bottom |
| iPhone on iOS 18.4, and an iPad | PASS (picture on both; taps tried on the iPhone) |
| Text with accents and an emoji, Backspace, Return | PASS |
| Paste, with the text put in the paste event | PASS |
| Rotate | PASS. Upside down, an iPhone with Face ID keeps its landscape picture, as a real one does |
| Screenshot | PASS: the file is on the Desktop and the pane says so; nothing held it up, so macOS did not ask |
| Helper killed | PASS: back within 1 s. Killed again within a minute, the pane says so and Try again works in 0.8 s |
| Device shut down elsewhere | PASS: the pane says so within about 1 s, and Start works |
| Device deleted elsewhere | PASS after a fix: "is not installed any more" when hmux gets focus; Choose another works |
| Device added elsewhere | PASS after a fix: it was missing from ⌘K until a restart |
| Device started elsewhere | PASS after a fix: the picture came by itself 3 s later |
| Helper frozen | PASS after a fix: replaced after 9 s, and live again |
| Turned, then out of view for 34 s | PASS after a fix: still turned, and Safari is upright |
| Tab closed | PASS: no helper 35 s later, and the device keeps running |
| hmux QA quit with the picture live | PASS: no helper 35 s later |
| hmux QA restarted with a split | PASS: the split is back and live |
| Simulator settings from the pane | PASS |
| Helper signed with Developer ID and the hardened runtime | PASS on its own: picture and Home |

## Not checked

- Dead keys (⌥E, then E), an input method and the emoji picker on a real keyboard. They have a text field to type into since the final review; only tests cover it.
- ⌘V reading the real clipboard: the owner's clipboard was left alone.
- Screenshot when macOS asks about the Desktop and the answer is No: it did not ask here.
- With Device Hub closed: it belongs to the owner and stayed open.
- Side tabs, collapsed and expanded, in the real app: only in the browser mock.
- A whole app signed for release. Notarization is only tested by the next release.

## Open

- Twice, the first tap on a device that had just started did nothing, while three simulators were starting at once. It did not happen again in 8 tries.
- While hmux is in the background the list is not read, so a pane can show an old state until the window gets focus. That is as planned.
- When the helper crashes with a finger or key down, the device may keep it down until the next tap.
- A simulator set to a hardware keyboard layout other than US may type other letters. Pasting is right.
