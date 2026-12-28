# iOS simulator pane: does it work inside hmux?

**Verdict: go, with changes.** A live simulator beside a chat works in hmux QA,
started by the background server. Speed, terminal lag, crashes and signing all
hold up. The changes stage 2 needs are listed below.

Measured 2026-12-28 on macOS 27.0, Xcode 27.0, an iOS 26.5 iPhone 17 simulator,
a debug build of hmux QA. Design: `docs/superpowers/specs/2026-12-28-simulator-pane-design.md`.
The code was on `spike/simulator-pane` and has been deleted.

## Results

| # | Check | Passes when | Middle result | |
|---|---|---|---|---|
| 1 | First picture, helper started by the background server | 2 s | 0.83 s | pass |
| 2 | Scrolling in Settings | 30 fps | about 97 fps | pass |
| 3 | Tap to new picture, Back button | 150 ms | 26 ms | pass |
| 3 | Tap to new picture, a Settings row | 150 ms | 167 ms | **over**, see below |
| 4 | Typing with capitals, digits, space and Delete | in order | in order | pass |
| 5 | Terminal echo, 200 keys, simulator closed / open and scrolling | 5 ms worse | middle 35 / 34 ms, 95th percentile 36 / 40 ms | pass |
| 6 | 17 MB file in a terminal | 10% slower | 544 / 572 ms, 5% | pass |
| 7 | `kill -9` on the helper | 1 s | message after 32 ms, terminal fine, Try again works | pass |
| 8 | Hidden for 5 min, then shown | 1 s, memory flat | 7 ms, flat | pass, one full run |
| 9 | Pane closed, app quit | no helper left | none left | pass |
| 10 | CPU of one core, still / scrolling | written down | helper 0 / 10%, server 2 / 5%, page under 1 / 23%, web view graphics under 1 / 50% | |
| 11 | Device Hub on the same simulator | both work | taps 8 to 41 ms, about 102 fps | pass |
| 12 | The owner uses it | would use it | "it doesnt feel delayed"; Device Hub is "slightly faster" | |

Notes:

- **Tap times** end when the page draws the picture, so what the eye sees is a
  little later.
- **Settings rows:** a shorter press shortened the delay, which fits iOS holding
  touches in scrolling lists to see whether a scroll follows. Not proven.
  Counted as passed after the owner tried it.
- **Check 8** was meant to be three hidden runs. In two of them the window was
  showing again before the end. Memory was flat in all three.
- **Pictures of the pane** were made by drawing the live page again in Chrome,
  dark and light. This session may not take screenshots.

## Signing

The helper loads Apple's code and takes input with the QA signature and with
Developer ID, hardened runtime and hmux's entitlements. No extra entitlement is
needed. The Developer ID copy was started from a shell and was not notarized.

## Found on the way

- **Touch can be dead from boot.** With Device Hub open, its `dtuhidd` sometimes
  attaches just after the simulator has added its touch service. The service is
  dropped and can't be added again. The sign is "Disconnecting service …
  ScreenTouchService" in the simulator's log. Restarting `backboardd` in the
  simulator repairs it, and closes the apps running there.
- **Home** goes to input target 0x32, like touch and keys.
- **Encoding** takes 6.5 to 7.8 ms a picture at 1400 px high, not the 40 ms the
  first probe suggested. Full size takes about 10.5 ms.

## What stage 2 needs

- Video 1400 px high, or the pane's own height if smaller. H.264 and WebCodecs
  are good enough; JPEG is not needed.
- A server loop that is woken by video. The proof polls every 2 ms on
  connections with a simulator.
- A slow viewer holds the helper back at 128 kB, so no picture that others
  depend on is dropped.
- No video while no pane shows the simulator, the hidden window included.
- Check for dead touch after a boot. Repair it unasked only if hmux booted the
  device; otherwise offer it, since it closes apps.
- Close the simulator with its tab. In the proof the helper carries on.
- Time each step from tap to picture and trim it. Drawing the screen without
  video, as Device Hub probably does, only if the difference is still felt: the
  picture would lie on top of menus and dialogs.

## Still unknown

Rotate, iOS 18, iPad, Return and keys outside the US layout, a notarized build,
and macOS 13 (WebCodecs needs Safari 16.4, so 13.3).
