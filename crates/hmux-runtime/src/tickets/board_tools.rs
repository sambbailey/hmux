//! The `board_*` MCP tools: the owner's own Claude chat tab reading and editing
//! its project's board. Reads and Backlog edits run at once; anything that
//! starts, stops or discards agent work first waits for the owner's Allow
//! (`confirm`). Approve and merge is never offered. Called from
//! `acp_runtime::mcp`, which has already checked the caller is a lead chat tab
//! and resolved its project. Tool arguments are ticket text and never logged.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use hmux_core::link_board::LINKED_CHAT;
use serde_json::{json, Value};

use super::autoplan::Phase;
use super::commands::{self, TicketDto};
use super::config::{self, AgentTicketMode};
use super::confirm::{ConfirmAction, ConfirmRequest, Decision};
use super::db::Db;
use super::engine::{StartOutcome, TicketEngine};
use super::git;
use super::machine::{block_kind, BLOCK_ASK};
use super::machine::{SUB_CHECKING_AND_REVIEWING, SUB_RUNNING_CHECKS};
use super::{
    wait_done, BranchState, BranchWait, CreatedBy, NewTicket, Ticket, TicketKind, TicketState, Wait,
};
use crate::eventlog;

const ID_HELP: &str = "give the ticket number, e.g. 4 or T-4 (a sub-task: T-18.1)";
const APPROVE_TEXT: &str = "Use board_approve to approve and merge a ticket in Review.";
const REVIEW_TEXT: &str =
    "A ticket reaches Review when its agent submits; it cannot be moved there.";
const CANCEL_TEXT: &str =
    "The request was cancelled (the turn was stopped or the tab closed); nothing was changed.";
/// The history line of a change a chat on a linked Mac made.
pub(super) const LINKED_CHAT_EVENT: &str = "linked_chat";
/// The tools on one ticket that change it and leave it on the board.
const CHANGING: &[&str] = &[
    "board_update",
    "board_answer",
    "board_approve_plan",
    "board_start",
    "board_resume",
    "board_move",
    "board_send_back",
    "board_approve",
    "board_reset",
];
/// Done tickets `board_list` shows, newest first; the rest are counted.
const DONE_SHOWN: usize = 10;
/// Lines of a check's output `board_get` shows.
const CHECK_TAIL_LINES: usize = 20;

/// Added to an epic's create/start result when the board has no check command.
pub(crate) const NO_CHECK_NOTE: &str =
    "No check command: tests won't run automatically. Set one in board settings.";

/// A ticket number from `4`, `"4"`, `"T-4"` or `"t-4"`.
pub(crate) fn parse_id(v: Option<&Value>) -> Result<u32, String> {
    let n = match v {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => {
            let s = s.trim();
            let s = s
                .strip_prefix("T-")
                .or_else(|| s.strip_prefix("t-"))
                .unwrap_or(s);
            s.parse::<u64>().ok()
        }
        _ => None,
    };
    n.filter(|n| *n > 0)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| ID_HELP.to_string())
}

/// A ticket named by number (`4`, `"T-4"`) or, for a sub-task, by its epic and
/// sub-task number (`"T-18.1"`, `"18.1"`).
#[derive(Debug, PartialEq)]
pub(crate) enum TicketRef {
    Id(u32),
    Sub(u32, u32),
}

pub(crate) fn parse_ref(v: Option<&Value>) -> Result<TicketRef, String> {
    if let Some(Value::String(s)) = v {
        let s = s.trim();
        let s = s
            .strip_prefix("T-")
            .or_else(|| s.strip_prefix("t-"))
            .unwrap_or(s);
        if let Some((p, n)) = s.split_once('.') {
            return match (p.parse::<u32>(), n.parse::<u32>()) {
                (Ok(p), Ok(n)) if p > 0 && n > 0 => Ok(TicketRef::Sub(p, n)),
                _ => Err(ID_HELP.to_string()),
            };
        }
    }
    parse_id(v).map(TicketRef::Id)
}

/// What a ticket from `board_create` or `plan_add_subtask` waits for. A
/// sub-task takes the previous sibling unless told otherwise.
#[derive(Debug, Default)]
pub(crate) struct Order {
    after: Vec<AfterRef>,
    parallel: bool,
}

/// One entry of `after`. A branch is filled in by [`TicketEngine::look_up`].
#[derive(Debug, PartialEq)]
enum AfterRef {
    Ticket(TicketRef),
    Branch(BranchWait),
}

const NONE_IN_LIST: &str = "\"none\" stands alone, not in a list";

/// One value of `after`: a ticket, or else the name of a local branch.
fn after_ref(v: &Value) -> Result<AfterRef, String> {
    match parse_ref(Some(v)) {
        Ok(r) => Ok(AfterRef::Ticket(r)),
        Err(e) => match v.as_str().map(str::trim) {
            Some("none") => Err(NONE_IN_LIST.into()),
            Some(name) if !name.is_empty() => Ok(AfterRef::Branch(BranchWait {
                name: name.to_string(),
                tip: None,
                own: false,
                state: BranchState::Open,
            })),
            _ => Err(e),
        },
    }
}

/// `after` as sent: one value or a list of them. Empty when there is none.
fn after_refs(v: Option<&Value>) -> Result<Vec<AfterRef>, String> {
    let values = match v {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::String(s)) if matches!(s.trim(), "" | "none") => return Ok(Vec::new()),
        Some(Value::Array(a)) => a.as_slice(),
        Some(v) => std::slice::from_ref(v),
    };
    let mut refs = Vec::new();
    for v in values {
        let r = after_ref(v)?;
        if !refs.contains(&r) {
            refs.push(r);
        }
    }
    Ok(refs)
}

/// "A", "A and B", "A, B and C".
pub(crate) fn wait_names(names: &[String]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

impl Order {
    pub(crate) fn from_args(args: &Value) -> Result<Self, String> {
        let after = after_refs(args.get("after"))?;
        let parallel = args
            .get("parallel")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if parallel && !after.is_empty() {
            return Err("give after or parallel, not both".into());
        }
        Ok(Self { after, parallel })
    }

    /// The `starts_after` of a new ticket under `parent` (None: top level).
    pub(crate) fn resolve(&self, db: &Db, project: &str, parent: Option<u32>) -> Result<Vec<Wait>> {
        if self.after.is_empty() {
            let sibling = match parent {
                Some(epic) if !self.parallel => db
                    .children(project, epic)?
                    .into_iter()
                    .rev()
                    // A reviewer's parked follow-up may never be started.
                    .find(|c| !(c.proposed && matches!(c.created_by, CreatedBy::Reviewer(_))))
                    .map(|c| c.id),
                _ => None,
            };
            return Ok(sibling.map(Wait::Ticket).into_iter().collect());
        }
        let mut waits: Vec<Wait> = Vec::new();
        for r in &self.after {
            let wait = match r {
                AfterRef::Branch(b) => {
                    if parent.is_some() {
                        bail!(
                            "A sub-task can only wait for its siblings; let the epic wait for {}.",
                            b.name
                        );
                    }
                    Wait::Branch(b.clone())
                }
                AfterRef::Ticket(r) => {
                    let (found, name) = match *r {
                        TicketRef::Id(n) => (db.ticket(project, n)?, format!("T-{n}")),
                        TicketRef::Sub(p, n) => (db.subtask(project, p, n)?, format!("T-{p}.{n}")),
                    };
                    let found =
                        found.ok_or_else(|| anyhow!("There is no {name} on this board."))?;
                    if let Some(epic) = parent {
                        if found.parent_id != Some(epic) {
                            bail!(
                                "{} is not a sub-task of T-{epic}; a sub-task can only wait for a sibling.",
                                found.label()
                            );
                        }
                    }
                    Wait::Ticket(found.id)
                }
            };
            // Two spellings may name one ticket.
            if !waits.iter().any(|w| w.same(&wait)) {
                waits.push(wait);
            }
        }
        Ok(waits)
    }

    /// The order an edit asks for: None leaves it alone; an empty string, an
    /// empty list or "none" clears it.
    pub(crate) fn from_edit(args: &Value) -> Result<Option<Self>, String> {
        match args.get("after") {
            None | Some(Value::Null) => Ok(None),
            v => {
                let after = after_refs(v)?;
                let parallel = after.is_empty();
                Ok(Some(Self { after, parallel }))
            }
        }
    }

    /// `resolve` for a ticket that already exists, which could close a loop.
    pub(crate) fn resolve_edit(&self, db: &Db, project: &str, id: u32) -> Result<Vec<Wait>> {
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        let mut waits = self.resolve(db, project, t.parent_id)?;
        for w in &mut waits {
            // What is already known about a branch that stays in the list.
            if let Some(kept) = t.starts_after.iter().find(|k| k.same(w)) {
                *w = kept.clone();
            }
        }
        for after in waits.iter().filter_map(Wait::ticket) {
            refuse_loop(db, project, &t, after)?;
        }
        Ok(waits)
    }
}

impl TicketEngine {
    /// Fill in the branches `order` names, from git. A branch of a ticket at
    /// work becomes a wait for that ticket, so that the loop check covers it.
    /// A branch already in the list of `edited` needs no look: it may be
    /// deleted by now. Runs git: call it before taking the database lock.
    pub(crate) fn look_up(
        &self,
        project: &str,
        mut order: Order,
        edited: Option<u32>,
    ) -> Result<Order, String> {
        if !order.after.iter().any(|r| matches!(r, AfterRef::Branch(_))) {
            return Ok(order);
        }
        let repo = self.repo_of(project);
        let tips = match &repo {
            Some(repo) => git::branch_tips(repo).map_err(err)?,
            None => Default::default(),
        };
        let cfg = self.with_db(|db| config::load(db, project)).map_err(err)?;
        let working = self
            .with_db(|db| {
                let mut working = Vec::new();
                for t in db.tickets(project)? {
                    if let Some(run) = db.active_run(project, t.id)? {
                        working.push((run.branch, t.parent_id.unwrap_or(t.id)));
                    }
                }
                Ok::<_, anyhow::Error>(working)
            })
            .map_err(err)?;
        let listed = match edited {
            Some(id) => self.with_db(|db| db.ticket(project, id)).map_err(err)?,
            None => None,
        };
        let listed = listed.map(|t| t.starts_after).unwrap_or_default();
        for r in &mut order.after {
            let AfterRef::Branch(b) = r else { continue };
            // `resolve_edit` takes what is saved for it.
            if listed
                .iter()
                .any(|w| matches!(w, Wait::Branch(k) if k.name == b.name))
            {
                continue;
            }
            let unknown = || format!("There is no ticket or local branch \"{}\".", b.name);
            let repo = repo.as_deref().ok_or_else(unknown)?;
            let tip = tips.get(&b.name).ok_or_else(unknown)?;
            let base = cfg
                .base_branch
                .clone()
                .or_else(|| git::current_branch(repo))
                .ok_or("cannot pick a base branch (detached HEAD)")?;
            if b.name == base {
                return Err(format!(
                    "{base} is the base branch; there is nothing to wait for."
                ));
            }
            if let Some((_, id)) = working.iter().find(|(branch, _)| *branch == b.name) {
                *r = AfterRef::Ticket(TicketRef::Id(*id));
                continue;
            }
            b.tip = Some(tip.clone());
            b.own = !git::contains(repo, &format!("refs/heads/{base}"), tip)
                || git::has_commit_entry(repo, &b.name);
            if b.own && git::is_merged(repo, &base, tip) {
                b.state = BranchState::Merged;
            }
        }
        Ok(order)
    }
}

/// Refuse to make `t` start after a ticket that cannot be Done before `t`
/// starts. An epic is Done after its sub-tasks, and they start after it does.
pub(crate) fn refuse_loop(db: &Db, project: &str, t: &Ticket, after: u32) -> Result<()> {
    let all = db.tickets(project)?;
    let mut next = vec![after];
    let mut seen = std::collections::HashSet::new();
    while let Some(id) = next.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(n) = all.iter().find(|n| n.id == id) else {
            continue;
        };
        if n.state == TicketState::Done {
            continue;
        }
        if n.id == t.id || n.parent_id == Some(t.id) {
            bail!(
                "{} can't start after T-{after}: that ticket is itself waiting for {}.",
                t.label(),
                t.label()
            );
        }
        let epic = all.iter().find(|p| Some(p.id) == n.parent_id);
        next.extend(
            [Some(n), epic]
                .into_iter()
                .flatten()
                .filter(|w| w.state == TicketState::Backlog)
                .flat_map(|w| w.starts_after.iter().filter_map(Wait::ticket)),
        );
        next.extend(all.iter().filter(|c| c.parent_id == Some(id)).map(|c| c.id));
    }
    Ok(())
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn opt(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(String::from)
}

/// The chat says the owner already planned this ticket with it.
fn says_planned(args: &Value) -> bool {
    args.get("planned_with_user").and_then(Value::as_bool) == Some(true)
}

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// "10 minutes", "1 minute", "45 seconds".
fn duration_text(secs: u64) -> String {
    match secs {
        60 => "1 minute".into(),
        s if s % 60 == 0 => format!("{} minutes", s / 60),
        1 => "1 second".into(),
        s => format!("{s} seconds"),
    }
}

/// The column a state shows in, as an index into the board's four columns.
fn column_of(state: &str) -> usize {
    match state {
        "backlog" => 0,
        "in_progress" | "blocked" => 1,
        "review" => 2,
        _ => 3,
    }
}

fn state_tag(t: &TicketDto, now_ms: u64) -> String {
    let mut s = t.state.clone();
    if let Some(k) = &t.blocked_kind {
        s.push_str(&format!(": {k}"));
    } else if let Some(c) = &t.checks {
        // In Review the checks share the ticket with its reviewer.
        let review = match t.sub_status.as_deref() {
            Some(SUB_CHECKING_AND_REVIEWING) => "reviewing, ",
            Some(SUB_RUNNING_CHECKS) if t.state == "review" => "review passed, ",
            _ => "",
        };
        s.push_str(&format!(": {review}{}", c.words(now_ms)));
    } else if let Some(sub) = &t.sub_status {
        s.push_str(&format!(": {sub}"));
    }
    s
}

fn flags(t: &TicketDto) -> Vec<String> {
    let mut f = Vec::new();
    if t.proposed {
        f.push("proposed".to_string());
    }
    if let Some(by) = &t.created_by_label {
        f.push(format!("from {by}"));
    }
    if t.checks_failing {
        f.push("checks failing".to_string());
    }
    if !t.base_conflicts.is_empty() {
        f.push("conflicts with base".to_string());
    }
    f
}

/// `T-18.1` for a sub-task, else `T-<id>`.
pub(super) fn ticket_label(t: &TicketDto) -> String {
    match (t.parent_id, t.subtask_index) {
        (Some(p), Some(n)) => format!("T-{p}.{n}"),
        _ => format!("T-{}", t.id),
    }
}

fn ticket_line(t: &TicketDto, now_ms: u64) -> String {
    let tag = state_tag(t, now_ms);
    let mut line = format!("{} [{tag}] {}", ticket_label(t), t.title);
    if let Some(p) = t.progress.as_deref().filter(|p| !p.trim().is_empty()) {
        line.push_str(&format!(" ({})", p.trim()));
    }
    let mut f = flags(t);
    f.extend(
        t.waits_for
            .iter()
            .filter_map(|w| w.problem.as_ref())
            .map(|p| format!("needs the user: {p}")),
    );
    if !f.is_empty() {
        line.push_str(&format!(" {{{}}}", f.join(", ")));
    }
    line
}

/// "Column name" for a target state, from the board's column names.
fn column_name(columns: &[String], to: TicketState) -> String {
    columns
        .get(column_of(to.as_str()))
        .cloned()
        .unwrap_or_else(|| to.as_str().to_string())
}

/// What an asking tool is about, for the card the owner sees.
pub(super) struct Asked {
    /// 0 for a schedule.
    pub ticket_id: u32,
    pub label: String,
    pub title: String,
}

impl TicketEngine {
    /// Run one `board_*` tool for chat tab `agent_id` on its project `project`.
    /// May block on the owner's Allow for the asking tools.
    pub fn board_call(
        &self,
        agent_id: &str,
        project: &str,
        tool: &str,
        args: &Value,
    ) -> Result<String, String> {
        let id = || self.resolve_ref(project, parse_ref(args.get("id"))?);
        let res = match tool {
            "board_list" => self.board_list(project),
            "board_get" => id().and_then(|id| self.board_get(project, id)),
            "board_changes" => id().and_then(|id| {
                self.board_changes(
                    project,
                    id,
                    args.get("since_review")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                )
            }),
            "board_create" => self.board_create(agent_id, project, args),
            "board_update" => id().and_then(|id| {
                let order = Order::from_edit(args)?
                    .map(|o| self.look_up(project, o, Some(id)))
                    .transpose()?;
                let description = opt(args, "description");
                let planned = says_planned(args)
                    && self.check_planned_with_user(project, id, description.as_deref())?;
                commands::ticket_edit(
                    self,
                    project,
                    id,
                    opt(args, "title"),
                    description,
                    opt(args, "acceptance"),
                    None,
                    order.as_ref(),
                )
                .map_err(err)?;
                let mut note = self.order_note(project, id, order.as_ref());
                if planned {
                    self.planned_with_user(agent_id, project, id).map_err(err)?;
                    note.push_str(" hmux will not plan it again.");
                }
                Ok(format!("Updated {}.{note}", self.label_of(project, id)))
            }),
            "board_reorder" => self.board_reorder(project, args),
            "board_answer" => id().and_then(|id| self.board_answer(project, id, arg(args, "text"))),
            "board_approve_plan" => id().and_then(|id| self.board_approve_plan(project, id)),
            "board_message" => {
                id().and_then(|id| self.board_message(project, id, arg(args, "text")))
            }
            "board_start" => {
                id().and_then(|id| self.board_ask(agent_id, project, id, ConfirmAction::Start))
            }
            "board_resume" => id().and_then(|id| {
                let note = opt(args, "note")
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty());
                self.board_ask(agent_id, project, id, ConfirmAction::Resume { note })
            }),
            "board_move" => id().and_then(|id| {
                let to = match arg(args, "to") {
                    "done" => return Err(APPROVE_TEXT.to_string()),
                    "review" => return Err(REVIEW_TEXT.to_string()),
                    "backlog" => TicketState::Backlog,
                    "in_progress" => TicketState::InProgress,
                    _ => return Err("to must be backlog or in_progress".into()),
                };
                let t = self.ticket_exists(project, id)?;
                let ok = match to {
                    TicketState::Backlog => matches!(
                        t.state,
                        TicketState::InProgress | TicketState::Blocked | TicketState::Review
                    ),
                    _ => matches!(t.state, TicketState::Backlog | TicketState::Blocked),
                };
                if !ok {
                    return Err(format!(
                        "{} is {}; it cannot move to {}.",
                        t.label(),
                        t.state.as_str(),
                        to.as_str()
                    ));
                }
                self.board_ask(agent_id, project, id, ConfirmAction::Move { to })
            }),
            "board_send_back" => id().and_then(|id| {
                let notes = arg(args, "notes").trim();
                if notes.is_empty() {
                    return Err("say what needs changing".into());
                }
                self.board_ask(
                    agent_id,
                    project,
                    id,
                    ConfirmAction::SendBack {
                        notes: notes.to_string(),
                    },
                )
            }),
            "board_approve" => id().and_then(|id| {
                let t = self.ticket_exists(project, id)?;
                if t.state != TicketState::Review {
                    return Err(format!(
                        "{} is {}; only a ticket in Review can be approved.",
                        t.label(),
                        t.state.as_str()
                    ));
                }
                if let Some(sub) = t.sub_status.as_deref() {
                    return Err(format!(
                        "{} is busy ({sub}); wait for it to finish, then approve it. While the reviewer runs it decides first: it sends the ticket back, or passes it (and merges it itself when auto-merge is on).",
                        t.label()
                    ));
                }
                self.board_ask(agent_id, project, id, ConfirmAction::Approve)
            }),
            "board_reset" => {
                id().and_then(|id| self.board_ask(agent_id, project, id, ConfirmAction::Reset))
            }
            "board_delete" => {
                id().and_then(|id| self.board_ask(agent_id, project, id, ConfirmAction::Delete))
            }
            t if t.starts_with("board_schedule_") => {
                self.schedule_call(agent_id, project, t, args)
            }
            other => Err(format!("unknown tool {other}")),
        };
        if res.is_ok() && CHANGING.contains(&tool) {
            if let Ok(id) = id() {
                self.note_linked_chat(agent_id, project, id, tool);
            }
        }
        if let Err(e) = &res {
            eventlog::log(format!(
                "board tool {tool} by {agent_id} on {project} failed ({} bytes)",
                e.len()
            ));
        }
        res
    }

    fn board_list(&self, project: &str) -> Result<String, String> {
        let b = commands::board_state(self, project).map_err(err)?;
        let (rev_live, rev_max) = self
            .with_db(|db| -> Result<(usize, u32)> {
                let cfg = config::load(db, project)?;
                let live = db
                    .reviewing_runs(project)?
                    .iter()
                    .filter(|r| r.review_agent_id.is_some())
                    .count();
                Ok((live, cfg.reviewer_max_concurrent))
            })
            .map_err(err)?;
        let mut out = format!(
            "Board: {} of {} agent slots in use; {} of {} reviewer slots in use (set in board settings); git: {}\n",
            b.running,
            b.max_concurrent,
            rev_live,
            rev_max,
            if b.is_git { "yes" } else { "no" }
        );
        for (i, name) in b.columns.iter().enumerate() {
            // Sub-tasks are listed under their epic, not in a column of their own.
            let nested = |t: &TicketDto| {
                t.parent_id
                    .is_some_and(|p| b.tickets.iter().any(|e| e.id == p))
            };
            let mut col: Vec<&TicketDto> = b
                .tickets
                .iter()
                .filter(|t| column_of(&t.state) == i && !nested(t))
                .collect();
            out.push_str(&format!("\n{name} ({})\n", col.len()));
            let mut hidden = 0;
            if i == 3 {
                col.sort_by_key(|t| std::cmp::Reverse(t.updated_ms));
                hidden = col.len().saturating_sub(DONE_SHOWN);
                col.truncate(DONE_SHOWN);
            }
            if col.is_empty() {
                out.push_str("  (empty)\n");
            }
            for t in col {
                out.push_str(&format!("  {}\n", ticket_line(t, self.host().now_ms())));
                for k in t
                    .subtask_ids
                    .iter()
                    .filter_map(|id| b.tickets.iter().find(|k| k.id == *id))
                {
                    out.push_str(&format!("    {}\n", ticket_line(k, self.host().now_ms())));
                }
            }
            if hidden > 0 {
                out.push_str(&format!("  …and {hidden} older\n"));
            }
        }
        Ok(out)
    }

    fn board_get(&self, project: &str, id: u32) -> Result<String, String> {
        let d = commands::ticket_detail(self, project, id).map_err(err)?;
        let t = &d.ticket;
        let mut out = format!(
            "{}: {}\nState: {}\n",
            ticket_label(t),
            t.title,
            state_tag(t, self.host().now_ms())
        );
        let f = flags(t);
        if !f.is_empty() {
            out.push_str(&format!("Flags: {}\n", f.join(", ")));
        }
        if let Some(detail) = &t.blocked_detail {
            out.push_str(&format!("Blocked: {detail}\n"));
            if t.blocked_kind.as_deref() == Some("ask") {
                let (more, file) =
                    commands::ask_extras(d.events.iter().map(|e| (e.kind.as_str(), &e.payload)));
                if let Some(m) = more {
                    out.push_str(&format!("Details: {m}\n"));
                }
                if let Some(f) = file {
                    out.push_str(&format!("File: {f}\n"));
                }
            }
        }
        if t.waiting {
            let waits: Vec<String> = t
                .waits_for
                .iter()
                .map(|w| format!("{} ({})", w.label, w.status))
                .collect();
            out.push_str(&format!("Starts after: {}\n", waits.join(", ")));
            for problem in t.waits_for.iter().filter_map(|w| w.problem.as_ref()) {
                out.push_str(&format!("Needs the user: {problem}\n"));
            }
        }
        if let Some(p) = &t.progress {
            out.push_str(&format!("Progress: {p}\n"));
        }
        if let Some(b) = &t.branch {
            out.push_str(&format!("Branch: {b}\n"));
        }
        if let Some([files, add, del]) = t.diff_stat {
            out.push_str(&format!("Changes: {files} files, +{add} -{del}\n"));
        }
        if let Some(e) = &t.last_error {
            out.push_str(&format!("Last merge failed: {e}\n"));
        }
        if !t.description.trim().is_empty() {
            out.push_str(&format!("\nDescription:\n{}\n", t.description.trim()));
        }
        if !t.acceptance.trim().is_empty() {
            out.push_str(&format!(
                "\nAcceptance criteria:\n{}\n",
                t.acceptance.trim()
            ));
        }
        out.push_str(&self.plan_text(project, id));
        if let Some(c) = d.checks.last() {
            let result = match (c.timed_out, c.exit_code) {
                (true, _) => "timed out".to_string(),
                (_, Some(0)) => "passed".to_string(),
                (_, Some(n)) => format!("failed (exit {n})"),
                (_, None) => "failed".to_string(),
            };
            out.push_str(&format!("\nLast check `{}`: {result}\n", c.command));
            if result != "passed" {
                let lines: Vec<&str> = c.output_tail.lines().collect();
                let tail = &lines[lines.len().saturating_sub(CHECK_TAIL_LINES)..];
                out.push_str(&tail.join("\n"));
                out.push('\n');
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
        Ok(out)
    }

    fn board_changes(&self, project: &str, id: u32, since_review: bool) -> Result<String, String> {
        self.ticket_exists(project, id)?;
        let changes = commands::ticket_changes(self, project, id, since_review).map_err(err)?;
        if changes.is_empty() {
            return Ok("No changes yet.".into());
        }
        Ok(changes
            .iter()
            .map(|c| {
                let (a, d) = line_delta(c.old.as_deref(), c.new.as_deref());
                format!("{} {} (+{a} -{d})", c.status, c.path)
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Chat-created tickets follow `agent_ticket_mode`: `hold` parks them
    /// (`proposed`) so auto-start never picks them up and the owner starts
    /// them or Allows `board_start`; `auto` leaves them for auto-start.
    fn board_create(&self, agent_id: &str, project: &str, args: &Value) -> Result<String, String> {
        let title = arg(args, "title").trim();
        if title.is_empty() {
            return Err("a ticket needs a title".into());
        }
        let kind = match args.get("kind").and_then(Value::as_str) {
            None | Some("") => TicketKind::Task,
            Some(k) => TicketKind::parse(k)
                .ok_or_else(|| format!("unknown ticket kind {k:?}; use task or epic"))?,
        };
        let parent_id = match args.get("parent_id") {
            None | Some(Value::Null) => None,
            v => Some(parse_id(v)?),
        };
        let order = self.look_up(project, Order::from_args(args)?, None)?;
        // A sub-task is never planned on its own.
        let planned = says_planned(args) && parent_id.is_none();
        if planned && kind == TicketKind::Epic {
            return Err("Create the epic and its sub-tasks first, then set planned_with_user on the epic with board_update.".into());
        }
        if planned && arg(args, "description").trim().is_empty() {
            return Err(super::autoplan::NEEDS_DESCRIPTION.into());
        }
        let cfg = self
            .with_db(|db| config::load(db, project))
            .unwrap_or_default();
        let t = self
            .chat_create(
                project,
                title,
                arg(args, "description").trim(),
                arg(args, "acceptance").trim(),
                cfg.agent_ticket_mode == AgentTicketMode::Hold,
                kind,
                parent_id,
                &order,
                Some(agent_id),
                planned,
            )
            .map_err(err)?;
        self.note_linked_chat(agent_id, project, t.id, "board_create");
        let backlog = column_name(&cfg.columns, TicketState::Backlog);
        let mut out = if t.parent_id.is_none() && !planned {
            let first = super::tools::planned_first(t.proposed);
            format!("Created {} in {backlog}. {first}", t.label())
        } else if t.proposed {
            format!("Created {} in {backlog}. It is parked (proposed) until the user starts it or you call board_start.", t.label())
        } else {
            format!("Created {} in {backlog}. It starts on its own when a slot is free (auto-start); no board_start needed.", t.label())
        };
        if let Some(note) = self.waits_note(project, &t) {
            out.push(' ');
            out.push_str(&note);
        }
        if kind == TicketKind::Epic && cfg.check_command.trim().is_empty() {
            out.push(' ');
            out.push_str(NO_CHECK_NOTE);
        }
        Ok(out)
    }

    /// Say in the ticket's history that a chat on a linked Mac did `tool`;
    /// nothing for this machine's own chats. The change is already made, so a
    /// failed write is only logged.
    pub(super) fn note_linked_chat(&self, agent_id: &str, project: &str, id: u32, tool: &str) {
        if agent_id != LINKED_CHAT {
            return;
        }
        let now = self.host().now_ms();
        let wrote = self.with_db(|db| {
            db.add_event(project, id, LINKED_CHAT_EVENT, &json!({"tool": tool}), now)
        });
        match wrote {
            Ok(()) => self.host().board_changed(project),
            Err(_) => eventlog::log(format!("history of {tool} on ticket {id} not written")),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn chat_create(
        &self,
        project: &str,
        title: &str,
        description: &str,
        acceptance: &str,
        proposed: bool,
        kind: TicketKind,
        parent_id: Option<u32>,
        order: &Order,
        chat: Option<&str>,
        planned: bool,
    ) -> Result<Ticket> {
        self.create_ordered(
            project,
            NewTicket {
                title: title.to_string(),
                description: description.to_string(),
                acceptance: acceptance.to_string(),
                created_by: CreatedBy::Chat,
                proposed,
                screenshots: Vec::new(),
                starts_after: Vec::new(),
                kind,
                parent_id,
            },
            Some(order),
            chat,
            planned,
        )
    }

    /// The entries `t` still waits for, as the user names them.
    pub(crate) fn open_waits(&self, project: &str, t: &Ticket) -> Vec<(String, Wait)> {
        if t.starts_after.is_empty() {
            return Vec::new();
        }
        let Ok(all) = self.tickets(project) else {
            return Vec::new();
        };
        t.starts_after
            .iter()
            .filter(|w| !wait_done(w, project, &all))
            .map(|w| {
                let name = match w {
                    Wait::Ticket(n) => self.label_of(project, *n),
                    Wait::Branch(b) => b.name.clone(),
                };
                (name, w.clone())
            })
            .collect()
    }

    /// "T-20.2 starts after T-20.1.", if `t` has something to wait for.
    pub(crate) fn waits_note(&self, project: &str, t: &Ticket) -> Option<String> {
        let open = self.open_waits(project, t);
        if open.is_empty() {
            return None;
        }
        let names: Vec<String> = open.iter().map(|(n, _)| n.clone()).collect();
        let mut note = format!("{} starts after {}.", t.label(), wait_names(&names));
        for (name, w) in &open {
            if matches!(w, Wait::Branch(b) if !b.own && b.state == BranchState::Open) {
                note.push_str(&format!(
                    " {name} has no commits of its own yet; it counts once it has some and they are merged."
                ));
            }
        }
        Some(note)
    }

    /// What an edit's reply says about the order it set, if it set one.
    pub(crate) fn order_note(&self, project: &str, id: u32, order: Option<&Order>) -> String {
        if order.is_none() {
            return String::new();
        }
        self.ticket_exists(project, id)
            .ok()
            .and_then(|t| self.waits_note(project, &t))
            .map_or_else(
                || " It waits for no other ticket.".to_string(),
                |n| format!(" {n}"),
            )
    }

    fn board_reorder(&self, project: &str, args: &Value) -> Result<String, String> {
        let ids = args
            .get("ids")
            .and_then(Value::as_array)
            .ok_or_else(|| "ids must be a list of ticket numbers".to_string())?;
        let ids = ids
            .iter()
            .map(|v| self.resolve_ref(project, parse_ref(Some(v))?))
            .collect::<Result<Vec<u32>, String>>()?;
        commands::ticket_reorder(self, project, &ids).map_err(err)?;
        let order: Vec<String> = self
            .tickets(project)
            .map_err(err)?
            .iter()
            .filter(|t| t.state == TicketState::Backlog)
            .map(|t| t.label())
            .collect();
        Ok(format!(
            "Backlog order: {}",
            if order.is_empty() {
                "(empty)".to_string()
            } else {
                order.join(", ")
            }
        ))
    }

    fn board_answer(&self, project: &str, id: u32, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("board_answer needs the answer text".into());
        }
        let t = self.ticket_exists(project, id)?;
        if t.state == TicketState::Backlog {
            return self.answer_planner(project, &t, text);
        }
        let asking = t.state == TicketState::Blocked
            && t.blocked_reason.as_deref().map(block_kind) == Some(BLOCK_ASK);
        if !asking {
            return Err(format!("{} is not waiting on a question.", t.label()));
        }
        commands::ticket_answer(self, project, id, text).map_err(err)?;
        Ok(format!("Answered {}.", t.label()))
    }

    /// Answer what a ticket's planner, or the check of its plan, asks the
    /// owner, as if they had typed it in the planner's chat.
    fn answer_planner(&self, project: &str, t: &Ticket, text: &str) -> Result<String, String> {
        let (plan, planner) = self
            .with_db(|db| {
                Ok::<_, anyhow::Error>((
                    db.auto_plan(project, t.id)?,
                    db.plan_agent(project, t.id)?,
                ))
            })
            .map_err(err)?;
        let asked = plan.filter(|a| a.phase == Phase::Asking).zip(planner);
        let Some((before, planner)) = asked else {
            return Err(format!("{} is not waiting on a question.", t.label()));
        };
        // First, as in the planner's chat: the turn may end at once.
        self.on_planner_message(&planner, text);
        if let Err(e) = self.host().prompt(&planner, text, &[]) {
            // Still open: the planner never heard it.
            let _ = self.with_db(|db| db.set_auto_plan(project, t.id, &before));
            self.host().set_needs_you(&planner, true);
            self.host().board_changed(project);
            return Err(err(e));
        }
        Ok(format!("Answered the planner of {}.", t.label()))
    }

    /// Approve a ticket's finished plan for the owner; it then starts by the
    /// board's order.
    fn board_approve_plan(&self, project: &str, id: u32) -> Result<String, String> {
        let t = self.ticket_exists(project, id)?;
        let cfg = self.with_db(|db| config::load(db, project)).map_err(err)?;
        if cfg.agent_ticket_mode == AgentTicketMode::Hold {
            return Err(format!(
                "This board holds agent tickets for the user: they approve the plan on {}'s page.",
                t.label()
            ));
        }
        let auto = self.with_db(|db| db.auto_plan(project, id)).map_err(err)?;
        if super::autoplan::in_hand(auto.as_ref()) {
            return Err(format!(
                "{} is still being planned, or its planner has a question open: see board_get.",
                t.label()
            ));
        }
        if t.plan_approved_ms.is_some() {
            return Err(format!("{}'s plan is already approved.", t.label()));
        }
        Ok(
            match super::plan::ticket_plan_approve(self, project, id).map_err(err)? {
                StartOutcome::Started => {
                    format!("Approved the plan of {}. It started.", t.label())
                }
                StartOutcome::Queued(m) | StartOutcome::Held(m) => {
                    format!("{}: {m}", t.label())
                }
            },
        )
    }

    /// What `board_get` says of a Backlog ticket's plan: the questions open, or
    /// the plan that waits for approval.
    fn plan_text(&self, project: &str, id: u32) -> String {
        let Ok((Some(t), Some(a))) = self.with_db(|db| {
            Ok::<_, anyhow::Error>((db.ticket(project, id)?, db.auto_plan(project, id)?))
        }) else {
            return String::new();
        };
        let mut out = String::new();
        for q in a.open_questions() {
            out.push_str(&format!("\nThe planner asks: {}\n", q.question));
            if let Some(d) = Some(q.detail.trim()).filter(|d| !d.is_empty()) {
                out.push_str(&format!("Details: {d}\n"));
            }
            for c in &q.choices {
                out.push_str(&format!("- {}: {}\n", c.name, c.line));
            }
        }
        let waits = t.state == TicketState::Backlog
            && t.plan_approved_ms.is_none()
            && !t.plan.is_empty()
            && a.phase == Phase::Ready;
        if waits {
            out.push_str("\nThe plan waits for the user's approval.\n");
            out.push_str(&format!("\nDesign:\n{}\n\nSteps:\n", t.design.trim()));
            for s in &t.plan {
                out.push_str(&format!("{}. {}\n", s.n, s.title));
            }
        }
        out
    }

    /// Tell a ticket's building agent something, under the board's setting for it.
    fn board_message(&self, project: &str, id: u32, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("board_message needs a text".into());
        }
        let t = self.ticket_exists(project, id)?;
        let cfg = self.with_db(|db| config::load(db, project)).map_err(err)?;
        if !cfg.chats_message_ticket_agents {
            return Err("This board does not let chats message its ticket agents. The user can turn that on there: Settings, Board, \"Chats can message ticket agents\".".into());
        }
        if t.state != TicketState::InProgress {
            return Err(format!(
                "{} is {}; only a ticket in progress has an agent at work to message.",
                t.label(),
                t.state.as_str()
            ));
        }
        if super::machine::waiting_for_slot(&t) {
            return Err(format!(
                "{} waits for a slot; its agent goes on once one frees.",
                t.label()
            ));
        }
        let run = self
            .with_db(|db| db.active_run(project, id))
            .map_err(err)?
            .ok_or_else(|| format!("{} has no running work.", t.label()))?;
        let body = format!("Message from one of the user's chats, not from the user:\n\n{text}");
        self.host().prompt(&run.agent_id, &body, &[]).map_err(err)?;
        Ok(format!("Sent to {}'s agent.", t.label()))
    }

    /// The ticket id a reference names in `project`. A dotted `T-18.1` is the
    /// sub-task numbered 1 under epic 18.
    pub(crate) fn resolve_ref(&self, project: &str, r: TicketRef) -> Result<u32, String> {
        match r {
            TicketRef::Id(id) => Ok(id),
            TicketRef::Sub(p, n) => self
                .with_db(|db| db.subtask(project, p, n))
                .map_err(err)?
                .map(|t| t.id)
                .ok_or_else(|| format!("There is no T-{p}.{n} on this board.")),
        }
    }

    /// How a ticket is named to the owner and agents: `T-18.1` or `T-4`.
    pub(crate) fn label_of(&self, project: &str, id: u32) -> String {
        self.with_db(|db| db.ticket(project, id))
            .ok()
            .flatten()
            .map_or_else(|| format!("T-{id}"), |t| t.label())
    }

    fn ticket_exists(&self, project: &str, id: u32) -> Result<Ticket, String> {
        self.with_db(|db| db.ticket(project, id))
            .map_err(err)?
            .ok_or_else(|| format!("There is no T-{id} on this board."))
    }

    /// "Reset T-n?", for an epic also the branches that go with it: its own and
    /// each unmerged sub-task's (merged ones are already in the epic branch).
    pub(super) fn reset_prompt(&self, project: &str, id: u32, ticket: &super::Ticket) -> String {
        if ticket.kind != super::TicketKind::Epic {
            return format!("Reset {}?", ticket.label());
        }
        let branches = self
            .with_db(|db| {
                let kids = db.children(project, id)?;
                let mut out = Vec::new();
                for i in std::iter::once(id).chain(
                    kids.iter()
                        .filter(|k| k.state != super::TicketState::Done)
                        .map(|k| k.id),
                ) {
                    if let Some(r) = db.active_run(project, i)? {
                        out.push(r.branch);
                    }
                }
                let redone: Vec<String> = kids
                    .iter()
                    .filter(|k| k.state == super::TicketState::Done)
                    .map(|k| k.label())
                    .collect();
                Ok::<_, anyhow::Error>((out, redone))
            })
            .unwrap_or_default();
        let (branches, redone) = branches;
        let mut text = format!("Reset epic T-{id} and its sub-tasks?");
        if !branches.is_empty() {
            text.push_str(&format!(" Branches removed: {}.", branches.join(", ")));
        }
        if !redone.is_empty() {
            text.push_str(&format!(
                " Merged sub-tasks go back to Backlog and will be redone: {}.",
                redone.join(", ")
            ));
        }
        text
    }

    /// Ask the owner, then (on Allow) do `action` on T-`id`.
    fn board_ask(
        &self,
        agent_id: &str,
        project: &str,
        id: u32,
        action: ConfirmAction,
    ) -> Result<String, String> {
        let ticket = self.ticket_exists(project, id)?;
        let lbl = ticket.label();
        let starts = matches!(
            action,
            ConfirmAction::Start
                | ConfirmAction::Move {
                    to: TicketState::InProgress
                }
        );
        let plan = self.with_db(|db| db.auto_plan(project, id)).map_err(err)?;
        if starts && super::autoplan::unplanned(&ticket, plan.as_ref()) {
            return Err(format!(
                "{lbl} is being planned. It starts once its plan is approved."
            ));
        }
        let title = ticket.title.clone();
        let asked = Asked {
            ticket_id: id,
            label: lbl.clone(),
            title,
        };
        self.owner_allows(agent_id, project, asked, &action, |columns| match &action {
            ConfirmAction::Start => format!("Start {lbl}?"),
            ConfirmAction::Resume { .. } => format!("Resume {lbl}?"),
            ConfirmAction::Move { to } => format!("Move {lbl} to {}?", column_name(columns, *to)),
            ConfirmAction::SendBack { .. } => format!("Send {lbl} back?"),
            ConfirmAction::Approve => format!("Approve and merge {lbl}?"),
            ConfirmAction::Reset => self.reset_prompt(project, id, &ticket),
            ConfirmAction::Delete => format!("Delete {lbl}?"),
            // Asked for in `schedule_tools`, never about a ticket.
            ConfirmAction::Schedule { .. } => format!("Change {lbl}?"),
        })?;
        self.board_do(project, id, action).map_err(err)
    }

    /// Ok once the owner allows `action`, or at once where the board lets chats
    /// act by themselves. Blocks while the card is open; `body` is the alert's
    /// text, given the board's column names.
    pub(super) fn owner_allows(
        &self,
        agent_id: &str,
        project: &str,
        asked: Asked,
        action: &ConfirmAction,
        body: impl FnOnce(&[String]) -> String,
    ) -> Result<(), String> {
        let cfg = self.with_db(|db| config::load(db, project)).map_err(err)?;
        let kind = action.kind();
        let verb = action.verb();
        let lbl = asked.label;
        // A schedule's name is the owner's text, which is never logged.
        let logged = match action {
            ConfirmAction::Schedule { .. } => "schedule",
            _ => lbl.as_str(),
        };
        // Auto mode gives chat agents full control of the board: no Allow needed.
        if cfg.agent_ticket_mode == AgentTicketMode::Auto {
            eventlog::log(format!(
                "board confirm skipped {agent_id} {logged} {kind} (auto mode)"
            ));
            return Ok(());
        }
        // The card would need a tab on this machine to show on.
        if agent_id == hmux_core::link_board::LINKED_CHAT {
            return Err(format!(
                "That board asks the user first, and can't ask from here. They can do it for {lbl} on that board."
            ));
        }
        let secs = cfg.confirm_timeout_secs;

        #[allow(unused_mut)]
        let mut wait = Duration::from_secs(secs);
        #[cfg(test)]
        if let Some(w) = *super::engine::lock(&self.inner.confirm_wait) {
            wait = w;
        }
        let body = body(&cfg.columns);
        let confirms = &self.inner.confirms;
        let cid = confirms.open(ConfirmRequest {
            id: 0,
            agent_id: agent_id.to_string(),
            project: project.to_string(),
            ticket_id: asked.ticket_id,
            ticket_label: lbl.clone(),
            ticket_title: asked.title,
            action: action.clone(),
            expires_ms: self.host().now_ms() + secs * 1000,
        });
        let decision = {
            let _shown = ConfirmShown::new(self, agent_id);
            self.host()
                .alert(agent_id, "Claude needs you".into(), body, "needs-you", None);
            confirms.wait(cid, wait)
        };
        eventlog::log(format!(
            "board confirm {cid} {agent_id} {logged} {kind} -> {decision:?}"
        ));
        match decision {
            Decision::Allow => Ok(()),
            Decision::Deny => Err(format!("The user denied {verb} {lbl}. Do not retry; ask them in chat if you need to.")),
            Decision::TimedOut => Err(format!(
                "No answer from the user within {}; nothing was changed. Ask them in chat before trying again.",
                duration_text(secs)
            )),
            Decision::Cancelled => Err(CANCEL_TEXT.into()),
        }
    }

    fn board_do(&self, project: &str, id: u32, action: ConfirmAction) -> Result<String> {
        let lbl = self.label_of(project, id);
        Ok(match action {
            ConfirmAction::Start => {
                // Only the owner starts a sent-back ticket over the limit.
                let t = self.with_db(|db| db.ticket(project, id))?;
                if t.is_some_and(|t| super::machine::waiting_for_slot(&t)) {
                    bail!("{lbl} starts by itself when a slot frees");
                }
                let mut out = match commands::ticket_start(self, project, id)? {
                    StartOutcome::Started => format!("Started {lbl}."),
                    StartOutcome::Queued(m) | StartOutcome::Held(m) => {
                        format!("{lbl} queued: {m}.")
                    }
                };
                let no_check = self.with_db(|db| {
                    let epic = db
                        .ticket(project, id)?
                        .is_some_and(|t| t.kind == TicketKind::Epic);
                    Ok::<_, anyhow::Error>(
                        epic && config::load(db, project)?.check_command.trim().is_empty(),
                    )
                })?;
                if no_check {
                    out.push(' ');
                    out.push_str(NO_CHECK_NOTE);
                }
                out
            }
            ConfirmAction::Resume { note } => {
                commands::ticket_resume(self, project, id, note)?;
                format!("Resumed {lbl}.")
            }
            ConfirmAction::Move { to } => {
                // Backlog is a reset; In Progress starts a Backlog ticket or
                // resumes a blocked one (the state may have moved meanwhile).
                let state = self
                    .with_db(|db| db.ticket(project, id))?
                    .ok_or_else(|| anyhow!("no ticket {lbl}"))?
                    .state;
                match (to, state) {
                    (TicketState::InProgress, TicketState::Backlog) => {
                        if let StartOutcome::Queued(m) | StartOutcome::Held(m) =
                            commands::ticket_start(self, project, id)?
                        {
                            return Ok(format!("{lbl} queued: {m}."));
                        }
                    }
                    (TicketState::InProgress, _) => {
                        commands::ticket_resume(self, project, id, None)?
                    }
                    _ => commands::ticket_move(self, project, id, to.as_str())?,
                }
                let cols = self
                    .with_db(|db| config::load(db, project))
                    .map(|c| c.columns)
                    .unwrap_or_default();
                format!("Moved {lbl} to {}.", column_name(&cols, to))
            }
            ConfirmAction::SendBack { notes } => {
                commands::ticket_send_back(self, project, id, &notes)?;
                format!("Sent {lbl} back with your notes.")
            }
            ConfirmAction::Approve => {
                commands::ticket_approve(self, project, id)?;
                format!("Approved {lbl}; merging.")
            }
            ConfirmAction::Reset => {
                commands::ticket_reset(self, project, id)?;
                format!("Reset {lbl} to Backlog.")
            }
            ConfirmAction::Schedule { .. } => bail!("not a ticket action"),
            ConfirmAction::Delete => {
                commands::ticket_delete(self, project, id)?;
                format!("Deleted {lbl}.")
            }
        })
    }

    /// The owner's Allow or Deny on chat confirm `id`.
    pub fn respond_confirm(&self, id: u64, allow: bool) -> Result<()> {
        if self.inner.confirms.respond(id, allow) {
            Ok(())
        } else {
            Err(anyhow!("That request is no longer open."))
        }
    }

    pub fn pending_confirms(&self) -> Vec<ConfirmRequest> {
        self.inner.confirms.pending()
    }

    /// End `agent_id`'s open confirms (its turn was stopped or its tab closed).
    pub fn cancel_confirms(&self, agent_id: &str) {
        self.inner.confirms.cancel_agent(agent_id);
    }

    #[cfg(test)]
    pub fn set_confirm_wait(&self, d: Duration) {
        *super::engine::lock(&self.inner.confirm_wait) = Some(d);
    }
}

/// While a confirm is open: the card list is current and the tab shows
/// "needs you". On drop (any exit) both are put back.
struct ConfirmShown<'a> {
    eng: &'a TicketEngine,
    agent_id: &'a str,
}

impl<'a> ConfirmShown<'a> {
    fn new(eng: &'a TicketEngine, agent_id: &'a str) -> Self {
        eng.host().confirms_changed(&eng.pending_confirms());
        eng.host().set_needs_you(agent_id, true);
        ConfirmShown { eng, agent_id }
    }
}

impl Drop for ConfirmShown<'_> {
    fn drop(&mut self) {
        let pending = self.eng.pending_confirms();
        // Another confirm of the same tab still waits: it still needs you.
        if !pending.iter().any(|r| r.agent_id == self.agent_id) {
            self.eng.host().set_needs_you(self.agent_id, false);
        }
        self.eng.host().confirms_changed(&pending);
    }
}

/// Lines added and removed between two file contents (a plain LCS-free
/// count: lines only in one side). Binary or missing content counts as empty.
fn line_delta(old: Option<&str>, new: Option<&str>) -> (usize, usize) {
    use std::collections::HashMap;
    let mut counts: HashMap<&str, i64> = HashMap::new();
    for l in old.unwrap_or_default().lines() {
        *counts.entry(l).or_default() -= 1;
    }
    for l in new.unwrap_or_default().lines() {
        *counts.entry(l).or_default() += 1;
    }
    let add = counts
        .values()
        .filter(|v| **v > 0)
        .map(|v| *v as usize)
        .sum();
    let del = counts
        .values()
        .filter(|v| **v < 0)
        .map(|v| (-*v) as usize)
        .sum();
    (add, del)
}

#[cfg(test)]
#[path = "tests/board_tools_tests.rs"]
mod tests;
