//! The `ticket_*` MCP tools: what an agent working a ticket can ask of the
//! board. Called from `acp_runtime::mcp` (lead callers only). Tool arguments
//! are ticket text and are never logged; only ids are.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use hmux_core::must_ask::{self, MustAsk, LEVEL_SCALE};
use serde_json::{json, Value};

use super::board_tools::{parse_ref, Order, TicketRef};
use super::commands::{open_ask, ticket_file_path, AskOption};
use super::config::{self, AgentTicketMode};
use super::engine::{lock, snapshot, AskSlot, TicketEngine};
use super::git;
use super::machine::{
    self, block_kind, Input, BLOCK_ASK, NO_SUMMARY_NUDGE, SUB_CHECKING_AND_REVIEWING, SUB_CONFLICT,
    SUB_MERGE_WAIT, SUB_MERGING, SUB_READY, SUB_RUNNING_CHECKS,
};
use super::plan::{ground_steps, StepInput};
use super::stops::{EndedBy, StopKind};
use super::{
    CreatedBy, ModelPick, ModelTier, NewTicket, PickedBy, PlanChange, PlanStep, Run, StepStatus,
    Ticket, TicketKind, TicketState,
};
use crate::acp_runtime::TicketTools;
use crate::api::misc::preview_data_url;
use crate::eventlog;
use crate::link::board::Fail;

const SUBMIT_BOTH_TEXT: &str = "Submitted. The checks and the review are running at the same time. End your turn: you get one message if something must change.";

const SUBMIT_WAIT_SLACK: Duration = Duration::from_secs(60);
const SUBMIT_PENDING_TEXT: &str = "Still running checks; you'll be told the result.";
const MERGE_PENDING_TEXT: &str = "Still merging; you'll be told the result.";
const MERGE_CHECKING_TEXT: &str = "Its checks are running first, because none passed on its commit. If they pass, it merges. If they fail, it goes back to its agent, and you'll be told when it is ready again.";
const NO_PLAN_TEXT: &str = "This ticket has no approved plan.";
const WAITING_TEXT: &str =
    "You are waiting on the owner. End your turn; the answer arrives as a message.";
pub(super) const NEEDS_DECISION_TEXT: &str =
    "This one is yours to decide. Call again with decision: what you will do and why.";
const ASK_TYPED_TEXT: &str =
    "The owner wrote in your tab; the message follows. Your question is still open. \
End your turn to read it. Reply, and if it answers the question call ticket_answer.";
const PLAN_CHANGE_TYPED_TEXT: &str =
    "The owner wrote in your tab; the message follows. Your plan change is still open: \
only the owner's Approve or Request changes buttons decide it. End your turn to read it and reply.";
const ASK_TIMEOUT_TEXT: &str = "No answer yet. End your turn; the answer will arrive as a message.";

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// What an agent that made a ticket is told about its planning. `waits`: the
/// plan waits for the user's Approve.
pub(super) fn planned_first(waits: bool) -> &'static str {
    if waits {
        "It is planned first, then waits for the user to approve the plan."
    } else {
        "It is planned first, then starts on its own."
    }
}

/// How much a question or plan change is the owner's to settle, 1 to 11.
/// `None` when the agent gave no level.
pub(super) fn level_arg(args: &Value) -> Result<Option<u32>, String> {
    match args.get("level") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=u64::from(LEVEL_SCALE)).contains(n))
            .map(|n| Some(n as u32))
            .ok_or_else(|| format!("level must be a whole number from 1 to {LEVEL_SCALE}")),
    }
}

/// Whether an agent settles a question of `level` itself, on a board that lets
/// agents decide up to `limit`. `scale` is the highest level in the text the
/// question was rated with: before today's, a 10 was the owner's.
pub(super) fn within_limit(level: u32, limit: u32, scale: u32) -> bool {
    level < LEVEL_SCALE && level <= limit && (level < 10 || scale == LEVEL_SCALE)
}

/// Why an 11 must reach the owner; any other level needs no reason.
pub(super) fn must_ask_arg(args: &Value, level: Option<u32>) -> Result<Option<MustAsk>, String> {
    if level != Some(LEVEL_SCALE) {
        return Ok(None);
    }
    args.get("must_ask_reason")
        .and_then(Value::as_str)
        .and_then(MustAsk::parse)
        .map(Some)
        .ok_or_else(must_ask::refusal)
}

/// A ticket given as `"T-3"`, `"3"` or `3`, or a sub-task as `"T-18.1"` / `"18.1"`.
fn ticket_ref(v: Option<&Value>) -> Option<TicketRef> {
    super::board_tools::parse_ref(v).ok()
}

fn busy_checking(t: &super::Ticket) -> bool {
    t.state == TicketState::InProgress && t.sub_status.as_deref() == Some(SUB_RUNNING_CHECKS)
}

/// What a reviewer may run without asking: reading the code and the diff.
const REVIEWER_READ_TOOLS: [&str; 15] = [
    "Read",
    "Grep",
    "Glob",
    "Bash(git diff:*)",
    "Bash(git log:*)",
    "Bash(git show:*)",
    "Bash(git status:*)",
    "Bash(git blame:*)",
    "Bash(git ls-files:*)",
    "Bash(ls:*)",
    "Bash(cat:*)",
    "Bash(head:*)",
    "Bash(tail:*)",
    "Bash(wc:*)",
    "Bash(rg:*)",
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Claimed {
    Ours,
    /// Another answer is on its way to the agent.
    ByAnother,
    /// The agent's call has ended: the answer goes as a prompt.
    NoCall,
}

/// A question being answered (see [`TicketEngine::claim_ask`]).
struct AskClaim {
    run: Option<Run>,
    slot: Claimed,
}

/// The agent's new word on where it stands, over any commit subject.
fn set_progress(t: &mut Ticket, text: &str, now: u64, tip: Option<String>) {
    t.progress = Some(text.to_string());
    t.progress_ms = Some(now);
    t.progress_tip = tip;
    t.progress_commit = None;
}

impl TicketEngine {
    /// Deliver the user's answer to a blocked ticket. The agent's open
    /// `ticket_ask` receives it directly; when that call already timed out the
    /// answer is sent to the agent as a prompt instead.
    pub fn answer(&self, project: &str, id: u32, text: &str) -> Result<()> {
        let claim = self.claim_ask(project, id)?;
        self.deliver(&claim, project, id, text)
    }

    /// As [`TicketEngine::answer`], but only to the question `ask_id`. `text` runs once that
    /// question is known to be the open one. `Ok(false)`: it is not, and
    /// nothing was sent.
    pub(super) fn answer_ask(
        &self,
        project: &str,
        id: u32,
        ask_id: i64,
        text: impl FnOnce() -> Result<String>,
    ) -> Result<bool> {
        // Claimed first: while it is, the agent cannot open another question.
        let claim = self.claim_ask(project, id)?;
        if claim.slot == Claimed::ByAnother {
            return Ok(false);
        }
        let is_open = || {
            self.with_db(|db| super::commands::open_ask(db, project, id))
                .map(|a| a.is_some_and(|a| a.ask_id == ask_id))
        };
        let text = match is_open().and_then(|open| open.then(text).transpose()) {
            Ok(Some(text)) => text,
            other => {
                self.release(&claim);
                return other.map(|_| false);
            }
        };
        match self.deliver(&claim, project, id, &text) {
            Ok(()) => Ok(true),
            // Someone answered it in between (only when no call is waiting).
            Err(_) if claim.slot == Claimed::NoCall && !is_open()? => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Mark the run's open question as being answered so its waiter keeps
    /// waiting through the transition; the text is handed over only once the
    /// transition has succeeded.
    fn claim_ask(&self, project: &str, id: u32) -> Result<AskClaim> {
        let run = self.with_db(|db| db.active_run(project, id))?;
        let slot = match &run {
            None => Claimed::NoCall,
            Some(r) => match lock(&self.inner.signal.0).asks.get_mut(&r.id) {
                None => Claimed::NoCall,
                Some(slot @ (AskSlot::Open | AskSlot::Typed)) => {
                    *slot = AskSlot::Answering;
                    Claimed::Ours
                }
                Some(_) => Claimed::ByAnother,
            },
        };
        Ok(AskClaim { run, slot })
    }

    /// The claimed question stays open.
    fn release(&self, claim: &AskClaim) {
        self.settle(claim, AskSlot::Open);
    }

    /// Our claimed slot becomes `to`; false when there is none (any more).
    fn settle(&self, claim: &AskClaim, to: AskSlot) -> bool {
        let (Claimed::Ours, Some(r)) = (claim.slot, &claim.run) else {
            return false;
        };
        let (m, cv) = &self.inner.signal;
        match lock(m).asks.get_mut(&r.id) {
            Some(slot @ AskSlot::Answering) => {
                *slot = to;
                cv.notify_all();
                true
            }
            _ => false,
        }
    }

    fn deliver(&self, claim: &AskClaim, project: &str, id: u32, text: &str) -> Result<()> {
        let answer = text.to_string();
        let input = Input::Answered {
            answer,
            in_tab: false,
        };
        let t = match self.input(project, id, input) {
            Ok(t) => t,
            Err(e) => {
                self.release(claim);
                return Err(e);
            }
        };
        if super::machine::waiting_for_slot(&t) {
            // Kept for when a slot frees: the agent's call keeps waiting.
            self.release(claim);
            return Ok(());
        }
        if self.settle(claim, AskSlot::Answered(text.to_string())) {
            return Ok(());
        }
        let run = claim.run.as_ref().ok_or_else(|| anyhow!("no active run"))?;
        self.host().prompt(
            &run.agent_id,
            &format!("Answer to your question: {text}"),
            &[],
        )
    }

    /// Drop an open plan-change request: the step stays as it was.
    pub(super) fn clear_plan_change(&self, project: &str, id: u32) -> Result<()> {
        self.with_db(|db| {
            if db
                .ticket(project, id)?
                .is_some_and(|t| t.plan_change.is_some())
            {
                db.set_plan_change(project, id, None)?;
            }
            Ok(())
        })
    }

    fn tool(&self, run: &Run, tool: &str, args: &Value) -> Result<String, String> {
        match tool {
            "ticket_get" => self.tool_get(run),
            "ticket_progress" => self.tool_progress(run, arg(args, "text")),
            "ticket_ask" => self.tool_ask(run, args),
            "ticket_answer" => self.tool_answer(run, arg(args, "answer").trim()),
            "ticket_submit_for_review" => self.tool_submit(run, arg(args, "summary")),
            "ticket_create" => self.tool_create(run, args),
            "ticket_nothing_to_do" => self.tool_nothing_to_do(run, arg(args, "reason")),
            "ticket_step_done" | "ticket_plan_change" if !self.plan_approved(run) => {
                Err(NO_PLAN_TEXT.into())
            }
            "ticket_step_done" => self.tool_step_done(run, args),
            "ticket_plan_change" => self.tool_plan_change(run, args),
            other => Err(format!("unknown tool {other}")),
        }
    }

    /// The epic `agent_id` leads: its active run and ticket.
    fn leading_run(&self, agent_id: &str) -> Result<Run, String> {
        let run = match self.with_db(|db| db.run_by_agent(agent_id)) {
            Ok(Some(r)) => r,
            Ok(None) => return Err("This tab is not working on a ticket.".into()),
            Err(e) => {
                eventlog::log(format!("epic tool lookup {agent_id} failed: {e:#}"));
                return Err("internal error".into());
            }
        };
        let epic = self
            .with_db(|db| db.ticket(&run.project_id, run.ticket_id))
            .ok()
            .flatten()
            .is_some_and(|t| t.kind == TicketKind::Epic);
        if epic {
            Ok(run)
        } else {
            Err("This tab is not an epic lead.".into())
        }
    }

    /// Sub-task `n` of the epic `run` leads, or why it is not one.
    fn child_of(&self, run: &Run, r: Option<TicketRef>) -> Result<Ticket, String> {
        let not_child = |n: String| format!("{n} is not a sub-task of this epic");
        let Some(r) = r else {
            return Err("give the sub-task as \"T-18.1\"".into());
        };
        let (found, name) = match r {
            TicketRef::Id(n) => (
                self.with_db(|db| db.ticket(&run.project_id, n)),
                format!("T-{n}"),
            ),
            TicketRef::Sub(p, n) => (
                self.with_db(|db| db.subtask(&run.project_id, p, n)),
                format!("T-{p}.{n}"),
            ),
        };
        match found {
            Ok(Some(t)) if t.parent_id == Some(run.ticket_id) => Ok(t),
            Ok(_) => Err(not_child(name)),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Whose overview `agent_id` may read: `(project, epic, you, is_reviewer)`.
    /// An epic's lead and reviewer see their own epic; a sub-task's agent and
    /// reviewer see the parent epic with the sub-task marked. A flat ticket's
    /// reviewer gets `None` for the epic; anyone else is refused.
    fn overview_target(
        &self,
        agent_id: &str,
    ) -> Result<(String, Option<u32>, Option<u32>, bool), String> {
        let found = self.with_db(|db| {
            Ok::<_, anyhow::Error>(match db.run_by_agent(agent_id)? {
                Some(r) => Some((r, false)),
                None => db.run_by_review_agent(agent_id)?.map(|r| (r, true)),
            })
        });
        let (run, reviewer) = match found {
            Ok(Some(x)) => x,
            Ok(None) => return Err("This tab is not working on a ticket.".into()),
            Err(e) => {
                eventlog::log(format!("epic_overview lookup {agent_id} failed: {e:#}"));
                return Err("internal error".into());
            }
        };
        let t = self
            .with_db(|db| db.ticket(&run.project_id, run.ticket_id))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "internal error".to_string())?;
        let project = run.project_id;
        Ok(match (t.kind, t.parent_id) {
            (TicketKind::Epic, _) => (project, Some(t.id), None, reviewer),
            (_, Some(p)) => (project, Some(p), Some(t.id), reviewer),
            _ => (project, None, None, reviewer),
        })
    }

    fn epic_tool(&self, run: &Run, tool: &str, args: &Value) -> Result<String, String> {
        if tool == "epic_status" {
            return self.epic_status(run);
        }
        if tool == "epic_add_subtask" {
            return self.epic_add_subtask(run, args);
        }
        let sub = self.child_of(run, ticket_ref(args.get("subtask")))?;
        let n = sub.id;
        let lbl = sub.label();
        let (project, text) = (run.project_id.as_str(), arg(args, "text").trim());
        match tool {
            "epic_merge" => self.epic_merge(run, &sub),
            "epic_merge_resolved" => self.epic_merge_resolved(run, &sub),
            "epic_tell" => {
                if text.is_empty() {
                    return Err("epic_tell needs some text".into());
                }
                let sub_run = self
                    .with_db(|db| db.active_run(project, n))
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("{lbl} has no running agent"))?;
                self.host()
                    .prompt(
                        &sub_run.agent_id,
                        &format!("Message from the epic lead: {text}"),
                        &[],
                    )
                    .map_err(|e| e.to_string())?;
                Ok(format!("Sent to {lbl}."))
            }
            "epic_answer" => {
                if text.is_empty() {
                    return Err("epic_answer needs the answer".into());
                }
                let asking = sub.state == TicketState::Blocked
                    && sub.blocked_reason.as_deref().map(block_kind) == Some(BLOCK_ASK);
                if !asking {
                    return Err(format!("{lbl} has no open question"));
                }
                // The agent rated it above what agents may decide.
                let rated = self
                    .with_db(|db| db.events(project, n))
                    .map_err(|e| e.to_string())?
                    .iter()
                    .rev()
                    .find(|e| e.kind == "ask")
                    .is_some_and(|e| e.payload["level"].is_u64());
                if rated {
                    return Err(format!("{lbl}'s question is for the owner to answer."));
                }
                self.answer(project, n, text).map_err(|e| e.to_string())?;
                self.with_db(|db| {
                    db.set_stop_ender(project, n, StopKind::Question, EndedBy::Agent)
                })
                .map_err(|e| e.to_string())?;
                Ok(format!("Answered {lbl}."))
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    fn epic_status(&self, run: &Run) -> Result<String, String> {
        let subs = self
            .with_db(|db| db.children(&run.project_id, run.ticket_id))
            .map_err(|e| e.to_string())?;
        let merged = subs.iter().filter(|t| t.state == TicketState::Done).count();
        let mut out = String::new();
        for t in &subs {
            let status = t
                .sub_status
                .as_deref()
                .map(|s| format!("/{s}"))
                .unwrap_or_default();
            out.push_str(&format!(
                "{} {}{status} {}\n",
                t.label(),
                t.state.as_str(),
                t.title
            ));
        }
        out.push_str(&format!("{merged}/{} merged", subs.len()));
        Ok(out)
    }

    /// Merge a ready sub-task into the epic branch and wait for the outcome.
    fn epic_merge(&self, run: &Run, sub: &Ticket) -> Result<String, String> {
        let (project, n) = (run.project_id.as_str(), sub.id);
        let lbl = sub.label();
        if sub.state != TicketState::Review || sub.sub_status.as_deref() != Some(SUB_READY) {
            return Err(format!("{lbl} is not ready to merge"));
        }
        let before = self
            .with_db(|db| db.events(project, n))
            .map_err(|e| e.to_string())?
            .last()
            .map_or(0, |e| e.id);
        self.input(project, n, Input::LeadMerge)
            .map_err(|e| e.to_string())?;
        #[allow(unused_mut)]
        let mut wait = SUBMIT_WAIT_SLACK;
        #[cfg(test)]
        if let Some(w) = *lock(&self.inner.submit_wait) {
            wait = w;
        }
        let deadline = Instant::now() + wait;
        let (m, cv) = &self.inner.signal;
        let mut g = lock(m);
        let t = loop {
            let t = self
                .with_db(|db| db.ticket(project, n))
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("no ticket T-{n}"))?;
            // A merge waiting on a git lock has not ended either.
            let merging = t.state == TicketState::Review
                && matches!(t.sub_status.as_deref(), Some(SUB_MERGING | SUB_MERGE_WAIT));
            if !merging {
                break t;
            }
            let now = Instant::now();
            if now >= deadline {
                let checking = !self.check_entries(Some((project, n))).is_empty();
                return Ok(if checking {
                    MERGE_CHECKING_TEXT.into()
                } else {
                    MERGE_PENDING_TEXT.into()
                });
            }
            // Bounded so a missed wake-up cannot stall past the next look.
            g = cv
                .wait_timeout(g, (deadline - now).min(Duration::from_millis(250)))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        };
        drop(g);
        let events = self
            .with_db(|db| db.events(project, n))
            .map_err(|e| e.to_string())?;
        let latest = |kind: &str| {
            events
                .iter()
                .rev()
                .take_while(|e| e.id > before)
                .find(|e| e.kind == kind)
                .and_then(|e| e.payload.get("error").and_then(Value::as_str))
                .unwrap_or_default()
                .to_string()
        };
        let checks_failed = events
            .iter()
            .any(|e| e.id > before && e.kind == "checks_failed");
        if t.state != TicketState::Done && checks_failed {
            return Ok(format!(
                "Not merged: {lbl}'s checks failed, so it went back to its agent. You'll be told when it is ready again."
            ));
        }
        Ok(match (t.state, t.sub_status.as_deref()) {
            (TicketState::Done, _) => format!("Merged {lbl}."),
            (TicketState::Review, Some(SUB_CONFLICT)) => format!(
                "Merge conflict in {}. The merge is in progress in your worktree: resolve the files, commit the merge, then call epic_merge_resolved for {lbl}.",
                latest("merge_conflict")
            ),
            (TicketState::Review, Some(SUB_READY)) => {
                epic_merge_blocked(&lbl, &latest("merge_error"))
            }
            (TicketState::Blocked, _) => format!(
                "{lbl} is blocked: {}",
                t.blocked_reason.unwrap_or_default()
            ),
            (other, _) => format!("{lbl} is now {}.", other.as_str()),
        })
    }

    /// The lead resolved a sub-task's conflict in its worktree: finish the merge.
    fn epic_merge_resolved(&self, run: &Run, sub: &Ticket) -> Result<String, String> {
        let (project, n) = (run.project_id.as_str(), sub.id);
        let lbl = sub.label();
        if sub.state != TicketState::Review || sub.sub_status.as_deref() != Some(SUB_CONFLICT) {
            return Err(format!("{lbl} is not in conflict"));
        }
        let sub_run = self
            .with_db(|db| db.active_run(project, n))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("{lbl} has no run"))?;
        match git::merge_pending(&run.worktree_path, &run.branch, &sub_run.branch) {
            Ok(None) => {}
            Ok(Some(left)) => {
                return Err(format!(
                    "The merge of {lbl} is not finished: {left}. Resolve and commit, then call epic_merge_resolved again."
                ))
            }
            Err(e) => return Err(format!("cannot read your worktree: {e:#}")),
        }
        self.input(project, n, Input::MergeOk)
            .map_err(|e| e.to_string())?;
        Ok(format!("Merged {lbl}."))
    }

    fn epic_add_subtask(&self, run: &Run, args: &Value) -> Result<String, String> {
        let title = arg(args, "title").trim();
        if title.is_empty() {
            return Err("epic_add_subtask needs a title".into());
        }
        let after = match args.get("after").filter(|v| !v.is_null()) {
            Some(v) => Some(self.child_of(run, ticket_ref(Some(v)))?.id),
            None => None,
        };
        let cfg = snapshot(run).unwrap_or_default();
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let now = self.host().now_ms();
        let created = self.with_db(|db| {
            let mut r = db
                .active_run(project, id)?
                .ok_or_else(|| anyhow!("this run has ended"))?;
            let epic_open = db
                .ticket(project, id)?
                .is_some_and(|t| t.state == TicketState::InProgress && !busy_checking(&t));
            if !epic_open {
                return Ok(Err(
                    "The epic is not open for new sub-tasks right now.".to_string()
                ));
            }
            if r.created_count >= cfg.max_created_per_run {
                return Ok(Err(format!(
                    "Ticket limit for this run reached ({}). Mention the rest in your summary.",
                    cfg.max_created_per_run
                )));
            }
            // An approved epic builds only what its plan covers: a sub-task the
            // lead adds has no steps, so it waits parked for the owner.
            let approved = db
                .ticket(project, id)?
                .is_some_and(|e| e.plan_approved_ms.is_some());
            let t = db.create_ticket(
                project,
                NewTicket {
                    title: title.to_string(),
                    description: arg(args, "description").trim().to_string(),
                    acceptance: arg(args, "acceptance").trim().to_string(),
                    created_by: CreatedBy::Ticket(id),
                    proposed: approved,
                    screenshots: Vec::new(),
                    starts_after: after.into_iter().map(super::Wait::Ticket).collect(),
                    kind: TicketKind::Task,
                    parent_id: Some(id),
                },
                now,
            )?;
            r.created_count += 1;
            db.update_run(&r)?;
            Ok::<_, anyhow::Error>(Ok(if approved {
                format!(
                    "{} (parked: this epic follows an approved plan, so the owner must plan and approve it before it starts)",
                    t.label()
                )
            } else {
                t.label()
            }))
        });
        let label = created.map_err(|e| e.to_string())??;
        self.after(project);
        Ok(label)
    }

    /// The run of the ticket `agent_id` is reviewing right now. A tab that is
    /// no reviewer, or whose verdict is in, has none.
    fn reviewing_run(&self, agent_id: &str) -> Result<Run, String> {
        let run = match self.with_db(|db| db.run_by_review_agent(agent_id)) {
            Ok(Some(r)) => r,
            Ok(None) => {
                return Err(
                    "This tab is not reviewing a ticket, or its verdict is already in.".into(),
                )
            }
            Err(e) => {
                eventlog::log(format!("review tool lookup {agent_id} failed: {e:#}"));
                return Err("internal error".into());
            }
        };
        let live = self
            .with_db(|db| db.ticket(&run.project_id, run.ticket_id))
            .ok()
            .flatten()
            .is_some_and(|t| machine::under_review(&t));
        if live {
            Ok(run)
        } else {
            Err("This ticket is no longer under review; your verdict was not used.".into())
        }
    }

    fn review_tool(&self, run: &Run, tool: &str, args: &Value) -> Result<String, String> {
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let cfg = snapshot(run).unwrap_or_default();
        match tool {
            "review_pass" => {
                let summary = arg(args, "summary").trim();
                if summary.is_empty() {
                    return Err("review_pass needs a summary".into());
                }
                let passed = self
                    .input(
                        project,
                        id,
                        Input::ReviewPass {
                            summary: summary.to_string(),
                        },
                    )
                    .map_err(|e| e.to_string())?;
                if machine::checks_pending(&passed) {
                    return Ok("Verdict recorded: pass. The checks are still running; the ticket goes on when they pass. You are done.".into());
                }
                Ok(if cfg.reviewer_auto_merge {
                    "Verdict recorded: pass. The ticket is being merged. You are done."
                } else {
                    "Verdict recorded: pass. The owner will approve the merge. You are done."
                }
                .into())
            }
            "review_send_back" => {
                let notes = arg(args, "notes").trim();
                if notes.is_empty() {
                    return Err("review_send_back needs notes".into());
                }
                let t = self
                    .input(
                        project,
                        id,
                        Input::ReviewSendBack {
                            notes: notes.to_string(),
                        },
                    )
                    .map_err(|e| e.to_string())?;
                Ok(if super::machine::waiting_for_slot(&t) {
                    "Verdict recorded: sent back with your notes. The agent gets them when a slot frees. You are done."
                } else if t.state == TicketState::InProgress {
                    "Verdict recorded: sent back to the agent with your notes. You are done."
                } else {
                    "Verdict recorded. The send-back limit for this ticket is reached, so it waits for the owner. You are done."
                }
                .into())
            }
            "review_raise_ticket" => self.tool_raise(run, &cfg, args),
            other => Err(format!("unknown tool {other}")),
        }
    }

    /// Park a follow-up ticket from a review: capped per run, never a copy of
    /// an open ticket, never started on its own.
    fn tool_raise(
        &self,
        run: &Run,
        cfg: &super::config::BoardConfig,
        args: &Value,
    ) -> Result<String, String> {
        let title = arg(args, "title").trim();
        if title.is_empty() {
            return Err("review_raise_ticket needs a title".into());
        }
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let now = self.host().now_ms();
        let raised = self.with_db(|db| {
            let mut r = db
                .active_run(project, id)?
                .ok_or_else(|| anyhow!("this run has ended"))?;
            if r.review_raised >= cfg.reviewer_max_raised {
                return Ok(Err(format!(
                    "Skipped: you have already raised {} tickets for this ticket, which is the limit. Put anything else in your verdict notes.",
                    cfg.reviewer_max_raised
                )));
            }
            let dup = db.tickets(project)?.into_iter().find(|t| {
                t.state != TicketState::Done && t.title.trim().eq_ignore_ascii_case(title)
            });
            if let Some(d) = dup {
                return Ok(Err(format!(
                    "Skipped: {} already tracks that. Nothing was created.",
                    d.label()
                )));
            }
            // Raised while reviewing an epic: a proposed child of that epic.
            // A sub-task or flat ticket's follow-up stays top-level.
            let parent_id = db
                .ticket(project, id)?
                .filter(|r| r.kind == crate::tickets::TicketKind::Epic)
                .map(|r| r.id);
            let t = db.create_ticket(
                project,
                NewTicket {
                    title: title.to_string(),
                    description: arg(args, "description").trim().to_string(),
                    acceptance: arg(args, "acceptance").trim().to_string(),
                    created_by: CreatedBy::Reviewer(id),
                    proposed: true,
                    screenshots: Vec::new(),
                    starts_after: Vec::new(),
                    kind: crate::tickets::TicketKind::Task,
                    parent_id,
                },
                now,
            )?;
            r.review_raised += 1;
            db.update_run(&r)?;
            db.transition(project, id, |_| {
                Ok(vec![("review_raised".to_string(), json!({"ticket": t.id, "label": t.label()}))])
            })?;
            Ok::<_, anyhow::Error>(Ok((t.label(), t.parent_id.is_none())))
        });
        match raised.map_err(|e| e.to_string())? {
            Ok((n, plans)) => {
                self.after(project);
                // An epic's sub-task is planned with its epic, not by itself.
                let planned = if plans {
                    format!(" {}", planned_first(true))
                } else {
                    String::new()
                };
                Ok(format!(
                    "Raised {n}. It is parked in the backlog for the owner.{planned} Your verdict is still needed."
                ))
            }
            Err(skipped) => Ok(skipped),
        }
    }

    fn tool_get(&self, run: &Run) -> Result<String, String> {
        let d = self
            .detail(&run.project_id, run.ticket_id)
            .map_err(|e| e.to_string())?;
        let cfg = snapshot(run).unwrap_or_default();
        let t = &d.ticket;
        let mut out = format!("{}: {}\n", t.label(), t.title);
        out.push_str(&format!("Branch: {}\n", run.branch));
        out.push_str(&format!(
            "Base branch: {}\n",
            cfg.base_branch.as_deref().unwrap_or("(unknown)")
        ));
        let check = cfg.check_command.trim();
        out.push_str(&format!(
            "Check command: {}\n",
            if check.is_empty() { "(none)" } else { check }
        ));
        if !t.description.trim().is_empty() {
            out.push_str(&format!("\nDescription:\n{}\n", t.description.trim()));
        }
        if !t.acceptance.trim().is_empty() {
            out.push_str(&format!(
                "\nAcceptance criteria:\n{}\n",
                t.acceptance.trim()
            ));
        }
        if !t.screenshots.is_empty() {
            out.push_str("\nScreenshots from the owner (open them with your file-reading tool):\n");
            for p in &t.screenshots {
                out.push_str(&format!("- {p}\n"));
            }
        }
        let notes: Vec<&str> = d
            .events
            .iter()
            .filter(|e| e.kind == "send_back")
            .filter_map(|e| e.payload.get("notes").and_then(Value::as_str))
            .collect();
        if !notes.is_empty() {
            out.push_str("\nNotes from earlier reviews:\n");
            for n in notes {
                out.push_str(&format!("- {}\n", n.trim()));
            }
        }
        if let Some(p) = t.parent_id {
            if let Ok(o) = self.epic_overview(&run.project_id, p, Some(t.id)) {
                out.push_str(&format!("\n{o}"));
            }
        }
        Ok(out)
    }

    fn tool_progress(&self, run: &Run, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("ticket_progress needs some text".into());
        }
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let now = self.host().now_ms();
        let tip = self.branch_tip(run);
        self.with_db(|db| {
            db.transition(project, id, |t| {
                set_progress(t, text, now, tip);
                t.updated_ms = now;
                Ok(vec![("progress".to_string(), json!({"text": text}))])
            })
        })
        .map_err(|e| e.to_string())?;
        self.host().board_changed(project);
        Ok("Noted.".into())
    }

    /// The commit the run's branch is at. Runs git: not under the database lock.
    fn branch_tip(&self, run: &Run) -> Option<String> {
        let repo = self.repo_of(&run.project_id)?;
        git::rev(&repo, &format!("refs/heads/{}", run.branch)).ok()
    }

    fn plan_approved(&self, run: &Run) -> bool {
        self.with_db(|db| db.ticket(&run.project_id, run.ticket_id))
            .ok()
            .flatten()
            .is_some_and(|t| t.plan_approved_ms.is_some())
    }

    fn tool_step_done(&self, run: &Run, args: &Value) -> Result<String, String> {
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let n = args.get("n").and_then(Value::as_u64).unwrap_or(0) as u32;
        let note = arg(args, "note").trim().to_string();
        let now = self.host().now_ms();
        let tip = self.branch_tip(run);
        let progress = self
            .with_db(|db| {
                let t = db
                    .ticket(project, id)?
                    .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
                let mut plan = t.plan.clone();
                let Some(i) = plan.iter().position(|s| s.n == n) else {
                    return Err(anyhow!("no step {n}; the plan has {} steps", plan.len()));
                };
                let done_before = plan[i].status == StepStatus::Done;
                plan[i].status = StepStatus::Done;
                if !done_before {
                    plan[i].note = note.clone();
                }
                let done = plan.iter().filter(|s| s.status == StepStatus::Done).count();
                let text = format!("step {done}/{}: {}", plan.len(), plan[i].title);
                if done_before {
                    return Ok(text);
                }
                db.set_plan(project, id, &plan)?;
                db.transition(project, id, |t| {
                    set_progress(t, &text, now, tip);
                    t.updated_ms = now;
                    Ok(vec![(
                        "step_done".to_string(),
                        json!({"n": n, "note": note}),
                    )])
                })?;
                Ok(text)
            })
            .map_err(|e| e.to_string())?;
        self.host().board_changed(project);
        Ok(format!("Recorded. Progress: {progress}"))
    }

    /// The level when it is within what the board lets agents decide. Read
    /// from the live settings, so a change reaches tickets already running.
    ///
    /// A 10 is the agent's only when both the tool text it was rated with
    /// (`level_scale`, added by hmux-hook) and the text the run was started
    /// with are today's: before, 10 meant data loss, money or a secret.
    fn own_level(&self, run: &Run, args: &Value) -> Result<Option<u32>, String> {
        let Some(level) = level_arg(args)? else {
            return Ok(None);
        };
        let limit = self
            .with_db(|db| config::load(db, &run.project_id))
            .map_err(|e| e.to_string())?
            .resolved()
            .agents_decide_up_to;
        let new_scale = run.level_scale == LEVEL_SCALE
            && args.get("level_scale").and_then(Value::as_u64) == Some(u64::from(LEVEL_SCALE));
        let scale = if new_scale {
            LEVEL_SCALE
        } else {
            hmux_core::must_ask::OLD_LEVEL_SCALE
        };
        Ok(within_limit(level, limit, scale).then_some(level))
    }

    fn tool_plan_change(&self, run: &Run, args: &Value) -> Result<String, String> {
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let n = args.get("n").and_then(Value::as_u64).unwrap_or(0) as u32;
        let reason = arg(args, "reason").trim().to_string();
        if reason.is_empty() {
            return Err("ticket_plan_change needs a reason".into());
        }
        let own = self.own_level(run, args)?;
        must_ask_arg(args, level_arg(args)?)?;
        if lock(&self.inner.signal.0).asks.contains_key(&run.id) {
            return Err("You already have a question open.".into());
        }
        let strings = |k: &str| -> Option<Vec<String>> {
            args.get(k).and_then(Value::as_array).map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
        };
        let text = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
        let t = self
            .with_db(|db| db.ticket(project, id))
            .map_err(|e| e.to_string())?
            .ok_or("no such ticket")?;
        let before = t
            .plan
            .iter()
            .find(|s| s.n == n)
            .cloned()
            .ok_or_else(|| format!("no step {n}; the plan has {} steps", t.plan.len()))?;
        let mut after = before.clone();
        if let Some(v) = text("title") {
            after.title = v;
        }
        if let Some(v) = strings("files") {
            after.files = v;
        }
        if let Some(v) = strings("new_files") {
            after.new_files = v;
        }
        if let Some(v) = text("change") {
            after.change = v;
        }
        if let Some(v) = text("check") {
            after.check = v;
        }
        let same = after == before;
        after.note = reason.clone();
        let input = StepInput {
            title: after.title.clone(),
            files: after.files.clone(),
            new_files: after.new_files.clone(),
            change: after.change.clone(),
            check: after.check.clone(),
            sub: after.sub,
        };
        ground_steps(&run.worktree_path, &[input]).map_err(|e| {
            // The lone step is numbered 1 there; name the real one.
            e.to_string().replacen("step 1:", &format!("step {n}:"), 1)
        })?;
        if let Some(level) = own {
            if same {
                return Err(format!("Nothing in step {n} changes. Fix the problem, note it in ticket_step_done or your review summary, and carry on."));
            }
            after.status = StepStatus::Changed;
            let payload =
                json!({"n": n, "reason": reason, "level": level, "before": before, "after": after});
            let title = after.title.clone();
            self.decided(run, "plan_change_applied", payload, Some(after))?;
            return Ok(format!("Step {n} updated to \"{title}\". Carry on."));
        }
        let change = PlanChange {
            n,
            reason: reason.clone(),
            after: after.clone(),
        };
        let payload = json!({"n": n, "reason": reason, "before": before, "after": after});
        let now = self.host().now_ms();
        self.with_db(|db| {
            db.set_plan_change(project, id, Some(&change))?;
            db.transition(project, id, |t| {
                t.updated_ms = now;
                Ok(vec![("plan_change".to_string(), payload)])
            })
            .map(|_| ())
        })
        .map_err(|e| e.to_string())?;
        self.host().board_changed(project);
        let res = self.tool_ask(
            run,
            &json!({
                "question": format!("Plan change for step {n}: {reason}"),
                "level": args.get("level"),
                "must_ask_reason": args.get("must_ask_reason"),
                "level_scale": args.get("level_scale"),
            }),
        );
        if res.is_err() {
            let _ = self.clear_plan_change(project, id);
        }
        res
    }

    /// Log something the agent settled itself, and carry on. Refused while a
    /// question is open, so it is never a way round the owner.
    fn decided(
        &self,
        run: &Run,
        event: &'static str,
        payload: Value,
        step: Option<PlanStep>,
    ) -> Result<(), String> {
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        if lock(&self.inner.signal.0).asks.contains_key(&run.id) {
            return Err("You already have a question open.".into());
        }
        let t = self
            .with_db(|db| db.ticket(project, id))
            .map_err(|e| e.to_string())?
            .ok_or("no such ticket")?;
        if t.blocked_reason.as_deref().map(block_kind) == Some(BLOCK_ASK) {
            return Err(WAITING_TEXT.into());
        }
        self.input(
            project,
            id,
            Input::Decided {
                event,
                payload,
                step,
            },
        )
        .map_err(|e| e.to_string())?;
        self.host().board_changed(project);
        Ok(())
    }

    fn tool_create(&self, run: &Run, args: &Value) -> Result<String, String> {
        let title = arg(args, "title").trim();
        if title.is_empty() {
            return Err("ticket_create needs a title".into());
        }
        let cfg = snapshot(run).unwrap_or_default();
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let proposed = cfg.agent_ticket_mode == AgentTicketMode::Hold;
        let now = self.host().now_ms();
        let after_this = args
            .get("after_this")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // Count and create under one lock so parallel calls cannot overshoot.
        let created = self.with_db(|db| {
            let mut r = db
                .active_run(project, id)?
                .ok_or_else(|| anyhow!("this run has ended"))?;
            if r.created_count >= cfg.max_created_per_run {
                return Ok(None);
            }
            let t = db.create_ticket(
                project,
                NewTicket {
                    title: title.to_string(),
                    description: arg(args, "description").trim().to_string(),
                    acceptance: arg(args, "acceptance").trim().to_string(),
                    created_by: CreatedBy::Ticket(id),
                    proposed,
                    screenshots: Vec::new(),
                    starts_after: after_this
                        .then_some(super::Wait::Ticket(id))
                        .into_iter()
                        .collect(),
                    kind: crate::tickets::TicketKind::Task,
                    parent_id: None,
                },
                now,
            )?;
            r.created_count += 1;
            db.update_run(&r)?;
            Ok::<_, anyhow::Error>(Some(t))
        });
        let Some(t) = created.map_err(|e| e.to_string())? else {
            return Err(format!(
                "Ticket limit for this run reached ({}). Mention the rest in your summary.",
                cfg.max_created_per_run
            ));
        };
        self.after(project);
        let mut msg = format!("Created {}. {}", t.label(), planned_first(proposed));
        if after_this {
            let after = self.label_of(&run.project_id, id);
            msg.push_str(&format!(" It will start after {after} is done."));
        }
        Ok(msg)
    }

    fn tool_ask(&self, run: &Run, args: &Value) -> Result<String, String> {
        // The question is one line; anything after its first line is detail.
        let raw = arg(args, "question").trim();
        if raw.is_empty() {
            return Err("ticket_ask needs a question".into());
        }
        let (question, spill) = raw.split_once('\n').unwrap_or((raw, ""));
        let question = question.trim();
        let detail = [spill.trim(), arg(args, "detail").trim()]
            .iter()
            .filter(|d| !d.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n\n");
        let detail = (!detail.is_empty()).then_some(detail);
        let level = level_arg(args)?;
        let must_ask_reason = must_ask_arg(args, level)?;
        if let Some(level) = self.own_level(run, args)? {
            let decision = arg(args, "decision").trim();
            if decision.is_empty() {
                return Err(NEEDS_DECISION_TEXT.into());
            }
            let payload = json!({"question": question, "detail": detail, "decision": decision, "level": level});
            self.decided(run, "decided", payload, None)?;
            return Ok(format!(
                "This one is yours to decide. Go with your decision and carry on: {decision}"
            ));
        }
        let file = Some(arg(args, "file").trim().to_string()).filter(|f| !f.is_empty());
        let approval = args
            .get("approval")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let options = self.ask_options(run, args)?;
        if approval && !options.is_empty() {
            return Err("An approval takes no options: ask which one, or ask for approval.".into());
        }
        let (project, id) = (run.project_id.clone(), run.ticket_id);
        let key = run.id;
        let cfg = snapshot(run).unwrap_or_default();
        let (m, cv) = &self.inner.signal;
        {
            let mut g = lock(m);
            if g.asks.contains_key(&key) {
                return Err("You already have a question open.".into());
            }
            g.asks.insert(key, AskSlot::Open);
        }
        let forget = || {
            lock(m).asks.remove(&key);
        };
        let blocked = match self.input(
            &project,
            id,
            Input::Ask {
                question: question.to_string(),
                detail,
                file,
                approval,
                level,
                must_ask_reason,
                options,
            },
        ) {
            Ok(t) => {
                t.state == TicketState::Blocked
                    && t.blocked_reason.as_deref().map(block_kind) == Some(BLOCK_ASK)
            }
            Err(e) => {
                forget();
                return Err(e.to_string());
            }
        };
        if !blocked {
            forget();
            return Err("You cannot ask a question right now.".into());
        }
        let deadline = Instant::now() + Duration::from_secs(cfg.ask_timeout_secs);
        let mut g = lock(m);
        loop {
            match g.asks.get(&key).cloned() {
                Some(AskSlot::Answered(answer)) => {
                    g.asks.remove(&key);
                    return Ok(answer);
                }
                Some(AskSlot::Typed) => {
                    g.asks.remove(&key);
                    drop(g);
                    let plan = self
                        .with_db(|db| db.ticket(&project, id))
                        .ok()
                        .flatten()
                        .is_some_and(|t| t.plan_change.is_some());
                    return Ok(if plan {
                        PLAN_CHANGE_TYPED_TEXT
                    } else {
                        ASK_TYPED_TEXT
                    }
                    .into());
                }
                Some(AskSlot::Answering) => {
                    // `answer` is mid-transition: the state change is its own.
                    let now = Instant::now();
                    if now < deadline {
                        g = cv
                            .wait_timeout(g, deadline - now)
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                        continue;
                    }
                }
                _ => {}
            }
            // Still this run's open question? Anything else (answered elsewhere,
            // resumed, reset, a newer run) ends the wait.
            let open = match self.with_db(|db| {
                Ok::<_, anyhow::Error>((db.active_run(&project, id)?, db.ticket(&project, id)?))
            }) {
                Ok((Some(r), Some(t))) => {
                    r.id == key
                        && ((t.state == TicketState::Blocked
                            && t.blocked_reason.as_deref().map(block_kind) == Some(BLOCK_ASK))
                            // Answered, and the answer waits for a slot.
                            || (t.state == TicketState::InProgress
                                && super::machine::waiting_for_slot(&t)))
                }
                Ok(_) => false,
                Err(e) => {
                    eventlog::log(format!("ask wait {project}/T-{id} failed: {e:#}"));
                    false
                }
            };
            let gone = !open;
            if gone {
                g.asks.remove(&key);
                return Ok("The ticket moved on; your question is no longer open.".into());
            }
            let now = Instant::now();
            if now >= deadline {
                g.asks.remove(&key);
                return Ok(ASK_TIMEOUT_TEXT.into());
            }
            g = cv
                .wait_timeout(g, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// The designs a question offers, each with a picture the app can show.
    fn ask_options(&self, run: &Run, args: &Value) -> Result<Vec<AskOption>, String> {
        let Some(raw) = args.get("options").filter(|o| !o.is_null()) else {
            return Ok(vec![]);
        };
        let mut options: Vec<AskOption> = serde_json::from_value(raw.clone())
            .map_err(|e| format!("options need a name, a line and a picture each: {e}"))?;
        if options.is_empty() {
            return Ok(options);
        }
        if !(2..=6).contains(&options.len()) {
            return Err("Give 2 to 6 options, or none.".into());
        }
        let mut seen = vec![];
        for o in &mut options {
            o.name = o.name.trim().to_string();
            o.line = o.line.trim().to_string();
            let name = o.name.to_lowercase();
            if name.is_empty() || o.line.is_empty() || seen.contains(&name) {
                return Err("Each option needs its own name and a line on how it differs.".into());
            }
            seen.push(name);
            ticket_file_path(self, &run.project_id, run.ticket_id, &o.picture)
                .and_then(|p| preview_data_url(&p))
                .map_err(|e| {
                    format!(
                        "picture of {}: {e}. Use a png, jpg, gif or webp in your worktree.",
                        o.name
                    )
                })?;
        }
        Ok(options)
    }

    /// The agent closes its question: what the owner typed in its tab answered it.
    fn tool_answer(&self, run: &Run, answer: &str) -> Result<String, String> {
        if answer.is_empty() {
            return Err("ticket_answer needs the answer".into());
        }
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let (ask, typed) = self
            .with_db(|db| {
                let events = db.events(project, id)?;
                let since_ask = events.iter().rev().take_while(|e| e.kind != "ask");
                let typed = since_ask.into_iter().any(|e| e.kind == "owner_message");
                Ok::<_, anyhow::Error>((open_ask(db, project, id)?, typed))
            })
            .map_err(|e| e.to_string())?;
        match ask {
            None => Err("You have no question open.".into()),
            Some(a) if a.plan_change => {
                Err("Only the owner's buttons decide a plan change.".into())
            }
            Some(_) if !typed => {
                Err("The owner has not written since you asked; only they can answer.".into())
            }
            Some(_) => {
                let claim = self.claim_ask(project, id).map_err(|e| e.to_string())?;
                let input = Input::Answered {
                    answer: answer.to_string(),
                    in_tab: true,
                };
                let done = self.input(project, id, input);
                self.release(&claim);
                done.map_err(|e| e.to_string())?;
                Ok("Question closed. Carry on.".into())
            }
        }
    }

    fn tool_submit(&self, run: &Run, summary: &str) -> Result<String, String> {
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        // An epic is submitted by the board once its sub-tasks are all merged.
        let open = self
            .with_db(|db| {
                Ok::<_, anyhow::Error>(match db.ticket(project, id)? {
                    Some(t) if t.kind == TicketKind::Epic => db
                        .children(project, id)?
                        .iter()
                        .filter(|c| c.state != TicketState::Done)
                        .count(),
                    _ => 0,
                })
            })
            .map_err(|e| e.to_string())?;
        if open > 0 {
            return Err(format!(
                "{open} sub-tasks are not merged yet; once they all are, you integrate the epic and submit it"
            ));
        }
        let merge_in = self
            .with_db(|db| db.ticket(project, id))
            .map_err(|e| e.to_string())?
            .and_then(|t| t.merge_in);
        if let Some(sha) = merge_in {
            if !git::contains(&run.worktree_path, "HEAD", &sha) {
                return Err(format!(
                    "Your branch does not contain {sha}. Run git merge {sha}, resolve the \
                     conflicts, commit the merge, then submit again. Don't squash or rebase it."
                ));
            }
        }
        let dirty = git::is_dirty(&run.worktree_path);
        let has_commits = git::commits_past(&run.worktree_path, &run.base_sha)
            .map_err(|e| format!("cannot read the branch: {e:#}"))?
            > 0;
        let before = self
            .with_db(|db| db.events(project, id))
            .map_err(|e| e.to_string())?
            .last()
            .map_or(0, |e| e.id);
        let submitted = self
            .input(
                project,
                id,
                Input::Submit {
                    summary: summary.to_string(),
                    has_commits,
                    dirty,
                },
            )
            .map_err(|e| e.to_string())?;
        // Either side may answer now, so its one message comes as a prompt. The
        // returned ticket, not a fresh read: a fast failure is told only once.
        if submitted.sub_status.as_deref() == Some(SUB_CHECKING_AND_REVIEWING) {
            return Ok(SUBMIT_BOTH_TEXT.into());
        }

        // Wait for the checks worker (if any) to report back, but not forever:
        // the checks have their own timeout, plus slack for the merge-free tail.
        let cfg = snapshot(run).unwrap_or_default();
        #[allow(unused_mut)]
        let mut wait = Duration::from_secs(cfg.check_timeout_secs) + SUBMIT_WAIT_SLACK;
        #[cfg(test)]
        if let Some(w) = *lock(&self.inner.submit_wait) {
            wait = w;
        }
        let deadline = Instant::now() + wait;
        let (m, cv) = &self.inner.signal;
        let mut g = lock(m);
        let ticket = loop {
            let t = self
                .with_db(|db| db.ticket(project, id))
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("no ticket T-{id}"))?;
            if !busy_checking(&t) {
                break t;
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(SUBMIT_PENDING_TEXT.into());
            }
            g = cv
                .wait_timeout(g, deadline - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        };
        drop(g);

        Ok(match ticket.state {
            TicketState::Review => {
                let cfg = snapshot(run).unwrap_or_default();
                if cfg.check_command.trim().is_empty() {
                    "Ticket is in Review.".to_string()
                } else {
                    "Checks passed; ticket is in Review.".to_string()
                }
            }
            TicketState::Blocked => format!(
                "Ticket is blocked: {}",
                ticket.blocked_reason.unwrap_or_default()
            ),
            TicketState::InProgress => {
                let events = self
                    .with_db(|db| db.events(project, id))
                    .map_err(|e| e.to_string())?;
                self.failure_text(&events, before)
            }
            other => format!("Ticket is now {}.", other.as_str()),
        })
    }

    fn is_scheduled(&self, run: &Run) -> anyhow::Result<bool> {
        let t = self.with_db(|db| db.ticket(&run.project_id, run.ticket_id))?;
        Ok(t.is_some_and(|t| machine::scheduled(&t)))
    }

    /// End a scheduled ticket that found nothing to change. Its worktree and
    /// branch are deleted, so any doubt about work left in them refuses.
    fn tool_nothing_to_do(&self, run: &Run, reason: &str) -> Result<String, String> {
        let scheduled = self.is_scheduled(run).map_err(|e| {
            eventlog::log(format!(
                "nothing to do lookup {} failed: {e:#}",
                run.agent_id
            ));
            "internal error".to_string()
        })?;
        if !scheduled {
            return Err("Only a scheduled ticket can end with nothing to do.".into());
        }
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("Say what you checked and why nothing needs changing.".into());
        }
        let dir = &run.worktree_path;
        // Without its `.git` file, git would answer for a parent repo.
        if !git::is_worktree_root(dir) {
            return Err(
                "This folder is no longer the ticket's worktree, so it can't be checked for work."
                    .into(),
            );
        }
        let unreadable = |e| format!("Cannot read your ticket's branch: {e:#}");
        git::rev(dir, &format!("refs/heads/{}", run.branch)).map_err(unreadable)?;
        let ahead = git::commits_past(dir, &run.base_sha).map_err(unreadable)?;
        // HEAD may have been moved off the ticket's branch, which goes too.
        if ahead > 0 || !git::contains(dir, &run.base_sha, &run.branch) {
            return Err("Your branch has commits: call ticket_submit_for_review.".into());
        }
        if git::has_uncommitted(dir) {
            return Err(
                "You have uncommitted changes: commit and submit them, or discard them first."
                    .into(),
            );
        }
        self.input(
            &run.project_id,
            run.ticket_id,
            Input::NothingToDo {
                reason: reason.to_string(),
            },
        )
        .map_err(|e| e.to_string())?;
        Ok("Ticket closed: nothing to do.".into())
    }

    /// Why the last submit did not reach Review, from events newer than `after`.
    fn failure_text(&self, events: &[super::EventRow], after: i64) -> String {
        for e in events.iter().rev().take_while(|e| e.id > after) {
            match e.kind.as_str() {
                "checks_failed" => {
                    let tail = e
                        .payload
                        .get("output_tail")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    return format!(
                        "Checks failed. Fix the problems, commit, and submit again.\n\nOutput (tail):\n{tail}"
                    );
                }
                "submit_rejected" => {
                    let why = e
                        .payload
                        .get("reason")
                        .and_then(Value::as_str)
                        .unwrap_or("not ready");
                    if why == "no summary" {
                        return format!("Not submitted: no summary. {NO_SUMMARY_NUDGE}");
                    }
                    return format!("Not submitted: {why}. Fix that, then submit again.");
                }
                _ => {}
            }
        }
        "Not submitted; the ticket is still in progress.".to_string()
    }
}

impl TicketTools for TicketEngine {
    fn is_planner_agent(&self, agent_id: &str) -> bool {
        matches!(self.with_db(|db| db.plan_by_agent(agent_id)), Ok(Some(_)))
    }

    fn plan_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String> {
        use super::plan::{
            plan_add_step, plan_add_subtask, plan_pick_model, plan_remove_step, plan_save_design,
            plan_save_mock, plan_save_steps, plan_ticket_edit, plan_update_step, StepInput,
            StepPatch, TicketText, Unread,
        };
        // The ticket always comes from the store: any id in `args` is ignored.
        let (project, id) = match self.with_db(|db| db.plan_by_agent(agent_id)) {
            Ok(Some(p)) => p,
            Ok(None) => return Err("This tab is not planning a ticket.".into()),
            Err(e) => return Err(e.to_string()),
        };
        if tool == "plan_ask" {
            return self.plan_ask(agent_id, &project, id, args);
        }
        let s = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
        let undo = |ev: i64| format!(" (undo: event {ev})");
        match tool {
            "plan_ticket_get" => {
                let t = self
                    .with_db(|db| db.ticket(&project, id))
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("T-{id} no longer exists."))?;
                let kids = self
                    .with_db(|db| db.children(&project, id))
                    .unwrap_or_default();
                let named = super::commands::title_is_stopgap(self, &project, &t)
                    .map_err(|e| e.to_string())?;
                lock(&self.inner.plan_seen).insert((project.clone(), id), TicketText::of(&t));
                let whose = if named {
                    "stopgap, replace it"
                } else {
                    "the owner's, keep it unless they ask"
                };
                let mut out = format!(
                    "{} ({}): {}\nTitle: {whose}\n\nDescription:\n{}\n\nAcceptance criteria:\n{}\n",
                    t.label(),
                    t.state.as_str(),
                    t.title,
                    t.description,
                    t.acceptance
                );
                if let Some(note) = self.waits_note(&project, &t) {
                    out.push_str(&format!("\n{note}\n"));
                }
                if !kids.is_empty() {
                    out.push_str("\nSub-tasks:\n");
                    for k in &kids {
                        out.push_str(&format!("- {} {}\n", k.label(), k.title));
                    }
                }
                if let Some(p) = &t.model_pick {
                    out.push_str(&format!("\nModel pick: {}\n", pick_line(p)));
                }
                for k in &kids {
                    if let Some(p) = &k.model_pick {
                        out.push_str(&format!(
                            "\nModel pick for {}: {}\n",
                            k.label(),
                            pick_line(p)
                        ));
                    }
                }
                if !t.design.is_empty() {
                    out.push_str(&format!("\nDesign:\n{}\n", t.design));
                }
                if !t.plan.is_empty() {
                    out.push_str("\nPlan steps:\n");
                    for st in &t.plan {
                        match st.sub {
                            Some(sub) => {
                                out.push_str(&format!("{}. [T-{sub}] {}\n", st.n, st.title))
                            }
                            None => out.push_str(&format!("{}. {}\n", st.n, st.title)),
                        }
                        if !st.files.is_empty() {
                            out.push_str(&format!("   Files: {}\n", st.files.join(", ")));
                        }
                        if !st.new_files.is_empty() {
                            out.push_str(&format!("   New: {}\n", st.new_files.join(", ")));
                        }
                        out.push_str(&format!(
                            "   Change: {}\n   Check: {}\n",
                            st.change, st.check
                        ));
                    }
                }
                Ok(out)
            }
            "plan_ticket_update" => {
                let key = (project.clone(), id);
                let seen = lock(&self.inner.plan_seen).get(&key).cloned();
                let (title, description, acceptance) =
                    (s("title"), s("description"), s("acceptance"));
                let order = Order::from_edit(args)?
                    .map(|o| self.look_up(&project, o, Some(id)))
                    .transpose()?;
                let edit = plan_ticket_edit(
                    self,
                    &project,
                    id,
                    seen.as_ref(),
                    title.clone(),
                    description.clone(),
                    acceptance.clone(),
                    order.as_ref(),
                );
                match edit {
                    Ok(ev) => {
                        // Only what it wrote: the other fields may hold words it has not read.
                        if let Some(seen) = lock(&self.inner.plan_seen).get_mut(&key) {
                            if let Some(v) = title {
                                seen.title = v.trim().to_string();
                            }
                            if let Some(v) = description {
                                seen.description = v;
                            }
                            if let Some(v) = acceptance {
                                seen.acceptance = v;
                            }
                        }
                        let note = self.order_note(&project, id, order.as_ref());
                        Ok(format!("Updated T-{id}.{note}{}", undo(ev)))
                    }
                    Err(e) => {
                        // The refusal shows it the text, so it has read it now.
                        if let Some(u) = e.downcast_ref::<Unread>() {
                            lock(&self.inner.plan_seen).insert(key, u.now.clone());
                        }
                        Err(e.to_string())
                    }
                }
            }
            "plan_add_subtask" => {
                let (sub, ev) = plan_add_subtask(
                    self,
                    &project,
                    id,
                    s("title").unwrap_or_default(),
                    s("description").unwrap_or_default(),
                    s("acceptance").unwrap_or_default(),
                    &self.look_up(&project, Order::from_args(args)?, None)?,
                )
                .map_err(|e| e.to_string())?;
                let t = self
                    .with_db(|db| db.ticket(&project, sub))
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| format!("T-{sub} no longer exists."))?;
                let waits = self
                    .waits_note(&project, &t)
                    .map(|n| {
                        format!(
                            " {}",
                            n.replace(" starts after", " (this one) starts after")
                        )
                    })
                    .unwrap_or_default();
                Ok(format!(
                    "Added sub-task T-{sub} under T-{id}.{waits}{}",
                    undo(ev)
                ))
            }
            "plan_save_design" => {
                let Some(markdown) = s("markdown") else {
                    return Err("plan_save_design needs markdown".into());
                };
                plan_save_design(self, &project, id, markdown)
                    .map(|ev| format!("Saved the design for T-{id}.{}", undo(ev)))
                    .map_err(|e| e.to_string())
            }
            "plan_save_mock" => {
                let Some(html) = s("html") else {
                    return Err("plan_save_mock needs html".into());
                };
                plan_save_mock(self, &project, id, html)
                    .map(|p| format!("Saved the mock for T-{id}: {}", p.display()))
                    .map_err(|e| e.to_string())
            }
            "plan_save_steps" => {
                let steps: Vec<StepInput> =
                    serde_json::from_value(args.get("steps").cloned().unwrap_or(Value::Null))
                        .map_err(|e| {
                            format!("steps must be a list of {{title, files, change, check}}: {e}")
                        })?;
                let n = steps.len();
                let subs: Vec<u32> = steps.iter().filter_map(|s| s.sub).collect();
                let ev = plan_save_steps(self, &project, id, steps).map_err(|e| e.to_string())?;
                let remind = self.pick_reminder(&project, id, &subs);
                Ok(format!(
                    "Saved {n} plan steps for T-{id}.{}{remind}",
                    undo(ev)
                ))
            }
            "plan_pick_model" => {
                let tier = match s("tier").as_deref() {
                    Some("base") => ModelTier::Base,
                    Some("stronger") => ModelTier::Stronger,
                    _ => return Err("plan_pick_model needs tier: base or stronger".into()),
                };
                let sub = match args.get("sub").filter(|v| !v.is_null()) {
                    Some(v) => {
                        Some(v.as_u64().ok_or("plan_pick_model needs sub as a number")? as u32)
                    }
                    None => None,
                };
                let reason = s("reason").unwrap_or_default();
                let saved = plan_pick_model(self, &project, id, tier, &reason, sub)
                    .map_err(|e| e.to_string())?;
                if !saved {
                    return Ok("The owner picked this ticket's model; it stays.".into());
                }
                let target = sub.unwrap_or(id);
                let label = self
                    .with_db(|db| db.ticket(&project, target))
                    .map_err(|e| e.to_string())?
                    .map_or_else(|| format!("T-{target}"), |t| t.label());
                let model = match tier {
                    ModelTier::Base => "base",
                    ModelTier::Stronger => "stronger",
                };
                Ok(format!("Saved: {label} starts on the {model} model."))
            }
            "plan_add_step" => {
                let after = args
                    .get("after")
                    .and_then(Value::as_u64)
                    .ok_or("plan_add_step needs after")? as u32;
                let step: StepInput =
                    serde_json::from_value(args.get("step").cloned().unwrap_or(Value::Null))
                        .map_err(|_| "plan_add_step needs step".to_string())?;
                let ev =
                    plan_add_step(self, &project, id, after, step).map_err(|e| e.to_string())?;
                // The new plan has `total` steps; the old ones from `k` on moved up by one.
                let total = self.step_count(&project, id)?;
                let k = after + 1;
                Ok(format!(
                    "Added step {k}.{}{}",
                    shifted(k, total - 1, k + 1),
                    undo(ev)
                ))
            }
            "plan_update_step" => {
                let n = args
                    .get("n")
                    .and_then(Value::as_u64)
                    .ok_or("plan_update_step needs n")? as u32;
                // A field of the wrong type is named, like any other missing arg.
                for f in ["title", "files", "new_files", "change", "check", "sub"] {
                    if let Some(v) = args.get(f) {
                        if serde_json::from_value::<StepPatch>(json!({ f: v })).is_err() {
                            return Err(format!("plan_update_step needs {f}"));
                        }
                    }
                }
                let patch: StepPatch = serde_json::from_value(args.clone())
                    .map_err(|_| "plan_update_step needs valid fields".to_string())?;
                plan_update_step(self, &project, id, n, patch)
                    .map(|ev| format!("Updated step {n}.{}", undo(ev)))
                    .map_err(|e| e.to_string())
            }
            "plan_remove_step" => {
                let n = args
                    .get("n")
                    .and_then(Value::as_u64)
                    .ok_or("plan_remove_step needs n")? as u32;
                let ev = plan_remove_step(self, &project, id, n).map_err(|e| e.to_string())?;
                // The old plan had one more step than the new one.
                let old = self.step_count(&project, id)? + 1;
                Ok(format!(
                    "Removed step {n}.{}{}",
                    shifted(n + 1, old, n),
                    undo(ev)
                ))
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    fn is_plan_checker(&self, agent_id: &str) -> bool {
        matches!(
            self.with_db(|db| db.auto_plan_by_checker(agent_id)),
            Ok(Some(_))
        )
    }

    fn plan_check_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String> {
        match tool {
            "plan_check_done" => self.check_done(agent_id, args),
            _ => Err(format!("unknown tool {tool}")),
        }
    }

    fn planner_allowed_tools(&self, _agent_id: &str) -> Vec<String> {
        REVIEWER_READ_TOOLS.iter().map(|s| s.to_string()).collect()
    }

    fn is_ticket_agent(&self, agent_id: &str) -> bool {
        matches!(self.with_db(|db| db.run_by_agent(agent_id)), Ok(Some(_)))
    }

    fn call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String> {
        let run = match self.with_db(|db| db.run_by_agent(agent_id)) {
            Ok(Some(r)) => r,
            Ok(None) => return Err("This tab is not working on a ticket.".into()),
            Err(e) => {
                eventlog::log(format!(
                    "ticket tool {tool} lookup {agent_id} failed: {e:#}"
                ));
                return Err("internal error".into());
            }
        };
        let res = self.tool(&run, tool, args);
        if let Err(e) = &res {
            eventlog::log(format!(
                "ticket tool {tool} on {}/T-{} failed ({} bytes)",
                run.project_id,
                run.ticket_id,
                e.len()
            ));
        }
        res
    }

    fn has_approved_plan(&self, agent_id: &str) -> bool {
        matches!(self.with_db(|db| db.run_by_agent(agent_id)), Ok(Some(r)) if self.plan_approved(&r))
    }

    fn is_scheduled_agent(&self, agent_id: &str) -> bool {
        matches!(self.with_db(|db| db.run_by_agent(agent_id)), Ok(Some(r)) if self.is_scheduled(&r).unwrap_or(false))
    }

    fn is_epic_lead(&self, agent_id: &str) -> bool {
        self.leading_run(agent_id).is_ok()
    }

    fn epic_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String> {
        let run = self.leading_run(agent_id)?;
        let res = self.epic_tool(&run, tool, args);
        if let Err(e) = &res {
            eventlog::log(format!(
                "epic tool {tool} on {}/T-{} failed ({} bytes)",
                run.project_id,
                run.ticket_id,
                e.len()
            ));
        }
        res
    }

    fn is_subtask_agent(&self, agent_id: &str) -> bool {
        self.overview_target(agent_id)
            .is_ok_and(|(_, _, you, reviewer)| you.is_some() && !reviewer)
    }

    fn overview_call(&self, agent_id: &str) -> Result<String, String> {
        let (project, epic, you, reviewer) = self.overview_target(agent_id)?;
        match epic {
            Some(epic) => self
                .epic_overview(&project, epic, you)
                .map_err(|e| e.to_string()),
            None if reviewer => Ok("This ticket is not part of an epic.".into()),
            None => Err("This ticket is not part of an epic.".into()),
        }
    }

    fn chats_message_ticket_agents(&self, project: &str) -> bool {
        self.with_db(|db| config::load(db, project))
            .is_ok_and(|c| c.chats_message_ticket_agents)
    }

    fn agent_of_ticket(&self, project: &str, ticket: &str) -> Option<Result<String, String>> {
        let ticket = ticket.trim();
        if !(ticket.starts_with("T-") || ticket.starts_with("t-")) {
            return None;
        }
        let r = parse_ref(Some(&Value::from(ticket))).ok()?;
        Some(self.resolve_ref(project, r).and_then(|id| {
            let found = self
                .with_db(|db| db.ticket(project, id))
                .map_err(|e| e.to_string())?;
            if found.is_none() {
                return Err(format!("There is no T-{id} on this board."));
            }
            match self
                .with_db(|db| db.active_run(project, id))
                .map_err(|e| e.to_string())?
            {
                Some(run) => Ok(run.agent_id),
                None => Err(format!(
                    "{} has no running agent, so nothing was sent. Tell the user.",
                    self.label_of(project, id)
                )),
            }
        }))
    }

    fn is_merger_agent(&self, agent_id: &str) -> bool {
        matches!(self.with_db(|db| db.merge_of_agent(agent_id)), Ok(Some(_)))
    }

    fn merge_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String> {
        self.merger_call(agent_id, tool, args)
    }

    fn is_reviewer_agent(&self, agent_id: &str) -> bool {
        matches!(
            self.with_db(|db| db.run_by_review_agent(agent_id)),
            Ok(Some(_))
        )
    }

    fn review_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String> {
        let run = self.reviewing_run(agent_id)?;
        let res = self.review_tool(&run, tool, args);
        if let Err(e) = &res {
            eventlog::log(format!(
                "review tool {tool} on {}/T-{} failed ({} bytes)",
                run.project_id,
                run.ticket_id,
                e.len()
            ));
        }
        res
    }

    fn is_proof_agent(&self, agent_id: &str) -> bool {
        self.is_proof_tab(agent_id)
    }

    fn proof_call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String> {
        let res = self.proof_tool(agent_id, tool, args);
        if let Err(e) = &res {
            eventlog::log(format!("proof tool {tool} failed ({} bytes)", e.len()));
        }
        res
    }

    fn proof_allowed_tools(&self, agent_id: &str) -> Vec<String> {
        self.proof_tools_allowed(agent_id)
    }

    fn reviewer_allowed_tools(&self, agent_id: &str) -> Vec<String> {
        let Ok(Some(run)) = self.with_db(|db| db.run_by_review_agent(agent_id)) else {
            return Vec::new();
        };
        let mut tools: Vec<String> = REVIEWER_READ_TOOLS.iter().map(|s| s.to_string()).collect();
        let check = snapshot(&run).map(|c| c.check_command).unwrap_or_default();
        let check = check.trim();
        if !check.is_empty() {
            tools.push(format!("Bash({check}:*)"));
        }
        tools
    }

    fn has_ticket_history(&self, agent_id: &str) -> bool {
        match self.with_db(|db| db.any_run_by_agent(agent_id)) {
            Ok(b) => b,
            Err(e) => {
                eventlog::log(format!("ticket history lookup {agent_id} failed: {e:#}"));
                // Unknown: treat as a ticket tab, so board tools stay off.
                true
            }
        }
    }

    fn board_call(
        &self,
        agent_id: &str,
        project: &str,
        tool: &str,
        args: &Value,
    ) -> Result<String, String> {
        // Only a chat of this machine comes this way, so a call is passed on once.
        let machine = args.get("machine").and_then(Value::as_str);
        let machine = machine.map(str::trim).unwrap_or_default();
        let here = matches!(
            machine.to_lowercase().as_str(),
            "" | "this mac" | "this machine"
        ) || self.host().is_this_machine(machine);
        let create = tool == "board_create";
        if !here {
            let mut body = self
                .host()
                .linked_board(project, machine, tool, args)
                .map_err(Fail::text)?;
            if create {
                let m = self.host().linked_machine(project);
                body.push_str(&on_their_board(m.as_deref().unwrap_or(machine)));
            }
            return Ok(body);
        }
        // The machine new tickets run on, when it could not take this one.
        let mut away = None;
        if create && machine.is_empty() {
            if let Some(m) = self.host().new_tickets_on(project) {
                let numbered = |key: &str| match args.get(key) {
                    None | Some(Value::Null) => false,
                    Some(Value::String(s)) => !s.trim().is_empty(),
                    Some(_) => true,
                };
                if numbered("parent_id") || numbered("after") {
                    return Err(format!(
                        "New tickets run on {m}, and each board has its own ticket numbers. Pass machine with parent_id or after: \"{m}\" or \"this mac\", whichever board that ticket is on."
                    ));
                }
                match self.host().linked_board(project, &m, tool, args) {
                    Ok(body) => return Ok(body + &on_their_board(&m)),
                    // Nothing happened there, so it is safe to make one here.
                    Err(Fail::NotSent(why) | Fail::Unlinked(why)) => away = Some((m, why)),
                    Err(e) => return Err(e.text()),
                }
            }
        }
        let mut body = TicketEngine::board_call(self, agent_id, project, tool, args)?;
        if create {
            if let Some((m, why)) = away {
                body.push_str(&format!(
                    " New tickets run on {m}, but it could not be used, so this one is on this Mac's board. Tell the user. Reason: {why}"
                ));
            } else if self.host().linked_machine(project).is_some() {
                body.push_str(" It is on this Mac's board.");
            }
        }
        if tool == "board_list" {
            if let Some(m) = self.host().linked_machine(project) {
                body.push_str(&format!(
                    "\nThis is this machine's board. This workspace is linked to {m}, which has its own board and ticket numbers: pass machine: \"{m}\" to use it."
                ));
                if self.host().new_tickets_on(project).is_some() {
                    body.push_str(
                        " New tickets go there unless board_create gets machine: \"this mac\".",
                    );
                }
                body.push('\n');
            }
        }
        Ok(body)
    }
}

/// Ends the reply to a ticket made on the linked machine `m`.
fn on_their_board(m: &str) -> String {
    format!(" It is on {m}'s board: pass machine: \"{m}\" in later calls about it.")
}

/// Reply text for old steps `first..=last` that moved to start at `to`.
fn shifted(first: u32, last: u32, to: u32) -> String {
    if first > last {
        String::new()
    } else if first == last {
        format!(" Step {first} is now {to}.")
    } else {
        format!(
            " Steps {first}\u{2013}{last} are now {to}\u{2013}{}.",
            to + (last - first)
        )
    }
}

impl TicketEngine {
    /// How many plan steps ticket `id` has now.
    fn step_count(&self, project: &str, id: u32) -> Result<u32, String> {
        self.with_db(|db| db.ticket(project, id))
            .map_err(|e| e.to_string())?
            .map(|t| t.plan.len() as u32)
            .ok_or_else(|| format!("T-{id} no longer exists."))
    }

    /// What `plan_save_steps` adds while a model pick the board asks for is
    /// missing. Empty when there is nothing to remind of.
    fn pick_reminder(&self, project: &str, id: u32, subs: &[u32]) -> String {
        let missing = self.with_db(|db| {
            let cfg = config::load(db, project)?;
            if !(cfg.advisor_enabled && cfg.advisor_planner_picks) {
                return Ok(Vec::new());
            }
            let epic = db
                .ticket(project, id)?
                .is_some_and(|t| t.kind == TicketKind::Epic);
            let mut targets = if epic { subs.to_vec() } else { vec![id] };
            targets.sort_unstable();
            targets.dedup();
            let mut missing = Vec::new();
            for target in targets {
                if let Some(t) = db.ticket(project, target)? {
                    if t.model_pick.is_none() {
                        missing.push(t.label());
                    }
                }
            }
            anyhow::Ok(missing)
        });
        match missing {
            Ok(m) if !m.is_empty() => format!(
                " No model picked yet for {}: call plan_pick_model{}.",
                m.join(", "),
                if subs.is_empty() { "" } else { " with sub" }
            ),
            _ => String::new(),
        }
    }
}

fn pick_line(p: &ModelPick) -> String {
    let tier = match p.tier {
        ModelTier::Base => "base",
        ModelTier::Stronger => "stronger",
    };
    match p.by {
        PickedBy::Owner => format!("{tier} (the owner's pick; it stays)"),
        PickedBy::Planner => format!("{tier}: {}", p.reason),
    }
}

/// What the lead hears when its `epic_merge` left the sub-task unmerged.
fn epic_merge_blocked(label: &str, why: &str) -> String {
    let why = if why.is_empty() {
        "no reason was recorded; check git status in your worktree"
    } else {
        why
    };
    format!("Not merged: {why}. Fix that, then call epic_merge for {label} again.")
}

#[cfg(test)]
#[path = "tests/tools_tests.rs"]
mod tests;
