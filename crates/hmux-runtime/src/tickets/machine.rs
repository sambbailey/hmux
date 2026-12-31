//! Pure ticket state machine. No IO, no clock: the engine feeds `Input`s and
//! executes the returned `Effect`s, persisting `Step` as the new ticket state.

use hmux_core::must_ask::MustAsk;
use serde_json::{json, Value};

use super::commands::AskOption;
use super::config::{BoardConfig, EpicQuestionsTo, MergerFor, ProofUnproved};
use super::proof::ProofOutcome;
use super::recover::{Recoveries, NOBODY_HERE};
use super::stops::StopKind;
use super::{
    CreatedBy, PlanStep, Run, Ticket, TicketKind, TicketState, REBASE_QUEUED, REBASE_SENT,
};

pub const BLOCK_ASK: &str = "ask";
pub const BLOCK_PERMISSION: &str = "permission";
pub const BLOCK_STOPPED: &str = "stopped";
pub const BLOCK_CHECKS: &str = "checks";
pub const BLOCK_ERROR: &str = "error";
pub const BLOCK_MERGE: &str = "merge";
/// A Backlog ticket whose start failed before it had an agent: it waits for
/// the owner's Start.
pub const BLOCK_START: &str = "start";
/// A Backlog ticket whose start failed on a full disk: it starts again by
/// itself once there is room.
pub const BLOCK_DISK: &str = "disk";

pub const NO_SUMMARY_NUDGE: &str = "Submit again with a summary: what changed and why, how you verified it, anything the reviewer should look at.";

pub const SUB_RUNNING_CHECKS: &str = "running checks";
pub const SUB_MERGING: &str = "merging";
/// Sent back on a full board: in Review until a slot frees, then the agent gets
/// what the `slot_wait` event kept for it.
pub const SUB_WAITING_SLOT: &str = "waiting for slot";
pub const SLOT_WAIT_EVENT: &str = "slot_wait";
/// A top-level merge is blocked by uncommitted changes in the base checkout and
/// retries. Not busy: the owner may still Approve, Send back or Reset.
pub const SUB_MERGE_WAIT: &str = "waiting for main checkout";
/// Seconds between unattended merge retries.
pub const MERGE_RETRY_SECS: u64 = 300;

/// The merger agent is settling a conflict.
pub const SUB_RESOLVING: &str = "resolving conflict";
/// The merger's result waits for the owner. Not busy: they may send it back.
pub const SUB_APPLY: &str = "waiting for you to apply";

/// What a ticket's merge conflicts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictWith {
    /// Commits on the base branch.
    Base,
    /// Uncommitted edits in its checkout.
    LocalEdits,
}

impl ConflictWith {
    pub fn as_str(self) -> &'static str {
        match self {
            ConflictWith::Base => "base",
            ConflictWith::LocalEdits => "local_edits",
        }
    }

    pub fn parse(s: &str) -> ConflictWith {
        match s {
            "local_edits" => ConflictWith::LocalEdits,
            _ => ConflictWith::Base,
        }
    }
}

/// hmux is proving the ticket in Review (not busy: the owner may act).
pub const SUB_PROVING: &str = "proving";

/// A reviewer agent is reviewing the ticket in Review.
pub const SUB_REVIEWING: &str = "reviewing";
/// The checks and the reviewer are both at work on a submitted ticket.
pub const SUB_CHECKING_AND_REVIEWING: &str = "checking and reviewing";
/// A sub-task passed review (or was approved) and waits for the lead's merge.
pub const SUB_READY: &str = "ready to merge";
/// A sub-task's merge into the epic branch conflicts; the lead resolves it.
pub const SUB_CONFLICT: &str = "conflict";

/// An epic's sub-tasks are all merged and the lead integrates (not busy: the
/// lead is working, the owner may act). Idle turn ends are nudged with the
/// integrate prompt, with one extra nudge for the merge turn's own end.
pub const SUB_INTEGRATING: &str = "integrating";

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
    /// A restart cut off the agent's turn or background commands.
    WorkLost,
    /// An epic lead's turn ended. The engine counts its sub-tasks: `ready`
    /// wait at "ready to merge", `conflicts` wait on the lead to resolve a
    /// merge, `questions` wait on the lead's answer, `open_children` are not
    /// Done yet.
    LeadTurnEnded {
        ready: usize,
        conflicts: usize,
        questions: usize,
        open_children: usize,
    },
    /// Every sub-task of the epic is Done: the lead integrates.
    SubtasksDone,
    /// The lead merges a sub-task that is ready to merge.
    LeadMerge,
    /// The epic is being reset: its merged (Done) sub-task goes back to
    /// Backlog too, its work lived on the epic branch that is going away.
    ResetWithEpic,
    PermissionOpened,
    PermissionClosed,
    PermissionStale,
    TabExited {
        error: Option<String>,
    },
    /// `question` is one line; `detail`, `file` and `approval` are optional
    /// extras the UI shows folded away, as an Open button, and as
    /// Approve / Request changes.
    Ask {
        question: String,
        detail: Option<String>,
        file: Option<String>,
        approval: bool,
        /// The agent's rating, 1 to 11. A rated question that gets here is
        /// above what agents may decide, so only the owner answers it.
        level: Option<u32>,
        /// Why an 11 must reach the owner.
        must_ask_reason: Option<MustAsk>,
        options: Vec<AskOption>,
    },
    /// The agent settled something itself: log it (`event`, `payload`), and
    /// put the changed plan step in place if there is one.
    Decided {
        event: &'static str,
        payload: Value,
        step: Option<PlanStep>,
    },
    Answered {
        answer: String,
        /// The owner typed it in the agent's tab: it goes on at once, over
        /// the limit if need be. From anywhere else it waits for a slot.
        in_tab: bool,
    },
    Submit {
        summary: String,
        has_commits: bool,
        dirty: bool,
    },
    /// A scheduled check found nothing to change. The tool has already made
    /// sure the branch holds no work.
    NothingToDo {
        reason: String,
    },
    ChecksPassed,
    /// `ChecksPassed` for an epic whose sub-tasks are not all Done (the engine
    /// rewrites it into this): it must not merge.
    ChecksPassedHeld {
        open_children: usize,
    },
    ChecksFailed {
        output_tail: String,
    },
    Approve,
    /// The merge a restart cut off, taken up again.
    MergeRestart,
    MergeOk,
    MergeFailed {
        error: String,
        conflict: bool,
    },
    /// The branch moved after it was submitted, so nothing was merged: the
    /// new commits need a look first. Never retried as it stands.
    BranchChanged {
        error: String,
    },
    /// The base checkout's uncommitted changes, or a git lock file, block the
    /// merge; it retries.
    MergeWaiting {
        error: String,
        /// Tell the owner: set on the first wait of a stop only.
        alert: bool,
    },
    /// The wait is over and the merge runs again.
    MergeResume,
    /// The merge conflicts and the merger takes over.
    ConflictFound {
        with: ConflictWith,
        paths: Vec<String>,
    },
    /// The merger settled it.
    MergerDone {
        with: ConflictWith,
        /// What the owner did, when it was the owner (Accept).
        owner: Option<String>,
    },
    /// The merger's result is for the owner to apply.
    MergerHeld {
        why: String,
    },
    /// The attempt ended without a result; `alert` once none are left.
    MergerFailed {
        alert: Option<String>,
        /// What the owner did, when it was the owner (Send back, or Accept
        /// of a result the files outran).
        owner: Option<String>,
    },
    SendBack {
        notes: String,
    },
    /// A waiting ticket takes its slot: the prompt it was held back from,
    /// or the answer it was given while the board was full.
    SlotFree {
        prompt: String,
        extra: String,
        answer: Option<String>,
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
        /// What `text` answers an open question with, when it can only be that.
        answer: Option<String>,
    },
    /// The owner stopped the ticket's tab.
    OwnerStopped,
    /// The reviewer passed the ticket.
    ReviewPass {
        summary: String,
    },
    /// The reviewer passed an epic that still has sub-tasks which are not Done
    /// (the engine rewrites `ReviewPass` into this): it must not merge, the
    /// owner decides.
    ReviewPassHeld {
        summary: String,
        open_children: usize,
    },
    /// The reviewer sent the ticket back to its agent.
    ReviewSendBack {
        notes: String,
    },
    /// The reviewer tab died or ended without a verdict.
    ReviewerFailed {
        error: String,
    },
    /// Proof passed (proved, partly or nothing to run) on `sha`.
    ProofPass {
        outcome: ProofOutcome,
        reason: Option<String>,
        sha: String,
    },
    /// Nothing failed, and nothing could be proved either.
    ProofHeld {
        why: String,
    },
    ProofSendBack {
        notes: String,
    },
    /// Proof couldn't run: never a pass.
    ProofFailed {
        error: String,
    },
}

impl Input {
    fn name(&self) -> &'static str {
        match self {
            Input::Start => "start",
            Input::StartEpic { .. } => "start",
            Input::TurnEnded => "turn_ended",
            Input::WorkLost => "work_lost",
            Input::LeadTurnEnded { .. } => "lead_turn_ended",
            Input::SubtasksDone => "subtasks_done",
            Input::LeadMerge => "lead_merge",
            Input::ResetWithEpic => "reset_with_epic",
            Input::PermissionOpened => "permission_opened",
            Input::PermissionClosed => "permission_closed",
            Input::PermissionStale => "permission_stale",
            Input::TabExited { .. } => "tab_exited",
            Input::Ask { .. } => "ask",
            Input::Decided { .. } => "decide",
            Input::Answered { .. } => "answered",
            Input::Submit { .. } => "submit",
            Input::NothingToDo { .. } => "nothing_to_do",
            Input::ChecksPassed | Input::ChecksPassedHeld { .. } => "checks_passed",
            Input::ChecksFailed { .. } => "checks_failed",
            Input::Approve => "approve",
            Input::MergeRestart => "merge_restart",
            Input::MergeOk => "merge_ok",
            Input::MergeFailed { .. } => "merge_failed",
            Input::BranchChanged { .. } => "branch_changed",
            Input::MergeWaiting { .. } => "merge_waiting",
            Input::MergeResume => "merge_resume",
            Input::ConflictFound { .. } => "conflict_found",
            Input::MergerDone { .. } => "merger_done",
            Input::MergerHeld { .. } => "merger_held",
            Input::MergerFailed { .. } => "merger_failed",
            Input::SlotFree { .. } => "slot_free",
            Input::SendBack { .. } => "send_back",
            Input::BaseMoved { .. } => "base_moved",
            Input::CaughtUp { .. } => "caught_up",
            Input::ResetToBacklog => "reset_to_backlog",
            Input::ManualMove { .. } => "manual_move",
            Input::Resume { .. } => "resume",
            Input::OwnerReply { .. } => "owner_reply",
            Input::OwnerStopped => "owner_stopped",
            Input::ReviewPass { .. } => "review_pass",
            Input::ReviewPassHeld { .. } => "review_pass",
            Input::ReviewSendBack { .. } => "review_send_back",
            Input::ReviewerFailed { .. } => "reviewer_failed",
            Input::ProofPass { .. } => "proof_pass",
            Input::ProofHeld { .. } => "proof_held",
            Input::ProofSendBack { .. } => "proof_send_back",
            Input::ProofFailed { .. } => "proof_failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    CreateWorktreeAndTab,
    /// (BoardConfig template field name, extra: notes / output)
    Prompt(String, Option<String>),
    RunChecks,
    /// Cancel the ticket's checks, waiting or running (no-op without any).
    StopChecks,
    Merge,
    /// Start the read-only reviewer tab for the ticket in Review.
    StartReviewer,
    /// Hand the kept answer to the agent's open `ticket_ask`, or send it as
    /// a message when that call is gone.
    DeliverAnswer(String),
    /// Stop and archive the ticket's reviewer tab (no-op without one).
    StopReviewer,
    /// Start Proof on the ticket in Review.
    StartProof,
    /// Stop the ticket's Proof agent and app (no-op without them).
    StopProof,
    /// Unattended: refuse the agent's open permission prompt.
    DenyPermission,
    /// Unattended: run the merge again after `MERGE_RETRY_SECS`.
    MergeLater,
    /// Start the merger agent's tab on a conflict.
    StartMerger {
        with: ConflictWith,
        paths: Vec<String>,
    },
    /// Stop and archive the merger's tab (no-op without one).
    StopMerger,
    ArchiveTab,
    RemoveWorktree {
        delete_branch: bool,
    },
    StopAgent,
    Notify(TicketState),
    /// Alert the owner that a merge is waiting on the checkout, and why.
    NotifyMergeWaiting {
        error: String,
    },
    /// Take the Done ticket off the board.
    ArchiveTicket,
    FlagBehindBaseOthers,
    /// A sub-task merged into its epic branch.
    SubtaskMerged,
    /// Render `template` (a `BoardConfig` template key) with the sub-task's
    /// prompt variables plus `vars`, and prompt the parent epic's lead (queued
    /// if busy). No-op when the epic has no live run.
    TellLead {
        template: String,
        vars: Vec<(String, String)>,
    },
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
    pub proof_rounds: Option<u32>,
    /// The branch is no longer what Proof proved.
    pub unprove: bool,
    pub conflict_attempts: Option<u32>,
    /// Run outcome to record when the run ends.
    pub ended: Option<String>,
    /// Retries used, when this step used one.
    pub recoveries: Option<Recoveries>,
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
    /// A plan step the agent changed, to replace the one with its number.
    pub plan_step: Option<PlanStep>,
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
        Some(SUB_RUNNING_CHECKS)
            | Some(SUB_CHECKING_AND_REVIEWING)
            | Some(SUB_MERGING)
            | Some(SUB_REVIEWING)
            | Some(SUB_RESOLVING)
    )
}

/// A reviewer is wanted for this ticket.
pub(super) fn under_review(t: &Ticket) -> bool {
    t.state == TicketState::Review
        && matches!(
            t.sub_status.as_deref(),
            Some(SUB_REVIEWING | SUB_CHECKING_AND_REVIEWING)
        )
}

/// The checks of a submit are waiting or running.
pub(super) fn checks_pending(t: &Ticket) -> bool {
    matches!(
        t.sub_status.as_deref(),
        Some(SUB_RUNNING_CHECKS | SUB_CHECKING_AND_REVIEWING)
    )
}

/// Whether the ticket counts against `max_concurrent`: it keeps its slot until
/// its checks end, so a failed check goes straight back to the agent.
pub(super) fn holds_slot(t: &Ticket) -> bool {
    t.kind == TicketKind::Task
        && (t.state == TicketState::InProgress || checks_pending(t))
        && !waiting_for_slot(t)
}

/// Sent back (Review) or answered (In Progress), and waiting for a free slot.
pub(super) fn waiting_for_slot(t: &Ticket) -> bool {
    matches!(t.state, TicketState::Review | TicketState::InProgress)
        && t.sub_status.as_deref() == Some(SUB_WAITING_SLOT)
}

/// Whether this ticket is proved before it merges. Sub-tasks are not: their
/// epic is proved once.
fn proves(cfg: &BoardConfig, t: &Ticket) -> bool {
    cfg.proof_enabled && t.parent_id.is_none()
}

/// A ticket a schedule created, which may end with nothing to do. Never an
/// epic: its sub-tasks hold work of their own.
pub(super) fn scheduled(t: &Ticket) -> bool {
    matches!(t.created_by, CreatedBy::Trigger(_)) && t.kind == TicketKind::Task
}

/// A sub-task parked in Review for its lead (not busy: the owner may act).
fn waiting_on_lead(t: &Ticket) -> bool {
    matches!(
        t.sub_status.as_deref(),
        Some(SUB_READY) | Some(SUB_CONFLICT)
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
            plan_step: None,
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
    fn enter_review(&mut self, cfg: &BoardConfig, t: &Ticket) {
        self.go(TicketState::Review);
        if cfg.reviewer_enabled {
            self.sub_status = Some(SUB_REVIEWING.into());
            self.effects.push(Effect::StartReviewer);
        } else if proves(cfg, t) {
            self.prove();
        }
    }

    /// Check a submitted commit. With the reviewer on, it looks at the same
    /// time.
    fn start_checks(&mut self, cfg: &BoardConfig) {
        if cfg.reviewer_enabled {
            self.go(TicketState::Review);
            self.sub_status = Some(SUB_CHECKING_AND_REVIEWING.into());
            self.effects.push(Effect::RunChecks);
            self.effects.push(Effect::StartReviewer);
        } else {
            self.sub_status = Some(SUB_RUNNING_CHECKS.into());
            self.effects.push(Effect::RunChecks);
        }
    }

    /// The checks and the review have both passed.
    fn passed(&mut self, t: &Ticket, cfg: &BoardConfig) {
        if t.parent_id.is_some() {
            // A sub-task never merges itself: the lead merges it.
            self.effects.push(Effect::StopReviewer);
            self.ready_for_lead(t);
        } else if proves(cfg, t) {
            self.effects.push(Effect::StopReviewer);
            self.prove();
        } else if cfg.reviewer_auto_merge {
            self.sub_status = Some(SUB_MERGING.into());
            self.effects.push(Effect::StopReviewer);
            self.effects.push(Effect::Merge);
        } else {
            self.review_for_owner(cfg);
        }
    }

    /// The checks of a submit passed; `open_children` holds an epic back.
    fn checks_passed(&mut self, t: &Ticket, cfg: &BoardConfig, open_children: usize) -> bool {
        match (t.state, t.sub_status.as_deref()) {
            (TicketState::InProgress, Some(SUB_RUNNING_CHECKS)) => {
                self.event("checks_passed", json!({}));
                self.enter_review(cfg, t);
            }
            (TicketState::Review, Some(SUB_CHECKING_AND_REVIEWING)) => {
                self.event("checks_passed", json!({}));
                self.sub_status = Some(SUB_REVIEWING.into());
            }
            (TicketState::Review, Some(SUB_RUNNING_CHECKS)) if open_children > 0 => {
                self.event(
                    "checks_passed",
                    json!({"held_open_children": open_children}),
                );
                self.review_for_owner(cfg);
            }
            (TicketState::Review, Some(SUB_RUNNING_CHECKS)) => {
                self.event("checks_passed", json!({}));
                self.passed(t, cfg);
            }
            _ => return false,
        }
        true
    }

    /// Wait in Review while hmux proves the ticket.
    fn prove(&mut self) {
        self.sub_status = Some(SUB_PROVING.into());
        self.effects.push(Effect::StartProof);
    }

    /// Proof is done without merging: back to Review for the owner, who is
    /// notified.
    fn proof_for_owner(&mut self, cfg: &BoardConfig) {
        self.sub_status = None;
        self.effects.push(Effect::StopProof);
        if cfg.notify_on.contains(&TicketState::Review) {
            self.effects.push(Effect::Notify(TicketState::Review));
        }
    }

    fn hold_proof(&mut self, cfg: &BoardConfig, why: &str) {
        self.event("proof_held", json!({"why": why}));
        self.proof_for_owner(cfg);
    }

    /// The owner acts on a ticket being proved: its Proof stops.
    fn drop_proof(&mut self, t: &Ticket) {
        if t.sub_status.as_deref() == Some(SUB_PROVING) {
            self.effects.push(Effect::StopProof);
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

    /// Unattended: use a retry of `kind` instead of stopping, if one is left.
    /// Records it as a stop hmux settled.
    fn recover(&mut self, run: Option<&Run>, cfg: &BoardConfig, kind: StopKind, why: &str) -> bool {
        if !cfg.unattended {
            return false;
        }
        let mut used = self
            .run_delta
            .recoveries
            .or_else(|| run.map(|r| r.recoveries))
            .unwrap_or_default();
        let Some(n) = used.take(kind) else {
            return false;
        };
        self.run_delta.recoveries = Some(used);
        self.event(
            "recovered",
            json!({"kind": kind.as_str(), "try": n, "reason": why}),
        );
        true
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

    /// `resume_agent` with its prompt, or, on a full board, a wait in Review
    /// that keeps the prompt for later.
    fn send_back_to_agent(&mut self, full: bool, key: &str, extra: &str) {
        if full {
            self.sub_status = Some(SUB_WAITING_SLOT.into());
            self.event(SLOT_WAIT_EVENT, json!({"prompt": key, "extra": extra}));
        } else {
            self.resume_agent();
            self.prompt(key, Some(extra));
        }
    }

    fn reset(&mut self) {
        if self.sub_status.as_deref() == Some(SUB_RESOLVING) {
            self.effects.push(Effect::StopMerger);
        }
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

    /// `T-n title`, how a sub-task is named to its lead.
    fn subtask_name(t: &Ticket) -> String {
        format!("{} {}", t.label(), t.title)
    }

    fn tell_lead(&mut self, template: &str, vars: Vec<(String, String)>) {
        self.effects.push(Effect::TellLead {
            template: template.to_string(),
            vars,
        });
    }

    /// A sub-task is done with review: it waits for the lead to merge it.
    fn ready_for_lead(&mut self, t: &Ticket) {
        self.sub_status = Some(SUB_READY.into());
        self.tell_lead(
            "epic_ready_prompt",
            vec![("subtask".into(), Self::subtask_name(t))],
        );
    }

    /// The owner takes a sub-task back (send back, reset) while its merge
    /// conflicts: the lead has a merge in progress to abort.
    fn taken_back(&mut self, t: &Ticket) {
        if t.parent_id.is_some() && t.sub_status.as_deref() == Some(SUB_CONFLICT) {
            self.tell_lead(
                "epic_taken_back",
                vec![("subtask".into(), Self::subtask_name(t))],
            );
        }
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
    step_on(t, run, cfg, input, false)
}

/// `step` on a board whose running slots may all be taken (`full`): a ticket
/// sent back from Review then waits instead of going back to its agent.
pub(super) fn step_on(
    t: &Ticket,
    run: Option<&Run>,
    cfg: &BoardConfig,
    input: Input,
    full: bool,
) -> Result<Step, MachineError> {
    // A lead takes no slot.
    let full = full && t.kind == TicketKind::Task;
    let mut s = Step::stay(t);
    // A sub-task's question goes to the lead, not the owner.
    let asks_lead = matches!(&input, Input::Ask { level, must_ask_reason: None, .. } if sub_asks_lead(t, cfg, *level));
    // Ends quietly: there is nothing for the owner to look at.
    let quiet = matches!(input, Input::NothingToDo { .. });
    let reason = apply(t, run, cfg, input, full, &mut s)?;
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
        // Its verdict, not its arrival, is what the owner hears about.
        let reviewing = matches!(
            s.sub_status.as_deref(),
            Some(SUB_REVIEWING | SUB_CHECKING_AND_REVIEWING | SUB_PROVING)
        );
        if cfg.notify_on.contains(&s.to) && !reviewing && !asks_lead && !quiet {
            s.effects.push(Effect::Notify(s.to));
        }
    } else if s.to == TicketState::Blocked && cfg.notify_on.contains(&s.to) && !asks_lead {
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

fn sub_asks_lead(t: &Ticket, cfg: &BoardConfig, level: Option<u32>) -> bool {
    level.is_none() && t.parent_id.is_some() && cfg.epic_questions_to == EpicQuestionsTo::Lead
}

/// An agent's turn ended while it should be working: nudge it with
/// `prompt_key`, or block the ticket past `max_nudges`.
fn turn_ended(
    t: &Ticket,
    run: Option<&Run>,
    cfg: &BoardConfig,
    prompt_key: &str,
    extra_nudges: u32,
    s: &mut Step,
) -> &'static str {
    let nudges = run.map_or(0, |r| r.nudges);
    if nudges < cfg.max_nudges + extra_nudges {
        if t.rebase_status.as_deref() == Some(REBASE_QUEUED) {
            // The turn ended with the rebase message still waiting:
            // that is the instruction, not a generic nudge.
            s.effects.push(Effect::DeliverRebase {
                reset: false,
                idle: true,
            });
        } else {
            s.prompt(prompt_key, None);
        }
        s.run_delta.nudges = Some(nudges + 1);
        s.event("nudge", json!({"nudges": nudges + 1}));
        ""
    } else if s.recover(
        run,
        cfg,
        StopKind::Stopped,
        "agent stopped without finishing",
    ) {
        s.run_delta.nudges = Some(0);
        s.escalate(cfg, "stopped without finishing");
        s.prompt(prompt_key, None);
        ""
    } else {
        s.block(BLOCK_STOPPED, "agent stopped without finishing");
        "agent stopped without finishing"
    }
}

fn apply(
    t: &Ticket,
    run: Option<&Run>,
    cfg: &BoardConfig,
    input: Input,
    full: bool,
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
    // Answered and waiting for a slot: its agent waits too, so a turn that
    // ends or a tab that goes changes nothing until the slot frees.
    if in_progress
        && waiting_for_slot(t)
        && matches!(
            input,
            Input::TurnEnded | Input::WorkLost | Input::TabExited { .. }
        )
    {
        return Ok("");
    }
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
            Ok(turn_ended(t, run, cfg, "nudge_prompt", 0, s))
        }
        Input::WorkLost => {
            if !in_progress || busy(t) {
                return Ok("");
            }
            // Not the agent's fault: no nudge is counted. The prompt carries
            // what was lost (see `Effect::Prompt`).
            s.event("work_lost", json!({}));
            s.prompt("nudge_prompt", None);
            Ok("")
        }
        Input::LeadTurnEnded {
            ready,
            conflicts,
            questions,
            open_children,
        } => {
            if t.kind != TicketKind::Epic {
                return Err(not_allowed(t, &input));
            }
            if !in_progress || busy(t) {
                return Ok("");
            }
            if *open_children == 0 {
                return Ok(if t.sub_status.as_deref() == Some(SUB_INTEGRATING) {
                    // +1: the turn that did the last merge ends too.
                    turn_ended(t, run, cfg, "epic_integrate_prompt", 1, s)
                } else {
                    turn_ended(t, run, cfg, "nudge_prompt", 0, s)
                });
            }
            // Something waits on the lead: a conflict first (it blocks every
            // later merge), then a question, then a merge.
            let key = if *conflicts > 0 {
                "epic_conflict_prompt"
            } else if *questions > 0 {
                "epic_question_prompt"
            } else if *ready > 0 {
                "epic_ready_prompt"
            } else {
                // Waiting on sub-tasks that are still being worked: idle is fine.
                return Ok("");
            };
            Ok(turn_ended(t, run, cfg, key, 0, s))
        }
        Input::SubtasksDone => {
            if t.kind != TicketKind::Epic || !in_progress {
                return Err(not_allowed(t, &input));
            }
            if busy(t) {
                return Ok("");
            }
            // The lead owns integration: it runs the tests on the combined
            // branch, fixes what breaks, then submits like any other agent
            // (which runs the board's checks, if any, and enters Review).
            s.sub_status = Some(SUB_INTEGRATING.into());
            s.run_delta.nudges = Some(0);
            s.prompt("epic_integrate_prompt", None);
            s.event("integrating", json!({}));
            Ok("")
        }
        Input::LeadMerge => {
            if !in_review || t.parent_id.is_none() || t.sub_status.as_deref() != Some(SUB_READY) {
                return Err(not_allowed(t, &input));
            }
            s.approve();
            Ok("")
        }
        Input::PermissionOpened => Ok(""),
        Input::PermissionStale => {
            if !in_progress || busy(t) {
                return Ok("");
            }
            if cfg.unattended {
                s.event("permission_refused", json!({"reason": NOBODY_HERE}));
                s.effects.push(Effect::DenyPermission);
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
            let why = error.as_deref().unwrap_or("agent tab exited");
            if s.recover(run, cfg, StopKind::TabExited, why) {
                s.prompt(
                    "nudge_prompt",
                    Some("Your tab exited and was started again."),
                );
                return Ok("");
            }
            s.block(BLOCK_ERROR, why);
            Ok("agent tab exited")
        }
        Input::Ask {
            question,
            detail,
            file,
            approval,
            level,
            must_ask_reason,
            options,
        } => {
            if busy(t) {
                return Ok("");
            }
            if !agent_active {
                return Err(not_allowed(t, &input));
            }
            let lead = sub_asks_lead(t, cfg, *level);
            s.block(BLOCK_ASK, question);
            s.event(
                "ask",
                json!({"question": question, "detail": detail, "file": file, "approval": approval, "level": level, "must_ask_reason": must_ask_reason.map(MustAsk::key), "must_ask_label": must_ask_reason.map(MustAsk::label), "lead": lead, "options": options}),
            );
            if lead {
                s.tell_lead(
                    "epic_question_prompt",
                    vec![
                        ("subtask".into(), Step::subtask_name(t)),
                        ("question".into(), question.clone()),
                        ("detail".into(), detail.clone().unwrap_or_default()),
                        ("file".into(), file.clone().unwrap_or_default()),
                    ],
                );
            }
            if cfg.advisor_escalate_on_ask {
                s.escalate(cfg, "agent asked a question");
            }
            Ok("agent asked a question")
        }
        Input::Decided {
            event,
            payload,
            step,
        } => {
            if !agent_active || busy(t) {
                return Err(not_allowed(t, &input));
            }
            if t.state == Blocked {
                s.go(InProgress);
            }
            s.event(event, payload.clone());
            s.plan_step = step.clone();
            Ok("agent carried on")
        }
        Input::Answered { answer, .. } => {
            if t.state != Blocked || reason_kind != Some(BLOCK_ASK) {
                return Err(not_allowed(t, &input));
            }
            s.go(InProgress);
            s.event("answer", json!({"answer": answer}));
            if full {
                // The answer is kept; the agent gets it when a slot frees.
                s.sub_status = Some(SUB_WAITING_SLOT.into());
                s.event(SLOT_WAIT_EVENT, json!({"answer": answer}));
                return Ok("answered, waiting for a slot");
            }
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
                let nudge = if scheduled(t) {
                    "Make at least one commit, or call ticket_nothing_to_do if there was nothing to change."
                } else {
                    "Make at least one commit before submitting."
                };
                s.prompt("nudge_prompt", Some(nudge));
                s.event("submit_rejected", json!({"reason": "no commits"}));
                return Ok("");
            }
            if summary.trim().is_empty() {
                s.prompt("nudge_prompt", Some(NO_SUMMARY_NUDGE));
                s.event("submit_rejected", json!({"reason": "no summary"}));
                return Ok("");
            }
            s.event("submit", json!({"summary": summary}));
            s.run_delta.unprove = true;
            if cfg.check_command.trim().is_empty() {
                s.event("checks_skipped", json!({}));
                s.enter_review(cfg, t);
                Ok("submitted")
            } else {
                s.start_checks(cfg);
                Ok(if cfg.reviewer_enabled {
                    "submitted"
                } else {
                    ""
                })
            }
        }
        Input::NothingToDo { reason } => {
            if !scheduled(t) || !agent_active || busy(t) {
                return Err(not_allowed(t, &input));
            }
            s.go(Done);
            s.event("nothing_to_do", json!({"reason": reason}));
            s.effects.push(Effect::ArchiveTab);
            s.effects.push(Effect::RemoveWorktree {
                delete_branch: true,
            });
            s.effects.push(Effect::ArchiveTicket);
            s.run_delta.ended = Some("nothing_to_do".into());
            Ok("nothing to do")
        }
        Input::ChecksPassed => Ok(match s.checks_passed(t, cfg, 0) {
            true => "checks passed",
            false => "",
        }),
        Input::ChecksPassedHeld { open_children } => {
            Ok(match s.checks_passed(t, cfg, *open_children) {
                true => "checks passed",
                false => "",
            })
        }
        Input::ChecksFailed { output_tail } => {
            if in_review && t.sub_status.as_deref() == Some(SUB_MERGING) {
                // The pre-merge re-run failed: back to the agent with the output.
                s.event("checks_failed", json!({"output_tail": output_tail}));
                s.send_back_to_agent(full, "checks_failed_prompt", output_tail);
                return Ok("pre-merge checks failed");
            }
            if !(in_progress || in_review) || !checks_pending(t) {
                return Ok("");
            }
            if in_review {
                // The code has to change, so the rest of a review is wasted.
                if under_review(t) {
                    s.effects.push(Effect::StopReviewer);
                }
                s.go(TicketState::InProgress);
                s.run_delta.nudges = Some(0);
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
                Ok("checks failed")
            } else if s.recover(
                run,
                cfg,
                StopKind::Checks,
                &format!("checks failed {failures} times"),
            ) {
                s.sub_status = None;
                s.run_delta.check_failures = Some(0);
                s.escalate(cfg, &format!("checks failed {failures} times"));
                s.prompt("checks_failed_prompt", Some(output_tail));
                Ok("checks failed")
            } else {
                let detail = format!("checks failed {failures} times");
                s.block(BLOCK_CHECKS, &detail);
                Ok("checks failed")
            }
        }
        Input::Approve => approve_from(t, &input, unproved(cfg, t, run), s),
        // hmux restarted mid-merge. Nobody approved anything, so no
        // `approve` event: the merge is gated as it was before.
        Input::MergeRestart if t.parent_id.is_none() => {
            if t.state != TicketState::Review || busy(t) || waiting_for_slot(t) {
                return Err(not_allowed(t, &input));
            }
            s.sub_status = Some(SUB_MERGING.into());
            s.effects.push(Effect::Merge);
            Ok("")
        }
        Input::MergeRestart => approve_from(t, &input, false, s),
        Input::MergeOk => {
            let sub_task = t.parent_id.is_some();
            let from_conflict = sub_task && t.sub_status.as_deref() == Some(SUB_CONFLICT);
            if !in_review || (t.sub_status.as_deref() != Some(SUB_MERGING) && !from_conflict) {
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
            if sub_task {
                s.effects.push(Effect::SubtaskMerged);
            }
            s.run_delta.ended = Some("merged".into());
            Ok("merged")
        }
        Input::MergeWaiting { error, alert } => {
            if in_review && t.sub_status.as_deref() == Some(SUB_MERGING) {
                s.sub_status = Some(SUB_MERGE_WAIT.into());
                s.event("merge_waiting", json!({"error": error}));
                if *alert {
                    s.effects.push(Effect::NotifyMergeWaiting {
                        error: error.clone(),
                    });
                }
            }
            Ok("")
        }
        Input::ConflictFound { with, paths } => {
            if in_review && t.parent_id.is_none() && t.sub_status.as_deref() == Some(SUB_MERGING) {
                s.sub_status = Some(SUB_RESOLVING.into());
                s.event("merger_started", json!({"with": with, "paths": paths}));
                s.effects.push(Effect::StartMerger {
                    with: *with,
                    paths: paths.clone(),
                });
            }
            Ok("")
        }
        Input::MergerDone { with, .. } => {
            let resolving = matches!(t.sub_status.as_deref(), Some(SUB_RESOLVING | SUB_APPLY));
            if !in_review || !resolving {
                return Ok("");
            }
            s.event("merger_done", json!({"with": with}));
            s.effects.push(Effect::StopMerger);
            match with {
                ConflictWith::LocalEdits => {
                    s.sub_status = Some(SUB_MERGING.into());
                    s.effects.push(Effect::Merge);
                    Ok("")
                }
                // The branch changed, so it is checked and reviewed again.
                ConflictWith::Base => {
                    s.run_delta.unprove = true;
                    s.resume_agent();
                    s.behind_base = false;
                    s.base_conflicts.clear();
                    if cfg.check_command.trim().is_empty() {
                        s.enter_review(cfg, t);
                        Ok("conflict settled")
                    } else {
                        s.start_checks(cfg);
                        Ok("")
                    }
                }
            }
        }
        Input::MergerHeld { why } => {
            if in_review && t.sub_status.as_deref() == Some(SUB_RESOLVING) {
                s.sub_status = Some(SUB_APPLY.into());
                s.event("merger_held", json!({"why": why}));
                s.effects.push(Effect::StopMerger);
                s.effects
                    .push(Effect::NotifyMergeWaiting { error: why.clone() });
            }
            Ok("")
        }
        Input::MergerFailed { alert, .. } => {
            let resolving = matches!(t.sub_status.as_deref(), Some(SUB_RESOLVING | SUB_APPLY));
            if in_review && resolving {
                // Back to the merge: it starts the merger again, or waits.
                s.sub_status = Some(SUB_MERGING.into());
                s.event("merger_failed", json!({"report": alert}));
                s.effects.push(Effect::StopMerger);
                if let Some(report) = alert {
                    s.effects.push(Effect::NotifyMergeWaiting {
                        error: report.clone(),
                    });
                }
                s.effects.push(Effect::Merge);
            }
            Ok("")
        }
        Input::MergeResume => {
            if in_review && t.sub_status.as_deref() == Some(SUB_MERGE_WAIT) {
                s.sub_status = Some(SUB_MERGING.into());
            }
            Ok("")
        }
        Input::BranchChanged { error } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_MERGING) {
                return Ok("");
            }
            s.run_delta.unprove = true;
            if cfg.unattended && cfg.reviewer_enabled && t.parent_id.is_none() {
                // Nobody approves while unattended: the reviewer looks at the
                // new commits, and only its pass merges them.
                s.event("branch_changed", json!({"error": error}));
                s.sub_status = Some(SUB_REVIEWING.into());
                s.effects.push(Effect::StartReviewer);
                return Ok("");
            }
            let input = Input::MergeFailed {
                error: error.clone(),
                conflict: false,
            };
            let attended = BoardConfig {
                unattended: false,
                ..cfg.clone()
            };
            apply(t, run, &attended, input, full, s)
        }
        Input::MergeFailed { error, conflict } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_MERGING) {
                return Ok("");
            }
            if !conflict && t.parent_id.is_some() {
                // Not a conflict (the epic worktree has uncommitted edits):
                // back to ready; the lead fixes it and merges again.
                s.sub_status = Some(SUB_READY.into());
                s.event("merge_error", json!({"error": error}));
                s.tell_lead(
                    "epic_merge_blocked",
                    vec![
                        ("subtask".into(), Step::subtask_name(t)),
                        ("error".into(), error.clone()),
                    ],
                );
                Ok("")
            } else if !conflict && s.recover(run, cfg, StopKind::MergeFailed, error) {
                // Stays merging: tried again a while later.
                s.event(
                    "merge_retry",
                    json!({"error": error, "after_secs": MERGE_RETRY_SECS}),
                );
                s.effects.push(Effect::MergeLater);
                Ok("")
            } else if !conflict {
                // The state stays Review, so nothing below alerts: the owner
                // was not told either while it was reviewing and merging.
                s.sub_status = None;
                s.event("merge_error", json!({"error": error}));
                if cfg.notify_on.contains(&TicketState::Review) {
                    s.effects.push(Effect::Notify(TicketState::Review));
                }
                Ok("")
            } else if t.parent_id.is_some() {
                // A sub-task's conflict is the lead's to resolve, a few times.
                let attempts = run.map_or(0, |r| r.conflict_attempts) + 1;
                s.run_delta.conflict_attempts = Some(attempts);
                s.event(
                    "merge_conflict",
                    json!({"error": error, "attempts": attempts}),
                );
                if attempts > cfg.epic_max_conflict_attempts {
                    s.block(BLOCK_MERGE, error);
                    Ok("merge conflict")
                } else {
                    s.sub_status = Some(SUB_CONFLICT.into());
                    s.tell_lead(
                        "epic_conflict_prompt",
                        vec![
                            ("subtask".into(), Step::subtask_name(t)),
                            ("paths".into(), error.clone()),
                        ],
                    );
                    Ok("")
                }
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
            if !in_review || busy(t) || waiting_for_slot(t) {
                return Err(not_allowed(t, &input));
            }
            s.taken_back(t);
            s.drop_proof(t);
            s.event("send_back", json!({"notes": notes}));
            s.send_back_to_agent(full, "send_back_prompt", notes);
            Ok("sent back")
        }
        Input::ReviewPass { summary } => {
            if !under_review(t) {
                return Ok("");
            }
            s.event(
                "review_pass",
                json!({
                    "summary": summary,
                    "auto_merge": cfg.reviewer_auto_merge,
                    "sha": run.and_then(|r| r.submitted_sha.as_deref()),
                }),
            );
            if checks_pending(t) {
                s.sub_status = Some(SUB_RUNNING_CHECKS.into());
                s.effects.push(Effect::StopReviewer);
            } else {
                s.passed(t, cfg);
            }
            Ok("")
        }
        Input::ReviewPassHeld {
            summary,
            open_children,
        } => {
            if !under_review(t) {
                return Ok("");
            }
            s.event(
                "review_pass",
                json!({
                    "summary": summary,
                    "auto_merge": false,
                    "held_open_children": open_children,
                    "sha": run.and_then(|r| r.submitted_sha.as_deref()),
                }),
            );
            if checks_pending(t) {
                s.sub_status = Some(SUB_RUNNING_CHECKS.into());
                s.effects.push(Effect::StopReviewer);
            } else {
                s.review_for_owner(cfg);
            }
            Ok("")
        }
        Input::ReviewSendBack { notes } => {
            if !under_review(t) {
                return Ok("");
            }
            let rounds = run.map_or(0, |r| r.review_rounds);
            let over = rounds >= cfg.reviewer_max_rounds;
            let why = format!("{rounds} send-backs");
            if over && !s.recover(run, cfg, StopKind::ReviewRounds, &why) {
                s.event(
                    "review_gave_up",
                    json!({"notes": notes, "rounds": rounds, "max_rounds": cfg.reviewer_max_rounds}),
                );
                if checks_pending(t) {
                    s.effects.push(Effect::StopChecks);
                }
                s.review_for_owner(cfg);
                return Ok("");
            }
            s.effects.push(Effect::StopReviewer);
            if checks_pending(t) {
                s.effects.push(Effect::StopChecks);
            }
            s.run_delta.review_rounds = Some(rounds + 1);
            s.event(
                "review_send_back",
                json!({"notes": notes, "round": rounds + 1, "max_rounds": cfg.reviewer_max_rounds}),
            );
            if cfg.advisor_escalate_on_send_back {
                s.escalate(cfg, "reviewer sent it back");
            }
            s.send_back_to_agent(full, "send_back_prompt", notes);
            Ok("sent back by reviewer")
        }
        Input::ReviewerFailed { error } => {
            if !under_review(t) {
                return Ok("");
            }
            if s.recover(run, cfg, StopKind::ReviewerFailed, error) {
                // A new reviewer in its place.
                s.effects.push(Effect::StopReviewer);
                s.effects.push(Effect::StartReviewer);
                return Ok("");
            }
            s.event("reviewer_failed", json!({"error": error}));
            if checks_pending(t) {
                s.effects.push(Effect::StopChecks);
            }
            s.review_for_owner(cfg);
            Ok("")
        }
        Input::ProofPass {
            outcome,
            reason,
            sha,
        } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_PROVING) {
                return Ok("");
            }
            s.event(
                "proof_pass",
                json!({"outcome": outcome, "reason": reason, "sha": sha}),
            );
            let merges = cfg.reviewer_enabled && cfg.reviewer_auto_merge;
            let waits =
                *outcome == ProofOutcome::Partly && cfg.proof_unproved == ProofUnproved::Wait;
            if merges && waits {
                s.hold_proof(cfg, "some criteria need a Mac or you");
            } else if merges {
                s.sub_status = Some(SUB_MERGING.into());
                s.effects.push(Effect::StopProof);
                s.effects.push(Effect::Merge);
            } else {
                s.proof_for_owner(cfg);
            }
            Ok("")
        }
        Input::ProofHeld { why } => {
            if !in_review || t.sub_status.as_deref() != Some(SUB_PROVING) {
                return Ok("");
            }
            s.hold_proof(cfg, why);
            Ok("")
        }
        Input::ProofSendBack { notes } => {
            // Also the replay before a merge, which counts no round.
            let merging = t.sub_status.as_deref() == Some(SUB_MERGING);
            if !in_review || !(merging || t.sub_status.as_deref() == Some(SUB_PROVING)) {
                return Ok("");
            }
            let rounds = run.map_or(0, |r| r.proof_rounds);
            if merging {
                s.effects.push(Effect::StopProof);
                s.event("proof_send_back", json!({"notes": notes}));
                s.send_back_to_agent(full, "send_back_prompt", notes);
                return Ok("sent back by Proof");
            }
            let over = rounds + 1 >= cfg.proof_max_rounds;
            if over {
                let why = format!("{} failed rounds", rounds + 1);
                if !s.recover(run, cfg, StopKind::ProofRounds, &why) {
                    s.run_delta.proof_rounds = Some(rounds + 1);
                    s.event(
                        "proof_gave_up",
                        json!({"notes": notes, "rounds": rounds + 1, "max_rounds": cfg.proof_max_rounds}),
                    );
                    s.proof_for_owner(cfg);
                    return Ok("");
                }
                s.escalate(cfg, "proof failed");
            }
            s.effects.push(Effect::StopProof);
            s.run_delta.proof_rounds = Some(rounds + 1);
            s.event(
                "proof_send_back",
                json!({"notes": notes, "round": rounds + 1, "max_rounds": cfg.proof_max_rounds}),
            );
            s.send_back_to_agent(full, "send_back_prompt", notes);
            Ok("sent back by Proof")
        }
        Input::ProofFailed { error } => {
            let merging = t.sub_status.as_deref() == Some(SUB_MERGING);
            if !in_review || !(merging || t.sub_status.as_deref() == Some(SUB_PROVING)) {
                return Ok("");
            }
            if !merging && s.recover(run, cfg, StopKind::ProofFailed, error) {
                // A new Proof agent in its place.
                s.effects.push(Effect::StopProof);
                s.effects.push(Effect::StartProof);
                return Ok("");
            }
            s.event("proof_failed", json!({"error": error}));
            s.proof_for_owner(cfg);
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
            // While the merger handles committed work, it settles this at
            // merge time; a sub-task's conflicts are still the lead's.
            let merger = cfg.merger_for != MergerFor::Off && t.parent_id.is_none();
            if !conflicts.is_empty()
                && cfg.auto_rebase_on_behind
                && !merger
                && !busy(t)
                && !waiting_on_lead(t)
                && !waiting_for_slot(t)
            {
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
        Input::SlotFree {
            prompt,
            extra,
            answer,
        } => {
            if !waiting_for_slot(t) {
                return Err(not_allowed(t, &input));
            }
            if let Some(answer) = answer {
                // Its work cycle goes on where the question left it.
                s.go(InProgress);
                s.event("slot_taken", json!({}));
                s.effects.push(Effect::DeliverAnswer(answer.clone()));
            } else {
                s.resume_agent();
                s.event("slot_taken", json!({}));
                s.prompt(prompt, Some(extra));
            }
            // A conflict that arrived during the wait is the agent's to settle now.
            let merger = cfg.merger_for != MergerFor::Off && t.parent_id.is_none();
            if !t.base_conflicts.is_empty() && cfg.auto_rebase_on_behind && !merger {
                s.effects.push(Effect::DeliverRebase {
                    reset: true,
                    idle: false,
                });
            }
            Ok("a slot freed")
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
        Input::OwnerReply { text, answer } => {
            if t.state != Blocked {
                return Ok("");
            }
            if reason_kind == Some(BLOCK_ASK) {
                let Some(answer) = answer else {
                    s.event("owner_message", json!({"text": text}));
                    return Ok("owner wrote in the tab; question still open");
                };
                s.go(InProgress);
                s.event("answer", json!({"answer": answer}));
                Ok("question answered in the tab")
            } else {
                s.resume_agent();
                s.event("resume", json!({"note": text}));
                Ok("owner replied in the tab")
            }
        }
        Input::ResetToBacklog => reset_from(t, &input, s),
        Input::ResetWithEpic => {
            if t.state != Done || t.parent_id.is_none() {
                return Err(not_allowed(t, &input));
            }
            s.go(Backlog);
            s.event("reset_with_epic", json!({}));
            Ok("reset with its epic")
        }
        Input::ManualMove { to } => match (t.state, to) {
            (Review, Done) => approve_from(t, &input, unproved(cfg, t, run), s),
            (Blocked | InProgress | Review, Backlog) => reset_from(t, &input, s),
            _ => Err(not_allowed(t, &input)),
        },
    }
}

/// Approving `t` now would skip a proof it has not passed.
fn unproved(cfg: &BoardConfig, t: &Ticket, run: Option<&Run>) -> bool {
    proves(cfg, t) && run.is_none_or(|r| r.proved_sha.is_none())
}

fn approve_from(
    t: &Ticket,
    input: &Input,
    unproved: bool,
    s: &mut Step,
) -> Result<&'static str, MachineError> {
    if t.state != TicketState::Review || busy(t) || waiting_for_slot(t) {
        return Err(not_allowed(t, input));
    }
    if t.parent_id.is_some() {
        match t.sub_status.as_deref() {
            // The owner stands in for the lead.
            Some(SUB_READY) => s.approve(),
            // The lead is mid-merge; only it can finish.
            Some(SUB_CONFLICT) => return Err(not_allowed(t, input)),
            // Approved, but a sub-task waits for the lead to merge it.
            _ => {
                s.event("approve", json!({}));
                s.ready_for_lead(t);
            }
        }
    } else {
        s.drop_proof(t);
        s.approve();
        // With Proof on, the history says when the owner skipped it.
        if let Some((_, payload)) = s.events.last_mut() {
            if unproved {
                *payload = json!({"without_proof": true});
            }
        }
    }
    Ok("")
}

fn reset_from(t: &Ticket, input: &Input, s: &mut Step) -> Result<&'static str, MachineError> {
    match t.state {
        TicketState::Done => Err(not_allowed(t, input)),
        TicketState::Backlog => Ok(""),
        // Checks or a merge are in flight; resetting would tear down under them.
        _ if busy(t) => Err(not_allowed(t, input)),
        _ => {
            s.taken_back(t);
            s.drop_proof(t);
            s.reset();
            Ok("reset to backlog")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            progress_ms: None,
            progress_tip: None,
            progress_commit: None,
            behind_base: false,
            created_ms: 0,
            updated_ms: 0,
            screenshots: Vec::new(),
            starts_after: Vec::new(),
            base_conflicts: Vec::new(),
            rebase_status: None,
            rebase_at: None,
            kind: crate::tickets::TicketKind::Task,
            parent_id: None,
            sub_no: None,
            design: String::new(),
            plan: Vec::new(),
            plan_approved_ms: None,
            plan_change: None,
            merge_sha: None,
            merge_in: None,
            model_pick: None,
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
            submitted_sha: None,
            recoveries: Default::default(),
            level_scale: hmux_core::must_ask::LEVEL_SCALE,
            proof_agent_id: None,
            proof_rounds: 0,
            proved_sha: None,
        }
    }

    /// The merger off: conflicts go to the ticket's agent.
    fn cfg() -> BoardConfig {
        BoardConfig {
            merger_for: MergerFor::Off,
            ..BoardConfig::default()
        }
    }

    mod checks_and_review {
        use super::*;

        fn both() -> BoardConfig {
            BoardConfig {
                reviewer_enabled: true,
                reviewer_auto_merge: false,
                check_command: "make test".into(),
                ..cfg()
            }
        }

        fn auto() -> BoardConfig {
            BoardConfig {
                reviewer_auto_merge: true,
                ..both()
            }
        }

        fn a() -> Ticket {
            sub(TicketState::Review, SUB_CHECKING_AND_REVIEWING)
        }

        fn b() -> Ticket {
            sub(TicketState::Review, SUB_RUNNING_CHECKS)
        }

        fn submitted() -> Run {
            Run {
                submitted_sha: Some("abc".into()),
                ..run(0, 0)
            }
        }

        fn go(t: &Ticket, c: &BoardConfig, input: Input) -> Step {
            step(t, Some(&submitted()), c, input).unwrap()
        }

        fn pass() -> Input {
            Input::ReviewPass {
                summary: "ok".into(),
            }
        }

        fn failed() -> Input {
            Input::ChecksFailed {
                output_tail: "boom".into(),
            }
        }

        fn send_back() -> Input {
            Input::ReviewSendBack { notes: "n".into() }
        }

        fn gone() -> Input {
            Input::ReviewerFailed { error: "e".into() }
        }

        fn prompts(s: &Step) -> usize {
            s.effects
                .iter()
                .filter(|e| matches!(e, Effect::Prompt(..)))
                .count()
        }

        fn before_prompt(s: &Step, e: &Effect) -> bool {
            let at = |f: &dyn Fn(&Effect) -> bool| s.effects.iter().position(f);
            let prompt = at(&|x| matches!(x, Effect::Prompt(..)));
            at(&|x| x == e).is_some_and(|i| prompt.is_some_and(|p| i < p))
        }

        fn unchanged(s: &Step, t: &Ticket) {
            assert_eq!((s.to, &s.sub_status), (t.state, &t.sub_status));
            assert!(s.effects.is_empty(), "{:?}", s.effects);
        }

        #[test]
        fn submit_starts_checks_and_review_together() {
            let t = ticket(TicketState::InProgress);
            let s = go(&t, &both(), submit(true, false));
            assert_eq!(s.to, TicketState::Review);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_CHECKING_AND_REVIEWING));
            assert_eq!(s.effects, vec![Effect::RunChecks, Effect::StartReviewer]);
        }

        #[test]
        fn submit_without_a_reviewer_only_checks() {
            let t = ticket(TicketState::InProgress);
            let s = go(&t, &cfg_checks(), submit(true, false));
            assert_eq!(s.to, TicketState::InProgress);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_RUNNING_CHECKS));
            assert_eq!(s.effects, vec![Effect::RunChecks]);
        }

        #[test]
        fn submit_without_checks_only_reviews() {
            let t = ticket(TicketState::InProgress);
            let c = BoardConfig {
                check_command: String::new(),
                ..both()
            };
            let s = go(&t, &c, submit(true, false));
            assert_eq!(s.to, TicketState::Review);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_REVIEWING));
            assert_eq!(s.effects, vec![Effect::StartReviewer]);
        }

        #[test]
        fn checks_pass_first_leaves_the_review() {
            let s = go(&a(), &both(), Input::ChecksPassed);
            assert_eq!(s.to, TicketState::Review);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_REVIEWING));
            assert!(s.effects.is_empty(), "{:?}", s.effects);
            assert!(has_event(&s, "checks_passed"));
        }

        #[test]
        fn review_passes_first_waits_for_the_checks() {
            let s = go(&a(), &auto(), pass());
            assert_eq!(s.to, TicketState::Review);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_RUNNING_CHECKS));
            assert_eq!(s.effects, vec![Effect::StopReviewer]);
            let (_, p) = s.events.iter().find(|(k, _)| k == "review_pass").unwrap();
            assert_eq!(p["sha"], "abc");
        }

        #[test]
        fn the_second_pass_moves_the_ticket_on() {
            let s = go(&b(), &auto(), Input::ChecksPassed);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
            assert!(s.effects.contains(&Effect::Merge));

            let mut t = subtask(TicketState::Review, Some(SUB_RUNNING_CHECKS));
            let s = go(&t, &auto(), Input::ChecksPassed);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_READY));
            assert!(!s.effects.contains(&Effect::Merge));

            t = b();
            let proving = BoardConfig {
                proof_enabled: true,
                ..auto()
            };
            let s = go(&t, &proving, Input::ChecksPassed);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_PROVING));
            assert!(s.effects.contains(&Effect::StartProof));

            let s = go(&t, &both(), Input::ChecksPassed);
            assert_eq!(s.to, TicketState::Review);
            assert_eq!(s.sub_status, None);
            assert!(s.effects.contains(&Effect::Notify(TicketState::Review)));
        }

        #[test]
        fn a_held_epic_waits_for_the_owner_after_its_checks() {
            let held = Input::ChecksPassedHeld { open_children: 1 };
            let s = go(&b(), &auto(), held);
            assert_eq!(s.to, TicketState::Review);
            assert_eq!(s.sub_status, None);
            assert!(!s.effects.contains(&Effect::Merge));
        }

        #[test]
        fn failed_checks_stop_the_review_and_use_no_round() {
            for t in [a(), b()] {
                let s = go(&t, &both(), failed());
                assert_eq!(s.to, TicketState::InProgress);
                assert_eq!(s.sub_status, None);
                assert_eq!(prompts(&s), 1);
                assert!(s
                    .effects
                    .contains(&prompt("checks_failed_prompt", Some("boom"))));
                assert_eq!(s.run_delta.check_failures, Some(1));
                assert_eq!(s.run_delta.review_rounds, None);
                if t.sub_status == a().sub_status {
                    assert!(before_prompt(&s, &Effect::StopReviewer));
                }
            }
        }

        #[test]
        fn last_failed_check_blocks_from_review() {
            let c = both();
            let r = run(0, c.max_check_retries - 1);
            let s = step(&a(), Some(&r), &c, failed()).unwrap();
            assert_eq!(s.to, TicketState::Blocked);
            let reason = s.blocked_reason.unwrap();
            assert_eq!(block_kind(&reason), BLOCK_CHECKS);
            assert!(s.effects.contains(&Effect::StopReviewer));
        }

        #[test]
        fn a_send_back_cancels_the_checks() {
            let s = go(&a(), &both(), send_back());
            assert_eq!(s.to, TicketState::InProgress);
            assert_eq!(prompts(&s), 1);
            assert!(before_prompt(&s, &Effect::StopReviewer));
            assert!(before_prompt(&s, &Effect::StopChecks));
            assert_eq!(s.run_delta.review_rounds, Some(1));
        }

        #[test]
        fn a_late_verdict_or_result_is_ignored() {
            for input in [send_back(), pass()] {
                unchanged(&go(&b(), &both(), input), &b());
            }
            let reviewing = sub(TicketState::Review, SUB_REVIEWING);
            unchanged(&go(&reviewing, &both(), failed()), &reviewing);
        }

        #[test]
        fn giving_up_cancels_the_checks() {
            let over = Run {
                review_rounds: both().reviewer_max_rounds,
                ..submitted()
            };
            for input in [send_back(), gone()] {
                let s = step(&a(), Some(&over), &both(), input).unwrap();
                assert_eq!(s.to, TicketState::Review);
                assert_eq!(s.sub_status, None);
                assert!(s.effects.contains(&Effect::StopChecks));
            }
        }

        #[test]
        fn a_replaced_reviewer_keeps_the_checks() {
            let c = BoardConfig {
                unattended: true,
                ..both()
            };
            let s = go(&a(), &c, gone());
            assert_eq!(s.sub_status.as_deref(), Some(SUB_CHECKING_AND_REVIEWING));
            assert_eq!(s.effects, vec![Effect::StopReviewer, Effect::StartReviewer]);
        }

        #[test]
        fn a_settled_conflict_starts_both() {
            let t = sub(TicketState::Review, SUB_RESOLVING);
            let done = Input::MergerDone {
                with: ConflictWith::Base,
                owner: None,
            };
            let s = go(&t, &both(), done);
            assert_eq!(s.to, TicketState::Review);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_CHECKING_AND_REVIEWING));
            assert!(s.effects.contains(&Effect::RunChecks));
            assert!(s.effects.contains(&Effect::StartReviewer));
        }
    }

    mod unattended {
        use super::*;
        use crate::tickets::recover::{Recoveries, NOBODY_HERE};

        fn on() -> BoardConfig {
            BoardConfig {
                unattended: true,
                check_command: "make test".into(),
                ..cfg()
            }
        }

        fn used(r: Recoveries) -> Run {
            Run {
                recoveries: r,
                ..run(9, 9)
            }
        }

        fn retried(s: &Step) -> Option<(String, u64)> {
            s.events.iter().find(|e| e.0 == "recovered").map(|e| {
                (
                    e.1["kind"].as_str().unwrap().to_string(),
                    e.1["try"].as_u64().unwrap(),
                )
            })
        }

        /// `input` on `t` with no retries used, then with them all used.
        fn twice(t: &Ticket, input: Input, spent: Recoveries) -> (Step, Step) {
            let first = step(t, Some(&used(Recoveries::default())), &on(), input.clone()).unwrap();
            let last = step(t, Some(&used(spent)), &on(), input).unwrap();
            (first, last)
        }

        #[test]
        fn a_stopped_agent_is_resumed_once() {
            let t = ticket(TicketState::InProgress);
            let spent = Recoveries {
                stopped: 1,
                ..Default::default()
            };
            let (first, last) = twice(&t, Input::TurnEnded, spent);
            assert_eq!(first.to, TicketState::InProgress);
            assert_eq!(first.run_delta.nudges, Some(0));
            assert_eq!(retried(&first), Some(("stopped".into(), 1)));
            assert_eq!(first.run_delta.recoveries.unwrap().stopped, 1);
            assert_eq!(last.to, TicketState::Blocked);
            assert!(retried(&last).is_none());
        }

        #[test]
        fn a_dead_tab_is_restarted_twice() {
            let t = ticket(TicketState::InProgress);
            let exited = Input::TabExited { error: None };
            let once = Recoveries {
                tab: 1,
                ..Default::default()
            };
            let s = step(&t, Some(&used(once)), &on(), exited.clone()).unwrap();
            assert_eq!(s.to, TicketState::InProgress);
            assert_eq!(retried(&s), Some(("tab_exited".into(), 2)));
            let spent = Recoveries {
                tab: 2,
                ..Default::default()
            };
            let (_, last) = twice(&t, exited, spent);
            assert_eq!(last.to, TicketState::Blocked);
        }

        #[test]
        fn failing_checks_get_one_more_set_of_tries() {
            let t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
            let failed = Input::ChecksFailed {
                output_tail: "x".into(),
            };
            let spent = Recoveries {
                checks: 1,
                ..Default::default()
            };
            let (first, last) = twice(&t, failed, spent);
            assert_eq!(first.to, TicketState::InProgress);
            assert_eq!(first.run_delta.check_failures, Some(0));
            assert_eq!(retried(&first), Some(("checks".into(), 1)));
            assert_eq!(last.to, TicketState::Blocked);
        }

        #[test]
        fn used_up_reviews_get_one_more_round() {
            let t = sub(TicketState::Review, SUB_REVIEWING);
            let back = Input::ReviewSendBack { notes: "n".into() };
            let at_max = |r: Recoveries| Run {
                review_rounds: 3,
                ..used(r)
            };
            let s = step(
                &t,
                Some(&at_max(Recoveries::default())),
                &on(),
                back.clone(),
            )
            .unwrap();
            assert_eq!(s.to, TicketState::InProgress);
            assert_eq!(retried(&s), Some(("review_rounds".into(), 1)));
            let spent = Recoveries {
                review: 1,
                ..Default::default()
            };
            let s = step(&t, Some(&at_max(spent)), &on(), back).unwrap();
            assert_eq!(s.to, TicketState::Review);
            assert!(s.events.iter().any(|e| e.0 == "review_gave_up"));
        }

        #[test]
        fn a_failed_reviewer_is_replaced_once() {
            let t = sub(TicketState::Review, SUB_REVIEWING);
            let failed = Input::ReviewerFailed { error: "e".into() };
            let spent = Recoveries {
                reviewer: 1,
                ..Default::default()
            };
            let (first, last) = twice(&t, failed, spent);
            assert_eq!(first.sub_status.as_deref(), Some(SUB_REVIEWING));
            assert_eq!(
                first.effects,
                vec![Effect::StopReviewer, Effect::StartReviewer]
            );
            assert_eq!(last.sub_status, None);
            assert!(last.effects.contains(&Effect::Notify(TicketState::Review)));
        }

        #[test]
        fn a_branch_that_changed_after_review_is_reviewed_again_not_retried() {
            let t = sub(TicketState::Review, SUB_MERGING);
            let changed = Input::BranchChanged {
                error: "changed".into(),
            };
            let review = BoardConfig {
                reviewer_enabled: true,
                ..on()
            };
            let s = step(
                &t,
                Some(&used(Recoveries::default())),
                &review,
                changed.clone(),
            )
            .unwrap();
            assert_eq!(s.sub_status.as_deref(), Some(SUB_REVIEWING));
            assert_eq!(s.effects, vec![Effect::StartReviewer]);
            assert_eq!(retried(&s), None);
            // Attended: the owner looks again and approves.
            let s = step(&t, Some(&run(0, 0)), &cfg(), changed).unwrap();
            assert_eq!(s.sub_status, None);
            assert!(!s.effects.contains(&Effect::MergeLater));
            assert!(!s.effects.contains(&Effect::Merge));
            assert!(s.events.iter().any(|e| e.0 == "merge_error"));
        }

        #[test]
        fn a_failed_merge_is_retried_three_times_five_minutes_apart() {
            let t = sub(TicketState::Review, SUB_MERGING);
            let failed = Input::MergeFailed {
                error: "locked".into(),
                conflict: false,
            };
            let two = Recoveries {
                merge: 2,
                ..Default::default()
            };
            let s = step(&t, Some(&used(two)), &on(), failed.clone()).unwrap();
            assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
            assert_eq!(s.effects, vec![Effect::MergeLater]);
            assert_eq!(retried(&s), Some(("merge_failed".into(), 3)));
            let retry = s.events.iter().find(|e| e.0 == "merge_retry").unwrap();
            assert_eq!(retry.1["after_secs"], 300);
            let spent = Recoveries {
                merge: 3,
                ..Default::default()
            };
            let (_, last) = twice(&t, failed, spent);
            assert_eq!(last.sub_status, None);
            assert!(last.events.iter().any(|e| e.0 == "merge_error"));
        }

        #[test]
        fn a_permission_prompt_is_refused() {
            let t = ticket(TicketState::InProgress);
            let s = step(
                &t,
                Some(&used(Recoveries::default())),
                &on(),
                Input::PermissionStale,
            )
            .unwrap();
            assert_eq!(s.to, TicketState::InProgress);
            assert_eq!(s.effects, vec![Effect::DenyPermission]);
            let ev = s
                .events
                .iter()
                .find(|e| e.0 == "permission_refused")
                .unwrap();
            assert_eq!(ev.1["reason"], NOBODY_HERE);
            assert_eq!(
                NOBODY_HERE,
                "Nobody is here to allow this. Find another way, or call ticket_ask with a level."
            );
        }

        #[test]
        fn an_owner_stop_is_never_retried() {
            let t = ticket(TicketState::InProgress);
            let s = step(
                &t,
                Some(&used(Recoveries::default())),
                &on(),
                Input::OwnerStopped,
            )
            .unwrap();
            assert_eq!(s.to, TicketState::Blocked);
            assert!(retried(&s).is_none());
        }

        #[test]
        fn off_means_off() {
            let fresh = used(Recoveries::default());
            for (t, input) in [
                (ticket(TicketState::InProgress), Input::TurnEnded),
                (
                    ticket(TicketState::InProgress),
                    Input::TabExited { error: None },
                ),
                (ticket(TicketState::InProgress), Input::PermissionStale),
                (
                    sub(TicketState::InProgress, SUB_RUNNING_CHECKS),
                    Input::ChecksFailed {
                        output_tail: "x".into(),
                    },
                ),
                (
                    sub(TicketState::Review, SUB_REVIEWING),
                    Input::ReviewerFailed { error: "e".into() },
                ),
                (
                    sub(TicketState::Review, SUB_MERGING),
                    Input::MergeFailed {
                        error: "e".into(),
                        conflict: false,
                    },
                ),
            ] {
                let s = step(&t, Some(&fresh), &cfg(), input).unwrap();
                assert!(retried(&s).is_none(), "{:?}", s.events);
                assert!(s.run_delta.recoveries.is_none());
            }
        }

        #[test]
        fn a_new_run_starts_with_no_recoveries_used() {
            let r: Run = serde_json::from_value(serde_json::json!({
                "id": 1, "ticket_id": 1, "project_id": "p", "agent_id": "a", "branch": "b",
                "worktree_path": "/w", "base_sha": "s", "config_json": "{}", "started_ms": 0,
                "ended_ms": null, "outcome": null, "nudges": 0, "check_failures": 0, "created_count": 0,
                "reviewed_sha": null
            }))
            .unwrap();
            assert_eq!(r.recoveries, Recoveries::default());
        }
    }

    #[test]
    fn sub_tasks_never_go_to_the_merger() {
        let mut t = ticket(TicketState::Review);
        t.sub_status = Some(SUB_MERGING.into());
        t.parent_id = Some(9);
        let found = Input::ConflictFound {
            with: ConflictWith::Base,
            paths: vec!["a.rs".into()],
        };
        let s = step(&t, Some(&run(0, 0)), &BoardConfig::default(), found).unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert!(s.effects.is_empty());
    }

    #[test]
    fn with_the_merger_on_a_base_conflict_is_not_sent_to_the_agent() {
        for state in [TicketState::InProgress, TicketState::Review] {
            let conflicts = vec!["a.rs".into()];
            let input = Input::BaseMoved { conflicts };
            let s = step(
                &ticket(state),
                Some(&run(0, 0)),
                &BoardConfig::default(),
                input,
            )
            .unwrap();
            assert_eq!(s.to, state);
            assert!(s.effects.is_empty(), "{:?}", s.effects);
        }
    }

    fn cfg_checks() -> BoardConfig {
        BoardConfig {
            check_command: "make test".into(),
            ..cfg()
        }
    }

    fn scheduled(state: TicketState) -> Ticket {
        let mut t = ticket(state);
        t.created_by = CreatedBy::Trigger(1);
        t
    }

    fn nothing() -> Input {
        Input::NothingToDo {
            reason: "checked, all current".into(),
        }
    }

    #[test]
    fn nothing_to_do_finishes() {
        for archive_tab_on_done in [true, false] {
            let c = BoardConfig {
                archive_tab_on_done,
                delete_branch_on_merge: false,
                notify_on: vec![TicketState::Done],
                ..cfg_checks()
            };
            let t = scheduled(TicketState::InProgress);
            let s = step(&t, Some(&run(0, 0)), &c, nothing()).unwrap();
            assert_eq!(s.to, TicketState::Done);
            assert_eq!(
                s.effects,
                vec![
                    Effect::ArchiveTab,
                    Effect::RemoveWorktree {
                        delete_branch: true
                    },
                    Effect::ArchiveTicket,
                ]
            );
            assert_eq!(s.run_delta.ended.as_deref(), Some("nothing_to_do"));
            assert!(s.events.contains(&(
                "nothing_to_do".to_string(),
                json!({"reason": "checked, all current"})
            )));
        }
    }

    #[test]
    fn nothing_to_do_not_allowed() {
        let mut checking = scheduled(TicketState::InProgress);
        checking.sub_status = Some(SUB_RUNNING_CHECKS.into());
        let mut epic = scheduled(TicketState::InProgress);
        epic.kind = TicketKind::Epic;
        for t in [
            ticket(TicketState::InProgress),
            checking,
            epic,
            scheduled(TicketState::Review),
        ] {
            assert!(step(&t, None, &cfg(), nothing()).is_err(), "{t:?}");
        }
    }

    #[test]
    fn nothing_to_do_is_named_when_a_scheduled_ticket_submits_without_commits() {
        let nudge = |t: &Ticket| {
            let s = step(t, None, &cfg(), submit(false, false)).unwrap();
            s.effects
                .iter()
                .find_map(|e| match e {
                    Effect::Prompt(_, extra) => extra.clone(),
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(
            nudge(&scheduled(TicketState::InProgress)),
            "Make at least one commit, or call ticket_nothing_to_do if there was nothing to change."
        );
        assert_eq!(
            nudge(&ticket(TicketState::InProgress)),
            "Make at least one commit before submitting."
        );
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
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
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
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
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
                in_tab: false,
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
            Input::Answered {
                answer: "x".into(),
                in_tab: false,
            }
        )));
        assert!(not_allowed(step(
            &ticket(TicketState::Review),
            None,
            &cfg(),
            Input::Ask {
                question: "q".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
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
            advisor_escalate_on_ask: true,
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
            detail: None,
            file: None,
            approval: false,
            level: None,
            must_ask_reason: None,
            options: vec![],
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
                    question: "q".into(),
                    detail: None,
                    file: None,
                    approval: false,
                    level: None,
                    must_ask_reason: None,
                    options: vec![],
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
    fn dirty_merge_waits() {
        let t = sub(TicketState::Review, SUB_MERGING);
        let s = step(
            &t,
            Some(&run(0, 0)),
            &cfg(),
            Input::MergeWaiting {
                error: "dirty".into(),
                alert: true,
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGE_WAIT));
        assert!(s.events.iter().any(|e| e.0 == "merge_waiting"));
        assert!(s.effects.contains(&Effect::NotifyMergeWaiting {
            error: "dirty".into()
        }));
        // A sub-task's merge waits too, for a locked epic worktree.
        let mut child = t.clone();
        child.parent_id = Some(9);
        let s = step(
            &child,
            Some(&run(0, 0)),
            &cfg(),
            Input::MergeWaiting {
                error: "dirty".into(),
                alert: true,
            },
        )
        .unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGE_WAIT));
    }

    #[test]
    fn merge_resume_only_from_wait() {
        let t = sub(TicketState::Review, SUB_MERGE_WAIT);
        let s = step(&t, Some(&run(0, 0)), &cfg(), Input::MergeResume).unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        let t = ticket(TicketState::Review);
        let s = step(&t, Some(&run(0, 0)), &cfg(), Input::MergeResume).unwrap();
        assert_eq!(s.sub_status, None);
    }

    #[test]
    fn approve_allowed_while_waiting() {
        let t = sub(TicketState::Review, SUB_MERGE_WAIT);
        let s = step(&t, Some(&run(0, 0)), &cfg(), Input::Approve).unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert!(s.effects.contains(&Effect::Merge));
        assert!(step(
            &t,
            Some(&run(0, 0)),
            &cfg(),
            Input::SendBack { notes: "n".into() }
        )
        .is_ok());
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
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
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
    fn reset_with_epic_returns_done_subtask_to_backlog() {
        let mut t = ticket(TicketState::Done);
        t.parent_id = Some(9);
        let s = step(&t, None, &cfg(), Input::ResetWithEpic).unwrap();
        assert_eq!(s.to, TicketState::Backlog);
        assert!(has_event(&s, "reset_with_epic"));
        assert!(s.effects.is_empty(), "{:?}", s.effects);
        // Only a Done sub-task: not a flat ticket, not an open one.
        assert!(not_allowed(step(
            &ticket(TicketState::Done),
            None,
            &cfg(),
            Input::ResetWithEpic
        )));
        let mut open = ticket(TicketState::InProgress);
        open.parent_id = Some(9);
        assert!(not_allowed(step(&open, None, &cfg(), Input::ResetWithEpic)));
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
                    answer: (kind == BLOCK_ASK).then(|| "carry on".into()),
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
            let s = step(
                &t,
                None,
                &cfg(),
                Input::OwnerReply {
                    text: "hi".into(),
                    answer: None,
                },
            )
            .unwrap();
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

    fn cfg_send_back() -> BoardConfig {
        BoardConfig {
            advisor_enabled: true,
            ..cfg_reviewer()
        }
    }

    fn review_back(cfg: &BoardConfig) -> Step {
        step(
            &reviewing(),
            Some(&run_rounds(0)),
            cfg,
            Input::ReviewSendBack {
                notes: "fix x".into(),
            },
        )
        .unwrap()
    }

    #[test]
    fn review_send_back_escalates() {
        let s = review_back(&cfg_send_back());
        let switches: Vec<_> = s
            .effects
            .iter()
            .filter(|e| matches!(e, Effect::SetModel { .. }))
            .collect();
        assert_eq!(
            switches,
            [&Effect::SetModel {
                from: Some("claude-sonnet-5-5".into()),
                to: "claude-opus-5-5".into(),
                reason: "reviewer sent it back".into(),
            }]
        );
        let at = |f: fn(&Effect) -> bool| s.effects.iter().position(f).unwrap();
        assert!(
            at(|e| matches!(e, Effect::SetModel { .. })) < at(|e| matches!(e, Effect::Prompt(..)))
        );
    }

    #[test]
    fn review_send_back_trigger_off_does_not_escalate() {
        let s = review_back(&BoardConfig {
            advisor_escalate_on_send_back: false,
            ..cfg_send_back()
        });
        assert!(!escalated(&s));
        assert!(has_event(&s, "review_send_back"));
        assert_eq!(s.to, TicketState::InProgress);
    }

    #[test]
    fn review_send_back_on_the_stronger_model_stays() {
        let c = cfg_send_back();
        let s = review_back(&BoardConfig {
            model: Some(c.advisor_model.clone()),
            ..c
        });
        assert!(!escalated(&s));
    }

    #[test]
    fn review_send_back_with_the_advisor_off_does_not_escalate() {
        assert!(!escalated(&review_back(&cfg_reviewer())));
    }

    #[test]
    fn review_gave_up_does_not_escalate() {
        let c = cfg_send_back();
        assert!(!c.unattended);
        let s = step(
            &reviewing(),
            Some(&run_rounds(c.reviewer_max_rounds)),
            &c,
            Input::ReviewSendBack { notes: "n".into() },
        )
        .unwrap();
        assert!(has_event(&s, "review_gave_up"));
        assert!(!escalated(&s));
    }

    #[test]
    fn owner_send_back_does_not_escalate() {
        let t = ticket(TicketState::Review);
        let s = step(
            &t,
            Some(&run_rounds(0)),
            &cfg_send_back(),
            Input::SendBack { notes: "n".into() },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert!(!escalated(&s));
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

    // ---- epics: sub-tasks hand off to the lead ----

    fn subtask(state: TicketState, sub: Option<&str>) -> Ticket {
        let mut t = ticket(state);
        t.id = 7;
        t.title = "Parser".into();
        t.parent_id = Some(1);
        t.sub_status = sub.map(String::from);
        t
    }

    fn epic(state: TicketState) -> Ticket {
        let mut t = ticket(state);
        t.kind = crate::tickets::TicketKind::Epic;
        t
    }

    fn tells_lead(s: &Step, template: &str) -> Option<Vec<(String, String)>> {
        s.effects.iter().find_map(|e| match e {
            Effect::TellLead { template: k, vars } if k == template => Some(vars.clone()),
            _ => None,
        })
    }

    fn var<'a>(vars: &'a [(String, String)], k: &str) -> &'a str {
        vars.iter().find(|(n, _)| n == k).map_or("", |(_, v)| v)
    }

    #[test]
    fn subtask_review_pass_waits_ready_even_with_auto_merge() {
        let t = subtask(TicketState::Review, Some(SUB_REVIEWING));
        for auto in [false, true] {
            let c = BoardConfig {
                reviewer_enabled: true,
                reviewer_auto_merge: auto,
                ..cfg()
            };
            let s = step(
                &t,
                None,
                &c,
                Input::ReviewPass {
                    summary: "ok".into(),
                },
            )
            .unwrap();
            assert_eq!(s.to, TicketState::Review);
            assert_eq!(s.sub_status.as_deref(), Some(SUB_READY));
            assert!(s.effects.contains(&Effect::StopReviewer));
            assert!(!s.effects.contains(&Effect::Merge));
            let v = tells_lead(&s, "epic_ready_prompt").expect("tells lead");
            assert_eq!(var(&v, "subtask"), "T-7 Parser");
        }
    }

    #[test]
    fn subtask_approve_waits_ready() {
        let t = subtask(TicketState::Review, None);
        let s = step(&t, None, &cfg(), Input::Approve).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_READY));
        assert!(!s.effects.contains(&Effect::Merge));
        assert!(tells_lead(&s, "epic_ready_prompt").is_some());
        // Dragging to Done is the same approval.
        let s = step(
            &t,
            None,
            &cfg(),
            Input::ManualMove {
                to: TicketState::Done,
            },
        )
        .unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_READY));
        // Waiting on the lead is not busy: the owner can still act.
        assert!(!busy(&subtask(TicketState::Review, Some(SUB_READY))));
        assert!(!busy(&subtask(TicketState::Review, Some(SUB_CONFLICT))));
    }

    #[test]
    fn lead_merge_only_from_ready() {
        let t = subtask(TicketState::Review, Some(SUB_READY));
        let s = step(&t, None, &cfg(), Input::LeadMerge).unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert!(s.effects.contains(&Effect::Merge));
        for bad in [
            subtask(TicketState::Review, None),
            subtask(TicketState::Review, Some(SUB_CONFLICT)),
            subtask(TicketState::Review, Some(SUB_MERGING)),
            subtask(TicketState::InProgress, None),
            ticket(TicketState::Review),
        ] {
            assert!(not_allowed(step(&bad, None, &cfg(), Input::LeadMerge)));
        }
    }

    fn conflict(n: u32, cap: u32) -> Step {
        let t = subtask(TicketState::Review, Some(SUB_MERGING));
        let mut r = run(0, 0);
        r.conflict_attempts = n;
        let c = BoardConfig {
            epic_max_conflict_attempts: cap,
            ..cfg()
        };
        step(
            &t,
            Some(&r),
            &c,
            Input::MergeFailed {
                error: "src/a.rs".into(),
                conflict: true,
            },
        )
        .unwrap()
    }

    #[test]
    fn subtask_conflict_goes_to_lead_and_counts() {
        let s = conflict(0, 3);
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_CONFLICT));
        assert_eq!(s.run_delta.conflict_attempts, Some(1));
        let v = tells_lead(&s, "epic_conflict_prompt").expect("tells lead");
        assert_eq!(var(&v, "paths"), "src/a.rs");
        assert_eq!(var(&v, "subtask"), "T-7 Parser");
        // At the cap exactly is still allowed.
        let s = conflict(2, 3);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_CONFLICT));
        assert_eq!(s.run_delta.conflict_attempts, Some(3));
    }

    #[test]
    fn subtask_dirty_epic_worktree_returns_to_ready_and_tells_lead() {
        let t = subtask(TicketState::Review, Some(SUB_MERGING));
        let msg = "commit your changes in the epic worktree first: a.txt";
        let s = step(
            &t,
            None,
            &cfg(),
            Input::MergeFailed {
                error: msg.into(),
                conflict: false,
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_READY));
        assert_eq!(s.run_delta.conflict_attempts, None);
        let v = tells_lead(&s, "epic_merge_blocked").expect("tells lead");
        assert_eq!(var(&v, "error"), msg);
        assert_eq!(var(&v, "subtask"), "T-7 Parser");
        // Flat tickets keep today's behaviour.
        let t = sub(TicketState::Review, SUB_MERGING);
        let s = step(
            &t,
            None,
            &cfg(),
            Input::MergeFailed {
                error: "dirty".into(),
                conflict: false,
            },
        )
        .unwrap();
        assert_eq!(s.sub_status, None);
        assert!(!s
            .effects
            .iter()
            .any(|e| matches!(e, Effect::TellLead { .. })));
    }

    #[test]
    fn failed_merge_left_for_the_owner_alerts_once() {
        let fail = |t: &Ticket, c: &BoardConfig, conflict| {
            let input = Input::MergeFailed {
                error: "dirty".into(),
                conflict,
            };
            step(t, None, c, input).unwrap().effects
        };
        let alerts = |effects: Vec<Effect>| -> Vec<Effect> {
            effects
                .into_iter()
                .filter(|e| matches!(e, Effect::Notify(_)))
                .collect()
        };
        let flat = sub(TicketState::Review, SUB_MERGING);
        assert_eq!(
            alerts(fail(&flat, &cfg(), false)),
            vec![Effect::Notify(TicketState::Review)]
        );
        let quiet = BoardConfig {
            notify_on: vec![TicketState::Blocked],
            ..cfg()
        };
        assert!(alerts(fail(&flat, &quiet, false)).is_empty());
        // A sub-task's failed merge is the lead's to fix.
        let child = subtask(TicketState::Review, Some(SUB_MERGING));
        assert!(alerts(fail(&child, &cfg(), false)).is_empty());
        // A conflict goes back to the agent, or blocks with its own alert.
        assert!(alerts(fail(&flat, &cfg(), true)).is_empty());
        let no_rebase = BoardConfig {
            auto_rebase_on_behind: false,
            ..cfg()
        };
        assert_eq!(
            alerts(fail(&flat, &no_rebase, true)),
            vec![Effect::Notify(TicketState::Blocked)]
        );
    }

    #[test]
    fn subtask_conflict_over_cap_blocks() {
        let s = conflict(3, 3);
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(
            block_kind(s.blocked_reason.as_deref().unwrap()),
            BLOCK_MERGE
        );
        assert!(s.effects.contains(&Effect::Notify(TicketState::Blocked)));
        assert!(tells_lead(&s, "epic_conflict_prompt").is_none());
    }

    #[test]
    fn subtask_merge_ok_from_merging_or_conflict() {
        for sub_status in [SUB_MERGING, SUB_CONFLICT] {
            let t = subtask(TicketState::Review, Some(sub_status));
            let s = step(&t, None, &cfg(), Input::MergeOk).unwrap();
            assert_eq!(s.to, TicketState::Done);
            assert!(s.effects.contains(&Effect::SubtaskMerged));
            assert!(s.effects.contains(&Effect::FlagBehindBaseOthers));
        }
        // Flat tickets never emit it.
        let t = sub(TicketState::Review, SUB_MERGING);
        let s = step(&t, None, &cfg(), Input::MergeOk).unwrap();
        assert!(!s.effects.contains(&Effect::SubtaskMerged));
    }

    #[test]
    fn subtask_ask_to_lead_no_notify() {
        let t = subtask(TicketState::InProgress, None);
        let s = step(
            &t,
            None,
            &cfg(),
            Input::Ask {
                question: "why?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(block_kind(s.blocked_reason.as_deref().unwrap()), BLOCK_ASK);
        assert!(!s.effects.iter().any(|e| matches!(e, Effect::Notify(_))));
        let v = tells_lead(&s, "epic_question_prompt").expect("tells lead");
        assert_eq!(var(&v, "question"), "why?");
        assert_eq!(var(&v, "subtask"), "T-7 Parser");
        assert_eq!(var(&v, "detail"), "");
    }

    #[test]
    fn subtask_ask_passes_detail_and_file_to_lead() {
        let t = subtask(TicketState::InProgress, None);
        let s = step(
            &t,
            None,
            &cfg(),
            Input::Ask {
                question: "Approve the mock?".into(),
                detail: Some("Grouped tabs, needs-you dot.".into()),
                file: Some("docs/m.html".into()),
                approval: true,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
        let v = tells_lead(&s, "epic_question_prompt").expect("tells lead");
        assert_eq!(var(&v, "detail"), "Grouped tabs, needs-you dot.");
        assert_eq!(var(&v, "file"), "docs/m.html");
    }

    #[test]
    fn subtask_ask_to_owner_when_configured() {
        let c = BoardConfig {
            epic_questions_to: crate::tickets::config::EpicQuestionsTo::Owner,
            ..cfg()
        };
        let t = subtask(TicketState::InProgress, None);
        let s = step(
            &t,
            None,
            &c,
            Input::Ask {
                question: "why?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
        assert!(s.effects.contains(&Effect::Notify(TicketState::Blocked)));
        assert!(tells_lead(&s, "epic_question_prompt").is_none());
        // A flat ticket always notifies the owner.
        let s = step(
            &ticket(TicketState::InProgress),
            None,
            &cfg(),
            Input::Ask {
                question: "why?".into(),
                detail: None,
                file: None,
                approval: false,
                level: None,
                must_ask_reason: None,
                options: vec![],
            },
        )
        .unwrap();
        assert!(s.effects.contains(&Effect::Notify(TicketState::Blocked)));
        assert!(tells_lead(&s, "epic_question_prompt").is_none());
    }

    #[test]
    fn lead_idle_without_ready_is_not_nudged() {
        let t = epic(TicketState::InProgress);
        let s = step(
            &t,
            Some(&run(0, 0)),
            &cfg(),
            Input::LeadTurnEnded {
                ready: 0,
                conflicts: 0,
                questions: 0,
                open_children: 2,
            },
        )
        .unwrap();
        assert_noop(&t, &s);
        assert_eq!(s.run_delta.nudges, None);
    }

    #[test]
    fn lead_idle_with_a_conflict_or_question_waiting_is_nudged() {
        let t = epic(TicketState::InProgress);
        let c = cfg();
        let idle = |ready, conflicts, questions| Input::LeadTurnEnded {
            ready,
            conflicts,
            questions,
            open_children: 3,
        };
        let s = step(&t, Some(&run(0, 0)), &c, idle(0, 1, 0)).unwrap();
        assert_eq!(s.effects, vec![prompt("epic_conflict_prompt", None)]);
        assert_eq!(s.run_delta.nudges, Some(1));
        let s = step(&t, Some(&run(0, 0)), &c, idle(0, 0, 1)).unwrap();
        assert_eq!(s.effects, vec![prompt("epic_question_prompt", None)]);
        // A conflict outranks a question, a question a plain merge.
        let s = step(&t, Some(&run(0, 0)), &c, idle(1, 1, 1)).unwrap();
        assert_eq!(s.effects, vec![prompt("epic_conflict_prompt", None)]);
        let s = step(&t, Some(&run(0, 0)), &c, idle(1, 0, 1)).unwrap();
        assert_eq!(s.effects, vec![prompt("epic_question_prompt", None)]);
        // Same budget: past max_nudges the lead is blocked.
        let s = step(&t, Some(&run(c.max_nudges, 0)), &c, idle(0, 1, 0)).unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(
            block_kind(s.blocked_reason.as_deref().unwrap()),
            BLOCK_STOPPED
        );
    }

    #[test]
    fn lead_idle_with_ready_is_nudged_then_blocked() {
        let t = epic(TicketState::InProgress);
        let c = cfg();
        let input = || Input::LeadTurnEnded {
            ready: 1,
            conflicts: 0,
            questions: 0,
            open_children: 2,
        };
        let s = step(&t, Some(&run(0, 0)), &c, input()).unwrap();
        assert_eq!(s.effects, vec![prompt("epic_ready_prompt", None)]);
        assert_eq!(s.run_delta.nudges, Some(1));
        let s = step(&t, Some(&run(c.max_nudges, 0)), &c, input()).unwrap();
        assert_eq!(s.to, TicketState::Blocked);
        assert_eq!(
            block_kind(s.blocked_reason.as_deref().unwrap()),
            BLOCK_STOPPED
        );
    }

    #[test]
    fn lead_idle_with_no_open_children_takes_the_turn_end_path() {
        let t = epic(TicketState::InProgress);
        let s = step(
            &t,
            Some(&run(0, 0)),
            &cfg(),
            Input::LeadTurnEnded {
                ready: 0,
                conflicts: 0,
                questions: 0,
                open_children: 0,
            },
        )
        .unwrap();
        assert_eq!(s.effects, vec![prompt("nudge_prompt", None)]);
        assert_eq!(s.run_delta.nudges, Some(1));
    }

    fn idle_lead(t: &Ticket, nudges: u32) -> Step {
        step(
            t,
            Some(&run(nudges, 0)),
            &cfg(),
            Input::LeadTurnEnded {
                ready: 0,
                conflicts: 0,
                questions: 0,
                open_children: 0,
            },
        )
        .unwrap()
    }

    #[test]
    fn merge_turn_end_nudges_with_integrate_text() {
        let mut t = epic(TicketState::InProgress);
        t.sub_status = Some(SUB_INTEGRATING.into());
        let s = idle_lead(&t, 0);
        assert_eq!(s.effects, vec![prompt("epic_integrate_prompt", None)]);
        assert_eq!(s.run_delta.nudges, Some(1));
        assert_eq!(s.sub_status.as_deref(), Some(SUB_INTEGRATING));
    }

    #[test]
    fn integrating_budget_is_max_nudges_plus_one() {
        let mut t = epic(TicketState::InProgress);
        t.sub_status = Some(SUB_INTEGRATING.into());
        // cfg() has max_nudges 1: nudges 0 and 1 are sent, 2 blocks.
        assert_eq!(idle_lead(&t, 1).run_delta.nudges, Some(2));
        let s = idle_lead(&t, 2);
        assert_eq!(s.to, TicketState::Blocked);
        // A plain epic keeps the normal budget.
        let plain = epic(TicketState::InProgress);
        assert_eq!(idle_lead(&plain, 1).to, TicketState::Blocked);
        // Submitting leaves the integrating state.
        let s = step(&t, None, &cfg(), submit(true, false)).unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status, None);
    }

    #[test]
    fn subtasks_done_prompts_lead_to_integrate() {
        let t = epic(TicketState::InProgress);
        let s = step(&t, Some(&run(1, 0)), &cfg(), Input::SubtasksDone).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_INTEGRATING));
        assert_eq!(s.effects, vec![prompt("epic_integrate_prompt", None)]);
        assert_eq!(s.run_delta.nudges, Some(0));
        assert!(has_event(&s, "integrating"));
        // Only an In Progress epic integrates.
        assert!(not_allowed(step(
            &ticket(TicketState::InProgress),
            None,
            &cfg(),
            Input::SubtasksDone
        )));
        assert!(not_allowed(step(
            &epic(TicketState::Review),
            None,
            &cfg(),
            Input::SubtasksDone
        )));
    }

    #[test]
    fn empty_check_command_records_skipped_not_passed() {
        for blank in ["", "  "] {
            let c = BoardConfig {
                check_command: blank.into(),
                ..cfg()
            };
            for t in [
                ticket(TicketState::InProgress),
                epic(TicketState::InProgress),
            ] {
                let s = step(&t, None, &c, submit(true, false)).unwrap();
                assert!(has_event(&s, "checks_skipped"));
                assert!(!has_event(&s, "checks_passed"));
                assert!(!s.effects.contains(&Effect::RunChecks));
                assert_eq!(s.to, TicketState::Review);
            }
            let s = step(
                &epic(TicketState::InProgress),
                None,
                &c,
                Input::SubtasksDone,
            )
            .unwrap();
            assert!(!s.effects.contains(&Effect::RunChecks));
            assert!(!has_event(&s, "checks_passed"));
        }
    }

    #[test]
    fn review_pass_held_goes_to_the_owner_never_merges() {
        let t = sub(TicketState::Review, SUB_REVIEWING);
        let c = BoardConfig {
            reviewer_enabled: true,
            reviewer_auto_merge: true,
            ..cfg()
        };
        let s = step(
            &t,
            None,
            &c,
            Input::ReviewPassHeld {
                summary: "ok".into(),
                open_children: 2,
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Review);
        assert_eq!(s.sub_status, None);
        assert!(!s.effects.contains(&Effect::Merge), "{:?}", s.effects);
        assert!(s.effects.contains(&Effect::StopReviewer));
        assert!(has_event(&s, "review_pass"));
        // Only while a reviewer is reviewing.
        let idle = ticket(TicketState::Review);
        let s = step(
            &idle,
            None,
            &c,
            Input::ReviewPassHeld {
                summary: "ok".into(),
                open_children: 2,
            },
        )
        .unwrap();
        assert_noop(&idle, &s);
    }

    #[test]
    fn flat_ticket_review_pass_auto_merge_unchanged() {
        let t = sub(TicketState::Review, SUB_REVIEWING);
        let c = BoardConfig {
            reviewer_enabled: true,
            reviewer_auto_merge: true,
            ..cfg()
        };
        let s = step(
            &t,
            None,
            &c,
            Input::ReviewPass {
                summary: "ok".into(),
            },
        )
        .unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert!(s.effects.contains(&Effect::Merge));
        assert!(!s
            .effects
            .iter()
            .any(|e| matches!(e, Effect::TellLead { .. })));
        let s = step(&ticket(TicketState::Review), None, &cfg(), Input::Approve).unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert!(not_allowed(step(&t, None, &c, Input::LeadMerge)));
    }

    #[test]
    fn reset_from_ready() {
        let t = subtask(TicketState::Review, Some(SUB_READY));
        let s = step(&t, None, &cfg(), Input::ResetToBacklog).unwrap();
        assert_eq!(s.to, TicketState::Backlog);
        assert_eq!(s.sub_status, None);
        assert!(s.effects.contains(&Effect::StopAgent));
        let s = step(
            &t,
            None,
            &cfg(),
            Input::ManualMove {
                to: TicketState::Backlog,
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::Backlog);
        // Nothing to abort for the lead.
        assert!(tells_lead(&s, "epic_taken_back").is_none());
    }

    #[test]
    fn send_back_from_ready_returns_to_agent() {
        let t = subtask(TicketState::Review, Some(SUB_READY));
        let s = step(
            &t,
            None,
            &cfg(),
            Input::SendBack {
                notes: "fix".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.sub_status, None);
        assert!(s.effects.contains(&prompt("send_back_prompt", Some("fix"))));
    }

    #[test]
    fn send_back_from_conflict_tells_lead_abort() {
        let t = subtask(TicketState::Review, Some(SUB_CONFLICT));
        let s = step(
            &t,
            None,
            &cfg(),
            Input::SendBack {
                notes: "fix".into(),
            },
        )
        .unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        let v = tells_lead(&s, "epic_taken_back").expect("tells lead");
        assert_eq!(var(&v, "subtask"), "T-7 Parser");
        // Reset does too.
        let s = step(&t, None, &cfg(), Input::ResetToBacklog).unwrap();
        assert_eq!(s.to, TicketState::Backlog);
        assert!(tells_lead(&s, "epic_taken_back").is_some());
        assert!(crate::tickets::prompt::DEFAULT_EPIC_TAKEN_BACK.contains("git merge --abort"));
    }

    #[test]
    fn owner_approve_ready_merges() {
        let t = subtask(TicketState::Review, Some(SUB_READY));
        let s = step(&t, None, &cfg(), Input::Approve).unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING));
        assert!(s.effects.contains(&Effect::Merge));
        let s = step(
            &t,
            None,
            &cfg(),
            Input::ManualMove {
                to: TicketState::Done,
            },
        )
        .unwrap();
        assert!(s.effects.contains(&Effect::Merge));
        // A conflict is the lead's to finish.
        let c = subtask(TicketState::Review, Some(SUB_CONFLICT));
        assert!(not_allowed(step(&c, None, &cfg(), Input::Approve)));
    }

    #[test]
    fn ready_subtask_turn_end_not_nudged() {
        for sub_status in [SUB_READY, SUB_CONFLICT] {
            let t = subtask(TicketState::Review, Some(sub_status));
            let s = step(&t, Some(&run(0, 0)), &cfg(), Input::TurnEnded).unwrap();
            assert_noop(&t, &s);
            // Nor is a base move allowed to pull it back to the agent.
            let s = step(
                &t,
                None,
                &cfg(),
                Input::BaseMoved {
                    conflicts: vec!["a".into()],
                },
            )
            .unwrap();
            assert_eq!(s.to, TicketState::Review);
            assert!(!s
                .effects
                .iter()
                .any(|e| matches!(e, Effect::DeliverRebase { .. })));
        }
    }

    fn recovered(s: &Step) -> Option<String> {
        let (_, p) = s.events.iter().find(|(k, _)| k == "recovered")?;
        p["kind"].as_str().map(String::from)
    }

    fn cfg_proof() -> BoardConfig {
        BoardConfig {
            proof_enabled: true,
            reviewer_enabled: true,
            reviewer_auto_merge: true,
            ..cfg()
        }
    }

    fn proving() -> Ticket {
        sub(TicketState::Review, SUB_PROVING)
    }

    fn pass(outcome: ProofOutcome) -> Input {
        Input::ProofPass {
            outcome,
            reason: None,
            sha: "abc".into(),
        }
    }

    fn with_rounds(rounds: u32) -> Run {
        Run {
            proof_rounds: rounds,
            ..run(0, 0)
        }
    }

    #[test]
    fn a_review_pass_goes_to_proof_and_not_straight_to_the_merge() {
        let t = sub(TicketState::Review, SUB_REVIEWING);
        let s = step(
            &t,
            None,
            &cfg_proof(),
            Input::ReviewPass {
                summary: "ok".into(),
            },
        )
        .unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_PROVING));
        assert_eq!(s.effects, [Effect::StopReviewer, Effect::StartProof]);
        assert!(has_event(&s, "review_pass"));
    }

    #[test]
    fn without_a_reviewer_checks_lead_to_proof_quietly() {
        let mut c = cfg_proof();
        c.reviewer_enabled = false;
        let mut t = sub(TicketState::InProgress, SUB_RUNNING_CHECKS);
        let s = step(&t, None, &c, Input::ChecksPassed).unwrap();
        assert_eq!(s.sub_status.as_deref(), Some(SUB_PROVING));
        assert_eq!(s.effects, [Effect::StartProof]);
        // A sub-task is not proved: its epic is.
        t.parent_id = Some(9);
        let s = step(&t, None, &c, Input::ChecksPassed).unwrap();
        assert_eq!(s.sub_status, None);
        assert!(!s.effects.contains(&Effect::StartProof));
    }

    #[test]
    fn a_proof_pass_merges_or_waits_for_the_owner() {
        use ProofOutcome::*;
        for outcome in [Proved, Partly, NothingToRun] {
            let s = step(&proving(), None, &cfg_proof(), pass(outcome)).unwrap();
            assert_eq!(s.sub_status.as_deref(), Some(SUB_MERGING), "{outcome:?}");
            assert_eq!(s.effects, [Effect::StopProof, Effect::Merge]);
        }
        let mut c = cfg_proof();
        c.proof_unproved = ProofUnproved::Wait;
        let s = step(&proving(), None, &c, pass(Partly)).unwrap();
        assert!(has_event(&s, "proof_held") && has_event(&s, "proof_pass"));
        assert_eq!(s.sub_status, None);
        let owner = [Effect::StopProof, Effect::Notify(TicketState::Review)];
        assert_eq!(s.effects, owner);
        for (reviewer, auto) in [(true, false), (false, false)] {
            let mut c = cfg_proof();
            (c.reviewer_enabled, c.reviewer_auto_merge) = (reviewer, auto);
            let s = step(&proving(), None, &c, pass(Proved)).unwrap();
            assert_eq!(
                (s.sub_status.as_deref(), &s.effects[..]),
                (None, &owner[..])
            );
        }
        // Only a ticket being proved takes a pass.
        let t = ticket(TicketState::Review);
        let s = step(&t, None, &cfg_proof(), pass(Proved)).unwrap();
        assert!(s.effects.is_empty());
    }

    #[test]
    fn a_held_proof_waits_for_the_owner() {
        let held = Input::ProofHeld {
            why: "no app".into(),
        };
        let s = step(&proving(), None, &cfg_proof(), held).unwrap();
        assert!(has_event(&s, "proof_held"));
        assert_eq!(s.sub_status, None);
    }

    #[test]
    fn a_proof_send_back_counts_rounds_and_then_gives_up() {
        let back = || Input::ProofSendBack { notes: "n".into() };
        let s = step(&proving(), Some(&with_rounds(0)), &cfg_proof(), back()).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.run_delta.proof_rounds, Some(1));
        assert!(s.effects.contains(&Effect::StopProof));
        assert!(has_event(&s, "proof_send_back"));
        let s = step(&proving(), Some(&with_rounds(1)), &cfg_proof(), back()).unwrap();
        assert!(has_event(&s, "proof_gave_up"));
        assert_eq!((s.to, s.sub_status.as_deref()), (TicketState::Review, None));
        // Unattended: one more round, on the stronger model.
        let mut c = cfg_proof();
        c.unattended = true;
        c.advisor_enabled = true;
        let s = step(&proving(), Some(&with_rounds(1)), &c, back()).unwrap();
        assert_eq!(recovered(&s), Some("proof_rounds".to_string()));
        assert_eq!(s.to, TicketState::InProgress);
        assert!(escalated(&s));
    }

    #[test]
    fn a_proof_that_could_not_run_is_retried_once_unattended_and_never_passes() {
        let failed = || Input::ProofFailed { error: "e".into() };
        let s = step(&proving(), Some(&run(0, 0)), &cfg_proof(), failed()).unwrap();
        assert!(has_event(&s, "proof_failed"));
        assert!(!s.effects.contains(&Effect::Merge));
        let mut c = cfg_proof();
        c.unattended = true;
        let s = step(&proving(), Some(&run(0, 0)), &c, failed()).unwrap();
        assert_eq!(s.effects, [Effect::StopProof, Effect::StartProof]);
        assert_eq!(s.sub_status.as_deref(), Some(SUB_PROVING));
    }

    #[test]
    fn the_replay_before_a_merge_sends_back_or_waits() {
        let t = sub(TicketState::Review, SUB_MERGING);
        let back = Input::ProofSendBack { notes: "n".into() };
        let s = step(&t, Some(&with_rounds(1)), &cfg_proof(), back).unwrap();
        assert_eq!(s.to, TicketState::InProgress);
        assert_eq!(s.run_delta.proof_rounds, None);
        let mut c = cfg_proof();
        c.unattended = true;
        let failed = Input::ProofFailed { error: "e".into() };
        let s = step(&t, Some(&run(0, 0)), &c, failed).unwrap();
        assert_eq!((s.sub_status.as_deref(), recovered(&s)), (None, None));
    }

    #[test]
    fn the_owner_may_act_on_a_ticket_being_proved() {
        for input in [
            Input::Approve,
            Input::SendBack { notes: "n".into() },
            Input::ResetToBacklog,
        ] {
            let s = step(&proving(), Some(&run(0, 0)), &cfg_proof(), input).unwrap();
            assert!(s.effects.contains(&Effect::StopProof), "{:?}", s.effects);
        }
    }

    #[test]
    fn an_approve_without_a_proof_says_so() {
        let t = ticket(TicketState::Review);
        let approved = |run: &Run, c: &BoardConfig| {
            let s = step(&t, Some(run), c, Input::Approve).unwrap();
            let (_, p) = s.events.iter().find(|(k, _)| k == "approve").unwrap();
            p["without_proof"] == true
        };
        let mut proved = run(0, 0);
        proved.proved_sha = Some("abc".into());
        assert!(approved(&run(0, 0), &cfg_proof()));
        assert!(!approved(&proved, &cfg_proof()));
        assert!(!approved(&run(0, 0), &cfg()));
    }
}
