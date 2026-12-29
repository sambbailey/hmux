# T-16: designs in Overview and on the iPhone, checks in the real apps

Status: **not run** (opening or installing the apps needs the owner's OK). Overview and the phone screens were checked only in a headless browser with mock data.

Set up: start a ticket whose agent calls `ticket_ask` with three `options` (png pictures in its worktree).

1. Overview (⌥⌘0): its Needs you card shows three rows (picture, name, line, Pick) and Answer…. Click a picture: full size above the title bar; ← → change it, Esc closes only the picture.
2. Click Pick: the agent receives the option's name and the card goes.
3. The same on a workspace served by hmux-daemon: pictures load and Pick answers.
4. iPhone (build with this change, the Mac or server updated too): the list row says "3 designs". The question shows the pictures one under another, "Or type an answer" below; Answer appears once you type.
5. Tap a picture: full size with ‹ › Close Pick, clear of the notch and home bar. Pick answers.
6. iPhone on mobile data with WireGuard: the pictures arrive.
