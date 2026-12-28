# iPhone questions, stage 1: checks

Release build on the owner's iPhone 17 Pro Max, against hmux Dev built from
`feat/iphone-questions` (28 December 2026).

| Check | Result |
| --- | --- |
| Install, add the Mac, connect over SSH | Works |
| An old hmux server | The phone says "Update hmux on …" |
| A ticket's question shows and is answered | Works (owner) |
| An approval | Not checked on the phone; works in the simulator |
| A choice question with Other | Not checked on the phone; seen in the simulator, not sent |
| A permission | Not checked on the phone; seen in the simulator, not sent |
| Keyboard leaves the answer box in view | Not checked |
| Answered on the Mac while open on the phone | Not checked on the phone; works in the simulator |
| Locked for a minute, then used | Not checked |
| WireGuard off, then on | Not checked; a lost connection comes back in the simulator |
| Two machines | Not checked on the phone; works in the simulator |

Found on the way: opening a new hmux Dev build restarted the server of the
build macOS had registered before, from another folder. Running the new app
once with `HMUX_SERVER=remove`, then opening it, moves the server over.
