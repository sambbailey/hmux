# QA report: combined build regression (test/all, 0.3.14), 2026-12-02

## Environment
- Code: worktree `/Users/sambailey/Development/agmen-subclose`, branch `test/all`, commit `7dfefa3` (0.3.14).
- Target: hmux QA (`com.hmux.app.qa`, data dir `~/Library/Application Support/hmux-qa`, tmux socket `hmux-qa`). Prod and Dev were not touched.
- Build: `npm run build:qa`. **The QA driver's `eval`/`text`/`click` were refused by the page's CSP in that build (B-12)**, so I rebuilt the same commit with one extra Tauri config overlay that adds `'unsafe-eval'` to `script-src` (`tauri build --debug --bundles app --features qa --config src-tauri/tauri.qa.conf.json --config <scratch>/qa-csp-overlay.json`). That is the only difference from the build under test. No source was edited.
- How I drove it: `target/debug/hmux-cli qa …` (state, eval, click, select-agent, quit), Tauri `invoke` from `qa eval` for a few actions (acp_prompt, acp_set_config, stop_agent, remove_agent, remove_workspace), System Events scoped to the QA bundle id for the native Remove sheet, `tmux -L hmux-qa`, the relay logs (`acp/<id>/log.jsonl`) and `events.log`. Hang evidence came from `sample <pid>`.
- Claude: Haiku 5.5 (QA Settings → Default model set to Haiku 5.5), trivial prompts. Long turns used "write the integers 1..N" because this Claude Code build refuses `sleep N` in Bash.
- Projects: two throwaway projects `qa-a` (git) and `qa-b` (non-git) in the session scratchpad.

## Results

### 1. Claude tabs run in tmux and survive a quit (14.x)
| Case | Result | Notes |
|---|---|---|
| 14.1 quit mid-turn, turn finishes while closed, reopen | PASS | 1..1500 reply finished while closed; after reopen the transcript had the whole reply once, in order (checked 1500 numbers in sequence); `running → idle (reconnected)`. |
| 14.1 quit mid-turn, reopen while still running → continues live | PASS | 1..4000: reopened at ~1700 numbers, the count grew live (1705 → 2089 → 2465), turn ended normally, text complete once (`running → running (reconnected)`). |
| 14.1 `hmc-` session per Claude tab while closed | PASS | `hmc-<id>` listed for every Claude tab while hmux was closed; relay + adapter + claude kept running. |
| 14.2 permission card survives a quit | PASS | Write card open → quit → reopen: card back, tab Needs you (`needs_you → needs_you (reconnected)`); Yes wrote the file. |
| 14.3 Stop ends the `hmc-` session and its tab dir | PASS | `stop_agent` on a running subagent: session, relay process and `acp/<id>` gone. Close of a subagent tab and Remove of a Claude tab: same. |
| 14.4 auto-close ends the `hmc-` session and dir | PASS | Every tidied subagent: `stop gen N`, `host reports exit 0`, session and dir gone. |
| 14.5 `hmc-` session killed while closed → idle, restarts on a prompt | PASS | Killed mid-turn while closed; reopen: `running → idle (host gone)`, not stuck Running; selecting it started a fresh adapter (`session/load`). |
| 14.6 reconnected lead still spawns subagents | PASS | `mcp token recovered from the host log`; the reconnected lead spawned gamma/delta, eps/zeta, etc. without a restart. |
| 14.7 `hmux-hook mcp` with hmux closed | PASS | `tools/call list_agents` → `"hmux is closed; try again when it is open"`, `isError: true`. |
| 14.8 lead's subagents mid-turn at quit, finish **live** after reopen | PASS | eps/zeta: each report reached the lead exactly once (`got eps`, `got zeta`), then both auto-closed. |
| 14.8 subagents finish **while hmux is closed** | FAIL (B-8, B-9) | Works when the relaunch survives (gamma/delta: one wake each, once). But the relaunch **hangs** in 3 of 5 relaunches with a report owed (B-8), and after force-quitting the hung app those reports are lost (B-9). |
| Reconnect with a running subagent and a leftover chip | FAIL (B-10) | The running subagent is removed and stopped during reconnect. |
| 10.6 kill the adapter → Stopped + Restart | PASS | `adapter exited … crashed true`, "Claude stopped. Restart to continue this conversation." |

### 2. Subagent auto-close
| Case | Result | Notes |
|---|---|---|
| Finished subagent stays ~30 s, then becomes a chip | PASS | Tidied 30.3 s after it finished; it turned into a chip while another subagent was still running. |
| One you are viewing stays | PASS | Viewed for 46 s after it finished; still open. |
| ~15 s after you look away it closes | PASS | Closed 15.6 s after selecting the lead. |
| Reopen a chip, look away → closes again | PASS | Reopened quick2 from its chip, viewed 20 s, looked away; closed 15.4 s later and went back to a chip. |
| Subagents you typed to stay open, also across quit/reopen | PASS | `talk` stayed open for 2+ min and after a quit/reopen; it became a chip only when closed by hand. |
| Lead's run over → chips removed | PASS (O-30) | `removed (lead … finished its run)` for done chips. Exception: a subagent still in its 30 s grace when a **new** run starts tidies into a chip that lingers (O-30), and that state sets off B-10. |

### 3. In-app toasts with sound (13.x)
| Case | Result | Notes |
|---|---|---|
| 13.1/13.3 Claude tab in project B finishes while viewing A → toast + Glass | PASS | "qa-b · Claude Finished — …", `afplay /System/Library/Sounds/Glass.aiff` at the same second; gone after ~6 s. Clicking it switched to qa-b and that tab. |
| 13.2 needs-you toast is amber | PASS | "qa-b · Claude Needs permission: Write", mark `rgb(245,165,36)`, Glass played. |
| 13.4 hmux in background → macOS banner, no toast | PASS | `banner requested … sound=true`, `banner posted`; no toast, no in-app afplay. Banner on screen not checked visually. |
| 13.5 Banners off → nothing | PASS | Foreground and background: `banner suppressed … (banners off)`, no toast, no sound. |
| Play sound off → no sound | PASS | Toast shown, no afplay. |
| 13.6 burst → at most 3 toasts, each gone after 6 s | PASS | 6 alerts in 3 s: never more than 3 visible, oldest dropped, all gone ~6 s after the last. See O-31 (sound burst) and B-11 (double lead "Finished"). |

### 4. Terminal tabs never show a false "Stopped"
| Case | Result | Notes |
|---|---|---|
| New terminal tab, plus 5 created at once | PASS | All `idle` in state and `data-status="idle"` in the UI, no "Stopped" text; still idle 40 s later (periodic check) and after two relaunches. |

### 5. Leads don't get Claude's Workflow tool
| Case | Result | Notes |
|---|---|---|
| "Run 4 agents …" | PASS | 4 × `hmux: spawn_agent`, 4 subagent tabs (agent-one…four), answer "one, two, three, four". No Workflow call and no permission denial. `claude` runs with `--disallowedTools=Agent,Task,Workflow,…`. The lead ran them one after another, not in parallel (O-33). |

### Regression sweep (other QA.md areas)
| Case | Result | Notes |
|---|---|---|
| B-1 control characters in names | PASS (fixed) | `hmux term new $'bad\nname'` → "agent name cannot contain control characters", exit 1. |
| B-2 `read --tail N` | PASS (fixed) | `--tail 3` → exactly 3 lines; `--tail 0` → empty. |
| B-3 200 KB `send` | PASS (fixed) | 200 000 bytes arrived. |
| B-4 idle clients | PASS (fixed) | 5 idle socket clients open; a driver call still answered in 0.09 s. |
| 6.4 persistence across quit/relaunch | PASS | Terminal sessions and Claude tabs survived 10+ relaunches. |
| Settings → Default model (new tabs start on it) | PASS | Haiku 5.5 picked in Settings; new Claude tabs and a Claude Code tab (`modelChoice claude-haiku-5-5`) started on it. |
| Claude tab model/effort/mode pickers | PASS | Disabled before the first message ("Starts with your first message"), then working. |
| Claude Code terminal tab starts | PARTIAL | Starts with the default model; blocked by Claude's trust dialog in a fresh folder (O-22), so hooks and status were not exercised. |
| Remove asks for confirmation | PASS | Native sheet "Cancel / Remove"; Remove ends the session. |
| 7.x, 8.x, 9.x, 10.x (except 10.6), 11.x (except as above), 12.x, effort/usage UI | UNTESTED | Time and quota went to the new features. |

## Bugs

### B-8 Critical: hmux hangs on relaunch when a lead has subagent reports owed (deadlock)
- **Steps:** Claude tab lead → ask it to `spawn_agent` two background subagents (each writes 1..1500 or 1..2500 numbers) → quit hmux right after they start → wait until both finish (their `log.jsonl` has `stopReason`) → open hmux.
- **Expected:** hmux opens; the lead is woken once with each report.
- **Actual:** in 3 of 5 relaunches with a report owed the app froze: window unresponsive, `hmux.sock` refuses connections, `events.log` stops after `wake for 1 finished subagent turn(s)`. Only a force quit gets out (and see B-9).
- **events.log (run 1):**
  ```
  13:29:17.379Z transition afd36bc idle → running (subagents)
  13:29:17.382Z acp a41212b reconnect gen 4
  13:29:17.413Z acp ac562ef live gen 3
  13:29:17.414Z transition ac562ef running → idle (reconnected)
  13:29:17.414Z acp afd36bc wake for 1 finished subagent turn(s)
  <nothing more; 3 min later still silent>
  ```
  Same last line at 13:36:36.124Z and 13:37:05.766Z (two more hangs). Note: `startup complete` is never logged in a hung run; in the good runs the wake comes after it.
- **Evidence (`sample`, both hangs the same):** main thread: `startup → acp_runtime::host::sweep → AcpRuntime::connected → lock(tabs)` (waiting). Another thread: `subagents::deliver_due → deliver_to → send_prompt → hook → refresh_view → hooks_runtime::refresh_app_active → WebviewWindow::is_visible → mpsc recv` (waits for the main thread while holding the tabs lock). `send_prompt` takes `tab: &mut Tab`, so the tabs lock is held when `hook()` calls `refresh_view`, and `is_visible` must run on the main thread, which is waiting for that lock. Samples: `<scratchpad>/hang-sample.txt`, `hang-sample-2.txt`.
- **Frequency:** 3/5 relaunches with an owed report (timing race); 0/12 relaunches without one.
- **Suspected area:** `acp_runtime` `hook()` (`self.0.sink.refresh_view`) called with the tabs lock held; the wake runs while startup's reconnect sweep is still on the main thread.

### B-9 Major: subagent reports owed at a crash are lost
- **Steps:** after a B-8 hang, force quit hmux QA and open it again.
- **Expected:** the owed reports are still delivered once ("saved until its end is handled").
- **Actual:** the lead never got them. Run 1: alpha's report lost (only "got beta"). Run 2: neither eta's nor theta's report arrived. The subagents were then tidied as normal.
- **events.log (run 2, the relaunch that worked):**
  ```
  13:37:21.184Z transition afd36bc running → idle (subagents done)
  13:37:21.184Z acp a6e4ef6 live gen 4
  13:37:36.206Z acp affeb08 tidied (idle, untouched)
  13:37:36.221Z acp affeb08 removed (lead afd36bc finished its run)
  ```
  No `wake` line; the lead's `log.jsonl` has 0 `Subagent "eta" replied` / `"theta"` notes.
- **Frequency:** 2/2. **Suspected area:** the owed-report record is cleared before the wake prompt is actually written to the relay.

### B-10 Major: reconnect stops a still-running subagent when the lead has a leftover chip
- **Steps:** lead spawns background subagent `s1` ("reply hi"); within its 30 s grace, start a new run that spawns `long2` (1..15000 numbers); `s1` tidies into a chip during the new run (O-30). Quit while `long2` is running, then reopen.
- **Expected:** `long2` reconnects, keeps running, reports to the lead.
- **Actual:** during reconnect the lead briefly goes idle, and "lead finished its run" removes the chip **and** `long2`, then stops `long2`. Its work and report are lost.
- **events.log:**
  ```
  13:50:37.127Z transition afd36bc running → idle (reconnected)
  13:50:37.127Z acp a434d2b removed (lead afd36bc finished its run)
  13:50:37.136Z acp a69f552 removed (lead afd36bc finished its run)
  13:50:37.136Z transition afd36bc idle → running (subagents)
  13:50:37.136Z acp a69f552 reconnect gen 3
  13:50:37.145Z acp a69f552 stop gen 3
  ```
  (a69f552 = long2, `running` since 13:49:51.) First sighting at 13:41:32 (slow2 a170ac5) had the same pattern.
- **Frequency:** 2/2 with a leftover chip; 0/2 without one (eps/zeta, long1 survived).
- **Suspected area:** the "lead's run over" chip clean-up runs before the lead's subagents are reconnected (it sees none working).

### B-11 Minor (unconfirmed, 1 sighting): lead shows "Finished" while another wake is owed
- **Steps:** while viewing another project, lead spawns 4 background subagents that each reply "hi".
- **Expected:** one "Finished" for the lead after its last wake (O-25 fix).
- **Actual:** two "qa-a · Claude — Finished — ok" toasts and sounds; the lead went `running → done` with a second wake owed.
- **events.log:**
  ```
  13:46:40.172Z transition afd36bc running → done
  13:46:40.173Z toast requested afd36bc done
  13:46:40.175Z acp afd36bc wake for 2 finished subagent turn(s)
  13:46:41.430Z transition afd36bc running → done
  13:46:41.432Z toast requested afd36bc done
  ```

### B-12 Major (QA tooling): QA driver `eval`, `text` and `click` refused by the CSP
- **Steps:** `npm run build:qa`, open it, `hmux qa eval '1+1'` (also `text '.dev-tag'`, `click …`).
- **Expected:** `2`.
- **Actual:** `hmux: Refused to evaluate a string as JavaScript because 'unsafe-eval' or 'trusted-types-eval' is not an allowed source of script …`, exit 1. `qa-smoke.sh` would fail too. It worked on 2026-11-30; the config hasn't changed since, so a WebKit/macOS update is the likely trigger. `qa_driver::eval_script` uses `(0, eval)(code)`.
- **Frequency:** 3/3. **Workaround:** add `'unsafe-eval'` to `script-src` in the QA overlay only (what this run did).

## Observations
- O-29 `hmux qa new-agent --kind acp` is rejected by the CLI ("--kind must be claude or shell"), though the app's `qa.new_agent` accepts `acp`.
- O-30 A subagent still in its 30 s finish grace when the lead's run ends, if a new run starts before the grace ends, tidies into a chip that stays through the next run (it should have gone with the old run). It sets off B-10.
- O-31 Every subagent finish gets its own toast and Glass sound. A 4-subagent burst made 6 sounds in 3 s, with up to 5 `afplay` playing at once.
- O-32 Settings → Notifications → Play sound still says "With each banner." It now also covers toast sounds.
- O-33 Asked to "run 4 agents in parallel", the lead called `spawn_agent` one at a time (each finished before the next started). That is the model's choice, not hmux.
- O-34 The relay logs `host reports exit 0` when the adapter was killed by a signal; the tab is still marked crashed correctly.
- O-35 The context meter showed 10% mid-turn before a quit and 4% after the reconnect (single sighting).
- Test note: this Claude Code refuses `sleep N` in Bash ("don't chain shorter sleeps"); use long text output for long turns.

## Not tested, and why
- Visual check of macOS banners (Notification Center): only `banner posted` was checked.
- Claude Code terminal-tab hooks and status: stopped by the trust dialog in fresh folders (O-22).
- Teams (12.x), agent folders/worktrees, effort/usage UI, subagent transcript view, Claude tab commands menu, login/logout: no time or quota left after the new features.
- B-8 at 100%: it is a race; the stack traces show the cause.

## Cleanup
- Removed: all tabs I created (6 terminal tabs, 2 CLI terminal tabs, 4 Claude tabs, ~25 subagent tabs and chips, 1 Claude Code tab), projects `qa-a` and `qa-b`, their folders, the `~/.claude/projects` session folders for those two scratch paths, the `/tmp/x200k` file, and the monitor loops (`mon.sh`, `snd.sh`, `toastmon.sh`).
- After cleanup: `tmux -L hmux-qa` has no server, `acp/` is empty, no QA relay or adapter processes. The hmux QA app is quit.
- Left: QA Settings → Default model is Haiku 5.5 (was the default). The QA bundle in `target/debug/bundle/macos/hmux QA.app` is my CSP-overlay build; `npm run build:qa` rebuilds the plain one. Evidence in the session scratchpad: `hang-sample.txt`, `hang-sample-2.txt`, `toast.log`, `snd.log`, `mon.log`, `qa-csp-overlay.json`.

---

## Re-run: fixes on test/all HEAD ff4baed (2026-12-02, 14:28–14:40 UTC)

Fixes under test: a4a2839 (B-8), 40680aa (B-9), 65a48da (B-10), 86bb463 (B-11), 3df3633 (sound burst + Play sound copy), 72f6298 (reports tracked by prompt id), c4e9e38 (stale saved turns), ff4baed (owed-again reports restored under the tabs lock).

Environment: same as above. The plain `npm run build:qa` from ff4baed still refuses the driver's `eval` (B-12 unchanged), so I rebuilt with the same QA-only CSP overlay. Haiku 5.5, trivial prompts, throwaway projects `qa-a` (git) and `qa-b`.

| # | Case | Result | Evidence |
|---|---|---|---|
| 1 | B-8: reopen after a lead's 2 background subagents finished while hmux was closed, 6 relaunches | PASS 6/6 | Every relaunch reachable within 1–2 s, `startup complete` logged each time (in run 1 the first `wake` came 23 ms *before* `startup complete`, the same order that used to hang, and it didn't hang). Reports r1a…r6b: each exactly 1 in the lead's relay log, no duplicates afterwards. |
| 2 | B-9: SIGKILL hmux right after `wake for 1 finished subagent turn(s)` is logged, relaunch | PASS 2/2 | Kill landed 25–60 ms after the wake (`KILLED at 14:32:19.721`, wake 14:32:19.663). The first report had already been written (1 line hmux→lead); the second was still owed and arrived once after relaunch (`wake for 1 …` at 14:32:22.438). Final counts k1a=1 k1b=1, k2a=1 k2b=1. I could not land a kill *between* the wake line and the prompt write (the gap is under the watcher's latency), so the "logged but not written" window was not hit exactly. |
| 3 | B-10: leftover finished chip `s1` + `long2` running at quit, reopen | PASS | `transition ae397ad running → idle (reconnected)` / `idle → running (subagents)` / `a39510b running → running (reconnected)`, no `removed`/`stop` for long2. long2 finished live at 14:34:54, `Subagent "long2" replied` ×1, then the chip `s1` was removed (`ab004d9 removed (lead ae397ad finished its run)`) and long2 tidied 30 s later. |
| 4 | B-11: 4 subagents ("hi"), viewing another project | PASS | `running → idle (turn done, wake owed)` then the second wake, then a single `running → done` + `toast requested ae397ad done` (14:35:20). One lead "Finished" toast. |
| 5 | Sound burst + Play sound copy | PASS | 5 toasts in 3 s → 2 Glass sounds (14:35:17, 14:35:20). Setting now reads "With each banner or in-app toast (once per burst)." |
| 6 | Two subagents reply identical text ("same"), finished while closed, reopen | PASS | Lead got `Subagent "id1" replied: same` and `Subagent "id2" replied: same`, one each, in one `wake for 2 finished subagent turn(s)`. Only the finished-while-closed variant was tested (the replies are too short to still be running at quit). |
| 7 | Smoke 14.x and auto-close | PASS | 14.1 quit mid-turn (1..3000), reopen while running → `running → running (reconnected)`, reply complete and in order; 14.2 permission card back after reopen, No worked; 14.5 `hmc-` killed while closed → `running → idle (host gone)`; 14.7 `hmux-hook mcp` closed → "hmux is closed; try again when it is open"; a running subagent (v2) survived two quit/reopens and reported once; auto-close 30.3 s after finishing (long2), 15 s after looking away (v1: 14:37:14 → 14:37:29). |

### New or still-open observations
- O-30 still present: chips id1/id2, from a run that had already ended, stayed as chips through the next run (v1/v2) and were removed only when that run ended. It no longer sets off B-10.
- O-36 (single sighting) `stop_agent` on an old Claude tab, after which the UI showed that tab (its project became current after I removed my projects), started its adapter again (`acp abece5d start gen 4`), while the tab stayed `stopped` in state. At quit it left a live `hmc-abece5d`. I killed that session by hand.
- O-37 (unconfirmed) Right after `hmux qa add-project`, clicking `button.new` created the tab in the previously shown project (hmux-qa-proj), not the new one. I removed that tab at once.

### Re-run cleanup
I removed both projects and all their tabs and subagents, the monitor loops, the scratch folders and their `~/.claude/projects` session folders. I also killed `hmc-abece5d` (O-36). The QA app is quit, the `hmux-qa` tmux server has no sessions, and there are no QA relay or adapter processes. Left: `acp/abece5d` (old tab's log dir; the next launch treats it as host gone), Settings → Default model Haiku 5.5, and the CSP-overlay QA bundle in `target/debug`.
