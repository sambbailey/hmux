//! Ticket engine: feeds inputs to the pure state machine, persists the
//! result and executes the effects. Scheduling (auto start) lives here too.
//!
//! Locking: one mutex around the `Db`. `input` holds it only for the step and
//! the transition, never across git, checks or host calls. Slow effects run on
//! worker threads (see `effects.rs`) and report back through `apply`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use jiff::tz::TimeZone;
use serde_json::{json, Value};

use super::autoplan::{AutoPlan, Phase};
use super::board_tools::Order;
use super::commands::{open_ask, plain_answer};
use super::config::{self, AgentTicketMode, BoardConfig, PermissionMode};
use super::confirm::Confirms;
use super::db::Db;
use super::host::TicketHost;
use super::live_checks::{self, ChecksDto, ChecksState};
use super::machine::{self, block_kind, Input, BLOCK_ASK, BLOCK_ERROR};
use super::machine::{SUB_CHECKING_AND_REVIEWING, SUB_MERGING, SUB_RUNNING_CHECKS};
use super::stops::{self, EndedBy, StopKind};
use super::{CheckRecord, CreatedBy, EventRow, NewTicket, Run, Ticket, TicketKind, TicketState};
use crate::eventlog;
use crate::stop_all::Stopped;

/// How often in a row lost work wakes an agent before it counts as stopped.
const MAX_LOST_WAKES: u32 = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    TurnEnded,
    PermissionOpened,
    PermissionClosed,
    /// A restart cut off the agent's turn or background commands.
    WorkLost,
    Exited {
        error: Option<String>,
    },
    /// The owner stopped the tab.
    OwnerStopped,
}

#[derive(Debug, Clone)]
pub struct TicketDetail {
    pub ticket: Ticket,
    pub run: Option<Run>,
    pub checks: Vec<CheckRecord>,
    pub events: Vec<EventRow>,
}

/// An open `ticket_ask`'s answer slot.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum AskSlot {
    Open,
    /// `answer` is applying the transition; the waiter must keep waiting.
    Answering,
    Answered(String),
    /// The owner typed something that may not be the answer: the waiter
    /// returns, so the agent can read it.
    Typed,
}

/// Shared state for tool calls that block on a ticket.
#[derive(Default)]
pub(super) struct Signal {
    /// Bumped after every state change; waiters re-check their ticket.
    pub(super) gen: u64,
    /// Open `ticket_ask` waiters by run id (`Answered` once `answer` hands over
    /// the text). Keyed by run so a waiter of an ended run never sees an
    /// answer meant for the ticket's next run.
    pub(super) asks: HashMap<i64, AskSlot>,
}

pub(super) struct Inner {
    pub(super) db: Mutex<Db>,
    pub(super) host: Arc<dyn TicketHost>,
    /// Running worker threads; `idle()` waits for zero.
    pub(super) workers: (Mutex<usize>, Condvar),
    /// Workers that only wait (see `awake.rs`): they let the computer sleep.
    pub(super) resting: AtomicUsize,
    /// Restarts over lost work that woke each agent since its last turn end.
    pub(super) lost_wakes: Mutex<HashMap<String, u32>>,
    /// Agents with an open permission prompt → generation of the open.
    pub(super) perms: Mutex<(u64, HashMap<String, u64>)>,
    /// Wakes `ticket_ask` / `ticket_submit_for_review` waiters (see `tools.rs`).
    pub(super) signal: (Mutex<Signal>, Condvar),
    /// Serialises `schedule` so concurrent callers cannot overshoot the cap.
    pub(super) sched: Mutex<()>,
    /// The usage limit held back a start since it was last lifted.
    pub(super) limit_held: AtomicBool,
    /// What `limit_tick` last saw: the usage limit is hit.
    pub(super) limit_seen: AtomicBool,
    /// What `trigger_tick` last saw: the host's time zone.
    pub(super) trigger_zone: Mutex<Option<TimeZone>>,
    /// When `branch_tick` last looked, and what it saw.
    pub(super) branches: Mutex<super::branch_watch::BranchWatch>,
    /// Serialises `ticket_plan_open`, so two callers never create two planners.
    pub(super) plan_open: Mutex<()>,
    /// Serialises the end of a move, so `Keep` (an unlink) never lands between
    /// `Remove` deleting the ticket and storing `moved`.
    pub(super) move_ends: Mutex<()>,
    /// The checks now waiting for their turn or running.
    pub(super) live_checks: Mutex<live_checks::Registry>,
    /// The number of each ticket's current checks: every start and stop takes
    /// a new one, and a check with an older number is cancelled.
    pub(super) check_turns: Mutex<HashMap<(String, u32), u64>>,
    /// What each ticket's planner last read of its text, so it never writes
    /// over words of the owner's it has not seen. Lost on restart: the planner
    /// is then shown the text again before its next edit.
    pub(super) plan_seen: Mutex<HashMap<(String, u32), super::plan::TicketText>>,
    /// Epics whose reset cascade is running. Their sub-tasks do not start
    /// meanwhile, so the cascade needs no lock held across host calls.
    pub(super) resetting: Mutex<HashSet<(String, u32)>>,
    /// Start failures whose move back to Backlog could not be written:
    /// (project, ticket, error), tried again by `disk_tick`.
    pub(super) start_retry: Mutex<Vec<(String, u32, String)>>,
    /// Worktree volumes low on space (see `disk_guard`).
    pub(super) disk: Mutex<super::disk_guard::DiskMap>,
    /// Which projects saw a low disk and what the board was told (see
    /// `disk_tick`).
    pub(super) disk_seen: Mutex<super::disk_guard::DiskSeen>,
    /// Live Proof agents by (project, ticket).
    pub(super) proofs: Mutex<HashMap<(String, u32), Arc<super::proof_agent::Session>>>,
    /// Same for reviewer slots (`schedule_reviewers`).
    pub(super) rsched: Mutex<()>,
    /// Chat tabs' asking board tools waiting for the owner (see `board_tools`).
    pub(super) confirms: Confirms,
    /// Projects whose Review diffs are being measured → measure once more after.
    pub(super) measuring: Mutex<HashMap<String, bool>>,
    /// Test hook: replaces the confirm wait bound (the config still names it).
    #[cfg(test)]
    pub(super) confirm_wait: Mutex<Option<Duration>>,
    /// Test hook: replaces the `ticket_submit_for_review` wait bound.
    #[cfg(test)]
    pub(super) submit_wait: Mutex<Option<Duration>>,
}

/// What the scheduler reads of a project's board (see `queue`).
pub(super) struct Queue {
    pub(super) cfg: BoardConfig,
    pub(super) tickets: Vec<Ticket>,
    pub(super) plans: HashMap<u32, AutoPlan>,
    /// When everything was stopped, while this project's older tickets wait.
    pub(super) held: Option<u64>,
    /// Tickets on their way to or from the other machine.
    pub(super) moving: HashSet<u32>,
}

/// How many tickets hold a running slot.
pub(super) fn running_tasks(tickets: &[Ticket]) -> usize {
    tickets.iter().filter(|t| machine::holds_slot(t)).count()
}

pub(super) struct SlotWait {
    /// The `slot_wait` event's id: the order of the queue.
    event: i64,
    pub(super) since_ms: u64,
    input: Input,
}

/// An open question held while its kept answer is applied (see `hold_ask`).
pub(super) struct AskHold {
    eng: TicketEngine,
    run: i64,
}

impl Drop for AskHold {
    fn drop(&mut self) {
        let (m, cv) = &self.eng.inner.signal;
        if let Some(slot @ AskSlot::Answering) = lock(m).asks.get_mut(&self.run) {
            *slot = AskSlot::Open;
            cv.notify_all();
        }
    }
}

/// Result of a start request.
#[derive(Debug, Clone, PartialEq)]
pub enum StartOutcome {
    Started,
    /// Board full: the ticket waits in Backlog; the message says why.
    Queued(String),
    /// A sub-task whose epic is not running: the start was refused and the
    /// ticket is unchanged.
    Held(String),
}

#[derive(Clone)]
pub struct TicketEngine {
    pub(super) inner: Arc<Inner>,
}

/// A sub-task can start once its epic is In Progress or Blocked and its lead
/// has a run (the sub-task's worktree is cut from the lead's branch).
pub(super) fn parent_ready(db: &Db, project: &str, parent: u32) -> Result<bool> {
    let open = db
        .ticket(project, parent)?
        .is_some_and(|p| matches!(p.state, TicketState::InProgress | TicketState::Blocked));
    Ok(open && db.active_run(project, parent)?.is_some())
}

/// Whether run `id` is the ticket's live one and the ticket is at its checks.
pub(super) fn is_at_checks(t: &Ticket, live: Option<&Run>, id: i64) -> bool {
    matches!(
        t.sub_status.as_deref(),
        Some(SUB_RUNNING_CHECKS | SUB_CHECKING_AND_REVIEWING | SUB_MERGING)
    ) && live.is_some_and(|r| r.id == id)
}

/// Clears an epic's resetting mark on every exit path.
struct ResetGuard {
    inner: Arc<Inner>,
    key: (String, u32),
}

impl Drop for ResetGuard {
    fn drop(&mut self) {
        lock(&self.inner.resetting).remove(&self.key);
    }
}

/// A sub-task Blocked on its own `ask` (its question waits for an answer).
pub(super) fn asks_lead(c: &Ticket) -> bool {
    c.state == TicketState::Blocked
        && c.blocked_reason
            .as_deref()
            .is_some_and(|r| machine::block_kind(r) == machine::BLOCK_ASK)
}

/// `blocked_reason` of a ticket whose agent the owner stopped.
fn stopped_reason() -> String {
    format!(
        "{}: stopped by you; resume or reset",
        machine::BLOCK_STOPPED
    )
}

/// The stops of a change made without the state machine.
pub(super) fn settle_direct(
    db: &mut Db,
    before: &Ticket,
    after: &Ticket,
    (by, outcome): (EndedBy, &str),
    now_ms: u64,
) -> Result<()> {
    let run = db.active_run(&after.project_id, after.id)?;
    stops::settle(
        db,
        stops::Change {
            before,
            after,
            events: &[],
            by,
            outcome,
            run_id: run.as_ref().map(|r| r.id),
            agent_id: run.as_ref().map(|r| r.agent_id.as_str()),
            chat_mark: None,
            now_ms,
        },
    )
}

pub(super) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The config a run was started with, if it parses.
pub(super) fn snapshot(run: &Run) -> Option<BoardConfig> {
    let mut json: Value = serde_json::from_str(&run.config_json).ok()?;
    // A run started before this trigger existed keeps running without it.
    json.as_object_mut()?
        .entry("advisor_escalate_on_send_back")
        .or_insert(Value::Bool(false));
    serde_json::from_value(json).ok()
}

impl TicketEngine {
    pub fn new(db: Db, host: Arc<dyn TicketHost>) -> TicketEngine {
        TicketEngine {
            inner: Arc::new(Inner {
                db: Mutex::new(db),
                host,
                workers: (Mutex::new(0), Condvar::new()),
                resting: AtomicUsize::new(0),
                lost_wakes: Mutex::default(),
                perms: Mutex::new((0, HashMap::new())),
                signal: (Mutex::new(Signal::default()), Condvar::new()),
                sched: Mutex::new(()),
                limit_held: AtomicBool::new(false),
                limit_seen: AtomicBool::new(false),
                trigger_zone: Mutex::new(None),
                branches: Mutex::default(),
                plan_open: Mutex::new(()),
                move_ends: Mutex::new(()),
                live_checks: Default::default(),
                measuring: Mutex::default(),
                plan_seen: Mutex::new(HashMap::new()),
                check_turns: Mutex::default(),
                resetting: Mutex::new(HashSet::new()),
                proofs: Mutex::default(),
                disk: Mutex::default(),
                disk_seen: Mutex::default(),
                start_retry: Mutex::default(),
                rsched: Mutex::new(()),
                confirms: Confirms::default(),
                #[cfg(test)]
                confirm_wait: Mutex::new(None),
                #[cfg(test)]
                submit_wait: Mutex::new(None),
            }),
        }
    }

    /// Run `f` with the database locked. Keep it short; never do IO inside.
    pub fn with_db<R>(&self, f: impl FnOnce(&mut Db) -> R) -> R {
        f(&mut lock(&self.inner.db))
    }

    pub(super) fn host(&self) -> &dyn TicketHost {
        self.inner.host.as_ref()
    }

    /// Where the project's ticket worktrees live: the board setting, else the app default.
    pub(crate) fn worktree_root_for(&self, project: &str, cfg: &BoardConfig) -> std::path::PathBuf {
        cfg.worktree_root
            .clone()
            .unwrap_or_else(|| self.host().worktree_root(project))
    }

    pub fn create(&self, project: &str, t: NewTicket) -> Result<Ticket> {
        self.create_ordered(project, t, None, None, false)
    }

    /// `create`, with `order` (if any) deciding `starts_after` in the same
    /// step, so the ticket is never schedulable before it is set.
    /// `planned`: the owner already planned it with `chat`.
    pub(super) fn create_ordered(
        &self,
        project: &str,
        mut t: NewTicket,
        order: Option<&Order>,
        chat: Option<&str>,
        planned: bool,
    ) -> Result<Ticket> {
        let now = self.host().now_ms();
        let ticket = self.with_db(|db| {
            // One level only: a sub-task's parent is an open (not Done) epic
            // that is not itself a sub-task; epics have no parent.
            if let Some(pid) = t.parent_id {
                super::moves::not_moving(db, project, pid)?;
                let open_epic = t.kind == TicketKind::Task
                    && db.ticket(project, pid)?.is_some_and(|p| {
                        p.kind == TicketKind::Epic
                            && p.parent_id.is_none()
                            && p.state != TicketState::Done
                    });
                if !open_epic {
                    bail!("sub-tasks need an open epic as parent");
                }
            }
            if let Some(order) = order {
                t.starts_after = order.resolve(db, project, t.parent_id)?;
            }
            let made = db.create_ticket(project, t, now)?;
            // An epic a chat is making waits for its sub-tasks: planned once
            // the chat's turn ends.
            if let Some(chat) = chat.filter(|_| made.kind == TicketKind::Epic) {
                let a = AutoPlan {
                    chat: Some(chat.to_string()),
                    ..AutoPlan::new(Phase::Queued)
                };
                db.set_auto_plan(project, made.id, &a)?;
            }
            if planned {
                use super::autoplan::{Phase, PLANNED_WITH_USER_EVENT};
                db.set_auto_plan(project, made.id, &AutoPlan::new(Phase::Skipped))?;
                let by = serde_json::json!({ "agent": chat });
                db.add_event(project, made.id, PLANNED_WITH_USER_EVENT, &by, now)?;
            }
            Ok(made)
        })?;
        self.after(project);
        Ok(ticket)
    }

    /// How many tickets are running now: In Progress (Blocked and Review are
    /// not). Read with the current config limit.
    fn slots(&self, project: &str) -> Result<(usize, usize)> {
        self.with_db(|db| {
            let max = config::load(db, project)?.max_concurrent as usize;
            Ok((running_tasks(&db.tickets(project)?), max))
        })
    }

    pub(super) fn is_resetting(&self, project: &str, epic: u32) -> bool {
        lock(&self.inner.resetting).contains(&(project.to_string(), epic))
    }

    /// Why a Backlog epic or sub-task cannot start now, if it cannot: an epic
    /// needs sub-tasks and a free epic slot; a sub-task needs its epic's run.
    fn epic_hold(&self, project: &str, t: &Ticket) -> Result<Option<StartOutcome>> {
        self.with_db(|db| {
            if t.kind == TicketKind::Epic {
                if db.children(project, t.id)?.is_empty() {
                    bail!("Add sub-tasks first");
                }
                let max = config::load(db, project)?.epic_max_concurrent as usize;
                let open = db
                    .tickets(project)?
                    .iter()
                    .filter(|x| super::is_open_epic(x))
                    .count();
                if open >= max {
                    return Ok(Some(StartOutcome::Queued(format!(
                        "Waiting for a free epic slot ({open} of {max} running)"
                    ))));
                }
            } else if let Some(pid) = t.parent_id {
                if self.is_resetting(project, pid) || !parent_ready(db, project, pid)? {
                    return Ok(Some(StartOutcome::Held(
                        "Waiting for the epic to start".to_string(),
                    )));
                }
            }
            Ok(None)
        })
    }

    /// Start a Backlog ticket if a slot is free. A full board leaves it in
    /// Backlog and returns `Queued` with the message to show; the scheduler
    /// starts it when a slot frees. A sub-task whose epic is not running
    /// returns `Held`. The check and the start share the
    /// scheduler lock so concurrent starts cannot overshoot the limit.
    pub fn start_if_free(&self, project: &str, id: u32) -> Result<StartOutcome> {
        let outcome = {
            let _g = lock(&self.inner.sched);
            self.needs_agent()?;
            self.with_db(|db| super::moves::not_moving(db, project, id))?;
            let (running, max) = self.slots(project)?;
            let ticket = self.with_db(|db| db.ticket(project, id))?;
            let is_backlog = ticket
                .as_ref()
                .is_some_and(|t| t.state == TicketState::Backlog);
            let hold = match &ticket {
                Some(t) if is_backlog => self.epic_hold(project, t)?,
                _ => None,
            };
            let counts = ticket.as_ref().is_some_and(|t| t.kind == TicketKind::Task);
            if let Some(refused) = hold {
                refused
            } else if is_backlog && counts && running >= max {
                StartOutcome::Queued(format!(
                    "Waiting for a free slot ({running} of {max} running)"
                ))
            } else {
                self.apply(project, id, Input::Start)?;
                StartOutcome::Started
            }
        };
        self.host().release_project(project);
        self.after(project);
        Ok(outcome)
    }

    /// Apply one input, execute its effects, then notify the UI and schedule.
    pub fn input(&self, project: &str, id: u32, input: Input) -> Result<Ticket> {
        // Resuming a Blocked ticket takes a running slot again.
        if matches!(input, Input::Resume { .. }) {
            let _g = lock(&self.inner.sched);
            let (running, max) = self.slots(project)?;
            // A lead (epic) takes no running slot, so it never waits for one.
            let takes_slot = self
                .with_db(|db| db.ticket(project, id))?
                .is_some_and(|t| t.state == TicketState::Blocked && t.kind == TicketKind::Task);
            if takes_slot && running >= max {
                bail!("Waiting for a free slot ({running} of {max} running); resume it when one frees");
            }
            self.release_if_resumed(project, id, &input)?;
            let input = self.with_kept_answer(project, id, input);
            let t = self.apply(project, id, input);
            drop(_g);
            self.after(project);
            return t;
        }
        if matches!(input, Input::ResetToBacklog) {
            let epic = self
                .with_db(|db| db.ticket(project, id))?
                .is_some_and(|t| t.kind == TicketKind::Epic);
            if epic {
                let t = self.reset_epic(project, id);
                self.after(project);
                return t;
            }
        }
        // Dragging a card to Done is an approval: same checks as the button.
        if matches!(
            input,
            Input::ManualMove {
                to: TicketState::Done
            }
        ) {
            return self.approve(project, id);
        }
        self.release_if_resumed(project, id, &input)?;
        let t = self.apply(project, id, input);
        self.after(project);
        t
    }

    /// Refuse a change that ends in prompting or starting an agent while hmux is
    /// stopped. Ask before saving any of it.
    pub(super) fn needs_agent(&self) -> Result<()> {
        if self.host().quiet() {
            return Err(Stopped.into());
        }
        Ok(())
    }

    /// The owner puts a ticket back to work: after a stop of everything, the
    /// project's other tickets go on as well. Before the input is applied, which
    /// prompts the agent. Refused while hmux is stopped: no agent would take it up.
    fn release_if_resumed(&self, project: &str, id: u32, input: &Input) -> Result<()> {
        let from: &[TicketState] = match input {
            Input::Resume { .. } | Input::OwnerReply { .. } | Input::Answered { .. } => {
                &[TicketState::Blocked]
            }
            Input::SendBack { .. } => &[TicketState::Review],
            _ => return Ok(()),
        };
        self.needs_agent()?;
        if self.host().holds_project(project).is_none() {
            return Ok(());
        }
        let t = self.with_db(|db| db.ticket(project, id))?;
        if t.is_some_and(|t| from.contains(&t.state)) {
            self.host().release_project(project);
        }
        Ok(())
    }

    /// Wait for a start in flight. The caller has made the host quiet: none follows.
    pub(crate) fn settle_starts(&self) {
        drop(lock(&self.inner.sched));
    }

    /// Everything was stopped: block what is still in progress (its checks ran, or
    /// its agent had not started yet) as stopped by the owner.
    pub(crate) fn block_all_stopped(&self) {
        let _g = lock(&self.inner.sched);
        let found = self.with_db(|db| {
            let mut open = Vec::new();
            for p in db.projects()? {
                let tickets = db.tickets(&p)?;
                let at_work =
                    |t: &&Ticket| t.state == TicketState::InProgress || machine::checks_pending(t);
                open.extend(
                    tickets
                        .iter()
                        .filter(at_work)
                        .map(|t| (p.clone(), t.id, t.state)),
                );
            }
            Ok::<_, anyhow::Error>(open)
        });
        match found {
            Ok(open) => {
                for (project, id, from) in open {
                    self.block_stopped(&project, id, from);
                    self.host().board_changed(&project);
                }
            }
            Err(e) => eventlog::log(format!("tickets at work not blocked: {e:#}")),
        }
    }

    /// Block a ticket in state `from` as the owner's Stop on its tab does. No alert:
    /// the owner did it.
    pub(super) fn block_stopped(&self, project: &str, id: u32, from: TicketState) {
        let now = self.host().now_ms();
        let mut reviewed = false;
        let done = self.with_db(|db| {
            let before = db.ticket(project, id)?;
            reviewed = before
                .as_ref()
                .is_some_and(|t| t.state == from && machine::under_review(t));
            let after = db.transition(project, id, |t| {
                if t.state != from {
                    return Ok(vec![]);
                }
                t.state = TicketState::Blocked;
                t.sub_status = None;
                t.blocked_reason = Some(stopped_reason());
                t.updated_ms = now;
                let reason = Stopped.to_string();
                let change = json!({"from": from.as_str(), "to": "blocked", "reason": reason});
                Ok(vec![("state".to_string(), change)])
            })?;
            match &before {
                Some(before) => settle_direct(db, before, &after, (EndedBy::Owner, "stopped"), now),
                None => Ok(()),
            }
        });
        if let Err(e) = done {
            eventlog::log(format!("ticket {project}/T-{id} not blocked: {e:#}"));
        } else if reviewed {
            self.stop_reviewer(project, id);
        }
        self.wake_waiters();
    }

    /// Reset an epic: every sub-task goes back to Backlog first (open ones with
    /// their agent and worktree, a conflicted one too since the epic worktree
    /// goes with the lead; merged ones too, their work lived on the epic
    /// branch that is about to go), then the epic. Refused, with nothing
    /// touched, while the epic or a sub-task has checks or a merge in flight.
    /// The epic is marked as resetting for the whole cascade so no sub-task is
    /// restarted (cut from the epic's about-to-die branch) in between; the
    /// scheduler lock is not held across the host calls (they can re-enter
    /// the engine through the agent runtime's effect queue). If any
    /// sub-task does not end up in Backlog the epic is left as it is.
    fn reset_epic(&self, project: &str, id: u32) -> Result<Ticket> {
        let _resetting = {
            let _sched = lock(&self.inner.sched);
            self.begin_reset(project, id)?
        };
        let kids: Vec<Ticket> = self.with_db(|db| {
            let epic = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let all = db.children(project, id)?;
            if epic.state != TicketState::Backlog {
                if machine::busy(&epic) {
                    return Err(anyhow!(
                        "{} is {}; wait for it to finish before resetting",
                        epic.label(),
                        epic.sub_status.as_deref().unwrap_or("busy")
                    ));
                }
                if let Some(k) = all.iter().find(|k| {
                    k.state != TicketState::Done
                        && machine::busy(k)
                        && k.sub_status.as_deref() != Some(machine::SUB_CONFLICT)
                }) {
                    return Err(anyhow!(
                        "{} is {}; wait for it to finish before resetting {}",
                        k.label(),
                        k.sub_status.as_deref().unwrap_or("busy"),
                        epic.label()
                    ));
                }
            }
            Ok::<_, anyhow::Error>(all)
        })?;
        // An epic is never a sub-task, so its label is its id.
        let epic_label = format!("T-{id}");
        for k in &kids {
            // A sub-task already in Backlog (queued, approved) takes no reset
            // transition, but its copied steps are just as stale.
            if k.state == TicketState::Backlog {
                self.with_db(|db| super::plan::reset_plan(db, project, k.id))?;
            }
            let input = if k.state == TicketState::Done {
                // An archived Done sub-task must come back to the board, or
                // the epic could never finish.
                self.with_db(|db| db.unarchive(project, k.id))?;
                Input::ResetWithEpic
            } else {
                Input::ResetToBacklog
            };
            let after = self.apply(project, k.id, input).map_err(|e| {
                anyhow!(
                    "{} could not be reset: {e:#}; {} was not reset",
                    k.label(),
                    epic_label
                )
            })?;
            if after.state != TicketState::Backlog {
                return Err(anyhow!(
                    "{} could not be reset (it is {}); {} was not reset",
                    k.label(),
                    after.state.as_str(),
                    epic_label
                ));
            }
        }
        self.apply(project, id, Input::ResetToBacklog)
    }

    /// Mark `epic` as resetting (call under `sched`, so the mark and the
    /// scheduler's reads are ordered); the guard clears it.
    fn begin_reset(&self, project: &str, epic: u32) -> Result<ResetGuard> {
        if !lock(&self.inner.resetting).insert((project.to_string(), epic)) {
            bail!("T-{epic} is already being reset");
        }
        Ok(ResetGuard {
            inner: self.inner.clone(),
            key: (project.to_string(), epic),
        })
    }

    /// Step + persist + effects, without the board_changed/schedule epilogue.
    pub(super) fn apply(&self, project: &str, id: u32, input: Input) -> Result<Ticket> {
        let t = self.apply_step(project, id, input, None);
        self.wake_waiters();
        t
    }

    pub(super) fn next_check_turn(&self, project: &str, id: u32) -> u64 {
        let mut turns = lock(&self.inner.check_turns);
        let turn = turns.entry((project.to_string(), id)).or_default();
        *turn += 1;
        *turn
    }

    pub(super) fn check_turn_is(&self, project: &str, id: u32, turn: u64) -> bool {
        lock(&self.inner.check_turns).get(&(project.to_string(), id)) == Some(&turn)
    }

    /// [`Self::apply`] for the result of `run`'s checks, or what follows from a
    /// pre-merge check: dropped when the run is no longer the ticket's live one
    /// at its checks (stopped, or reset and started again while the command ran),
    /// or when `turn` is no longer the number of the ticket's checks.
    pub(super) fn apply_checked(
        &self,
        project: &str,
        id: u32,
        run: i64,
        input: Input,
        turn: Option<u64>,
    ) -> Result<Ticket> {
        let t = self.apply_step(project, id, input, Some((run, turn)));
        self.wake_waiters();
        t
    }

    /// Tell blocked tool calls that some ticket changed.
    pub(super) fn wake_waiters(&self) {
        let (m, cv) = &self.inner.signal;
        lock(m).gen += 1;
        cv.notify_all();
    }

    fn apply_step(
        &self,
        project: &str,
        id: u32,
        input: Input,
        checked: Option<(i64, Option<u64>)>,
    ) -> Result<Ticket> {
        // The three ways a ticket comes back from Review by taking a slot. The
        // count and the move share the scheduler lock, let go before effects.
        // And an answer from anywhere but the agent's tab.
        let takes_slot = matches!(
            input,
            Input::SendBack { .. }
                | Input::ReviewSendBack { .. }
                | Input::ChecksFailed { .. }
                | Input::Answered { in_tab: false, .. }
        );
        // Git facts for entering Review, read before the db lock is taken.
        let is_submit = matches!(input, Input::Submit { .. });
        let is_send_back = matches!(input, Input::SendBack { .. });
        let is_activity = matches!(
            input,
            Input::TurnEnded
                | Input::LeadTurnEnded { .. }
                | Input::Submit { .. }
                | Input::NothingToDo { .. }
                | Input::Ask { .. }
                | Input::Decided { .. }
        );
        let facts = (is_submit || is_send_back || matches!(input, Input::ChecksPassed))
            .then(|| self.branch_facts(project, id))
            .flatten();
        // Where each stop and decision happened in the chat, also read unlocked.
        let mark = self
            .with_db(|db| db.active_run(project, id))?
            .and_then(|r| self.host().chat_mark(&r.agent_id));
        let (by, outcome) = stops::ender(&input);
        // A kept answer goes to the agent's open call: held from here, so the
        // call never sees the ticket move on before it has the answer.
        let _held = matches!(
            input,
            Input::SlotFree {
                answer: Some(_),
                ..
            }
        )
        .then(|| self.hold_ask(project, id))
        .flatten();
        let (prev, new, run, step) = {
            // Taken before the db lock, as the scheduler does. Not for other
            // inputs: Start, SlotFree and Resume arrive with it already held.
            let _sched = takes_slot.then(|| lock(&self.inner.sched));
            let mut db = lock(&self.inner.db);
            let prev = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let run = db.active_run(project, id)?;
            // Under the lock a move holds it with, so it never runs twice.
            if matches!(input, Input::Start) {
                super::moves::not_moving(&db, project, id)?;
            }
            // Looked at under the same lock as the change.
            if checked.is_some_and(|(r, turn)| {
                !is_at_checks(&prev, run.as_ref(), r)
                    || turn.is_some_and(|n| !self.check_turn_is(project, id, n))
            }) {
                return Ok(prev);
            }
            let mut cfg = match run.as_ref().and_then(snapshot) {
                Some(c) => c,
                None => config::load(&db, project)?,
            };
            cfg.take_live_merger(&config::load(&db, project)?);
            let cfg = cfg.resolved();
            // An epic never merges to base past sub-tasks that are not Done.
            let open_children = if prev.kind == TicketKind::Epic
                && matches!(
                    input,
                    Input::Approve
                        | Input::ReviewPass { .. }
                        | Input::ChecksPassed
                        | Input::ManualMove {
                            to: TicketState::Done
                        }
                ) {
                db.children(project, id)?
                    .iter()
                    .filter(|k| k.state != TicketState::Done)
                    .count()
            } else {
                0
            };
            let input = match input {
                Input::Start if prev.kind == TicketKind::Epic => Input::StartEpic {
                    children: db.children(project, id)?.len(),
                },
                Input::Approve
                | Input::ManualMove {
                    to: TicketState::Done,
                } if open_children > 0 => {
                    bail!("{open_children} sub-tasks are not done")
                }
                Input::ReviewPass { summary } if open_children > 0 => Input::ReviewPassHeld {
                    summary,
                    open_children,
                },
                Input::ChecksPassed if open_children > 0 => {
                    Input::ChecksPassedHeld { open_children }
                }
                other => other,
            };
            // A ticket that still holds its slot needs no other.
            let full = takes_slot && !machine::holds_slot(&prev) && {
                let max = config::load(&db, project)?.max_concurrent as usize;
                running_tasks(&db.tickets(project)?) >= max
            };
            let mut step = machine::step_on(&prev, run.as_ref(), &cfg, input, full)?;
            if let Some(f) = &facts {
                // The machine clears the flag on entering Review; the branch decides.
                if step.to == TicketState::Review || (is_submit && step.behind_base) {
                    step.behind_base = f.lacks_base;
                    step.base_conflicts = f.conflicts.clone();
                }
            }
            let now = self.host().now_ms();
            let agent = run.as_ref().map(|r| r.agent_id.clone());
            const VERDICTS: [&str; 3] = ["review_pass", "review_send_back", "review_gave_up"];
            let is_verdict = |kind: &str| VERDICTS.contains(&kind);
            let first_verdict = step.events.iter().any(|(k, _)| is_verdict(k)) && {
                let run_id = run.as_ref().map(|r| r.id);
                !db.events(project, id)?
                    .iter()
                    .any(|e| e.run_id == run_id && is_verdict(&e.kind))
            };
            for (kind, payload) in &mut step.events {
                if is_verdict(kind) {
                    payload["first"] = json!(first_verdict);
                }
                if let (true, Some((files, added, deleted))) =
                    (kind == "submit", facts.as_ref().and_then(|f| f.diff))
                {
                    payload["diff"] = json!([files, added, deleted]);
                }
                if kind == "ask" || matches!(kind.as_str(), "decided" | "plan_change_applied") {
                    payload["agent"] = json!(agent);
                    payload["mark"] = json!(mark);
                }
            }
            // A merge that keeps waiting is one stop with a count, not an
            // event every retry.
            let mut logged = step.events.clone();
            if db
                .open_stops(project, id)?
                .iter()
                .any(|s| s.kind == StopKind::MergeWaiting)
            {
                logged.retain(|(kind, _)| kind != "merge_waiting");
            }
            let mut run_update = None;
            if let Some(r) = &run {
                let mut r2 = r.clone();
                // The review baseline is what the owner last saw: the tip when they sent it back.
                if let (true, Some(f)) = (is_send_back, &facts) {
                    r2.reviewed_sha = Some(f.tip.clone());
                }
                // What is now checked and reviewed. A submit that changes nothing
                // (already in Review, checks running) must not move it. An
                // unreadable branch records a commit no tip matches.
                if is_submit && prev.state != TicketState::Review && !machine::busy(&prev) {
                    let tip = facts.as_ref().map(|f| f.tip.clone());
                    r2.submitted_sha = Some(tip.unwrap_or_default());
                }
                let d = &step.run_delta;
                if let Some(n) = d.review_rounds {
                    r2.review_rounds = n;
                }
                if let Some(n) = d.proof_rounds {
                    r2.proof_rounds = n;
                }
                if d.unprove {
                    r2.proved_sha = None;
                }
                if let Some(n) = d.conflict_attempts {
                    r2.conflict_attempts = n;
                }
                if let Some(n) = d.nudges {
                    r2.nudges = n;
                }
                if let Some(n) = d.check_failures {
                    r2.check_failures = n;
                }
                if let Some(n) = d.recoveries {
                    r2.recoveries = n;
                }
                if let Some(outcome) = &d.ended {
                    r2.ended_ms = Some(now);
                    r2.outcome = Some(outcome.clone());
                }
                if r2 != *r {
                    run_update = Some(r2);
                }
            }
            let mut new = db.transition_with_run(
                project,
                id,
                |t| {
                    t.state = step.to;
                    t.sub_status = step.sub_status.clone();
                    t.blocked_reason = step.blocked_reason.clone();
                    t.behind_base = step.behind_base;
                    t.base_conflicts = step.base_conflicts.clone();
                    if let Some(new) = &step.plan_step {
                        if let Some(old) = t.plan.iter_mut().find(|s| s.n == new.n) {
                            *old = new.clone();
                        }
                    }
                    // Nothing left to tell the agent once the conflict is gone or
                    // the ticket is out of the agent's hands (Blocked keeps it).
                    if step.base_conflicts.is_empty()
                        || !matches!(step.to, TicketState::InProgress | TicketState::Blocked)
                    {
                        t.rebase_status = None;
                        t.rebase_at = None;
                    }
                    t.updated_ms = now;
                    Ok(logged)
                },
                run_update.as_ref(),
            )?;
            stops::settle(
                &mut db,
                stops::Change {
                    before: &prev,
                    after: &new,
                    events: &step.events,
                    by,
                    outcome: &outcome,
                    run_id: run.as_ref().map(|r| r.id),
                    agent_id: agent.as_deref(),
                    chat_mark: mark.as_deref(),
                    now_ms: now,
                },
            )?;
            // A plan change is only open while the ticket waits on that ask. Any
            // other move (answer, resume, send-back, reset) drops it, in the same
            // lock as the move so a new proposal can never be wiped later.
            let asking = new.state == TicketState::Blocked
                && new.blocked_reason.as_deref().map(block_kind) == Some(BLOCK_ASK);
            if new.plan_change.is_some() && !asking {
                db.set_plan_change(project, id, None)?;
            }
            // A reset is "rethink this": planning unlocks and the owner approves
            // again, so nothing of the discarded run's progress may carry over.
            if new.state == TicketState::Backlog && prev.state != TicketState::Backlog {
                super::plan::reset_plan(&mut db, project, id)?;
                new = db
                    .ticket(project, id)?
                    .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            }
            (prev, new, run, step)
        };
        // The agent acting proves any open permission prompt is stale (a
        // prompt that never reported a close): disarm its pending timer.
        if let (Some(r), true) = (&run, is_activity) {
            lock(&self.inner.perms).1.remove(&r.agent_id);
        }
        if let Some(r) = &run {
            let was = prev.state == TicketState::Blocked;
            let is = new.state == TicketState::Blocked;
            if was != is {
                self.host().set_needs_you(&r.agent_id, is);
            }
        }
        // The ticket this input produced, not a re-read: another thread (the
        // owner answering or resuming) may already have moved it on, and the
        // caller must still see its own transition. Only an effect failure,
        // which blocks the ticket here, changes what it gets back.
        match self.exec(project, &new, run.as_ref(), step.effects) {
            Ok(()) => {
                // The last sub-task merged while the epic was Blocked: its
                // integrate hand-off was refused then and is never retried,
                // so send it as soon as the epic is back at work.
                if prev.state == TicketState::Blocked
                    && new.state == TicketState::InProgress
                    && new.kind == TicketKind::Epic
                {
                    self.integrate_if_done(project, id);
                }
                Ok(new)
            }
            Err(e) => {
                self.fail(project, id, &e);
                self.with_db(|db| db.ticket(project, id))?
                    .ok_or_else(|| anyhow!("no ticket T-{id}"))
            }
        }
    }

    /// An epic at work whose children are all Done and that is not busy moves
    /// on to the lead's integration step.
    fn integrate_if_done(&self, project: &str, id: u32) {
        let ready = self.with_db(|db| {
            let epic = db.ticket(project, id)?;
            let kids = db.children(project, id)?;
            Ok::<_, anyhow::Error>(
                epic.is_some_and(|t| t.state == TicketState::InProgress && !machine::busy(&t))
                    && !kids.is_empty()
                    && kids.iter().all(|k| k.state == TicketState::Done),
            )
        });
        if matches!(ready, Ok(true)) {
            if let Err(e) = self.apply(project, id, Input::SubtasksDone) {
                eventlog::log(format!("epic {project}/T-{id} integration: {e:#}"));
            }
        }
    }

    /// Put a ticket in Blocked because an effect failed. This is the ONLY
    /// place that bypasses the state machine: effect failures are not inputs
    /// the machine models, and they must be able to block from any live state.
    pub(super) fn fail(&self, project: &str, id: u32, err: &anyhow::Error) {
        let msg = format!("{err:#}");
        eventlog::log(format!("ticket {project}/T-{id} effect failed: {msg}"));
        let refused = err.is::<Stopped>();
        if refused || self.host().quiet() {
            // The stop of everything is why, unless a merge failed on its own.
            let state = self.with_db(|db| db.ticket(project, id));
            match state.ok().flatten().map(|t| t.state) {
                Some(TicketState::Blocked) => return,
                Some(s @ (TicketState::InProgress | TicketState::Review))
                    if refused || s == TicketState::InProgress =>
                {
                    return self.block_stopped(project, id, s)
                }
                _ => {}
            }
        }
        self.block_directly(project, id, &format!("{BLOCK_ERROR}: {msg}"), &msg);
    }

    /// A start that failed before the ticket had a run: back to Backlog with
    /// the reason, plan and approval kept. On a full disk the volume is
    /// marked low first, so the slot this frees starts nothing, and the
    /// ticket starts again by itself once there is room; any other failure
    /// waits for the owner's Start. A failed write is kept and tried again.
    pub(super) fn start_failed(&self, project: &str, id: u32, err: &anyhow::Error) {
        let msg = format!("{err:#}");
        eventlog::log(format!("ticket {project}/T-{id} could not start: {msg}"));
        let full = hmux_core::disk::is_full(err);
        if full {
            self.disk_was_full(project);
        }
        let kind = if full {
            machine::BLOCK_DISK
        } else {
            machine::BLOCK_START
        };
        let now = self.host().now_ms();
        let res = self.with_db(|db| {
            let Some(before) = db.ticket(project, id)? else {
                return Ok(None);
            };
            if before.state != TicketState::InProgress || db.active_run(project, id)?.is_some() {
                return Ok(None);
            }
            let t = db.transition(project, id, |t| {
                t.state = TicketState::Backlog;
                t.sub_status = None;
                t.blocked_reason = Some(format!("{kind}: {msg}"));
                t.updated_ms = now;
                Ok(vec![
                    ("start_failed".to_string(), json!({"error": msg})),
                    (
                        "state".to_string(),
                        json!({"from": "in_progress", "to": "backlog", "reason": msg}),
                    ),
                ])
            })?;
            settle_direct(db, &before, &t, (EndedBy::Hmux, "failed"), now)?;
            Ok::<_, anyhow::Error>(Some(t))
        });
        match res {
            Ok(Some(t)) if !full => {
                let title = format!("{} couldn't start", t.label());
                self.host().notify_planning(project, &t, None, title, msg);
            }
            Ok(_) => {}
            Err(e) => {
                eventlog::log(format!(
                    "ticket {project}/T-{id} back to Backlog not saved, tried again: {e:#}"
                ));
                lock(&self.inner.start_retry).push((project.to_string(), id, msg));
            }
        }
        self.wake_waiters();
    }

    /// Try again the start failures whose write failed.
    pub(super) fn retry_start_failed(&self) {
        let due = std::mem::take(&mut *lock(&self.inner.start_retry));
        for (project, id, msg) in due {
            self.start_failed(&project, id, &anyhow!(msg));
            self.after(&project);
        }
    }

    /// Block a live ticket with `reason` (`kind: detail`), raising "needs you"
    /// and the notification. `msg` goes in the event log.
    pub(super) fn block_directly(&self, project: &str, id: u32, reason: &str, msg: &str) {
        let now = self.host().now_ms();
        let mut reviewed = false;
        let res = self.with_db(|db| {
            let run = db.active_run(project, id)?;
            let cfg = config::load(db, project)?;
            let mut was_blocked = false;
            let mut changed = false;
            let before = db.ticket(project, id)?;
            reviewed = before.as_ref().is_some_and(machine::under_review);
            let t = db.transition(project, id, |t| {
                if matches!(t.state, TicketState::Backlog | TicketState::Done) {
                    return Ok(vec![]);
                }
                changed = true;
                was_blocked = t.state == TicketState::Blocked;
                let from = t.state;
                t.state = TicketState::Blocked;
                t.sub_status = None;
                t.blocked_reason = Some(reason.to_string());
                t.updated_ms = now;
                Ok(vec![
                    (
                        "state".to_string(),
                        json!({"from": from.as_str(), "to": "blocked", "reason": msg}),
                    ),
                    ("error".to_string(), json!({"error": msg})),
                ])
            })?;
            if let (Some(before), true) = (&before, changed) {
                settle_direct(db, before, &t, (EndedBy::Hmux, "failed"), now)?;
            }
            Ok::<_, anyhow::Error>((t, run, cfg, changed, was_blocked))
        });
        match res {
            Ok((t, run, cfg, true, was_blocked)) => {
                if reviewed {
                    self.stop_reviewer(project, id);
                }
                if let (Some(r), false) = (&run, was_blocked) {
                    self.host().set_needs_you(&r.agent_id, true);
                }
                if !was_blocked && cfg.notify_on.contains(&TicketState::Blocked) {
                    let agent = run.as_ref().map(|r| r.agent_id.as_str());
                    self.host().notify(project, &t, agent, TicketState::Blocked);
                }
            }
            Ok(_) => {}
            Err(e) => eventlog::log(format!("ticket {project}/T-{id} fail() failed: {e:#}")),
        }
        self.wake_waiters();
    }

    pub(super) fn after(&self, project: &str) {
        self.schedule_reviewers(project);
        self.schedule_proofs(project);
        self.schedule_inner(project);
        self.autoplan_next(project);
        self.host().board_changed(project);
        self.refresh_diffs(project);
    }

    /// Start Backlog tickets (top first, never `proposed` (see below), never one still
    /// waiting for its parent) while fewer than
    /// `max_concurrent` are InProgress. Returns how many were started.
    fn schedule_inner(&self, project: &str) -> usize {
        let _g = lock(&self.inner.sched);
        if self.host().quiet() {
            return 0;
        }
        let q = match self.queue(project) {
            Ok(q) => q,
            Err(e) => {
                eventlog::log(format!("schedule {project} failed: {e:#}"));
                return 0;
            }
        };
        if self.held_by_limit() {
            return 0;
        }
        let mut running = running_tasks(&q.tickets);
        let mut started = 0;
        // Tickets sent back go first, oldest wait first. They were started
        // before, so `auto_start` does not govern them.
        for (id, wait) in self.slot_waits(project, &q.tickets) {
            if running >= q.cfg.max_concurrent as usize {
                break;
            }
            if q.held.is_some_and(|at| wait.since_ms <= at) {
                continue;
            }
            match self.apply(project, id, wait.input) {
                Ok(_) => {
                    running += 1;
                    started += 1;
                }
                Err(e) => eventlog::log(format!("resume {project}/T-{id} failed: {e:#}")),
            }
        }
        // A low disk holds new starts only: the ones above are work under way.
        if !q.cfg.auto_start || self.disk_low(project) {
            return started;
        }
        let mut open_epics = q.tickets.iter().filter(|t| super::is_open_epic(t)).count();
        for t in q.tickets.iter().filter(|t| self.may_start(&q, t)) {
            if !self.has_room(&q, t, running, open_epics) {
                continue;
            }
            let is_epic = t.kind == TicketKind::Epic;
            match self.apply(project, t.id, Input::Start) {
                Ok(_) => {
                    if is_epic {
                        open_epics += 1;
                    } else {
                        running += 1;
                    }
                    started += 1;
                }
                Err(e) => eventlog::log(format!("start {project}/T-{} failed: {e:#}", t.id)),
            }
        }
        started
    }

    /// What the scheduler reads of a project's board.
    pub(super) fn queue(&self, project: &str) -> Result<Queue> {
        // After a stop of everything only tickets made since start by themselves.
        let held = self.host().holds_project(project);
        let (cfg, tickets, plans, moving) = self.with_db(|db| {
            let tickets = db.tickets(project)?;
            let moving = super::moves::held_ids(db, project, &tickets)?;
            Ok::<_, anyhow::Error>((
                config::load(db, project)?,
                tickets,
                db.auto_plans(project)?,
                moving,
            ))
        })?;
        Ok(Queue {
            cfg,
            tickets,
            plans,
            held,
            moving,
        })
    }

    /// Whether this Backlog ticket is the scheduler's to start (room aside):
    /// not parked, not moving to or from the other machine, not an unapproved
    /// plan, not waiting for another ticket.
    pub(super) fn may_start(&self, q: &Queue, t: &Ticket) -> bool {
        let project = t.project_id.as_str();
        // In `auto` mode a chat-created ticket parked back when chat tickets
        // were always held is released too. Other parked tickets (owner
        // drafts, reviewer follow-ups, `hold`-mode tickets) stay parked.
        let release_chat = q.cfg.agent_ticket_mode == AgentTicketMode::Auto;
        // Except one the owner took out of the queue themselves.
        let owner_parked = |id: u32| {
            self.with_db(|db| db.events(project, id))
                .is_ok_and(|evs| evs.iter().any(|e| e.kind == super::commands::PARKED_EVENT))
        };
        let parked =
            t.proposed && !(release_chat && t.created_by == CreatedBy::Chat && !owner_parked(t.id));
        // A plan the owner has not approved is not the scheduler's to start.
        let unapproved = !t.plan.is_empty() && t.plan_approved_ms.is_none();
        // A start that failed for this ticket alone waits for the owner.
        let failed = t
            .blocked_reason
            .as_deref()
            .is_some_and(|r| block_kind(r) == machine::BLOCK_START);
        t.state == TicketState::Backlog
            && !failed
            && !q.moving.contains(&t.id)
            && q.held.is_none_or(|at| t.created_ms > at)
            && !parked
            && !unapproved
            // An agent's ticket needs an approved plan first.
            && !super::autoplan::unplanned(t, q.plans.get(&t.id))
            && !super::is_waiting(t, &q.tickets)
    }

    /// Whether there is room to start this ticket, with `running` tasks and
    /// `open_epics` epics under way.
    pub(super) fn has_room(
        &self,
        q: &Queue,
        t: &Ticket,
        running: usize,
        open_epics: usize,
    ) -> bool {
        let project = t.project_id.as_str();
        if t.kind == TicketKind::Epic {
            // Epics take no running slot; they need sub-tasks and an epic slot.
            let has_children = q.tickets.iter().any(|c| c.parent_id == Some(t.id));
            return has_children && open_epics < q.cfg.epic_max_concurrent as usize;
        }
        if running >= q.cfg.max_concurrent as usize {
            // Epics further down the board may still start.
            return false;
        }
        if let Some(pid) = t.parent_id {
            let ready = self.with_db(|db| parent_ready(db, project, pid));
            if self.is_resetting(project, pid) || !matches!(ready, Ok(true)) {
                return false;
            }
        }
        true
    }

    /// The tickets waiting for a slot, oldest wait first. A sub-task of an
    /// epic being reset is left out.
    fn slot_waits(&self, project: &str, tickets: &[Ticket]) -> Vec<(u32, SlotWait)> {
        let mut waits: Vec<(u32, SlotWait)> = tickets
            .iter()
            .filter(|t| machine::waiting_for_slot(t))
            .filter(|t| {
                !t.parent_id
                    .is_some_and(|pid| self.is_resetting(project, pid))
            })
            .filter_map(|t| match self.slot_wait(project, t.id) {
                Ok(w) => Some((t.id, w)),
                Err(e) => {
                    eventlog::log(format!("{project}/T-{} cannot resume: {e:#}", t.id));
                    None
                }
            })
            .collect();
        waits.sort_by_key(|(_, w)| w.event);
        waits
    }

    /// What a waiting ticket was held back from.
    pub(super) fn slot_wait(&self, project: &str, id: u32) -> Result<SlotWait> {
        let events = self.with_db(|db| db.events(project, id))?;
        let e = events
            .iter()
            .rev()
            .find(|e| e.kind == machine::SLOT_WAIT_EVENT)
            .ok_or_else(|| anyhow!("no record of what T-{id} waits with"))?;
        let text = |k: &str| {
            e.payload
                .get(k)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
        };
        Ok(SlotWait {
            event: e.id,
            since_ms: e.ms,
            input: Input::SlotFree {
                prompt: text("prompt").into(),
                extra: text("extra").into(),
                answer: e
                    .payload
                    .get("answer")
                    .and_then(serde_json::Value::as_str)
                    .map(String::from),
            },
        })
    }

    /// The answer a ticket was given while the board was full and has not
    /// had yet: its last `slot_wait` holds one, with no slot taken or resume
    /// since.
    fn kept_answer(&self, project: &str, id: u32) -> Option<String> {
        // Only the current run's: an answer kept before a reset or a new start
        // belongs to a question the new agent never asked.
        let run = self.with_db(|db| db.active_run(project, id)).ok()??;
        let events = self.with_db(|db| db.events(project, id)).ok()?;
        let last = events.iter().rev().find(|e| {
            e.run_id == Some(run.id)
                && matches!(
                    e.kind.as_str(),
                    machine::SLOT_WAIT_EVENT | "slot_taken" | "resume"
                )
        })?;
        (last.kind == machine::SLOT_WAIT_EVENT)
            .then(|| last.payload.get("answer")?.as_str().map(String::from))
            .flatten()
    }

    /// A Resume of a ticket stopped while its answer waited carries the answer.
    fn with_kept_answer(&self, project: &str, id: u32, input: Input) -> Input {
        let Input::Resume { note } = input else {
            return input;
        };
        let Some(answer) = self.kept_answer(project, id) else {
            return Input::Resume { note };
        };
        let kept = format!("Answer to your question: {answer}");
        Input::Resume {
            note: Some(match note.filter(|n| !n.trim().is_empty()) {
                Some(n) => format!("{n}\n\n{kept}"),
                None => kept,
            }),
        }
    }

    /// Mark the open `ticket_ask` of `id`'s run as being answered; dropped,
    /// it opens again unless the answer was handed over.
    pub(super) fn hold_ask(&self, project: &str, id: u32) -> Option<AskHold> {
        let run = self.with_db(|db| db.active_run(project, id)).ok()??;
        let (m, _) = &self.inner.signal;
        match lock(m).asks.get_mut(&run.id) {
            Some(slot @ (AskSlot::Open | AskSlot::Typed)) => *slot = AskSlot::Answering,
            _ => return None,
        }
        Some(AskHold {
            eng: self.clone(),
            run: run.id,
        })
    }

    /// Give `answer` to the run's open `ticket_ask`, or, when that call is
    /// gone, send it to the agent as a message.
    pub(super) fn hand_answer(&self, run: &Run, answer: &str) -> Result<()> {
        let handed = {
            let (m, cv) = &self.inner.signal;
            let mut g = lock(m);
            match g.asks.get_mut(&run.id) {
                Some(slot @ (AskSlot::Open | AskSlot::Typed | AskSlot::Answering)) => {
                    *slot = AskSlot::Answered(answer.to_string());
                    cv.notify_all();
                    true
                }
                _ => false,
            }
        };
        if handed {
            return Ok(());
        }
        self.host().prompt(
            &run.agent_id,
            &format!("Answer to your question: {answer}"),
            &[],
        )
    }

    /// The owner starts a waiting ticket now, over the limit if need be.
    pub(super) fn start_waiting(&self, project: &str, id: u32) -> Result<()> {
        {
            let _g = lock(&self.inner.sched);
            self.needs_agent()?;
            let wait = self.slot_wait(project, id)?;
            self.apply(project, id, wait.input)?;
        }
        self.host().release_project(project);
        self.after(project);
        Ok(())
    }

    /// True while the plan's usage limit is hit: nothing new starts by itself.
    /// Agents at work wait it out, and the owner can still start a ticket.
    pub(super) fn held_by_limit(&self) -> bool {
        let Some(until) = self.host().limited_until() else {
            return false;
        };
        if !self.inner.limit_held.swap(true, Ordering::SeqCst) {
            eventlog::log(format!("usage limit hit: new tickets wait until {until}"));
        }
        true
    }

    /// Called every few seconds: starts what the usage limit held once it lifts.
    /// The board shows what is held, so it also hears when the limit is hit.
    pub fn limit_tick(&self) {
        if self.host().quiet() {
            return;
        }
        let limited = self.host().limited_until().is_some();
        let was = self.inner.limit_seen.swap(limited, Ordering::SeqCst);
        let held = !limited && self.inner.limit_held.swap(false, Ordering::SeqCst);
        if limited == was && !held {
            return;
        }
        if held {
            eventlog::log("usage limit over: tickets start again");
        }
        match self.with_db(|db| db.projects()) {
            Ok(projects) => projects.iter().for_each(|p| self.after(p)),
            Err(e) => eventlog::log(format!("schedule after a usage limit failed: {e:#}")),
        }
    }

    pub fn schedule(&self, project: &str) {
        self.autoplan_next(project);
        if self.schedule_inner(project) > 0 {
            self.host().board_changed(project);
        }
    }

    /// Whether lost work may still wake `agent_id` for free. A tab that keeps
    /// losing it without ever ending a turn is treated as stopped instead.
    fn may_wake(&self, agent_id: &str) -> bool {
        let mut wakes = lock(&self.inner.lost_wakes);
        let n = wakes.entry(agent_id.to_string()).or_default();
        *n += 1;
        *n <= MAX_LOST_WAKES
    }

    /// Map an agent (tab) event onto its ticket. Non-ticket agents are ignored.
    pub fn on_agent_event(&self, agent_id: &str, mut ev: AgentEvent) {
        // As it arrived: lost work that may wake no more is no turn of a chat's.
        let ended = matches!(
            ev,
            AgentEvent::TurnEnded | AgentEvent::Exited { .. } | AgentEvent::OwnerStopped
        );
        match ev {
            AgentEvent::TurnEnded => {
                lock(&self.inner.lost_wakes).remove(agent_id);
            }
            AgentEvent::WorkLost if !self.may_wake(agent_id) => ev = AgentEvent::TurnEnded,
            _ => {}
        }
        if self.on_planner_event(agent_id, ev.clone())
            || self.on_checker_event(agent_id, ev.clone())
        {
            return;
        }
        if ended {
            self.release_planning_chat(agent_id);
        }
        let run = match self.with_db(|db| db.run_by_agent(agent_id)) {
            Ok(Some(r)) => r,
            Ok(None) => {
                return match self.with_db(|db| db.merge_of_agent(agent_id)) {
                    Ok(Some(_)) => self.on_merger_event(agent_id, ev),
                    _ => match self.with_db(|db| db.run_by_proof_agent(agent_id)) {
                        Ok(Some(run)) => self.on_proof_event(&run, agent_id, ev),
                        _ => self.on_reviewer_event(agent_id, ev),
                    },
                };
            }
            Err(e) => {
                eventlog::log(format!("agent event lookup {agent_id} failed: {e:#}"));
                return;
            }
        };
        let (project, id) = (run.project_id.clone(), run.ticket_id);
        let input = match ev {
            AgentEvent::TurnEnded => self.turn_input(&project, id),
            AgentEvent::PermissionOpened => {
                self.arm_permission_timer(&run);
                Input::PermissionOpened
            }
            AgentEvent::PermissionClosed => {
                lock(&self.inner.perms).1.remove(agent_id);
                Input::PermissionClosed
            }
            AgentEvent::OwnerStopped => Input::OwnerStopped,
            AgentEvent::WorkLost => Input::WorkLost,
            AgentEvent::Exited { error } => {
                lock(&self.inner.perms).1.remove(agent_id);
                Input::TabExited { error }
            }
        };
        if let Err(e) = self.input(&project, id, input) {
            eventlog::log(format!("agent event on {project}/T-{id} failed: {e:#}"));
        }
    }

    /// What an ended turn means: for an epic's lead it depends on how its
    /// sub-tasks stand, for every other agent it is a plain turn end.
    fn turn_input(&self, project: &str, id: u32) -> Input {
        let counts = self.with_db(|db| {
            let Some(t) = db.ticket(project, id)? else {
                return Ok(None);
            };
            if t.kind != TicketKind::Epic {
                return Ok(None);
            }
            let kids = db.children(project, id)?;
            let in_review = |c: &Ticket, sub: &str| {
                c.state == TicketState::Review && c.sub_status.as_deref() == Some(sub)
            };
            let ready = kids
                .iter()
                .filter(|c| in_review(c, machine::SUB_READY))
                .count();
            let conflicts = kids
                .iter()
                .filter(|c| in_review(c, machine::SUB_CONFLICT))
                .count();
            // A question only waits on the lead when questions are routed there.
            let cfg = match db.active_run(project, id)?.as_ref().and_then(snapshot) {
                Some(c) => c,
                None => config::load(db, project)?,
            };
            let questions = if cfg.epic_questions_to == config::EpicQuestionsTo::Lead {
                kids.iter().filter(|c| asks_lead(c)).count()
            } else {
                0
            };
            let open = kids.iter().filter(|c| c.state != TicketState::Done).count();
            Ok::<_, anyhow::Error>(Some((ready, conflicts, questions, open)))
        });
        match counts {
            Ok(Some((ready, conflicts, questions, open_children))) => Input::LeadTurnEnded {
                ready,
                conflicts,
                questions,
                open_children,
            },
            _ => Input::TurnEnded,
        }
    }

    /// The owner typed in a tab. A Blocked ticket's tab takes the message as
    /// the answer (`ask` block) or the nudge to carry on (any other block).
    /// Only the owner's typed messages come here, never the engine's prompts.
    pub fn on_owner_message(&self, agent_id: &str, text: &str) {
        if self.on_planner_message(agent_id, text) {
            return;
        }
        let run = match self.with_db(|db| db.run_by_agent(agent_id)) {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err(e) => {
                eventlog::log(format!("owner message lookup {agent_id} failed: {e:#}"));
                return;
            }
        };
        let (project, id) = (run.project_id.clone(), run.ticket_id);
        // Answered and waiting for a slot: the owner at its tab wants it on now.
        let waits = self
            .with_db(|db| db.ticket(&project, id))
            .ok()
            .flatten()
            .is_some_and(|t| t.state == TicketState::InProgress && machine::waiting_for_slot(&t));
        if waits {
            if let Err(e) = self.start_waiting(&project, id) {
                eventlog::log(format!("owner message on {project}/T-{id} failed: {e:#}"));
            }
            return;
        }
        let ask = match self.with_db(|db| open_ask(db, &project, id)) {
            Ok(a) => a,
            Err(e) => {
                eventlog::log(format!("owner message on {project}/T-{id} failed: {e:#}"));
                return;
            }
        };
        let answer = ask.as_ref().and_then(|a| plain_answer(a, text));
        let unsure = ask.is_some() && answer.is_none();
        let input = Input::OwnerReply {
            text: text.to_string(),
            answer,
        };
        // Stopped while its answer waited: typing in the tab resumes it, and
        // the answer goes with it, as a Resume would carry it.
        let kept = self.kept_answer(&project, id);
        if let Err(e) = self.input(&project, id, input) {
            eventlog::log(format!("owner message on {project}/T-{id} failed: {e:#}"));
        } else if let Some(kept) = kept.filter(|_| self.kept_answer(&project, id).is_none()) {
            if let Err(e) = self.hand_answer(&run, &kept) {
                eventlog::log(format!("kept answer for {project}/T-{id} not sent: {e:#}"));
            }
        } else if unsure {
            let (m, cv) = &self.inner.signal;
            if let Some(slot @ AskSlot::Open) = lock(m).asks.get_mut(&run.id) {
                *slot = AskSlot::Typed;
                cv.notify_all();
            }
        }
    }

    fn arm_permission_timer(&self, run: &Run) {
        let cfg = snapshot(run).unwrap_or_default();
        if cfg.permission_mode == PermissionMode::BypassPermissions {
            // Still recorded, so a close finds the open; nothing to time.
            self.arm_timer(&run.agent_id, run, &cfg, None);
            return;
        }
        self.arm_timer(&run.agent_id, run, &cfg, Some(Input::PermissionStale));
    }

    /// Record `agent`'s open permission prompt and, with `stale`, apply it to
    /// the ticket if the prompt is still open after `blocked_after_secs`.
    pub(super) fn arm_timer(
        &self,
        agent: &str,
        run: &Run,
        cfg: &BoardConfig,
        stale: Option<Input>,
    ) {
        let generation = {
            let mut p = lock(&self.inner.perms);
            p.0 += 1;
            let g = p.0;
            p.1.insert(agent.to_string(), g);
            g
        };
        let Some(stale) = stale else {
            return;
        };
        let eng = self.clone();
        let (agent, project, id) = (agent.to_string(), run.project_id.clone(), run.ticket_id);
        let secs = cfg.blocked_after_secs;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(secs));
            if lock(&eng.inner.perms).1.get(&agent) != Some(&generation) {
                return;
            }
            if let Err(e) = eng.input(&project, id, stale) {
                eventlog::log(format!(
                    "permission timer on {project}/T-{id} failed: {e:#}"
                ));
            }
        });
    }

    /// Remove a ticket from the board, whatever its state. A live run is torn
    /// down as on reset: agent stopped, tab archived, worktree and branch
    /// deleted (commits included). The rows go first, under the lock, so a
    /// start still setting up sees the ticket gone and cleans up after itself.
    /// An epic goes with its sub-tasks, all rows in one step so nothing is
    /// scheduled against a half-deleted epic. Refused while checks or a merge
    /// are in flight, or a sub-task waits on the lead to resolve a conflict.
    pub fn delete(&self, project: &str, id: u32) -> Result<()> {
        let gone = self.with_db(|db| {
            let t = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let mut all = vec![t.clone()];
            if t.kind == TicketKind::Epic {
                all.extend(db.children(project, id)?);
            }
            for t in &all {
                if t.sub_status.as_deref() == Some(machine::SUB_CONFLICT) {
                    return Err(anyhow!(
                        "{} is waiting on the lead to resolve a merge; reset it first",
                        t.label()
                    ));
                }
                if machine::busy(t) {
                    return Err(anyhow!(
                        "{} is {}; wait for it to finish before deleting",
                        t.label(),
                        t.sub_status.as_deref().unwrap_or("busy")
                    ));
                }
            }
            let mut gone = Vec::with_capacity(all.len());
            // Sub-tasks first, so their rows never outlive the epic's.
            for t in all.into_iter().rev() {
                let run = db.active_run(project, t.id)?;
                let planner = db.plan_agent(project, t.id)?;
                let checker = db.auto_plan(project, t.id)?.and_then(|a| a.checker);
                let now = self.host().now_ms();
                db.close_stops(project, t.id, EndedBy::Owner, "deleted", now)?;
                db.delete_ticket(project, t.id, now)?;
                gone.push((t, run, planner, checker));
            }
            Ok::<_, anyhow::Error>(gone)
        })?;
        for (ticket, run, planner, checker) in gone {
            self.close_checker(checker);
            let tid = ticket.id;
            // Its planning chat goes with it (it would otherwise linger, hidden, as a plain lead).
            if let Some(p) = planner {
                self.host().stop_agent(&p);
                self.host().archive_tab(&p);
            }
            eventlog::log(format!("ticket {project}/T-{tid} deleted"));
            lock(&self.inner.plan_seen).remove(&(project.to_string(), tid));
            super::screenshots::remove(&self.host().screenshots_root(), &ticket.screenshots);
            if let Some(r) = &run {
                lock(&self.inner.perms).1.remove(&r.agent_id);
                let teardown = vec![
                    machine::Effect::StopAgent,
                    machine::Effect::ArchiveTab,
                    machine::Effect::RemoveWorktree {
                        delete_branch: true,
                    },
                ];
                if let Err(e) = self.exec(project, &ticket, Some(r), teardown) {
                    eventlog::log(format!("ticket {project}/T-{tid} teardown failed: {e:#}"));
                }
            }
        }
        // Open `ticket_ask` / submit waiters see the ticket gone and return.
        self.wake_waiters();
        self.after(project);
        Ok(())
    }

    /// Hide every Done ticket from the board (nothing is deleted). Returns how many.
    pub fn archive_done(&self, project: &str) -> Result<usize> {
        let n = self.with_db(|db| db.archive_done(project))?;
        if n > 0 {
            eventlog::log(format!("ticket {project}: archived {n} done ticket(s)"));
            self.after(project);
        }
        Ok(n)
    }

    pub fn tickets(&self, project: &str) -> Result<Vec<Ticket>> {
        self.with_db(|db| db.tickets(project))
    }

    pub fn detail(&self, project: &str, id: u32) -> Result<TicketDetail> {
        self.with_db(|db| {
            let ticket = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            let run = db.active_run(project, id)?;
            let checks = match &run {
                Some(r) => db.checks(r.id)?,
                None => Vec::new(),
            };
            let events = db.events(project, id)?;
            Ok(TicketDetail {
                ticket,
                run,
                checks,
                events,
            })
        })
    }

    /// The ticket's checks are waiting for another ticket's to finish.
    pub fn checks_queued(&self, project: &str, id: u32) -> bool {
        self.checks_of(project, id)
            .is_some_and(|c| c.state == ChecksState::Waiting)
    }

    /// Where the ticket's checks stand, while it is at them.
    pub fn checks_of(&self, project: &str, id: u32) -> Option<ChecksDto> {
        self.check_entries(Some((project, id)))
            .into_iter()
            .rev()
            .find(|e| self.at_checks(&e.project, e.ticket, e.run))
            .map(|e| e.checks)
    }

    /// The same for every ticket's agent, by agent id.
    pub fn agent_checks(&self) -> HashMap<String, ChecksDto> {
        // Oldest first, so the newest check of an agent wins.
        self.check_entries(None)
            .into_iter()
            .filter(|e| self.at_checks(&e.project, e.ticket, e.run))
            .map(|e| (e.agent, e.checks))
            .collect()
    }

    /// Block until no worker thread is running (test hook).
    pub fn idle(&self) {
        let (m, cv) = &self.inner.workers;
        let mut n = lock(m);
        while *n > 0 {
            n = cv.wait(n).unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[cfg(test)]
#[path = "tests/engine_tests.rs"]
mod tests;
