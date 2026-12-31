# hmux

## UI and design

Before writing or changing any UI (Angular components, CSS) or drawing a mock or design canvas, read `docs/design/DESIGN.md`. It is the hmux design system: quiet, neutral-first, Geist type, theme tokens from `ui/src/styles.css`.

- Use theme tokens (`var(--text-3)`), never raw hex; the theme lint in `npm test` checks this.
- Accent (`--accent`) is for focus rings and drop targets only, never a resting state.
- Show selection and focus by contrast (fills, dimming), not by outlines.
- Reuse `.hmx-pill`, `.hmx-pop`, `.hmx-tag`, `.mono` before writing new CSS; shared CSS goes in `ui/src/styles.css` (component styles have a ~7 kB budget).
- Mocks use Geist and these tokens, not system-ui.

## Tests

Full test runs queue on this machine (one at a time unless its settings file allows more): start a whole suite as `hmux full-run -- <command>`. `npm test`, `scripts/ticket-checks.sh` and `scripts/ci-local.sh` queue by themselves. Targeted tests don't need it. The number of runs and the checks' build jobs and nice level are per machine: `docs/machine-settings.md`.

Ticket agents: run only the tests for what you changed, then submit. Submitting runs the full checks (`scripts/ticket-checks.sh`), so don't run them yourself first. Targeted tests use the worktree's own `target/`, never `~/Library/Caches/hmux-checks/target`: don't set `CARGO_TARGET_DIR`. After failed checks, rerun what failed, then submit. Do a full run yourself only if the ticket's acceptance criteria or approved plan ask for one.

The checks run the Rust tests with cargo-nextest where it is installed (`scripts/rust-tests.sh`), else with `cargo test`.

The Rust tests that fail get one more run, alone (`scripts/test-retry.sh`). One that then passes doesn't fail the checks: it is listed as FLAKY at the end of the output and in `flaky.log` next to the check build cache. If your change added or touched it, fix it.

Never stop processes by name (`pkill`, `killall`): other tickets' runs would be hit. Stop only processes you started, by process id.

To reproduce a flaky test, repeat that test. Never start busy loops or other artificial load: other tickets share this machine.

`scripts/ticket-checks.sh` runs only the side that changed since the base branch: `ui/` the UI steps, `crates/` and `src-tauri/` the Rust steps, `docs/` neither. Everything else, a file the other side's tests read, and the base branch itself run everything; `--all` forces it, and only `--all` also runs the daemon's tests as the dev and qa flavours. `npm test`, `scripts/ci-local.sh` and CI always run everything. Do a full run (`scripts/ticket-checks.sh --all`) before a push.

Broken-copy tests in Proof use `scripts/proof/test.sh <command>`.

## Worktrees

After merging a branch into master, remove its worktree and branch without asking. A git hook does it on `git merge`; when it says it kept one, or after a merge with conflicts, deal with the reason and run `scripts/clean-worktrees.sh`. Set the hook up in a new clone with `scripts/clean-worktrees.sh --install`.
