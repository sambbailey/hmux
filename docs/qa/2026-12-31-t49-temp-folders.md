# T-49: tests leaving temp folders (2026-12-31)

On 2026-12-30 about 120,000 `.tmp*` folders (9.3 GB) were in `$TMPDIR`, most
of them made by hmux's tests. This note gives what made them, what changed, and
the counts before and after.

## How it was measured

`cargo test -p hmux-core` and `cargo test -p hmux-runtime --lib` ran with
`TMPDIR` set to an empty folder of their own (`/tmp/t49e`, never the real
`$TMPDIR`). Whatever was left there afterwards was made by those tests. Each
leaking module was then run on its own, and each leaking test alone, the same
way.

| Run | Left in the empty TMPDIR |
| --- | --- |
| Before (hmux-core + hmux-runtime lib, part 4 already in) | 107 `.tmp*` folders |
| After the fixes below | 1 `.tmp*` folder (`events.log`, see the last cause) |

By module, before: `api::` 82, `acp_runtime::` 20 to 43 (it varied between
runs), `stop_all` 22, `sim_control` 10, `tmux_recovery` 2, `term_ops` 1, `link`
0 to 2. hmux-core left none once part 4 was in (`Store::save` no longer makes
its folder again).

What the folders held: 33 only `store.json`, 31 `hmux.tmux.conf` and
`store.json`, 21 `data` and `repo`, a few `hmux.tmux.conf` only or `worktrees`
only.

## Causes and fixes

1. **A host that keeps a clone of itself.** A test host that gets a Claude
   runtime gives it `AppAcpSink(h.clone())`, and the runtime is stored in the
   host's own state. The host is then never dropped, and neither are its temp
   folder and tmux server. Same with the session watch thread in
   `stop_all_tests.rs`, which held a clone in a loop that never ended.
   `api/tests.rs` (most of the 82), `stop_all_tests.rs`, `tmux_recovery_tests.rs`.
   Fix: only the host the test made owns the folder (a manual `Clone`; clones
   do not). In `api/tests.rs` the made host removes its folders and stops its
   tmux server when it drops; in `stop_all_tests.rs` and
   `tmux_recovery_tests.rs` clones hold the world or server only weakly, and the
   made host also ends its session watch.
2. **`mem::forget` and `keep()` in `api/tests.rs`.** `host_with_board` and
   `repo_workspace` kept their folders for good. They are now in the host's
   `dirs` and go with it.
3. **A background thread saving while the folder is removed.**
   `TempDir` removes the files, a runtime thread renames a fresh `store.json`
   in, and the last `rmdir` fails because the folder is not empty; `TempDir`
   ignores that. This left the folders holding only `store.json`
   (`acp_runtime::`). Since part 4 a save never makes the folder again
   (`atomic::write_in`), so trying the removal again finishes it:
   `hmux_test_util::GoneDir` / `remove_for_good`, used by the `acp_runtime`,
   `stop_all` and `tmux_recovery` fixtures.
4. **A call still waiting in a thread at the end of a test** keeps a host clone
   (`sim_control`): the made host removes the folder (`remove_for_good`).
   `term_ops::request_over_socket_lists_callers_tabs` keeps its fixture in a
   socket server thread for good: it removes the folder itself.
5. **A ticket worker still starting a ticket** after the test makes the
   worktree root, and with it the test's folder, again (`link` tests,
   `worktrees` only). The link test host's folder now goes only after
   `engine.idle()`.
6. **Static folders.** `eventlog`'s `log_file()` is one folder per test process
   and cannot be dropped (statics never are): one `events.log` folder per
   process that logs. Not fixed here; the per-run folder below takes it away.
7. **Killed runs** leave whatever they had: no Drop runs.

## Per-run temp folder

`scripts/rust-tests.sh` (what `scripts/ticket-checks.sh` runs) now makes
`${TMPDIR:-/tmp}/hmt.<pid>`, exports it as `TMPDIR` for the run, and removes it
on exit, INT, TERM and HUP. Before that it removes `hmt.<pid>` folders whose
process is gone (a killed run's). Nothing else in `$TMPDIR` is touched; the old
leftovers there stay. The name is short because sockets made inside it may have
at most 104 bytes of path.

`hmux-test-util`'s build lock moved from `temp_dir()` to `/tmp`: runs of one
checkout now have different temp folders and must still share it.

## Counts in the real $TMPDIR

`ls -f "$TMPDIR" | grep -cE '^(\.tmp|hmt\.|hmux-test)'`, the old leftovers
included (none were deleted):

| When | Count |
| --- | --- |
| Before `scripts/rust-tests.sh -p hmux-core -p hmux-runtime` (16:53) | 87437 |
| After it (16:56; 3727 tests passed under nextest) | 87437 |
