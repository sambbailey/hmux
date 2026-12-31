# Machine settings

One small file per machine, shared by every checkout and worktree:
`~/.config/hmux/machine.conf`, on macOS and Linux. It is read, never run, and
nothing needs it: without it every setting has the default below.

```
# ~/.config/hmux/machine.conf
HMUX_CHECKS_DAY_JOBS=4
HMUX_CHECKS_DAY_NICE=15
HMUX_CHECKS_NIGHT_JOBS=6
HMUX_CHECKS_NIGHT_NICE=5
HMUX_CHECKS_NIGHT_START=23:00
HMUX_CHECKS_NIGHT_END=07:00
HMUX_FULL_RUNS=1
```

| key | default | valid | meaning |
| --- | --- | --- | --- |
| `HMUX_CHECKS_DAY_JOBS` | 4 | 1 to 64 | build jobs of `scripts/ticket-checks.sh` outside the window |
| `HMUX_CHECKS_DAY_NICE` | 15 | 0 to 19 | its nice level outside the window |
| `HMUX_CHECKS_NIGHT_JOBS` | 6 | 1 to 64 | build jobs inside the window |
| `HMUX_CHECKS_NIGHT_NICE` | 5 | 0 to 19 | nice level inside the window |
| `HMUX_CHECKS_NIGHT_START` | none | `HH:MM` | first minute of the window |
| `HMUX_CHECKS_NIGHT_END` | none | `HH:MM` | first minute after it |
| `HMUX_FULL_RUNS` | 1 | 1 to 8 | full test runs that may go at once |

- `KEY=value` lines. Spaces around the key and the value are ignored, a line
  starting with `#` is a comment, and the last line for a key wins.
- An environment variable of the same name wins over the file, for one run:
  `HMUX_CHECKS_DAY_JOBS=8 scripts/ticket-checks.sh`.
- A value that is not valid falls back to the default, with a printed note. It
  never fails a run.
- There is a night window only with a start and an end that differ. It may cross
  midnight (23:00 to 07:00). The checks pick their limits when their turn
  starts, so a run that began at night finishes as it began. They print what
  they picked.
- `$HMUX_MACHINE_CONF` names another file.

## More than one full run at once

`HMUX_FULL_RUNS=2` lets two full runs (`hmux full-run`, the board's checks,
`npm test`, `scripts/ci-local.sh`) go at the same time. Before raising it:

- **Disk:** each slot after the first builds in its own folder (`target-2` next
  to `~/Library/Caches/hmux-checks/target`) or container volume, about 20 GB each.
- **Every hmux on the machine must be up to date** (apps, daemons and the `hmux`
  command). An older one only knows slot 1, and would queue behind it.

## cargo-nextest

Optional. Where `cargo nextest --version` works, the checks run the Rust tests
with it (`scripts/rust-tests.sh`), which is faster; version 0.9.155 was
measured (`docs/qa/2026-12-30-t46-timings.md`). To install it, download the
binary archive for your system and its `.sha256` file from the GitHub release
`cargo-nextest-0.9.155` of `nextest-rs/nextest`, check it
(`shasum -a 256 -c <file>.sha256`), and unpack `cargo-nextest` into
`~/.cargo/bin`. Deleting `~/.cargo/bin/cargo-nextest` goes back to `cargo test`.

