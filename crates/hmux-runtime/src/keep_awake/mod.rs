//! Whether local agents or this machine's ticket board need the computer to
//! stay awake
//! (see `docs/superpowers/specs/2026-12-27-mac-sleep-prevention-design.md`).
//! [`hold`] asks every [`TICK`] and holds off idle sleep meanwhile.

pub mod hold;

use std::time::Duration;

use hmux_core::status::Status;
use hmux_core::store::AgentKind;

use crate::acp_runtime::{bg_tasks::BgState, AcpRuntime};
use crate::app_state::{lock, AppState, CoreState};
use crate::host::Host;
use crate::{subagents_runtime, teams_runtime};

/// How often to look.
pub const TICK: Duration = Duration::from_secs(5);
/// A usage-limit wait longer than this lets the computer sleep.
pub(crate) const MAX_LIMIT_WAIT_MS: u64 = 5 * 60 * 60 * 1000;
/// A ticket's check waiting for its turn counts this long.
pub(crate) const MAX_TURN_WAIT_MS: u64 = 8 * 60 * 60 * 1000;
/// A background command counts this long: a forgotten dev server must not
/// keep the computer awake for good.
const MAX_BG_MS: u64 = 2 * 60 * 60 * 1000;
/// A question the owner can answer on their iPhone counts this long.
const MAX_ASK_MS: u64 = 8 * 60 * 60 * 1000;
/// Kept awake this long after work ends, to bridge the gap between two tasks.
const RELEASE_AFTER_MS: u64 = 60_000;

/// What one agent is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    /// Running: a turn of its own is going.
    pub status: Status,
    /// Waiting for the usage limit, which lifts then (Unix seconds).
    pub limited_until: Option<u64>,
    /// One of its subagents or teammates is running.
    pub helpers: bool,
    /// When each background command still running started (Unix ms).
    pub bg_started_ms: Vec<u64>,
}

/// Whether this agent's work needs the computer awake.
pub fn is_working(w: &Work, now_ms: u64) -> bool {
    if w.status == Status::Stopped {
        return false;
    }
    let turn = w.status == Status::Running
        && w.limited_until
            .is_none_or(|at| at.saturating_mul(1000) <= now_ms + MAX_LIMIT_WAIT_MS);
    turn || w.helpers
        || w.bg_started_ms
            .iter()
            .any(|&at| now_ms.saturating_sub(at) < MAX_BG_MS)
}

/// Whether any local agent needs the computer awake (never with the setting off).
pub fn any_working(state: &AppState, now_ms: u64) -> bool {
    any_working_in(state, state.acp.get(), now_ms)
}

pub(crate) fn any_working_in(state: &CoreState, acp: Option<&AcpRuntime>, now_ms: u64) -> bool {
    if !lock(&state.settings).keep_awake {
        return false;
    }
    let agents: Vec<(String, AgentKind, Status)> = lock(&state.store)
        .workspaces
        .iter()
        .flat_map(|w| w.agents.iter())
        .map(|a| (a.id.0.clone(), a.kind, a.status))
        .collect();
    // One lock at a time: other threads take some of these together.
    agents.into_iter().any(|(id, kind, stored)| {
        // A chat tab's status is also Running for work counted on its own here.
        let status = match (kind, stored) {
            (AgentKind::Acp, Status::Stopped) => Status::Stopped,
            (AgentKind::Acp, _) if acp.is_some_and(|acp| acp.in_turn(&id)) => Status::Running,
            (AgentKind::Acp, _) => Status::Idle,
            _ => stored,
        };
        let limited_until = lock(&state.limit_waits).get(&id).copied();
        let helpers = subagents_runtime::is_busy(state, &id, now_ms)
            || teams_runtime::has_running(state, &id);
        let bg_started_ms = acp
            .map(|acp| acp.bg_tasks(&id))
            .unwrap_or_default()
            .iter()
            .filter(|t| t.state == BgState::Running)
            .map(|t| t.started_ms)
            .collect();
        let work = Work {
            status,
            limited_until,
            helpers,
            bg_started_ms,
        };
        is_working(&work, now_ms)
    })
}

/// Whether one of the questions asked at these times keeps the computer awake.
pub fn waits(asked_ms: &[u64], now_ms: u64) -> bool {
    asked_ms
        .iter()
        .any(|&at| now_ms.saturating_sub(at) < MAX_ASK_MS)
}

/// The computer has to be awake for the owner's answer to reach it.
fn question_waits<H: Host>(host: &H, now_ms: u64) -> bool {
    if !host.state().phone_alerts.alerting() {
        return false;
    }
    let open = crate::api::open_questions(host, crate::api::NoArgs {}).unwrap_or_default();
    let asked: Vec<u64> = open.iter().map(|q| q.asked_ms).collect();
    waits(&asked, now_ms)
}

/// Whether to keep the computer awake now, by the setting, the agents' work,
/// the work of this machine's ticket board (every workspace's; a remote's
/// board runs in the remote's own engine) and the questions open.
pub fn wanted<H: Host>(host: &H, gate: &mut Gate, now_ms: u64) -> bool {
    let state = host.state();
    let (on, always) = {
        let s = lock(&state.settings);
        (s.keep_awake, s.keep_awake_always)
    };
    decide(on, always, gate, now_ms, || {
        any_working(state, now_ms)
            || host.ticket_engine().is_some_and(|e| e.at_work())
            || question_waits(host, now_ms)
    })
}

fn decide(
    on: bool,
    always: bool,
    gate: &mut Gate,
    now_ms: u64,
    working: impl FnOnce() -> bool,
) -> bool {
    if !on {
        // Turned off: let go at once, not a minute later.
        *gate = Gate::default();
        return false;
    }
    let work = gate.update(working(), now_ms);
    always || work
}

/// Holds on for [`RELEASE_AFTER_MS`] after the last work.
#[derive(Debug, Default)]
pub struct Gate {
    /// When work was last seen, while holding.
    last_work_ms: Option<u64>,
}

impl Gate {
    /// Whether to keep the computer awake now.
    pub fn update(&mut self, working: bool, now_ms: u64) -> bool {
        if working {
            self.last_work_ms = Some(now_ms);
        } else if self
            .last_work_ms
            .is_some_and(|at| now_ms.saturating_sub(at) >= RELEASE_AFTER_MS)
        {
            self.last_work_ms = None;
        }
        self.last_work_ms.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmux_core::paths::Paths;
    use hmux_core::store::Store;
    use hmux_core::tmux::Tmux;

    use crate::notify::{Banner, Notifier};

    const NOW: u64 = 1_800_000_000_000;
    const H: u64 = 3_600_000;

    fn work(status: Status) -> Work {
        Work {
            status,
            limited_until: None,
            helpers: false,
            bg_started_ms: vec![],
        }
    }

    fn limited(ms_away: i64) -> Work {
        Work {
            limited_until: Some((NOW as i64 + ms_away) as u64 / 1000),
            ..work(Status::Running)
        }
    }

    #[test]
    fn only_running_counts_by_itself() {
        assert!(is_working(&work(Status::Running), NOW));
        for s in [
            Status::Idle,
            Status::Done,
            Status::NeedsYou,
            Status::Stopped,
        ] {
            assert!(!is_working(&work(s), NOW), "{s:?}");
        }
    }

    #[test]
    fn a_limit_wait_counts_up_to_five_hours() {
        assert!(is_working(&limited(5 * H as i64), NOW));
        assert!(!is_working(&limited(5 * H as i64 + 1000), NOW));
        assert!(is_working(&limited(-1000), NOW), "reset passed");
    }

    #[test]
    fn helpers_and_recent_background_commands_count_under_an_idle_lead() {
        let helped = Work {
            helpers: true,
            ..work(Status::Idle)
        };
        assert!(is_working(&helped, NOW));
        let bg = |age: u64| Work {
            bg_started_ms: vec![NOW - age],
            ..work(Status::Idle)
        };
        assert!(is_working(&bg(2 * H - 1), NOW));
        assert!(!is_working(&bg(2 * H), NOW));
    }

    #[test]
    fn a_question_counts_for_eight_hours() {
        assert!(!waits(&[], NOW));
        assert!(waits(&[NOW - 8 * H + 1], NOW));
        assert!(!waits(&[NOW - 8 * H], NOW));
        assert!(waits(&[NOW - 9 * H, NOW], NOW), "a newer one");
    }

    #[test]
    fn a_stopped_agent_never_counts() {
        let w = Work {
            status: Status::Stopped,
            limited_until: Some(NOW / 1000 + 60),
            helpers: true,
            bg_started_ms: vec![NOW],
        };
        assert!(!is_working(&w, NOW));
    }

    #[test]
    fn off_lets_go_at_once_and_always_needs_no_work() {
        let mut g = Gate::default();
        assert!(decide(true, false, &mut g, NOW, || true));
        assert!(!decide(false, false, &mut g, NOW + 1, || true));
        assert!(!decide(false, true, &mut g, NOW + 2, || true), "off wins");
        assert!(
            !decide(true, false, &mut g, NOW + 3, || false),
            "no leftover minute"
        );
        assert!(decide(true, true, &mut g, NOW + 4, || false));
        assert!(!decide(true, false, &mut g, NOW + 5, || false));
    }

    #[test]
    fn the_gate_releases_a_minute_after_work_ends() {
        let mut g = Gate::default();
        assert!(!g.update(false, NOW));
        assert!(g.update(true, NOW));
        assert!(g.update(false, NOW + 59_999));
        assert!(g.update(true, NOW + 59_999), "work resumed");
        assert!(g.update(false, NOW + 119_998));
        assert!(!g.update(false, NOW + 119_999));
        assert!(!g.update(false, NOW + 120_500));
    }

    #[test]
    fn the_gate_survives_a_clock_that_moves_back() {
        let mut g = Gate::default();
        g.update(true, NOW);
        assert!(g.update(false, NOW - H));
        assert!(!g.update(false, NOW + 60_000));
    }

    struct NoNotify;
    impl Notifier for NoNotify {
        fn request_permission(&self) {}
        fn notify(&self, _: Banner) {}
    }

    #[test]
    fn any_working_reads_the_agents_and_the_setting() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        paths.ensure().unwrap();
        // No server is started: nothing here runs in tmux.
        let tmux = Tmux::for_tests("hmux-test-keep-awake", paths.tmux_conf.clone()).unwrap();
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let id = store.add_agent(&ws, Some("a"), AgentKind::Shell).unwrap();
        let core = CoreState::new(store, paths, Box::new(NoNotify));
        let state = AppState::new(std::sync::Arc::new(core), tmux);
        let set = |s: Status| lock(&state.store).agent_mut(&id).unwrap().status = s;

        set(Status::Idle);
        assert!(!any_working(&state, NOW));
        set(Status::Running);
        assert!(any_working(&state, NOW));
        lock(&state.limit_waits).insert(id.0.clone(), (NOW + 6 * H) / 1000);
        assert!(!any_working(&state, NOW), "a long limit wait");
        lock(&state.limit_waits).clear();
        lock(&state.settings).keep_awake = false;
        assert!(!any_working(&state, NOW), "turned off");
    }
}
