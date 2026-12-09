//! Pure ticket state machine. No IO, no clock: the engine feeds `Input`s and
//! executes the returned `Effect`s, persisting `Step` as the new ticket state.

use serde_json::{json, Value};

use super::config::BoardConfig;
use super::{Run, Ticket, TicketState, REBASE_QUEUED, REBASE_SENT};

pub const BLOCK_ASK: &str = "ask";
pub const BLOCK_PERMISSION: &str = "permission";
pub const BLOCK_STOPPED: &str = "stopped";
pub const BLOCK_CHECKS: &str = "checks";
pub const BLOCK_ERROR: &str = "error";
pub const BLOCK_MERGE: &str = "merge";

pub const NO_SUMMARY_NUDGE: &str = "Submit again with a summary: what changed and why, how you verified it, anything the reviewer should look at.";

pub const SUB_RUNNING_CHECKS: &str = "running checks";
pub const SUB_MERGING: &str = "merging";
/// A reviewer agent is reviewing the ticket in Review.
pub const SUB_REVIEWING: &str = "reviewing";

/// Kind prefix of a stored `blocked_reason` (`"<kind>: <detail>"`).
pub fn block_kind(reason: &str) -> &str {
    reason.split_once(':').map_or(reason, |(k, _)| k)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Start,
    /// Start of an epic: the engine passes its sub-task count.
    StartEpic {
        children: usize,
    },
    TurnEnded,
    PermissionOpened,
    PermissionClosed,
    PermissionStale,
    TabExited {
        error: Option<String>,
    },
    Ask {
        question: String,
    },
    Answered {
        answer: String,
    },
    Submit {
        summary: String,
        has_commits: bool,
        dirty: bool,
    },
    ChecksPassed,
    ChecksFailed {
        output_tail: String,
    },
    Approve,
    MergeOk,
    MergeFailed {
        error: String,
        conflict: bool,
    },
    SendBack {
        notes: String,
    },
    /// The base branch moved past the ticket's branch. `conflicts` are the
    /// paths `git merge-tree` reports when merging the base in (empty: clean).
    BaseMoved {
        conflicts: Vec<String>,
    },
    /// The board merged the base into the ticket's branch while merging.
    CaughtUp {
        base: String,
    },
    ResetToBacklog,
    ManualMove {
        to: TicketState,
    },
    Resume {
        note: Option<String>,
    },
    /// The owner typed in the ticket's tab. Their message is the prompt, so
    /// this only moves a Blocked ticket back to In Progress (an `ask` block
    /// counts as answered).
    OwnerReply {
        text: String,
    },
    /// The owner stopped the ticket's tab.
    OwnerStopped,
    /// The reviewer passed the ticket.
    ReviewPass {
        summary: String,
    },
    /// The reviewer sent the ticket back to its agent.
    ReviewSendBack {
        notes: String,
    },
    /// The reviewer tab died or ended without a verdict.
    ReviewerFailed {
        error: String,
    },
}

impl Input {
    fn name(&self) -> &'static str {
        match self {
            Input::Start => "start",
            Input::StartEpic { .. } => "start",
            Input::TurnEnded => "turn_ended",
            Input::PermissionOpened => "permission_opened",
            Input::PermissionClosed => "permission_closed",
            Input::PermissionStale => "permission_stale",
            Input::TabExited { .. } => "tab_exited",
            Input::Ask { .. } => "ask",
            Input::Answered { .. } => "answered",
            Input::Submit { .. } => "submit",
            Input::ChecksPassed => "checks_passed",
            Input::ChecksFailed { .. } => "checks_failed",
            Input::Approve => "approve",
            Input::MergeOk => "merge_ok",
            Input::MergeFailed { .. } => "merge_failed",
            Input::SendBack { .. } => "send_back",
            Input::BaseMoved { .. } => "base_moved",
            Input::CaughtUp { .. } => "caught_up",
            Input::ResetToBacklog => "reset_to_backlog",
            Input::ManualMove { .. } => "manual_move",
            Input::Resume { .. } => "resume",
            Input::OwnerReply { .. } => "owner_reply",
            Input::OwnerStopped => "owner_stopped",
            Input::ReviewPass { .. } => "review_pass",
            Input::ReviewSendBack { .. } => "review_send_back",
            Input::ReviewerFailed { .. } => "reviewer_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    CreateWorktreeAndTab,
    /// (BoardConfig template field name, extra: notes / output)
    Prompt(String, Option<String>),
    RunChecks,
    Merge,
    /// Start the read-only reviewer tab for the ticket in Review.
    StartReviewer,
    /// Stop and archive the ticket's reviewer tab (no-op without one).
    StopReviewer,
    ArchiveTab,
    RemoveWorktree {
        delete_branch: bool,
    },
    StopAgent,
    Notify(TicketState),
    FlagBehindBaseOthers,
    /// Tell the agent its branch conflicts with the moved base. The engine
    /// delivers it when the agent is idle, or steers it in after
    /// `rebase_steer_after_secs`, and tracks the status on the ticket.
    /// `reset`: the conflict set changed, so an already-sent message is stale.
    /// `idle`: the agent just ended its turn.
    DeliverRebase {
        reset: bool,
        idle: bool,
    },
    /// Advisor escalation: switch the agent to `to`. The executor records the
    /// `advisor_escalated` event and the run's new model only once it worked.
    SetModel {
        from: Option<String>,
        to: String,
        reason: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunDelta {
    pub nudges: Option<u32>,
    pub check_failures: Option<u32>,
    pub review_rounds: Option<u32>,
    pub conflict_attempts: Option<u32>,
    /// Run outcome to record when the run ends.
    pub ended: Option<String>,
}

/// Full new ticket status after an input (not a diff): `to`, `sub_status`,
/// `blocked_reason`, `behind_base` and `base_conflicts` replace the ticket's
/// current values.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub to: TicketState,
    pub sub_status: Option<String>,
    pub blocked_reason: Option<String>,
    pub behind_base: bool,
    pub base_conflicts: Vec<String>,
    pub effects: Vec<Effect>,
    pub events: Vec<(String, Value)>,
    pub run_delta: RunDelta,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachineError {
    NotAllowed { from: TicketState, input: String },
}

impl std::fmt::Display for MachineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MachineError::NotAllowed { from, input } => {
                write!(f, "{input} not allowed from {}", from.as_str())
            }
        }
    }
}

impl std::error::Error for MachineError {}

fn not_allowed(t: &Ticket, input: &Input) -> MachineError {
    MachineError::NotAllowed {
        from: t.state,
        input: input.name().to_string(),
    }
}

pub(super) fn busy(t: &Ticket) -> bool {
    matches!(
        t.sub_status.as_deref(),
        Some(SUB_RUNNING_CHECKS) | Some(SUB_MERGING) | Some(SUB_REVIEWING)
    )
}

impl Step {
    /// No change: same state, sub_status, reason and flag; nothing to do.
    fn stay(t: &Ticket) -> Step {
        Step {
            to: t.state,
            sub_status: t.sub_status.clone(),
            blocked_reason: t.blocked_reason.clone(),
            behind_base: t.behind_base,
            base_conflicts: t.base_conflicts.clone(),
            effects: Vec::new(),
            events: Vec::new(),
            run_delta: RunDelta::default(),
        }
    }

    /// Move to `to` with sub_status and blocked_reason cleared.
    fn go(&mut self, to: TicketState) {
        self.to = to;
        self.sub_status = None;
        self.blocked_reason = None;
    }

    /// Into Review. With the reviewer on, the ticket waits in Review as
    /// `reviewing` while a reviewer tab runs; the owner is notified on its
    /// verdict instead.
    fn enter_review(&mut self, cfg: &BoardConfig) {
        self.go(TicketState::Review);
        if cfg.reviewer_enabled {
            self.sub_status = Some(SUB_REVIEWING.into());
            self.effects.push(Effect::StartReviewer);
        }
    }

    /// The reviewer is done without handing the ticket on: back to Review for
    /// the owner, who is notified.
    fn review_for_owner(&mut self, cfg: &BoardConfig) {
        self.sub_status = None;
        self.effects.push(Effect::StopReviewer);
        if cfg.notify_on.contains(&TicketState::Review) {
            self.effects.push(Effect::Notify(TicketState::Review));
        }
    }

    fn block(&mut self, kind: &str, detail: &str) {
        self.go(TicketState::Blocked);
        self.blocked_reason = Some(format!("{kind}: {detail}"));
    }

    fn event(&mut self, kind: &str, payload: Value) {
        self.events.push((kind.to_string(), payload));
    }

    /// Advisor escalation: ask for a switch to the advisor model.
    /// No-op when the advisor is off or the run is already on that model.
    fn escalate(&mut self, cfg: &BoardConfig, reason: &str) {
        let Some(to) = cfg.escalation_target() else {
            return;
        };
        self.effects.push(Effect::SetModel {
            from: cfg.agent_model(),
            to,
            reason: reason.to_string(),
        });
    }

    fn prompt(&mut self, key: &str, extra: Option<&str>) {
        self.effects
            .push(Effect::Prompt(key.to_string(), extra.map(String::from)));
    }

    /// Back to the agent after review/merge: a fresh work cycle.
    fn resume_agent(&mut self) {
        self.go(TicketState::InProgress);
        self.run_delta.nudges = Some(0);
        self.run_delta.check_failures = Some(0);
    }

    fn reset(&mut self) {
        self.go(TicketState::Backlog);
        self.behind_base = false;
        self.base_conflicts.clear();
        self.effects.push(Effect::StopAgent);
        // The tab's worktree is about to go; the next Start makes a fresh tab.
        self.effects.push(Effect::ArchiveTab);
        self.effects.push(Effect::RemoveWorktree {
            delete_branch: true,
        });
        self.run_delta.ended = Some("reset".into());
    }

    fn approve(&mut self) {
        self.sub_status = Some(SUB_MERGING.into());
        self.effects.push(Effect::Merge);
        self.event("approve", json!({}));
    }
}

pub fn step(
    t: &Ticket,
    run: Option<&Run>,
    cfg: &BoardConfig,
    input: Input,
) -> Result<Step, MachineError> {
    let mut s = Step::stay(t);
    let reason = apply(t, run, cfg, input, &mut s)?;
    // `state` event and notification only when the state actually changes.
    if s.to != t.state {
        s.event(
            "state",
            json!({"from": t.state.as_str(), "to": s.to.as_str(), "reason": reason}),
        );
        if s.to == TicketState::Review || s.to == TicketState::Backlog {
            s.behind_base = false;
            s.base_conflicts.clear();
        }
        let reviewing = s.sub_status.as_deref() == Some(SUB_REVIEWING);
        if cfg.notify_on.contains(&s.to) && !reviewing {
            s.effects.push(Effect::Notify(s.to));
        }
    } else if s.to == TicketState::Blocked && cfg.notify_on.contains(&s.to) {
        // Blocked again for a different reason (e.g. a stale block, then the
        // agent asks): worth one alert. The same reason never re-alerts.
        let kind = |r: &Option<String>| r.as_deref().map(|r| block_kind(r).to_string());
        if kind(&s.blocked_reason) != kind(&t.blocked_reason) {
            s.effects.push(Effect::Notify(s.to));
        }
    }
    if s.to != t.state {
        // Back to work with a rebase message still waiting: deliver it now.
        let delivers = s
            .effects
            .iter()
            .any(|e| matches!(e, Effect::DeliverRebase { .. }));
        if s.to == TicketState::InProgress
            && t.rebase_status.as_deref() == Some(REBASE_QUEUED)
            && !delivers
        {
            s.effects.push(Effect::DeliverRebase {
                reset: false,
                idle: false,
            });
        }
    }
    Ok(s)
}

fn apply(
    t: &Ticket,
    run: Option<&Run>,
    cfg: &BoardConfig,
    input: Input,
    s: &mut Step,
) -> Result<&'static str, MachineError> {
    use TicketState::*;
    let in_progress = t.state == InProgress;
    let in_review = t.state == Review;
    let reason_kind = t.blocked_reason.as_deref().map(block_kind);
    // A Blocked ticket whose block is only a guess that the agent is stuck
    // (stale permission prompt, stopped turn) still lets the agent act: it
    // submits or asks, which proves it is alive.
    let agent_active = in_progress
        || (t.state == Blocked && matches!(reason_kind, Some(BLOCK_PERMISSION | BLOCK_STOPPED)));
    match &input {
        Input::Start => {
            if t.state != Backlog {
                return Err(not_allowed(t, &input));
            }
            s.go(InProgress);
            s.effects.push(Effect::CreateWorktreeAndTab);
            Ok("started")
        }
        Input::StartEpic { children } => {
            if t.state != Backlog || *children == 0 {
                return Err(not_allowed(t, &input));
            }
            s.go(InProgress);
            s.effects.push(Effect::CreateWorktreeAndTab);
            Ok("started")
        }
        Input::TurnEnded => {
            if !in_progress || busy(t) {
                return Ok("");
            }
            let nudges = run.map_or(0, |r| r.nudges);
            if nudges < cfg.max_nudges {
                if t.rebase_status.as_deref() == Some(REBASE_QUEUED) {
                    // The turn ended with the rebase message still waiting:
                    // that is the instruction, not a generic nudge.
                    s.effects.push(Effect::DeliverRebase {
                        reset: false,
                        idle: true,
                    });
                } else {
                    s.prompt("nudge_prompt", None);
                }
                s.run_delta.nudges = Some(nudges + 1);
                s.event("nudge", json!({"nudges": nudges + 1}));
                Ok("")
            } else {
                s.block(BLOCK_STOPPED, "agent stopped without finishing");
                Ok("agent stopped without finishing")
            }
        }
        Input::PermissionOpened => Ok(""),
        Input::PermissionStale => {
            if !in_progress || busy(t) {
                return Ok("");
            }
            s.block(BLOCK_PERMISSION, "agent is waiting on a permission prompt");
            Ok("permission pending")
        }
        Input::PermissionClosed => {
            if t.state == Blocked && reason_kind == Some(BLOCK_PERMISSION) {
                s.go(InProgress);
                Ok("permission resolved")
            } else {
                Ok("")
            }
        }
        Input::TabExited { error } => {
            if !in_progress {
                return Ok("");
            }
            s.block(BLOCK_ERROR, error.as_deref().unwrap_or("agent tab exited"));
            Ok("agent tab exited")
        }
        Input::Ask { question } => {
            if busy(t) {
                return Ok("");
            }
            if !agent_active {
                return Err(not_allowed(t, &input));
            }
            s.block(BLOCK_ASK, question);
            s.event("ask", json!({"question": question}));
            if cfg.advisor_escalate_on_ask {
                s.escalate(cfg, "agent asked a question");
            }
            Ok("agent asked a question")
        }
        Input::Answered { answer } => {
            if t.state != Blocked || reason_kind != Some(BLOCK_ASK) {
                return Err(not_allowed(t, &input));
            }
            s.go(InProgress);
            s.event("answer", json!({"answer": answer}));
            Ok("question answered")
        }
        Input::Submit {
            summary,
            has_commits,
            dirty,
        } => {
            if !agent_active || busy(t) {
                return Err(not_allowed(t, &input));
            }
            // The agent is demonstrably working: a stale permission/stopped
            // block is over. Later branches may move on from here.
            if t.state == Blocked {
                s.go(InProgress);
            }
            if *dirty {
                s.prompt(
                    "nudge_prompt",
                    Some("Commit your changes before submitting."),
                );
                s.event("submit_rejected", json!({"reason": "uncommitted changes"}));
                return Ok("");
            }
            if !has_commits && cfg.require_commits_to_submit {
                s.prompt(
                    "nudge_prompt",
                    Some("Make at least one commit before submitting."),
                );
                s.event("submit_rejected", json!({"reason": "no commits"}));
                return Ok("");
            }
            if summary.trim().is_empty() {
                s.prompt("nudge_prompt", Some(NO_SUMMARY_NUDGE));
                s.event("submit_rejected", json!({"reason": "no summary"}));
                return Ok("");
            }
            s.event("submit", json!({"summary": summary}));
            if cfg.check_command.trim().is_empty() {
                s.event("checks_skipped", json!({}));
                s.enter_review(cfg);
                Ok("submitted")
            } else {
                s.sub_status = Some(SUB_RUNNING_CHECKS.into());
                s.effects.push(Effect::RunChecks);
                Ok("")
            }
        }
        Input::ChecksPassed => {
            if !in_progress || t.sub_status.as_deref() != Some(SUB_RUNNING_CHECKS) {
                return Ok("");
            }
            s.event("checks_passed", json!({}));
            s.enter_review(cfg);
            Ok("checks passed")
        }
        Input::ChecksFailed { output_tail } => {
            if in_review && t.sub_status.as_deref() == Some(SUB_MERGING) {
                // The pre-merge re-run failed: back to the agent with the output.
                s.resume_agent();
                s.event("checks_failed", json!({"output_tail": output_tail}));
                s.prompt("checks_failed_prompt", Some(output_tail));
                return Ok("pre-merge checks failed");
            }
            if !in_progress || t.sub_status.as_deref() != Some(SUB_RUNNING_CHECKS) {
                return Ok("");
            }
            let failures = run.map_or(0, |r| r.check_failures) + 1;
            s.run_delta.check_failures = Some(failures);
            s.event(
                "checks_failed",
                json!({"failures": failures, "output_tail": output_tail}),
            );
            if failures < cfg.max_check_retries {
                s.sub_status = None;
                let n = cfg.advisor_escalate_after_check_failures;
                if n > 0 && failures >= n {
                    s.escalate(cfg, &format!("checks failed {failures} times"));
                }
                s.prompt("checks_failed_prompt", Some(output_tail));
                Ok("")
            } else {
                let detail = format!("checks failed {failures} times");
                s.block(BLOCK_CHECKS, &detail);
                Ok("checks failed")
            }
        }
        Input::Approve => approve_from(t, &input, s),
        Input::MergeOk => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_MERGING) {
                return Ok("");
            }
            s.go(Done);
            if cfg.archive_tab_on_done {
                s.effects.push(Effect::ArchiveTab);
            }
            s.effects.push(Effect::RemoveWorktree {
                delete_branch: cfg.delete_branch_on_merge,
            });
            s.effects.push(Effect::FlagBehindBaseOthers);
            s.run_delta.ended = Some("merged".into());
            Ok("merged")
        }
        Input::MergeFailed { error, conflict } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_MERGING) {
                return Ok("");
            }
            if !conflict {
                s.sub_status = None;
                s.event("merge_error", json!({"error": error}));
                Ok("")
            } else if cfg.auto_rebase_on_behind {
                s.resume_agent();
                s.event("merge_conflict", json!({"error": error}));
                s.prompt("rebase_prompt", Some(error));
                Ok("merge conflict, rebasing")
            } else {
                s.block(BLOCK_MERGE, error);
                s.event("merge_conflict", json!({"error": error}));
                Ok("merge conflict")
            }
        }
        Input::SendBack { notes } => {
            if !in_review || busy(t) {
                return Err(not_allowed(t, &input));
            }
            s.resume_agent();
            s.event("send_back", json!({"notes": notes}));
            s.prompt("send_back_prompt", Some(notes));
            Ok("sent back")
        }
        Input::ReviewPass { summary } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_REVIEWING) {
                return Ok("");
            }
            s.event(
                "review_pass",
                json!({"summary": summary, "auto_merge": cfg.reviewer_auto_merge}),
            );
            if cfg.reviewer_auto_merge {
                s.sub_status = Some(SUB_MERGING.into());
                s.effects.push(Effect::StopReviewer);
                s.effects.push(Effect::Merge);
            } else {
                s.review_for_owner(cfg);
            }
            Ok("")
        }
        Input::ReviewSendBack { notes } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_REVIEWING) {
                return Ok("");
            }
            let rounds = run.map_or(0, |r| r.review_rounds);
            if rounds >= cfg.reviewer_max_rounds {
                s.event(
                    "review_gave_up",
                    json!({"notes": notes, "rounds": rounds, "max_rounds": cfg.reviewer_max_rounds}),
                );
                s.review_for_owner(cfg);
                return Ok("");
            }
            s.resume_agent();
            s.effects.push(Effect::StopReviewer);
            s.run_delta.review_rounds = Some(rounds + 1);
            s.event(
                "review_send_back",
                json!({"notes": notes, "round": rounds + 1, "max_rounds": cfg.reviewer_max_rounds}),
            );
            s.prompt("send_back_prompt", Some(notes));
            Ok("sent back by reviewer")
        }
        Input::ReviewerFailed { error } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_REVIEWING) {
                return Ok("");
            }
            s.event("reviewer_failed", json!({"error": error}));
            s.review_for_owner(cfg);
            Ok("")
        }
        Input::BaseMoved { conflicts } => {
            if matches!(t.state, Backlog | Done) {
                return Ok("");
            }
            // A clean move is caught up by the board on approve; only a real
            // conflict needs the agent, and only once per conflict.
            s.behind_base = true;
            s.base_conflicts = conflicts.clone();
            if !t.behind_base {
                s.event("behind_base", json!({}));
            }
            let newly = !conflicts.is_empty() && t.base_conflicts.is_empty();
            if newly {
                s.event("base_conflict", json!({"paths": conflicts}));
            }
            let changed = *conflicts != t.base_conflicts;
            if !conflicts.is_empty() && cfg.auto_rebase_on_behind && !busy(t) {
                if in_review {
                    // The agent is idle with the ticket parked in Review: take it
                    // back, so it rebases without the owner doing anything.
                    s.resume_agent();
                    s.event("base_conflict_sent_back", json!({"paths": conflicts}));
                    s.effects.push(Effect::DeliverRebase {
                        reset: true,
                        idle: true,
                    });
                } else if in_progress
                    && (changed || t.rebase_status.as_deref() != Some(REBASE_SENT))
                {
                    s.effects.push(Effect::DeliverRebase {
                        reset: changed,
                        idle: false,
                    });
                }
            }
            Ok("")
        }
        Input::CaughtUp { base } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_MERGING) {
                return Ok("");
            }
            s.behind_base = false;
            s.base_conflicts.clear();
            s.event("caught_up", json!({"base": base}));
            Ok("")
        }
        Input::Resume { note } => {
            if t.state != Blocked {
                return Err(not_allowed(t, &input));
            }
            s.resume_agent();
            s.event("resume", json!({"note": note}));
            s.prompt("nudge_prompt", note.as_deref());
            Ok("resumed")
        }
        Input::OwnerStopped => {
            if !in_progress || busy(t) {
                return Ok("");
            }
            s.block(BLOCK_STOPPED, "stopped by you; resume or reset");
            Ok("stopped by owner")
        }
        Input::OwnerReply { text } => {
            if t.state != Blocked {
                return Ok("");
            }
            if reason_kind == Some(BLOCK_ASK) {
                s.go(InProgress);
                s.event("answer", json!({"answer": text}));
                Ok("question answered in the tab")
            } else {
                s.resume_agent();
                s.event("resume", json!({"note": text}));
                Ok("owner replied in the tab")
            }
        }
        Input::ResetToBacklog => reset_from(t, &input, s),
        Input::ManualMove { to } => match (t.state, to) {
            (Review, Done) => approve_from(t, &input, s),
            (Blocked | InProgress | Review, Backlog) => reset_from(t, &input, s),
            _ => Err(not_allowed(t, &input)),
        },
    }
}

fn approve_from(t: &Ticket, input: &Input, s: &mut Step) -> Result<&'static str, MachineError> {
    if t.state != TicketState::Review || busy(t) {
        return Err(not_allowed(t, input));
    }
    s.approve();
    Ok("")
}

fn reset_from(t: &Ticket, input: &Input, s: &mut Step) -> Result<&'static str, MachineError> {
    match t.state {
        TicketState::Done => Err(not_allowed(t, input)),
        TicketState::Backlog => Ok(""),
        // Checks or a merge are in flight; resetting would tear down under them.
        _ if busy(t) => Err(not_allowed(t, input)),
        _ => {
            s.reset();
            Ok("reset to backlog")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::CreatedBy;

    fn ticket(state: TicketState) -> Ticket {
        Ticket {
            id: 1,
            project_id: "p".into(),
            title: "t".into(),
            description: String::new(),
            acceptance: String::new(),
            state,
            sub_status: None,
            position: 0,
            blocked_reason: None,
            created_by: CreatedBy::User,
            proposed: false,
            progress: None,
            behind_base: false,
            created_ms: 0,
            updated_ms: 0,
            screenshots: Vec::new(),
            starts_after: None,
            base_conflicts: Vec::new(),
            rebase_status: None,
            rebase_at: None,
            kind: crate::tickets::TicketKind::Task,
            parent_id: None,
        }
    }

    fn blocked(kind: &str) -> Ticket {
        let mut t = ticket(TicketState::Blocked);
        t.blocked_reason = Some(format!("{kind}: x"));
        t
    }

    fn sub(state: TicketState, sub: &str) -> Ticket {
        let mut t = ticket(state);
        t.sub_status = Some(sub.into());
        t
    }

    fn run(nudges: u32, check_failures: u32) -> Run {
        Run {
            id: 1,
            ticket_id: 1,
            project_id: "p".into(),
            agent_id: "a".into(),
            branch: "b".into(),
            worktree_path: "/w".into(),
            base_sha: "s".into(),
            config_json: "{}".into(),
            started_ms: 0,
            ended_ms: None,
            outcome: None,
            nudges,
            check_failures,
            created_count: 0,
            reviewed_sha: None,
            review_rounds: 0,
            review_agent_id: None,
            review_raised: 0,
            conflict_attempts: 0,
        }
    }

    fn cfg() -> BoardConfig {
        BoardConfig::default()
    }

    fn cfg_checks() -> BoardConfig {
        BoardConfig {
            check_command: "make test".into(),
            ..cfg()
        }
    }

    fn submit(has_commits: bool, dirty: bool) -> Input {
        Input::Submit {
            summary: "done".into(),
            has_commits,
            dirty,
        }
    }

    fn submit_with(summary: &str) -> Input {
        Input::Submit {
            summary: summary.into(),
            has_commits: true,
            dirty: false,
        }
    }

    fn prompt(key: &str, extra: Option<&str>) -> Effect {
        Effect::Prompt(key.into(), extra.map(String::from))
    }

    fn has_event(s: &Step, kind: &str) -> bool {
        s.events.iter().any(|(k, _)| k == kind)
    }

    fn not_allowed(r: Result<Step, MachineError>) -> bool {
        matches!(r, Err(MachineError::NotAllowed { .. }))
    }

    fn assert_noop(t: &Ticket, s: &Step) {
        assert_eq!(s.to, t.state);
        assert_eq!(s.sub_status, t.sub_status);
        assert_eq!(s.blocked_reason, t.blocked_reason);
        assert!(s.effects.is_empty(), "{:?}", s.effects);
        assert!(s.events.is_empty(), "{:?}", s.events);
    }

    #[test]
    fn start_epic_needs_children_and_backlog() {
        let s = step(
            &ticket(TicketState::Backlog),
            None,
            &cfg(),
            Input::StartEpic { children: 2 },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.effects, vec![Effect::CreateWorktreeAndTab]);
        assert!(has_event(&s, "state"));
        assert!(not_allowed(step(
            &ticket(TicketState::Backlog),
            None,
            &cfg(),
            Input::StartEpic { children: 0 }
        )));
        for st in [
            TicketState::InProgress,
            TicketState::Blocked,
            TicketState::Review,
            TicketState::Done,
        ] {
            assert!(not_allowed(step(
                &ticket(st),
                None,
                &cfg(),
                Input::StartEpic { children: 2 }
            )));
        }
    }

    #[test]
    fn start_only_from_backlog() {
        let s = step(&ticket(TicketState::Backlog), None, &cfg(), Input::Start).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.effects, vec![Effect::CreateWorktreeAndTab]);
        assert!(has_event(&s, "state"));
        for st in [
            TicketState::InProgress,
            TicketState::Blocked,
            TicketState::Review,
            TicketState::Done,
        ] {
            assert!(
                not_allowed(step(&ticket(st), None, &cfg(), Input::Start)),
                "{st:?}"
            );
        }
    }

    #[test]
    fn turn_end_nudges_then_blocks() {
        let c = BoardConfig {
            max_nudges: 1,
            ..cfg()
        };
        let t = ticket(TicketState::InProgress);
        let s = step(&t, Some(&run(0, 0)), &c, Input::TurnEnded).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.effects, vec![prompt("nudge_prompt", None)]);
        assert_eq!(s.run_delta.nudges, Some(1));
        assert!(has_event(&s, "nudge"));
        assert!(!has_event(&s, "state"));

        let s = step(&t, Some(&run(1, 0)), &c, Input::TurnEnded).unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        let r = s.blocked_reason.unwrap();
        assert_eq!(block_kind(&r), BLOCK_STOPPED);
        assert!(r.contains("agent stopped without finishing"));
        assert!(s.effects.contains(&Effect::Notify(TicketState::Blocked)));
    }

    #[test]
    fn turn_end_noise_is_noop() {
        for t in [
            ticket(TicketState::Backlog),
            ticket(TicketState::Review),
            blocked(BLOCK_ASK),
            sub(TicketState::InProgress, SUB_RUNNING_CHECKS),
            sub(TicketState::Review, SUB_MERGING),
        ] {
            let s = step(&t, Some(&run(0, 0)), &cfg(), Input::TurnEnded).unwrap();
            assert_noop(&t, &s);
        }
    }

    #[test]
    fn permission_flow() {
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &cfg(), Input::PermissionOpened).unwrap();
        assert_noop(&t, &s);
        let s = step(&t, None, &cfg(), Input::PermissionStale).unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(block_kind(&s.blocked_reason.unwrap()), BLOCK_PERMISSION);

        let b = blocked(BLOCK_PERMISSION);
        let s = step(&b, None, &cfg(), Input::PermissionClosed).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.blocked_reason, None);

        // Blocked for another reason: closing a permission doesn't unblock.
        let b = blocked(BLOCK_ASK);
        let s = step(&b, None, &cfg(), Input::PermissionClosed).unwrap();
        assert_noop(&b, &s);
        let r = ticket(TicketState::Review);
        assert_noop(
            &r,
            &step(&r, None, &cfg(), Input::PermissionClosed).unwrap(),
        );
    }

    #[test]
    fn submit_and_ask_recover_from_stale_blocks() {
        for kind in [BLOCK_PERMISSION, BLOCK_STOPPED] {
            let b = blocked(kind);
            let s = step(&b, None, &cfg(), submit(true, false)).unwrap();
            assert_eq!(s.to, TicketState::Review, "submit from {kind}");
            assert_eq!(s.blocked_reason, None);
            // Dirty submit: back in progress, nudged to commit.
            let s = step(&b, None, &cfg(), submit(true, true)).unwrap();
            assert_eq!(s.to, TicketState::InProgress, "dirty submit from {kind}");
            assert_eq!(s.blocked_reason, None);
            let ask = Input::Ask {
                question: "q?".into(),
            };
            let s = step(&b, None, &cfg(), ask).unwrap();
            assert_eq!(s.to, TicketState::Blocked);
            assert_eq!(block_kind(s.blocked_reason.as_deref().unwrap()), BLOCK_ASK);
            // Different reason: one alert for the new block.
            assert!(s.effects.contains(&Effect::Notify(TicketState::Blocked)));
        }
        // Other blocks still refuse.
        for kind in [BLOCK_ASK, BLOCK_ERROR, BLOCK_CHECKS] {
            let b = blocked(kind);
            assert!(not_allowed(step(&b, None, &cfg(), submit(true, false))));
        }
    }

    #[test]
    fn no_repeat_alert_for_same_block() {
        let b = blocked(BLOCK_PERMISSION);
        let s = step(&b, None, &cfg(), Input::PermissionStale).unwrap();
        assert_noop(&b, &s);
        let b = blocked(BLOCK_STOPPED);
        let s = step(&b, None, &cfg(), Input::TurnEnded).unwrap();
        assert!(!s.effects.contains(&Effect::Notify(TicketState::Blocked)));
        // Stale on an in-progress ticket alerts exactly once.
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &cfg(), Input::PermissionStale).unwrap();
        let n = s
            .effects
            .iter()
            .filter(|e| matches!(e, Effect::Notify(_)))
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn ask_and_answer() {
        let t = ticket(TicketState::InProgress);
        let s = step(
            &t,
            None,
            &cfg(),
            Input::Ask {
                question: "which db?".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        let r = s.blocked_reason.clone().unwrap();
        assert_eq!(block_kind(&r), BLOCK_ASK);
        assert!(r.contains("which db?"));
        assert!(has_event(&s, "ask"));

        let b = Ticket {
            blocked_reason: Some(r),
            ..ticket(TicketState::Blocked)
        };
        let s = step(
            &b,
            None,
            &cfg(),
            Input::Answered {
                answer: "pg".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.blocked_reason, None);
        assert!(has_event(&s, "answer"));

        let b = blocked(BLOCK_STOPPED);
        assert!(not_allowed(step(
            &b,
            None,
            &cfg(),
            Input::Answered { answer: "x".into() }
        )));
        assert!(not_allowed(step(
            &ticket(TicketState::Review),
            None,
            &cfg(),
            Input::Ask {
                question: "q".into()
            }
        )));
    }

    #[test]
    fn tab_exit_blocks_with_error() {
        let t = ticket(TicketState::InProgress);
        let s = step(
            &t,
            None,
            &cfg(),
            Input::TabExited {
                error: Some("boom".into()),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        let r = s.blocked_reason.unwrap();
        assert_eq!(block_kind(&r), BLOCK_ERROR);
        assert!(r.contains("boom"));
        let s = step(&t, None, &cfg(), Input::TabExited { error: None }).unwrap();
        assert!(s.blocked_reason.unwrap().contains("agent tab exited"));
        let r = ticket(TicketState::Review);
        assert_noop(
            &r,
            &step(&r, None, &cfg(), Input::TabExited { error: None }).unwrap(),
        );
    }

    #[test]
    fn submit_dirty_asks_to_commit() {
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &cfg_checks(), submit(true, true)).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.sub_status, None);
        assert_eq!(
            s.effects,
            vec![prompt(
                "nudge_prompt",
                Some("Commit your changes before submitting.")
            )]
        );
        assert!(!s.effects.contains(&Effect::RunChecks));
    }

    #[test]
    fn submit_without_commits_refused() {
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &cfg_checks(), submit(false, false)).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(
            s.effects,
            vec![prompt(
                "nudge_prompt",
                Some("Make at least one commit before submitting.")
            )]
        );
        // Allowed when config doesn't require commits.
        let c = BoardConfig {
            require_commits_to_submit: false,
            ..cfg_checks()
        };
        let s = step(&t, None, &c, submit(false, false)).unwrap();
        assert_eq!(s.effects, vec![Effect::RunChecks]);
    }

    #[test]
    fn submit_without_summary_refused() {
        let t = ticket(TicketState::InProgress);
        for blank in ["", "   ", "\n\t "] {
            for c in [cfg(), cfg_checks()] {
                let s = step(&t, None, &c, submit_with(blank)).unwrap();
                assert_eq!(s.to, TicketState::InProgress);
                assert_eq!(s.sub_status, None);
                assert_eq!(
                    s.effects,
                    vec![prompt("nudge_prompt", Some(NO_SUMMARY_NUDGE))]
                );
                assert!(!has_event(&s, "submit"));
                let (_, p) = s
                    .events
                    .iter()
                    .find(|(k, _)| k == "submit_rejected")
                    .unwrap();
                assert_eq!(p["reason"], "no summary");
            }
        }
        // A short but non-empty summary is accepted.
        let s = step(&t, None, &cfg_checks(), submit_with("ok")).unwrap();
        assert_eq!(s.effects, vec![Effect::RunChecks]);
        assert!(has_event(&s, "submit"));
    }

    #[test]
    fn submit_runs_checks() {
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &cfg_checks(), submit(true, false)).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_RUNNING_CHECKS));
        assert_eq!(s.effects, vec![Effect::RunChecks]);
        let (_, p) = s.events.iter().find(|(k, _)| k == "submit").unwrap();
        assert_eq!(p["summary"], "done");
        // Submitting again while checks run is refused.
        let busy = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        assert!(not_allowed(step(
            &busy,
            None,
            &cfg_checks(),
            submit(true, false)
        )));
        assert!(not_allowed(step(
            &ticket(TicketState::Review),
            None,
            &cfg(),
            submit(true, false)
        )));
    }

    #[test]
    fn empty_check_command_skips_to_review() {
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &cfg(), submit(true, false)).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status, None);
        assert!(!s.effects.contains(&Effect::RunChecks));
        assert!(has_event(&s, "checks_skipped"));
        assert!(has_event(&s, "state"));
        assert!(s.effects.contains(&Effect::Notify(TicketState::Review)));
    }

    #[test]
    fn checks_passed_enters_review_and_clears_behind() {
        let mut t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        t.behind_base = true;
        let s = step(&t, None, &cfg_checks(), Input::ChecksPassed).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status, None);
        assert!(!s.behind_base);
        assert!(has_event(&s, "checks_passed"));
        // Stale result after the ticket moved on is ignored.
        let r = ticket(TicketState::Backlog);
        assert_noop(
            &r,
            &step(&r, None, &cfg_checks(), Input::ChecksPassed).unwrap(),
        );
    }

    fn advisor_cfg() -> BoardConfig {
        BoardConfig {
            advisor_enabled: true,
            max_check_retries: 5,
            ..cfg_checks()
        }
    }

    fn escalated(s: &Step) -> bool {
        s.effects
            .iter()
            .any(|e| matches!(e, Effect::SetModel { .. }))
    }

    fn fail_with(c: &BoardConfig, prior: u32) -> Step {
        let t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        let r = run(0, prior);
        step(
            &t,
            Some(&r),
            c,
            Input::ChecksFailed {
                output_tail: "x".into(),
            },
        )
        .unwrap()
    }

    #[test]
    fn advisor_escalates_on_second_check_failure() {
        let c = advisor_cfg();
        assert!(
            !escalated(&fail_with(&c, 0)),
            "first failure stays on the base model"
        );
        let s = fail_with(&c, 1);
        assert!(s.effects.contains(&Effect::SetModel {
            from: Some("claude-sonnet-5-5".into()),
            to: "claude-opus-5-5".into(),
            reason: "checks failed 2 times".into(),
        }));
        assert!(
            !has_event(&s, "advisor_escalated"),
            "recorded by the executor once the switch worked"
        );
        // The model switch goes out before the retry prompt.
        let at = |f: fn(&Effect) -> bool| s.effects.iter().position(f).unwrap();
        assert!(
            at(|e| matches!(e, Effect::SetModel { .. })) < at(|e| matches!(e, Effect::Prompt(..)))
        );
    }

    #[test]
    fn advisor_escalates_when_agent_asks() {
        let t = ticket(TicketState::InProgress);
        let ask = || Input::Ask {
            question: "which db?".into(),
        };
        let s = step(&t, None, &advisor_cfg(), ask()).unwrap();
        assert!(escalated(&s));
        let off = BoardConfig {
            advisor_escalate_on_ask: false,
            ..advisor_cfg()
        };
        assert!(!escalated(&step(&t, None, &off, ask()).unwrap()));
    }

    #[test]
    fn sonnet_only_run_never_escalates() {
        let t = ticket(TicketState::InProgress);
        // Advisor off: nothing escalates, however often checks fail or the agent asks.
        let off = BoardConfig {
            max_check_retries: 9,
            ..cfg_checks()
        };
        for prior in 0..5 {
            assert!(!escalated(&fail_with(&off, prior)));
        }
        assert!(!escalated(
            &step(
                &t,
                None,
                &off,
                Input::Ask {
                    question: "q".into()
                }
            )
            .unwrap()
        ));
        // Advisor on but no trigger fired: a clean submit and a pass never switch models.
        let on = advisor_cfg();
        assert!(!escalated(&fail_with(&on, 0)));
        assert!(!escalated(
            &step(&t, None, &on, submit(true, false)).unwrap()
        ));
        let r = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        assert!(!escalated(
            &step(&r, None, &on, Input::ChecksPassed).unwrap()
        ));
        // Threshold 0 disables the check-failure trigger.
        let never = BoardConfig {
            advisor_escalate_after_check_failures: 0,
            ..on
        };
        assert!(!escalated(&fail_with(&never, 3)));
    }

    #[test]
    fn advisor_escalates_once() {
        // The snapshot after an escalation has model = advisor model.
        let done = BoardConfig {
            model: Some("claude-opus-5-5".into()),
            ..advisor_cfg()
        };
        assert!(!escalated(&fail_with(&done, 2)));
    }

    #[test]
    fn checks_fail_retries_then_blocks() {
        let c = BoardConfig {
            max_check_retries: 3,
            ..cfg_checks()
        };
        let t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        let fail = || Input::ChecksFailed {
            output_tail: "oops".into(),
        };
        for (prior, expect) in [(0, 1), (1, 2)] {
            let s = step(&t, Some(&run(0, prior)), &c, fail()).unwrap();
            assert_eq!(s.to, TicketState::InProgress);
            assert_eq!(s.sub_status, None);
            assert_eq!(
                s.effects,
                vec![prompt("checks_failed_prompt", Some("oops"))]
            );
            assert_eq!(s.run_delta.check_failures, Some(expect));
            assert!(has_event(&s, "checks_failed"));
        }
        let s = step(&t, Some(&run(0, 2)), &c, fail()).unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(s.sub_status, None);
        let r = s.blocked_reason.unwrap();
        assert_eq!(block_kind(&r), BLOCK_CHECKS);
        assert!(r.ends_with("checks failed 3 times"), "{r}");
        assert_eq!(s.run_delta.check_failures, Some(3));
    }

    #[test]
    fn approve_starts_merge() {
        let t = ticket(TicketState::Review);
        let s = step(&t, None, &cfg_checks(), Input::Approve).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert_eq!(s.effects, vec![Effect::Merge]);
        assert!(!has_event(&s, "state"));
        assert!(not_allowed(step(
            &ticket(TicketState::InProgress),
            None,
            &cfg(),
            Input::Approve
        )));
        assert!(not_allowed(step(
            &sub(TicketState::Review, SUB_MERGING),
            None,
            &cfg(),
            Input::Approve
        )));
    }

    #[test]
    fn merge_ok_cleans_up_per_config() {
        let t = sub(TicketState::Review, SUB_MERGING);
        let s = step(&t, Some(&run(0, 0)), &cfg(), Input::MergeOk).unwrap();
        assert_eq!(s.to, TicketState::Done);
        assert_eq!(s.sub_status, None);
        assert_eq!(s.run_delta.ended.as_deref(), Some("merged"));
        assert!(s.effects.contains(&Effect::ArchiveTab));
        assert!(s.effects.contains(&Effect::RemoveWorktree {
            delete_branch: true
        }));
        assert!(s.effects.contains(&Effect::FlagBehindBaseOthers));

        let c = BoardConfig {
            archive_tab_on_done: false,
            delete_branch_on_merge: false,
            ..cfg()
        };
        let s = step(&t, Some(&run(0, 0)), &c, Input::MergeOk).unwrap();
        assert!(!s.effects.contains(&Effect::ArchiveTab));
        assert!(s.effects.contains(&Effect::RemoveWorktree {
            delete_branch: false
        }));
    }

    #[test]
    fn merge_conflict_rebases_or_blocks() {
        let t = sub(TicketState::Review, SUB_MERGING);
        let fail = |conflict| Input::MergeFailed {
            error: "CONFLICT in a.rs".into(),
            conflict,
        };
        let s = step(&t, None, &cfg(), fail(true)).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.sub_status, None);
        assert_eq!(
            s.effects,
            vec![prompt("rebase_prompt", Some("CONFLICT in a.rs"))]
        );

        let c = BoardConfig {
            auto_rebase_on_behind: false,
            ..cfg()
        };
        let s = step(&t, None, &c, fail(true)).unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(block_kind(&s.blocked_reason.unwrap()), BLOCK_MERGE);
    }

    #[test]
    fn merge_error_stays_in_review() {
        let t = sub(TicketState::Review, SUB_MERGING);
        let s = step(
            &t,
            None,
            &cfg(),
            Input::MergeFailed {
                error: "disk full".into(),
                conflict: false,
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status, None);
        assert_eq!(s.blocked_reason, None);
        assert!(has_event(&s, "merge_error"));
        assert!(!has_event(&s, "state"));
    }

    #[test]
    fn send_back_returns_to_agent() {
        let t = ticket(TicketState::Review);
        let s = step(
            &t,
            Some(&run(1, 2)),
            &cfg(),
            Input::SendBack {
                notes: "fix x".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.effects, vec![prompt("send_back_prompt", Some("fix x"))]);
        assert!(has_event(&s, "send_back"));
        assert_eq!(s.run_delta.nudges, Some(0));
        assert_eq!(s.run_delta.check_failures, Some(0));
        assert!(not_allowed(step(
            &ticket(TicketState::InProgress),
            None,
            &cfg(),
            Input::SendBack { notes: "n".into() }
        )));
    }

    fn moved(paths: &[&str]) -> Input {
        Input::BaseMoved {
            conflicts: paths.iter().map(|p| p.to_string()).collect(),
        }
    }

    #[test]
    fn clean_base_move_only_flags() {
        // No agent is prompted for a clean move, whatever the state or config.
        for st in [
            TicketState::InProgress,
            TicketState::Review,
            TicketState::Blocked,
        ] {
            let t = ticket(st);
            let s = step(&t, None, &cfg(), moved(&[])).unwrap();
            assert_eq!(s.to, st);
            assert!(s.behind_base);
            assert!(s.base_conflicts.is_empty());
            assert!(s.effects.is_empty(), "{st:?}: {:?}", s.effects);
            assert!(has_event(&s, "behind_base"));
            assert!(!has_event(&s, "base_conflict"));
        }
        // Backlog / Done: nothing.
        for st in [TicketState::Backlog, TicketState::Done] {
            let t = ticket(st);
            assert_noop(&t, &step(&t, None, &cfg(), moved(&[])).unwrap());
        }
    }

    fn deliver(reset: bool, idle: bool) -> Effect {
        Effect::DeliverRebase { reset, idle }
    }

    #[test]
    fn conflicting_base_move_delivers_rebase_for_in_progress() {
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &cfg(), moved(&["a.rs", "b.rs"])).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.base_conflicts, vec!["a.rs", "b.rs"]);
        assert_eq!(s.effects, vec![deliver(true, false)]);
        assert!(has_event(&s, "base_conflict"));
        // Same conflict set, message already sent: nothing more.
        let mut sent = t.clone();
        sent.behind_base = true;
        sent.base_conflicts = vec!["a.rs".into(), "b.rs".into()];
        sent.rebase_status = Some(REBASE_SENT.into());
        let s = step(&sent, None, &cfg(), moved(&["a.rs", "b.rs"])).unwrap();
        assert!(s.effects.is_empty(), "{:?}", s.effects);
        // Same set, still queued: re-evaluate (no reset, so no duplicate).
        let mut queued = sent.clone();
        queued.rebase_status = Some(REBASE_QUEUED.into());
        let s = step(&queued, None, &cfg(), moved(&["a.rs", "b.rs"])).unwrap();
        assert_eq!(s.effects, vec![deliver(false, false)]);
        // The conflict set changed: the sent message is stale, deliver again.
        let s = step(&sent, None, &cfg(), moved(&["a.rs", "c.rs"])).unwrap();
        assert_eq!(s.effects, vec![deliver(true, false)]);
        assert_eq!(s.base_conflicts, vec!["a.rs", "c.rs"]);
        // A later clean move clears the conflict.
        let s = step(&sent, None, &cfg(), moved(&[])).unwrap();
        assert!(s.base_conflicts.is_empty() && s.behind_base);
        assert!(s.effects.is_empty());
        // auto_rebase off: flagged, no message.
        let c = BoardConfig {
            auto_rebase_on_behind: false,
            ..cfg()
        };
        let s = step(&t, None, &c, moved(&["a.rs"])).unwrap();
        assert!(s.effects.is_empty());
        assert_eq!(s.base_conflicts, vec!["a.rs"]);
    }

    #[test]
    fn turn_end_with_queued_rebase_delivers_it_instead_of_nudging() {
        let mut t = ticket(TicketState::InProgress);
        t.rebase_status = Some(REBASE_QUEUED.into());
        let s = step(&t, Some(&run(0, 0)), &cfg(), Input::TurnEnded).unwrap();
        assert_eq!(s.effects, vec![deliver(false, true)]);
        assert_eq!(s.run_delta.nudges, Some(1));
        t.rebase_status = Some(REBASE_SENT.into());
        let s = step(&t, Some(&run(0, 0)), &cfg(), Input::TurnEnded).unwrap();
        assert_eq!(s.effects, vec![prompt("nudge_prompt", None)]);
    }

    #[test]
    fn resume_with_queued_rebase_delivers_it() {
        let mut t = blocked(BLOCK_PERMISSION);
        t.rebase_status = Some(REBASE_QUEUED.into());
        let s = step(&t, None, &cfg(), Input::PermissionClosed).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert!(
            s.effects.contains(&deliver(false, false)),
            "{:?}",
            s.effects
        );
    }

    #[test]
    fn conflicting_base_move_in_review_sends_the_ticket_back() {
        let t = ticket(TicketState::Review);
        let s = step(&t, None, &cfg(), moved(&["a.rs"])).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.base_conflicts, vec!["a.rs"]);
        assert_eq!(s.effects, vec![deliver(true, true)]);
        assert!(has_event(&s, "base_conflict_sent_back"));
        // auto_rebase off, or a merge in flight: stays in Review.
        let c = BoardConfig {
            auto_rebase_on_behind: false,
            ..cfg()
        };
        let s = step(&t, None, &c, moved(&["a.rs"])).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert!(s.effects.is_empty());
        let m = sub(TicketState::Review, SUB_MERGING);
        let s = step(&m, None, &cfg(), moved(&["a.rs"])).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert!(s.effects.is_empty());
    }

    #[test]
    fn caught_up_clears_flags_while_merging_only() {
        let mut t = sub(TicketState::Review, SUB_MERGING);
        t.behind_base = true;
        let s = step(
            &t,
            None,
            &cfg(),
            Input::CaughtUp {
                base: "main".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert!(!s.behind_base);
        assert!(s.effects.is_empty());
        assert!(has_event(&s, "caught_up"));
        let r = ticket(TicketState::Review);
        assert_noop(
            &r,
            &step(
                &r,
                None,
                &cfg(),
                Input::CaughtUp {
                    base: "main".into(),
                },
            )
            .unwrap(),
        );
    }

    #[test]
    fn entering_review_or_backlog_clears_conflicts() {
        let mut t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        t.behind_base = true;
        t.base_conflicts = vec!["a.rs".into()];
        let s = step(&t, None, &cfg_checks(), Input::ChecksPassed).unwrap();
        assert!(s.base_conflicts.is_empty() && !s.behind_base);
        let mut b = blocked(BLOCK_STOPPED);
        b.base_conflicts = vec!["a.rs".into()];
        let s = step(&b, None, &cfg(), Input::ResetToBacklog).unwrap();
        assert!(s.base_conflicts.is_empty());
    }

    #[test]
    fn review_to_done_drag_is_approve() {
        let t = ticket(TicketState::Review);
        let drag = step(
            &t,
            None,
            &cfg(),
            Input::ManualMove {
                to: TicketState::Done,
            },
        )
        .unwrap();
        let approve = step(&t, None, &cfg(), Input::Approve).unwrap();
        assert_eq!(drag, approve);
    }

    #[test]
    fn illegal_drag_rejected() {
        let cases = [
            (TicketState::Backlog, TicketState::Review),
            (TicketState::Backlog, TicketState::InProgress),
            (TicketState::Backlog, TicketState::Done),
            (TicketState::InProgress, TicketState::Done),
            (TicketState::InProgress, TicketState::Review),
            (TicketState::Blocked, TicketState::Done),
            (TicketState::Review, TicketState::InProgress),
            (TicketState::Done, TicketState::Backlog),
            (TicketState::Done, TicketState::Review),
        ];
        for (from, to) in cases {
            assert!(
                not_allowed(step(&ticket(from), None, &cfg(), Input::ManualMove { to })),
                "{from:?}->{to:?}"
            );
        }
    }

    #[test]
    fn reset_from_blocked_stops_and_removes() {
        let t = blocked(BLOCK_STOPPED);
        let s = step(&t, Some(&run(1, 1)), &cfg(), Input::ResetToBacklog).unwrap();
        assert_eq!(s.to, TicketState::Backlog);
        assert_eq!(s.blocked_reason, None);
        assert_eq!(s.sub_status, None);
        assert_eq!(
            s.effects,
            vec![
                Effect::StopAgent,
                Effect::ArchiveTab,
                Effect::RemoveWorktree {
                    delete_branch: true
                }
            ]
        );
        assert_eq!(s.run_delta.ended.as_deref(), Some("reset"));
        // Manual drag to Backlog behaves identically from Blocked/InProgress/Review.
        for st in [
            TicketState::Blocked,
            TicketState::InProgress,
            TicketState::Review,
        ] {
            let t = ticket(st);
            let a = step(
                &t,
                Some(&run(0, 0)),
                &cfg(),
                Input::ManualMove {
                    to: TicketState::Backlog,
                },
            )
            .unwrap();
            let b = step(&t, Some(&run(0, 0)), &cfg(), Input::ResetToBacklog).unwrap();
            assert_eq!(a, b);
        }
        assert!(not_allowed(step(
            &ticket(TicketState::Done),
            None,
            &cfg(),
            Input::ResetToBacklog
        )));
    }

    #[test]
    fn notify_respects_config() {
        let c = BoardConfig {
            notify_on: vec![],
            ..cfg()
        };
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &c, submit(true, false)).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert!(!s.effects.iter().any(|e| matches!(e, Effect::Notify(_))));
    }

    #[test]
    fn state_event_payload() {
        let s = step(&ticket(TicketState::Backlog), None, &cfg(), Input::Start).unwrap();
        let (_, p) = s.events.iter().find(|(k, _)| k == "state").unwrap();
        assert_eq!(p["from"], "backlog");
        assert_eq!(p["to"], "in_progress");
        assert!(p["reason"].is_string());
    }

    #[test]
    fn resume_from_any_blocked_kind() {
        for kind in [
            BLOCK_ASK,
            BLOCK_PERMISSION,
            BLOCK_STOPPED,
            BLOCK_CHECKS,
            BLOCK_ERROR,
            BLOCK_MERGE,
        ] {
            let t = blocked(kind);
            let s = step(
                &t,
                Some(&run(3, 3)),
                &cfg(),
                Input::Resume {
                    note: Some("go on".into()),
                },
            )
            .unwrap();
            assert_eq!(s.to, TicketState::InProgress, "{kind}");
            assert_eq!(s.blocked_reason, None);
            assert_eq!(s.sub_status, None);
            assert_eq!(s.run_delta.nudges, Some(0));
            assert_eq!(s.run_delta.check_failures, Some(0));
            assert_eq!(s.effects, vec![prompt("nudge_prompt", Some("go on"))]);
            assert!(has_event(&s, "state"));
        }
        let s = step(
            &blocked(BLOCK_STOPPED),
            None,
            &cfg(),
            Input::Resume { note: None },
        )
        .unwrap();
        assert_eq!(s.effects, vec![prompt("nudge_prompt", None)]);
    }

    #[test]
    fn resume_not_allowed_outside_blocked() {
        for st in [
            TicketState::Backlog,
            TicketState::InProgress,
            TicketState::Review,
            TicketState::Done,
        ] {
            assert!(
                not_allowed(step(
                    &ticket(st),
                    None,
                    &cfg(),
                    Input::Resume { note: None }
                )),
                "{st:?}"
            );
        }
    }

    #[test]
    fn ask_while_running_checks_is_noop() {
        let t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        let s = step(
            &t,
            None,
            &cfg(),
            Input::Ask {
                question: "which?".into(),
            },
        )
        .unwrap();
        assert_noop(&t, &s);
    }

    #[test]
    fn stale_permission_while_running_checks_is_noop() {
        let t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        assert_noop(&t, &step(&t, None, &cfg(), Input::PermissionStale).unwrap());
        assert_noop(
            &t,
            &step(&t, None, &cfg(), Input::PermissionOpened).unwrap(),
        );
    }

    #[test]
    fn tab_exit_while_running_checks_blocks() {
        let t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        let s = step(&t, None, &cfg(), Input::TabExited { error: None }).unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(s.sub_status, None);
        assert!(s
            .blocked_reason
            .as_deref()
            .unwrap()
            .starts_with(BLOCK_ERROR));
        // The in-flight check result then arrives against the blocked ticket: no-op.
        let mut b = ticket(TicketState::Blocked);
        b.blocked_reason = s.blocked_reason.clone();
        assert_noop(&b, &step(&b, None, &cfg(), Input::ChecksPassed).unwrap());
        assert_noop(
            &b,
            &step(
                &b,
                None,
                &cfg(),
                Input::ChecksFailed {
                    output_tail: "x".into(),
                },
            )
            .unwrap(),
        );
    }

    #[test]
    fn tab_exit_while_merging_is_noop() {
        let t = sub(TicketState::Review, SUB_MERGING);
        assert_noop(
            &t,
            &step(&t, None, &cfg(), Input::TabExited { error: None }).unwrap(),
        );
    }

    #[test]
    fn checks_failed_while_merging_sends_back_with_output() {
        let t = sub(TicketState::Review, SUB_MERGING);
        let s = step(
            &t,
            Some(&run(0, 2)),
            &cfg(),
            Input::ChecksFailed {
                output_tail: "boom".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.sub_status, None);
        assert!(!s.behind_base);
        assert!(s.effects.contains(&Effect::Prompt(
            "checks_failed_prompt".into(),
            Some("boom".into())
        )));
        assert!(has_event(&s, "checks_failed"));
    }

    #[test]
    fn reset_refused_while_merging() {
        let t = sub(TicketState::Review, SUB_MERGING);
        assert!(not_allowed(step(&t, None, &cfg(), Input::ResetToBacklog)));
        assert!(not_allowed(step(
            &t,
            None,
            &cfg(),
            Input::ManualMove {
                to: TicketState::Backlog
            }
        )));
        let c = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        assert!(not_allowed(step(&c, None, &cfg(), Input::ResetToBacklog)));
    }
    #[test]
    fn owner_reply_in_blocked_tab_resumes_without_prompt() {
        for kind in [
            BLOCK_ASK,
            BLOCK_PERMISSION,
            BLOCK_STOPPED,
            BLOCK_CHECKS,
            BLOCK_ERROR,
            BLOCK_MERGE,
        ] {
            let s = step(
                &blocked(kind),
                Some(&run(3, 3)),
                &cfg(),
                Input::OwnerReply {
                    text: "carry on".into(),
                },
            )
            .unwrap();
            assert_eq!(s.to, TicketState::InProgress, "{kind}");
            assert_eq!(s.blocked_reason, None);
            assert!(
                !s.effects.iter().any(|e| matches!(e, Effect::Prompt(..))),
                "the owner's message is the prompt: {kind}"
            );
            if kind == BLOCK_ASK {
                assert!(has_event(&s, "answer"));
            } else {
                assert!(has_event(&s, "resume"));
                assert_eq!(s.run_delta.nudges, Some(0));
            }
        }
    }

    #[test]
    fn owner_reply_outside_blocked_is_noop() {
        for st in [
            TicketState::Backlog,
            TicketState::InProgress,
            TicketState::Review,
            TicketState::Done,
        ] {
            let t = ticket(st);
            let s = step(&t, None, &cfg(), Input::OwnerReply { text: "hi".into() }).unwrap();
            assert_eq!(s.to, st);
            assert!(s.effects.is_empty() && s.events.is_empty(), "{st:?}");
        }
    }
    #[test]
    fn owner_stop_blocks_in_progress_only() {
        let s = step(
            &ticket(TicketState::InProgress),
            None,
            &cfg(),
            Input::OwnerStopped,
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(
            s.blocked_reason.as_deref(),
            Some("stopped: stopped by you; resume or reset")
        );
        for st in [
            TicketState::Backlog,
            TicketState::Review,
            TicketState::Done,
            TicketState::Blocked,
        ] {
            let s = step(&ticket(st), None, &cfg(), Input::OwnerStopped).unwrap();
            assert_eq!(s.to, st);
        }
        let busy_t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        let s = step(&busy_t, None, &cfg(), Input::OwnerStopped).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
    }

    fn cfg_reviewer() -> BoardConfig {
        BoardConfig {
            reviewer_enabled: true,
            ..cfg_checks()
        }
    }

    fn reviewing() -> Ticket {
        sub(TicketState::Review, SUB_REVIEWING)
    }

    fn run_rounds(rounds: u32) -> Run {
        Run {
            review_rounds: rounds,
            ..run(0, 0)
        }
    }

    #[test]
    fn checks_passed_with_reviewer_enters_reviewing() {
        let t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        let s = step(&t, None, &cfg_reviewer(), Input::ChecksPassed).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_REVIEWING));
        assert_eq!(s.effects, vec![Effect::StartReviewer]);
        assert!(!s.effects.contains(&Effect::Notify(TicketState::Review)));
        assert!(has_event(&s, "checks_passed"));
    }

    #[test]
    fn checks_passed_with_reviewer_off_is_unchanged() {
        let t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        let s = step(&t, None, &cfg_checks(), Input::ChecksPassed).unwrap();
        assert_eq!(s.sub_status, None);
        assert_eq!(s.effects, vec![Effect::Notify(TicketState::Review)]);
    }

    #[test]
    fn checks_skipped_with_reviewer_goes_to_reviewing() {
        let cfg = BoardConfig {
            reviewer_enabled: true,
            ..cfg()
        };
        let t = ticket(TicketState::InProgress);
        let s = step(&t, None, &cfg, submit(true, false)).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_REVIEWING));
        assert_eq!(s.effects, vec![Effect::StartReviewer]);
        assert!(has_event(&s, "checks_skipped"));
    }

    #[test]
    fn review_pass_auto_merge_approves() {
        let cfg = BoardConfig {
            reviewer_auto_merge: true,
            ..cfg_reviewer()
        };
        let s = step(
            &reviewing(),
            None,
            &cfg,
            Input::ReviewPass {
                summary: "good".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert_eq!(s.effects, vec![Effect::StopReviewer, Effect::Merge]);
        assert!(has_event(&s, "review_pass"));
    }

    #[test]
    fn review_pass_without_auto_merge_waits_for_owner() {
        let s = step(
            &reviewing(),
            None,
            &cfg_reviewer(),
            Input::ReviewPass {
                summary: "good".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status, None);
        assert_eq!(
            s.effects,
            vec![Effect::StopReviewer, Effect::Notify(TicketState::Review)]
        );
        let ev = s.events.iter().find(|(k, _)| k == "review_pass").unwrap();
        assert_eq!(ev.1["summary"], "good");
        assert_eq!(ev.1["auto_merge"], false);
        assert!(!s.effects.contains(&Effect::Merge));
    }

    #[test]
    fn review_send_back_resumes_agent_and_counts_round() {
        let s = step(
            &reviewing(),
            Some(&run_rounds(1)),
            &cfg_reviewer(),
            Input::ReviewSendBack {
                notes: "fix x".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.sub_status, None);
        assert_eq!(
            s.effects,
            vec![
                Effect::StopReviewer,
                prompt("send_back_prompt", Some("fix x"))
            ]
        );
        assert_eq!(s.run_delta.review_rounds, Some(2));
        assert_eq!(s.run_delta.nudges, Some(0));
        assert!(has_event(&s, "review_send_back"));
    }

    #[test]
    fn review_send_back_at_cap_stays_in_review() {
        let cfg = cfg_reviewer();
        let s = step(
            &reviewing(),
            Some(&run_rounds(cfg.reviewer_max_rounds)),
            &cfg,
            Input::ReviewSendBack {
                notes: "still bad".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status, None);
        assert!(has_event(&s, "review_gave_up"));
        assert!(!has_event(&s, "review_send_back"));
        assert_eq!(s.run_delta.review_rounds, None);
        assert_eq!(
            s.effects,
            vec![Effect::StopReviewer, Effect::Notify(TicketState::Review)]
        );
    }

    #[test]
    fn reviewer_failed_stops_and_notifies() {
        let s = step(
            &reviewing(),
            None,
            &cfg_reviewer(),
            Input::ReviewerFailed {
                error: "tab died".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status, None);
        assert!(has_event(&s, "reviewer_failed"));
        assert_eq!(
            s.effects,
            vec![Effect::StopReviewer, Effect::Notify(TicketState::Review)]
        );
    }

    #[test]
    fn verdict_ignored_when_not_reviewing() {
        for t in [
            ticket(TicketState::Review),
            sub(TicketState::Review, SUB_MERGING),
            ticket(TicketState::InProgress),
            ticket(TicketState::Done),
        ] {
            for i in [
                Input::ReviewPass {
                    summary: "s".into(),
                },
                Input::ReviewSendBack { notes: "n".into() },
                Input::ReviewerFailed { error: "e".into() },
            ] {
                let s = step(&t, None, &cfg_reviewer(), i).unwrap();
                assert_noop(&t, &s);
            }
        }
    }

    #[test]
    fn owner_actions_refused_while_reviewing() {
        let t = reviewing();
        for i in [
            Input::Approve,
            Input::ResetToBacklog,
            Input::SendBack { notes: "n".into() },
            Input::ManualMove {
                to: TicketState::Done,
            },
            Input::ManualMove {
                to: TicketState::Backlog,
            },
        ] {
            assert!(not_allowed(step(&t, None, &cfg_reviewer(), i)));
        }
        assert!(busy(&t));
    }
}
