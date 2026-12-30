# Proof: Linux trial (T-35)

**Result: Proof's four checks pass on Linux with no display. Two runs in a row passed, with no product code changes.**

| Check | Run 1 | Run 2 |
|---|---|---|
| 1. UI connection | pass | pass |
| 2. Isolation | pass | pass |
| 3. Stand-in Claude | pass | pass |
| 4. Clean-up | pass | pass |

Run on 2026-12-30, commit `db27a42d`: Ubuntu 24.04.5, aarch64, no `DISPLAY` or `WAYLAND_DISPLAY`, tmux 3.4, Node 22.24.0, Playwright 1.66.1 with its headless Chromium 161, debug builds of `hmux-daemon` and `hmux-hook`, a production build of the UI. Engine: Podman 5.8.0 on an Apple Silicon Mac (VM with 6 CPUs, 8 GiB).

Not covered: x86_64, a real (non-VM) Linux server, WebKit, a run with a real agent, and Docker: only Podman was tried.

## Running it

```
scripts/proof/run.sh
```

It queues through `hmux full-run`, builds the `hmux-ci` image (from `scripts/ci-local.Containerfile`) and `hmux-proof` on top of it, builds hmux from the last commit inside a container, and runs the checks twice. Output, screenshots and daemon logs land in `target/proof-results/`. It fails if any check fails.

Only Podman was tried. Docker is untested (Docker Desktop did not answer), and the `tag` line in `run.sh` that it needs, so that the `FROM localhost/hmux-ci` base is found, was added after the recorded runs.

For a Podman connection other than the default: `CONTAINER_CONNECTION=<name> scripts/proof/run.sh`.

| File | What it is |
|---|---|
| `scripts/proof/run.sh` | the one command (on the host) |
| `scripts/proof/inside.sh` | build, then the checks twice (in the container) |
| `scripts/proof/proof.mjs` | the four checks |
| `scripts/proof/tauri-stub.js` | stands in for the Tauri app |
| `scripts/proof/claude-stand-in` | stands in for Claude Code |
| `scripts/proof/Containerfile`, `package.json` | the image, with Playwright pinned |

## Output

### Run 1

```
# Proof trial: 2026-12-30T10:17:16.650Z
Chromium 161.0.8219.4 (headless), DISPLAY=unset, node v22.24.0

## 1. UI connection
  ok   "Add workspace…" added /tmp/proof-main-xKzIWW/project; saved by the daemon in store.json
  ok   typed into the terminal; the shell wrote typed.txt: proof-42
  ok   the daemon saved it in hmux.db: T-1 "Proof ticket made by clicking", state backlog
  ok   the ticket is on the board
  ok   after a reload the ticket is still on the board
PASS 1. UI connection

## 2. Isolation
  ok   daemon HOME=/tmp/proof-main-xKzIWW/home TMUX_TMPDIR=/tmp/proof-main-xKzIWW/tmux
  ok   data folder is /tmp/proof-main-xKzIWW/data: bin daemon-token events.log hmux.db hmux.db-shm hmux.db-wal hmux.lock hmux.sock hmux.tmux.conf server-owned settings.json store.json
  ok   tmux socket is /tmp/proof-main-xKzIWW/tmux/tmux-1000/hmux-proof
  ok   daemon listens on 127.0.0.1:38535 only
  ok   no other address has that port
  ok   hmux's hooks went into the test HOME's Claude settings
  ok   the owner's Claude settings are unchanged (sha256 b21e27f28c5f0596)
  ok   the owner's tmux server is unchanged: 271 owner 1798625836
  ok   nothing written to /home/ci/.local/share/hmux or /home/ci/.local/share/hmux-dev
PASS 2. Isolation

## 3. Stand-in Claude
  ok   with no claude the board asks for Claude and has no "New ticket"
  ok   with the stand-in the board is open, with "New ticket"
  ok   Settings › Agents reads "Ready": installed and signed in
  ok   stand-in calls: -p --input-format stream-json --output-format stream-json --verbose --strict-mcp-config --settings {"disableAllHooks":true} | auth status --json
PASS 3. Stand-in Claude

## 4. Clean-up
  ok   2 daemons stopped
  ok   tmux outlived its daemon (1 of 2), as the spike found
  ok   hmux's guard refuses `tmux kill-server`; the server is still there
  ended tmux server 449 (/tmp/proof-main-xKzIWW/tmux/…/hmux-proof)
  ok   no test tmux server answers
  ok   no process left behind
  ok   no port left open (used: 36069, 38535, 33861)
  ok   the owner's tmux server is still running
PASS 4. Clean-up

UI errors: none
PASS 1. UI connection
PASS 2. Isolation
PASS 3. Stand-in Claude
PASS 4. Clean-up
```

### Run 2

```
# Proof trial: 2026-12-30T10:17:21.889Z
Chromium 161.0.8219.4 (headless), DISPLAY=unset, node v22.24.0

## 1. UI connection
  ok   "Add workspace…" added /tmp/proof-main-ljESpk/project; saved by the daemon in store.json
  ok   typed into the terminal; the shell wrote typed.txt: proof-42
  ok   the daemon saved it in hmux.db: T-1 "Proof ticket made by clicking", state backlog
  ok   the ticket is on the board
  ok   after a reload the ticket is still on the board
PASS 1. UI connection

## 2. Isolation
  ok   daemon HOME=/tmp/proof-main-ljESpk/home TMUX_TMPDIR=/tmp/proof-main-ljESpk/tmux
  ok   data folder is /tmp/proof-main-ljESpk/data: bin daemon-token events.log hmux.db hmux.db-shm hmux.db-wal hmux.lock hmux.sock hmux.tmux.conf server-owned settings.json store.json
  ok   tmux socket is /tmp/proof-main-ljESpk/tmux/tmux-1000/hmux-proof
  ok   daemon listens on 127.0.0.1:44643 only
  ok   no other address has that port
  ok   hmux's hooks went into the test HOME's Claude settings
  ok   the owner's Claude settings are unchanged (sha256 b21e27f28c5f0596)
  ok   the owner's tmux server is unchanged: 826 owner 1798625841
  ok   nothing written to /home/ci/.local/share/hmux or /home/ci/.local/share/hmux-dev
PASS 2. Isolation

## 3. Stand-in Claude
  ok   with no claude the board asks for Claude and has no "New ticket"
  ok   with the stand-in the board is open, with "New ticket"
  ok   Settings › Agents reads "Ready": installed and signed in
  ok   stand-in calls: -p --input-format stream-json --output-format stream-json --verbose --strict-mcp-config --settings {"disableAllHooks":true} | auth status --json
PASS 3. Stand-in Claude

## 4. Clean-up
  ok   2 daemons stopped
  ok   tmux outlived its daemon (1 of 2), as the spike found
  ok   hmux's guard refuses `tmux kill-server`; the server is still there
  ended tmux server 999 (/tmp/proof-main-ljESpk/tmux/…/hmux-proof)
  ok   no test tmux server answers
  ok   no process left behind
  ok   no port left open (used: 36337, 44643, 45511)
  ok   the owner's tmux server is still running
PASS 4. Clean-up

UI errors: none
PASS 1. UI connection
PASS 2. Isolation
PASS 3. Stand-in Claude
PASS 4. Clean-up
```

## System libraries Chromium needed

On a bare `ubuntu:24.04`, `chrome-headless-shell` was missing 20 shared libraries, from these 17 packages:

```
libasound2t64 libatk1.0-0t64 libatspi2.0-0t64 libdbus-1-3 libexpat1 libgbm1
libglib2.0-0t64 libnspr4 libnss3 libx11-6 libxcb1 libxcomposite1 libxdamage1
libxext6 libxfixes3 libxkbcommon0 libxrandr2
```

It also needs a font and fontconfig's settings: `fontconfig fonts-liberation`. With no font package it crashes (`FATAL ... SkFontMgr_FontConfigInterface.cpp: Not implemented`). With the 19 packages above, installed `--no-install-recommends` on bare Ubuntu, it started, loaded a page and drew its text. The D-Bus errors it prints are harmless.

On top of the CI image, `playwright install-deps chromium` added these (more than the minimum: it includes `xvfb` and extra fonts that headless does not use):

```
fonts-freefont-ttf fonts-ipafont-gothic fonts-liberation
fonts-noto-color-emoji fonts-tlwg-loma-otf fonts-unifont fonts-wqy-zenhei
libasound2-data libasound2t64 libfontenc1 libnspr4 libnss3 libxaw7 libxfont2
libxkbfile1 libxmu6 libxmuu1 libxpm4 libxt6t64 x11-xkb-utils xauth
xfonts-cyrillic xfonts-encodings xfonts-scalable xfonts-utils xserver-common
xvfb
```

## Findings for building Proof

- **No app is needed.** The stand-in answers `server_connection` with the test daemon's port and token, plus a few app commands (flavour, version, remotes, the folder picker, event listening).
- **A server starts differently from the Mac's first run.** It opens in a "Home" workspace, so the project is added from the workspace menu, not the first-run card.
- **The board needs Claude installed, not signed in.** The spec says "installed and signed in"; from reading the code, the board's gate is whether the agent is added, which follows from the program being found. Sign-in is asked by Settings › Agents, which the check now opens. A signed-out stand-in was not tried.
- **The stand-in is also asked for usage** (`claude -p --input-format stream-json ...`). It refuses, which only logs `usage probe failed`.
- **A new ticket has no save button.** It saves as you type ("Saved draft") into `hmux.db`, not `store.json`.
- **tmux still outlives the daemon.** hmux's config refuses `tmux kill-server`, so the script ends its own test server by process id.
- **Chromium runs without its sandbox** (Playwright's default). The pages here are hmux's own; Proof on other projects should decide this.
- **A clean build is quick enough:** one run in a newly created VM, with no images or cached dependencies (commit `1b657da5`, before check 3 also opened Settings), built everything and passed twice in under 10 minutes on this Mac. Its log was not kept. The recorded runs above (`db27a42d`) reused cached dependencies.
- **Disk:** the images are 3.3 GB and the build volume about 1.5 GB. The first trial VM grew to 15 GB and, with other work running on the Mac, the disk filled (136 MB free), which corrupted image layers in the VM. `fstrim` inside the VM gave the space back, and the VM was then recreated. Proof's preflight should check free space.

## Choices made

- **Engine.** Docker Desktop did not answer and the old Podman machine would not start. The owner chose a temporary Podman machine, `hmux-proof`; both others were left untouched.
- **Isolation inside the container.** A sentinel `~/.claude/settings.json` and a tmux server named `hmux` stand for the owner's own, and must be unchanged afterwards.
- **Playwright's own Chromium**, because Ubuntu 24.04's `chromium` package is only a snap.
- **The check scripts are the tests** for this ticket; there is no product code to test.

## Left behind

No process, port or tmux server from the trial: each run checks processes and ports inside the container, the container is removed, and the `hmux-proof` machine and its downloaded image were deleted afterwards.

Some files dated during the trial remain in `~/.local/share/containers/podman/machine/`: an SSH key pair (`machine`, `machine.pub`), a `podman.sock` link that points to the deleted `hmux-proof` machine, and Podman's port files (`port-alloc.dat`, `port-alloc.lck`). The key was not deleted: the old machine's connection points at that path.

One thing from the earlier spike (not this trial) is still running on the Mac and was not touched: a tmux server on socket `hmux-proof-spike` (pid 12992). To end it: `kill 12992`.
