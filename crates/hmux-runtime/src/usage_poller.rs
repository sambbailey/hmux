//! Background `get_usage` polling (see `docs/superpowers/specs/2026-11-29-hmux-live-usage-design.md`).
//!
//! [`Poller::tick`] is the whole policy loop body: it decides whether a poll
//! is due ([`hmux_core::usage_policy`]), runs the injected probe, applies the
//! result through [`handle_usage`] and tracks backoff. The thread in
//! [`start`] just calls it once a second. Tests inject the probe and clock.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::host::Host;
use hmux_core::usage::{Usage, UsageSource};
use hmux_core::usage_desktop::read_desktop_usage;
use hmux_core::usage_policy::{self, PollInputs};
use hmux_core::usage_probe::{run_probe_logged, ProbeConfig, ProbeOutcome};
use serde::Serialize;

use crate::account_watch::{self, AccountWatch};
use crate::agent_limits::{self, AgentLimits};
use crate::api::misc::account_seen;
use crate::app_state::{lock, now_ms, CoreState};
use crate::eventlog;
use crate::hooks_runtime::{handle_usage, AppSink, EventSink};

/// Poll state the UI shows ("next check in 4m").
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageStatusDto {
    /// Epoch ms of the next poll if nothing changes.
    pub next_check_ms: Option<u64>,
    /// The last poll failed and we are waiting before retrying.
    pub backing_off: bool,
}

#[derive(Default)]
struct PollerState {
    last_poll_ms: Option<u64>,
    in_flight: bool,
    failures: u32,
    backoff_until_ms: Option<u64>,
    card_open: bool,
    force: bool,
    /// Org of the first desktop sample used; later samples must match.
    desktop_org: Option<String>,
}

pub struct Poller {
    core: Arc<CoreState>,
    st: Mutex<PollerState>,
    /// Claude Desktop's `plan-usage-history.json`, the fallback when a probe fails.
    desktop_path: Option<PathBuf>,
    /// The Codex and Grok Build accounts.
    pub limits: AgentLimits,
    /// Floor between automatic checks (dev and QA builds; 0: none).
    min_interval_ms: u64,
}

/// One probe: given the probe start time (ms, stamped as `observed_ms`).
pub type ProbeFn<'a> = &'a dyn Fn(u64) -> anyhow::Result<ProbeOutcome>;

impl Poller {
    pub fn new(core: Arc<CoreState>) -> Poller {
        Poller {
            core,
            st: Mutex::new(PollerState::default()),
            desktop_path: None,
            limits: AgentLimits::default(),
            min_interval_ms: 0,
        }
    }

    /// Use Claude Desktop's usage file as a fallback when the probe fails.
    pub fn with_desktop_path(mut self, path: PathBuf) -> Poller {
        self.desktop_path = Some(path);
        self
    }

    /// Never check automatically more often than this
    /// ([`hmux_core::flavor::Flavor::usage_min_interval_ms`]).
    pub fn with_min_interval(mut self, ms: u64) -> Poller {
        self.min_interval_ms = ms;
        self
    }

    /// The desktop file's newest fresh sample, pinning its org on first use.
    fn desktop_fallback(&self, now_ms: u64) -> Option<Usage> {
        let path = self.desktop_path.as_ref()?;
        let org = lock(&self.st).desktop_org.clone();
        let read = read_desktop_usage(path, now_ms, self.core.usage().as_ref(), org.as_deref())?;
        if org.is_none() {
            lock(&self.st).desktop_org = read.org;
        }
        Some(read.usage)
    }

    /// The usage card opened/closed: an open card counts as foreground.
    pub fn set_card_open(&self, open: bool) {
        lock(&self.st).card_open = open;
    }

    pub fn card_open(&self) -> bool {
        lock(&self.st).card_open
    }

    /// Manual ↻ Refresh. `Err("next check in Ns")` inside the 30 s floor or
    /// during backoff; `Err` while a poll is running.
    pub fn request_refresh(&self, now_ms: u64) -> Result<(), String> {
        let mut st = lock(&self.st);
        if st.in_flight {
            return Err("a check is already running".to_string());
        }
        let floor_left = match st.last_poll_ms {
            Some(t) if !usage_policy::manual_refresh_allowed(now_ms, Some(t)) => {
                usage_policy::MANUAL_FLOOR_MS - now_ms.saturating_sub(t)
            }
            _ => 0,
        };
        let backoff_left = st.backoff_until_ms.map_or(0, |b| b.saturating_sub(now_ms));
        let left = floor_left.max(backoff_left);
        if left > 0 {
            return Err(format!("next check in {}s", left.div_ceil(1000)));
        }
        st.force = true;
        Ok(())
    }

    /// The Claude account changed: check the new one's usage at once.
    pub fn account_changed(&self) {
        let mut st = lock(&self.st);
        st.force = true;
        st.failures = 0;
        st.backoff_until_ms = None;
        st.desktop_org = None;
    }

    pub fn status(&self, now_ms: u64) -> UsageStatusDto {
        let st = lock(&self.st);
        let i = self.inputs(now_ms, &st);
        UsageStatusDto {
            next_check_ms: Some(usage_policy::next_check_ms(&i)),
            backing_off: i.backoff_until_ms.is_some_and(|b| b > now_ms),
        }
    }

    /// Run one policy step; polls (synchronously) when due or forced.
    pub fn tick(&self, now_ms: u64, probe: ProbeFn, sink: &mut impl EventSink) {
        {
            let mut st = lock(&self.st);
            if st.in_flight || !self.core.settings().usage_meter {
                return;
            }
            let due = st.force || usage_policy::is_due(&self.inputs(now_ms, &st));
            if !due {
                return;
            }
            st.force = false;
            st.in_flight = true;
            st.last_poll_ms = Some(now_ms);
        }
        // `now_ms` is the probe start: a statusLine push that lands while the
        // probe runs is newer than its result and wins in `apply_usage`.
        let outcome = probe(now_ms);
        let usage = {
            let mut st = lock(&self.st);
            st.in_flight = false;
            let (retry_after, why) = match &outcome {
                Ok(ProbeOutcome::Usage(_)) => (None, String::new()),
                Ok(ProbeOutcome::RateLimited { retry_after_secs }) => {
                    (Some(*retry_after_secs), "rate limited".to_string())
                }
                Ok(ProbeOutcome::Unavailable) => (Some(None), "unavailable".to_string()),
                Err(e) => (Some(None), format!("failed: {e:#}")),
            };
            match retry_after {
                None => {
                    st.failures = 0;
                    st.backoff_until_ms = None;
                }
                Some(ra) => {
                    st.failures = st.failures.saturating_add(1);
                    let secs = usage_policy::backoff_delay_secs(st.failures, ra);
                    st.backoff_until_ms = Some(now_ms + secs * 1000);
                    eventlog::log(format!(
                        "usage probe {why}; failure {} in a row, retry in {secs}s",
                        st.failures
                    ));
                }
            }
            match outcome {
                Ok(ProbeOutcome::Usage(u)) => Some(u),
                _ => None,
            }
        };
        // Last resort: the probe failed, so try Claude Desktop's file.
        let usage = usage.or_else(|| self.desktop_fallback(now_ms));
        if let Some(u) = usage {
            handle_usage(&self.core, u, sink);
        }
        sink.usage_status(&self.status(now_ms));
    }

    fn inputs(&self, now_ms: u64, st: &PollerState) -> PollInputs {
        let settings = self.core.settings();
        let usage = self.core.usage();
        let last_push_ms = usage
            .as_ref()
            .filter(|u| u.source == UsageSource::Statusline)
            .map(|u| u.observed_ms);
        // A window whose reset time passed since we last polled: refresh now,
        // once (after that poll `last_poll_ms` is past the reset).
        let window_reset = usage.as_ref().is_some_and(|u| {
            [&u.five_hour, &u.seven_day]
                .into_iter()
                .flatten()
                .filter_map(|w| w.resets_at)
                .map(|r| r * 1000)
                .any(|r| r <= now_ms && st.last_poll_ms.is_none_or(|p| p < r))
        });
        // A held-back build is restarted often: the saved reading counts as its
        // last check, or every restart would ask again.
        let saved_ms = usage
            .as_ref()
            .filter(|u| self.min_interval_ms > 0 && u.source == UsageSource::ClaudeCode)
            .map(|u| u.observed_ms);
        PollInputs {
            now_ms,
            last_push_ms,
            last_poll_ms: st.last_poll_ms.or(saved_ms),
            foreground: lock(&self.core.view).app_active || st.card_open,
            interval_min: settings.usage_poll_mins,
            min_interval_ms: self.min_interval_ms,
            background_enabled: settings.usage_background,
            backoff_until_ms: st.backoff_until_ms,
            window_reset,
            in_flight: st.in_flight,
        }
    }
}

/// Ask Codex and Grok Build what their accounts have left, on a thread of its
/// own: a slow answer must not hold up Claude's.
fn start_agent_limits<H: Host>(app: H, poller: Arc<Poller>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        let core = &poller.core;
        if !core.settings().usage_meter {
            continue;
        }
        let card_open = poller.card_open();
        let active = lock(&core.view).app_active;
        let wanted = |agent: &str| card_open || active && core.has_acp_agent(agent);
        let sink = &mut AppSink(app.clone());
        poller
            .limits
            .tick(now_ms(), wanted, &agent_limits::probe, sink);
    });
}

/// Spawn the polling threads: one policy step per second.
pub fn start<H: Host>(app: H, poller: Arc<Poller>) {
    start_agent_limits(app.clone(), poller.clone());
    let data_dir = app.state().paths.data_dir.clone();
    let core = app.state().core.clone();
    let mut accounts = account_watch::default_config().map(|c| AccountWatch::new(c, &data_dir));
    let mut new_account = None;
    let host = app.clone();
    let mut look_for_account = move || {
        if let Some(who) = accounts.as_mut().and_then(AccountWatch::check) {
            new_account = Some(who);
        }
        if new_account.as_ref().is_some_and(|w| account_seen(&host, w)) {
            new_account = None;
        }
        // Not before the old account's usage is dropped, or it would count as the new one's.
        if new_account.is_none() {
            let account = accounts.as_ref().and_then(AccountWatch::account);
            host.state().core.set_usage_account(account);
        }
    };
    // Before the UI's first login check, which would take a switch made while hmux
    // was closed for the account it already knew.
    look_for_account();
    std::thread::spawn(move || {
        let mut cfg = ProbeConfig::new(&data_dir);
        if let Some(bin) = std::env::var_os("HMUX_USAGE_CLAUDE_BIN").filter(|b| !b.is_empty()) {
            cfg.claude_bin = bin.into(); // tests / dev: a fake claude
        }
        let probe = move |started: u64| run_probe_logged(&cfg, || started, &|l| eventlog::log(l));
        let mut ticks = 0u32;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            // Before the poll: a new account's reading must not merge into the old one's.
            look_for_account();
            poller.tick(now_ms(), &probe, &mut AppSink(app.clone()));
            ticks += 1;
            if ticks.is_multiple_of(60) {
                core.usage_heartbeat(now_ms());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use hmux_core::paths::Paths;
    use hmux_core::store::Store;
    use hmux_core::usage::{Usage, UsageSource, UsageWindow};

    use super::*;
    use crate::dto::UsageDto;
    use crate::notify::{Banner, Notifier};

    const MIN: u64 = 60_000;
    const T0: u64 = 1_000 * MIN;

    struct NoNotifier;
    impl Notifier for NoNotifier {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    #[derive(Default)]
    struct Rec {
        usage: Vec<UsageDto>,
        status: Vec<UsageStatusDto>,
    }
    impl EventSink for Rec {
        fn agent_status(&mut self, _: &str, _: hmux_core::status::Status, _: bool) {}
        fn usage_changed(&mut self, u: &UsageDto) {
            self.usage.push(u.clone());
        }
        fn usage_status(&mut self, s: &UsageStatusDto) {
            self.status.push(s.clone());
        }
    }

    fn setup(active: bool) -> (tempfile::TempDir, Arc<CoreState>, Poller) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let store = Store::load(&paths.store).unwrap();
        let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotifier)));
        core.view.lock().unwrap().app_active = active;
        let p = Poller::new(core.clone());
        (dir, core, p)
    }

    fn usage(observed_ms: u64, pct: f64, source: UsageSource, resets_at: u64) -> Usage {
        Usage {
            five_hour: Some(UsageWindow {
                pct,
                resets_at: Some(resets_at),
            }),
            seven_day: None,
            observed_ms,
            source,
        }
    }

    fn far() -> u64 {
        4_000_000_000
    }

    fn ok(pct: f64) -> impl Fn(u64) -> anyhow::Result<ProbeOutcome> {
        ok_at(pct, far())
    }

    fn ok_at(pct: f64, resets_at: u64) -> impl Fn(u64) -> anyhow::Result<ProbeOutcome> {
        move |t| {
            Ok(ProbeOutcome::Usage(usage(
                t,
                pct,
                UsageSource::ClaudeCode,
                resets_at,
            )))
        }
    }

    #[test]
    fn success_emits_usage_changed_with_claude_code_source() {
        let (_d, core, p) = setup(true);
        let mut sink = Rec::default();
        p.tick(T0, &ok(33.0), &mut sink);
        assert_eq!(sink.usage.len(), 1);
        assert_eq!(sink.usage[0].five_hour.as_ref().unwrap().pct, 33.0);
        assert_eq!(core.usage().unwrap().source, UsageSource::ClaudeCode);
        assert_eq!(core.usage().unwrap().observed_ms, T0);
        assert!(!sink.status.is_empty(), "status emitted after a poll");
        assert!(!sink.status.last().unwrap().backing_off);
    }

    /// A second account, read right after the first one hit its limit.
    #[test]
    fn account_change_drops_the_old_limit_and_polls_at_once() {
        let (_d, core, p) = setup(true);
        let (old, new) = (T0 / 1000 + 9_000, T0 / 1000 + 5_000);
        let mut sink = Rec::default();
        p.tick(T0, &ok_at(100.0, old), &mut sink);
        assert_eq!(core.limited_until(T0), Some(old));

        core.forget_account(T0 + 1_000);
        p.account_changed();
        assert_eq!(core.limited_until(T0 + 1_000), None);
        assert_eq!(hmux_core::usage::load(&core.paths.usage), None);

        p.tick(T0 + 2_000, &ok_at(3.0, new), &mut sink);
        let five = core.usage().unwrap().five_hour.unwrap();
        assert_eq!((five.pct, five.resets_at), (3.0, Some(new)));
        assert_eq!(core.limited_until(T0 + 2_000), None);
    }

    /// A terminal tab still shows the old account's numbers until its next reply.
    #[test]
    fn old_account_readings_are_ignored_after_a_change() {
        let (_d, core, _p) = setup(true);
        let old = T0 / 1000 + 9_000;
        let seen = |t, source| usage(t, 100.0, source, old);
        core.apply_usage(seen(T0, UsageSource::ClaudeCode));
        core.forget_account(T0 + 1_000);
        // A check that began before the change.
        assert!(!core.apply_usage(seen(T0 + 500, UsageSource::ClaudeCode)));
        assert!(!core.apply_usage(seen(T0 + 5_000, UsageSource::Statusline)));
        assert!(!core.apply_usage(seen(T0 + 6_000, UsageSource::Desktop)));
        assert_eq!(core.limited_until(T0 + 6_000), None);
        // Claude Code itself names those windows: it is the same account again.
        assert!(core.apply_usage(seen(T0 + 7_000, UsageSource::ClaudeCode)));
        assert!(core.apply_usage(seen(T0 + 8_000, UsageSource::Statusline)));
    }

    #[test]
    fn logout_then_login_still_ignores_the_old_account() {
        let (_d, core, _p) = setup(true);
        let old = T0 / 1000 + 9_000;
        core.apply_usage(usage(T0, 100.0, UsageSource::ClaudeCode, old));
        core.forget_account(T0 + 1_000);
        core.forget_account(T0 + 2_000);
        assert!(!core.apply_usage(usage(T0 + 5_000, 100.0, UsageSource::Statusline, old)));
    }

    #[test]
    fn poll_result_never_beats_newer_push() {
        let (_d, core, p) = setup(true);
        let mut sink = Rec::default();
        let probe = |t: u64| {
            // A statusLine push lands while the probe is running.
            core.apply_usage(usage(t + 500, 50.0, UsageSource::Statusline, far()));
            Ok(ProbeOutcome::Usage(usage(
                t,
                10.0,
                UsageSource::ClaudeCode,
                far(),
            )))
        };
        p.tick(T0, &probe, &mut sink);
        let cur = core.usage().unwrap();
        assert_eq!(
            (cur.source, cur.five_hour.unwrap().pct),
            (UsageSource::Statusline, 50.0)
        );
    }

    #[test]
    fn failure_sets_backoff_and_status() {
        let (_d, _core, p) = setup(true);
        let mut sink = Rec::default();
        let calls = Cell::new(0);
        let bad = |_t: u64| {
            calls.set(calls.get() + 1);
            Ok(ProbeOutcome::Unavailable)
        };
        p.tick(T0, &bad, &mut sink);
        assert_eq!(calls.get(), 1);
        let s = sink.status.last().unwrap();
        assert!(s.backing_off);
        assert_eq!(s.next_check_ms, Some(T0 + 2 * MIN));
        // Inside backoff: no probe, even after the 1-minute interval.
        p.tick(T0 + 90_000, &bad, &mut sink);
        assert_eq!(calls.get(), 1);
        // Second failure doubles it.
        p.tick(T0 + 2 * MIN, &bad, &mut sink);
        assert_eq!(calls.get(), 2);
        assert_eq!(
            p.status(T0 + 2 * MIN).next_check_ms,
            Some(T0 + 2 * MIN + 4 * MIN)
        );
        // Errors back off too; rate limit honours retry-after.
        let err = |_t: u64| Err(anyhow::anyhow!("boom"));
        p.tick(T0 + 6 * MIN, &err, &mut sink);
        assert_eq!(
            p.status(T0 + 6 * MIN).next_check_ms,
            Some(T0 + 6 * MIN + 8 * MIN)
        );
        let rl = |_t: u64| {
            Ok(ProbeOutcome::RateLimited {
                retry_after_secs: Some(3600),
            })
        };
        p.tick(T0 + 14 * MIN, &rl, &mut sink);
        assert_eq!(
            p.status(T0 + 14 * MIN).next_check_ms,
            Some(T0 + 14 * MIN + 60 * MIN)
        );
    }

    fn desktop_file(dir: &tempfile::TempDir, t: u64, org: &str, fh: u32) -> std::path::PathBuf {
        let p = dir.path().join("plan-usage-history.json");
        std::fs::write(
            &p,
            format!(
                r#"{{"version":2,"samples":[{{"t":{t},"org":"{org}","u":{{"fh":{fh},"sd":44}}}}]}}"#
            ),
        )
        .unwrap();
        p
    }

    #[test]
    fn desktop_file_fills_in_when_the_probe_fails() {
        let (d, core, p) = setup(true);
        let p = p.with_desktop_path(desktop_file(&d, T0 - MIN, "o1", 21));
        let mut sink = Rec::default();
        p.tick(T0, &|_| Ok(ProbeOutcome::Unavailable), &mut sink);
        let cur = core.usage().unwrap();
        assert_eq!(
            (cur.source, cur.five_hour.unwrap().pct),
            (UsageSource::Desktop, 21.0)
        );
        assert_eq!(sink.usage.len(), 1);
        assert!(
            sink.status.last().unwrap().backing_off,
            "the failed probe still backs off"
        );
    }

    #[test]
    fn desktop_file_is_not_read_when_the_probe_succeeds() {
        let (d, core, p) = setup(true);
        let p = p.with_desktop_path(desktop_file(&d, T0 - MIN, "o1", 21));
        let mut sink = Rec::default();
        p.tick(T0, &ok(5.0), &mut sink);
        assert_eq!(core.usage().unwrap().source, UsageSource::ClaudeCode);
    }

    #[test]
    fn desktop_org_is_pinned_to_the_first_one_seen() {
        let (d, core, p) = setup(true);
        let path = desktop_file(&d, T0 - 2 * MIN, "o1", 21);
        let p = p.with_desktop_path(path);
        let mut sink = Rec::default();
        let bad = |_: u64| Ok(ProbeOutcome::Unavailable);
        p.tick(T0, &bad, &mut sink);
        // Another org's newer sample must not replace it.
        desktop_file(&d, T0 + 100_000, "o2", 99);
        p.tick(T0 + 2 * MIN, &bad, &mut sink);
        assert_eq!(core.usage().unwrap().five_hour.unwrap().pct, 21.0);
    }

    #[test]
    fn meter_off_means_no_polling_at_all() {
        let (_d, core, p) = setup(true);
        let mut s = core.settings();
        s.usage_meter = false;
        *crate::app_state::lock(&core.settings) = s;
        let mut sink = Rec::default();
        let calls = Cell::new(0);
        let probe = |_t: u64| {
            calls.set(calls.get() + 1);
            Ok(ProbeOutcome::Unavailable)
        };
        p.tick(T0, &probe, &mut sink);
        p.set_card_open(true);
        p.tick(T0 + 10 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 0);
        // Turned back on: polls again.
        let mut s = core.settings();
        s.usage_meter = true;
        *crate::app_state::lock(&core.settings) = s;
        p.tick(T0 + 11 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn success_clears_backoff() {
        let (_d, _core, p) = setup(true);
        let mut sink = Rec::default();
        p.tick(T0, &|_| Ok(ProbeOutcome::Unavailable), &mut sink);
        p.tick(T0 + 2 * MIN, &ok(5.0), &mut sink);
        assert!(!p.status(T0 + 2 * MIN).backing_off);
        assert_eq!(p.status(T0 + 2 * MIN).next_check_ms, Some(T0 + 3 * MIN));
    }

    #[test]
    fn min_interval_holds_back_checks_and_survives_a_restart() {
        let (_d, core, p) = setup(true);
        let p = p.with_min_interval(30 * MIN);
        let mut sink = Rec::default();
        let calls = Cell::new(0);
        let probe = |t: u64| {
            calls.set(calls.get() + 1);
            ok(2.0)(t)
        };
        p.tick(T0, &probe, &mut sink);
        p.tick(T0 + 29 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 1);
        // Refresh still checks at once.
        assert_eq!(p.request_refresh(T0 + 29 * MIN), Ok(()));
        p.tick(T0 + 29 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 2);
        // Restarted: the saved reading counts as the last check.
        let p = Poller::new(core.clone()).with_min_interval(30 * MIN);
        p.tick(T0 + 58 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 2);
        p.tick(T0 + 59 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 3);
        // Prod (no floor) checks as soon as it starts.
        Poller::new(core).tick(T0 + 59 * MIN + 1_000, &probe, &mut sink);
        assert_eq!(calls.get(), 4);
    }

    #[test]
    fn manual_refresh_inside_floor_is_rejected() {
        let (_d, _core, p) = setup(true);
        let mut sink = Rec::default();
        p.tick(T0, &ok(1.0), &mut sink);
        assert_eq!(
            p.request_refresh(T0 + 10_000),
            Err("next check in 20s".to_string())
        );
        assert_eq!(p.request_refresh(T0 + 30_000), Ok(()));
        // The forced poll runs on the next tick, before the 60 s interval.
        let calls = Cell::new(0);
        let probe = |t: u64| {
            calls.set(calls.get() + 1);
            Ok(ProbeOutcome::Usage(usage(
                t,
                2.0,
                UsageSource::ClaudeCode,
                far(),
            )))
        };
        p.tick(T0 + 31_000, &probe, &mut sink);
        assert_eq!(calls.get(), 1);
        p.tick(T0 + 32_000, &probe, &mut sink);
        assert_eq!(calls.get(), 1, "force is consumed");
    }

    #[test]
    fn manual_refresh_during_backoff_is_rejected() {
        let (_d, _core, p) = setup(true);
        let mut sink = Rec::default();
        p.tick(T0, &|_| Ok(ProbeOutcome::Unavailable), &mut sink);
        assert_eq!(
            p.request_refresh(T0 + 45_000),
            Err("next check in 75s".to_string())
        );
    }

    #[test]
    fn background_toggle_off_stops_background_polls() {
        let (_d, core, p) = setup(false);
        let mut sink = Rec::default();
        let calls = Cell::new(0);
        let probe = |t: u64| {
            calls.set(calls.get() + 1);
            Ok(ProbeOutcome::Usage(usage(
                t,
                2.0,
                UsageSource::ClaudeCode,
                far(),
            )))
        };
        // Background, setting on: every 5 min.
        p.tick(T0, &probe, &mut sink);
        p.tick(T0 + 4 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 1);
        p.tick(T0 + 5 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 2);
        // Setting off: never in the background…
        let mut s = core.settings();
        s.usage_background = false;
        *crate::app_state::lock(&core.settings) = s;
        p.tick(T0 + 20 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 2);
        // …but an open card is foreground.
        p.set_card_open(true);
        p.tick(T0 + 20 * MIN, &probe, &mut sink);
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn reset_triggers_one_poll_not_a_loop() {
        let (_d, core, p) = setup(true);
        let mut sink = Rec::default();
        p.tick(T0 - 20_000, &ok_at(10.0, (T0 - 10_000) / 1000), &mut sink);
        // A window reset 10 s ago; a push landed 5 s ago. Poll (20 s ago) and
        // push are both inside the 60 s interval: only the reset makes it due.
        core.apply_usage(usage(
            T0 - 5_000,
            80.0,
            UsageSource::Statusline,
            (T0 - 10_000) / 1000,
        ));
        let calls = Cell::new(0);
        let probe = |t: u64| {
            calls.set(calls.get() + 1);
            // Still reports the old window: the reset is not visible yet.
            Ok(ProbeOutcome::Usage(usage(
                t,
                80.0,
                UsageSource::ClaudeCode,
                (T0 - 10_000) / 1000,
            )))
        };
        p.tick(T0, &probe, &mut sink);
        assert_eq!(calls.get(), 1, "reset → poll now");
        for s in 1..=30 {
            p.tick(T0 + s * 1_000, &probe, &mut sink);
        }
        assert_eq!(calls.get(), 1, "no loop: one poll per reset");
    }
}
