//! Pending Allow/Deny requests from a chat tab's asking board tools. A tool
//! call `open`s a request and blocks in `wait` until the owner responds, the
//! wait times out, or the tab's turn is stopped (`cancel_agent`). In memory
//! only: nothing survives a restart, so a stale request can never be allowed.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use super::engine::lock;
use super::TicketState;

#[derive(Debug, Clone, PartialEq)]
pub enum ConfirmAction {
    Start,
    Resume {
        note: Option<String>,
    },
    Move {
        to: TicketState,
    },
    SendBack {
        notes: String,
    },
    Approve,
    Reset,
    Delete,
    /// Something done to a schedule, not to a ticket. `kind` is `create`,
    /// `update`, `run` or `delete`; `detail` is what the owner reads first.
    Schedule {
        kind: &'static str,
        detail: String,
    },
}

impl ConfirmAction {
    /// For "The user denied {verb} T-n".
    pub fn verb(&self) -> &'static str {
        match self {
            ConfirmAction::Start => "starting",
            ConfirmAction::Resume { .. } => "resuming",
            ConfirmAction::Move { .. } => "moving",
            ConfirmAction::SendBack { .. } => "sending back",
            ConfirmAction::Approve => "approving",
            ConfirmAction::Reset => "resetting",
            ConfirmAction::Delete => "deleting",
            ConfirmAction::Schedule { kind, .. } => match *kind {
                "create" => "adding",
                "update" => "changing",
                "run" => "running",
                _ => "deleting",
            },
        }
    }

    /// Wire name for the UI.
    pub fn kind(&self) -> &'static str {
        match self {
            ConfirmAction::Start => "start",
            ConfirmAction::Resume { .. } => "resume",
            ConfirmAction::Move { .. } => "move",
            ConfirmAction::SendBack { .. } => "send_back",
            ConfirmAction::Approve => "approve",
            ConfirmAction::Reset => "reset",
            ConfirmAction::Delete => "delete",
            ConfirmAction::Schedule { kind, .. } => kind,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfirmRequest {
    pub id: u64,
    pub agent_id: String,
    pub project: String,
    pub ticket_id: u32,
    /// `T-18.1` for a sub-task.
    pub ticket_label: String,
    pub ticket_title: String,
    pub action: ConfirmAction,
    pub expires_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny,
    TimedOut,
    Cancelled,
}

#[derive(Default)]
struct State {
    next: u64,
    open: BTreeMap<u64, (ConfirmRequest, Option<Decision>)>,
}

#[derive(Default)]
pub struct Confirms {
    state: Mutex<State>,
    cv: Condvar,
}

impl Confirms {
    /// Register `req` (its `id` is replaced) and return its id.
    pub fn open(&self, mut req: ConfirmRequest) -> u64 {
        let mut g = lock(&self.state);
        g.next += 1;
        req.id = g.next;
        let id = req.id;
        g.open.insert(id, (req, None));
        id
    }

    /// Block until `id` is decided or `timeout` passes. The entry is removed
    /// either way, so a later `respond` is refused.
    pub fn wait(&self, id: u64, timeout: Duration) -> Decision {
        let deadline = Instant::now() + timeout;
        let mut g = lock(&self.state);
        loop {
            match g.open.get(&id) {
                None => return Decision::Cancelled,
                Some((_, Some(d))) => {
                    let d = *d;
                    g.open.remove(&id);
                    return d;
                }
                Some((_, None)) => {}
            }
            let now = Instant::now();
            if now >= deadline {
                g.open.remove(&id);
                return Decision::TimedOut;
            }
            g = self
                .cv
                .wait_timeout(g, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    fn decide(&self, id: u64, d: Decision) -> bool {
        let mut g = lock(&self.state);
        match g.open.get_mut(&id) {
            Some((_, slot @ None)) => {
                *slot = Some(d);
                self.cv.notify_all();
                true
            }
            _ => false,
        }
    }

    /// The owner's answer. False when `id` is unknown or already decided.
    pub fn respond(&self, id: u64, allow: bool) -> bool {
        self.decide(
            id,
            if allow {
                Decision::Allow
            } else {
                Decision::Deny
            },
        )
    }

    /// Cancel every undecided request of `agent_id`; returns how many.
    pub fn cancel_agent(&self, agent_id: &str) -> usize {
        let mut g = lock(&self.state);
        let mut n = 0;
        for (req, slot) in g.open.values_mut() {
            if req.agent_id == agent_id && slot.is_none() {
                *slot = Some(Decision::Cancelled);
                n += 1;
            }
        }
        if n > 0 {
            self.cv.notify_all();
        }
        n
    }

    /// Undecided requests, oldest first.
    pub fn pending(&self) -> Vec<ConfirmRequest> {
        lock(&self.state)
            .open
            .values()
            .filter(|(_, d)| d.is_none())
            .map(|(r, _)| r.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    fn req(agent: &str) -> ConfirmRequest {
        ConfirmRequest {
            id: 0,
            agent_id: agent.into(),
            project: "w1".into(),
            ticket_id: 4,
            ticket_label: "T-4".into(),
            ticket_title: "Fix it".into(),
            action: ConfirmAction::Delete,
            expires_ms: 0,
        }
    }

    fn answer_later(c: &Arc<Confirms>, id: u64, allow: bool) -> thread::JoinHandle<bool> {
        let c = c.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            c.respond(id, allow)
        })
    }

    #[test]
    fn allow_wakes_the_waiter() {
        let c = Arc::new(Confirms::default());
        let id = c.open(req("a1"));
        let h = answer_later(&c, id, true);
        let t = Instant::now();
        assert_eq!(c.wait(id, Duration::from_secs(5)), Decision::Allow);
        assert!(t.elapsed() < Duration::from_secs(1));
        assert!(h.join().unwrap());
        assert!(c.pending().is_empty());
    }

    #[test]
    fn deny_wakes_the_waiter() {
        let c = Arc::new(Confirms::default());
        let id = c.open(req("a1"));
        answer_later(&c, id, false);
        assert_eq!(c.wait(id, Duration::from_secs(5)), Decision::Deny);
    }

    #[test]
    fn wait_times_out() {
        let c = Confirms::default();
        let id = c.open(req("a1"));
        assert_eq!(c.wait(id, Duration::from_millis(50)), Decision::TimedOut);
        assert!(c.pending().is_empty());
    }

    #[test]
    fn respond_after_timeout_is_refused() {
        let c = Confirms::default();
        let id = c.open(req("a1"));
        c.wait(id, Duration::from_millis(10));
        assert!(!c.respond(id, true));
    }

    #[test]
    fn respond_twice_second_is_false() {
        let c = Confirms::default();
        let id = c.open(req("a1"));
        assert!(c.respond(id, true));
        assert!(!c.respond(id, false));
        assert_eq!(c.wait(id, Duration::from_millis(10)), Decision::Allow);
    }

    #[test]
    fn cancel_agent_cancels_only_that_agents() {
        let c = Confirms::default();
        let a = c.open(req("a1"));
        let b = c.open(req("a1"));
        let other = c.open(req("a2"));
        assert_eq!(c.cancel_agent("a1"), 2);
        let p: Vec<u64> = c.pending().iter().map(|r| r.id).collect();
        assert_eq!(p, [other]);
        assert_eq!(c.wait(a, Duration::from_millis(10)), Decision::Cancelled);
        assert_eq!(c.wait(b, Duration::from_millis(10)), Decision::Cancelled);
    }

    #[test]
    fn two_confirms_resolve_independently() {
        let c = Arc::new(Confirms::default());
        let first = c.open(req("a1"));
        let second = c.open(req("a1"));
        assert_eq!(
            c.pending().iter().map(|r| r.id).collect::<Vec<_>>(),
            [first, second]
        );
        let c2 = c.clone();
        let w1 = thread::spawn(move || c2.wait(first, Duration::from_millis(400)));
        let c3 = c.clone();
        let w2 = thread::spawn(move || c3.wait(second, Duration::from_secs(5)));
        thread::sleep(Duration::from_millis(50));
        assert!(c.respond(second, true));
        assert_eq!(w2.join().unwrap(), Decision::Allow);
        assert_eq!(
            c.pending().iter().map(|r| r.id).collect::<Vec<_>>(),
            [first]
        );
        assert_eq!(w1.join().unwrap(), Decision::TimedOut);
    }
}
