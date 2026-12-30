//! The merger agent's runtime side: the record of each attempt, the folder it
//! works in, what it is given to read, and its three `merge_*` tools. Where the
//! ticket goes next is decided by the machine (`ConflictFound`, `MergerDone`,
//! `MergerHeld`, `MergerFailed`).

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::combine::{self, Clash, ClashWhy, Combined};
use super::config::{self, BoardConfig, MergeStyle, MergerFor};
use super::db::Db;
use super::effects::{template, vars};
use super::engine::{lock, snapshot, AgentEvent, TicketEngine};
use super::git::{self, WorktreeMerge};
use super::host::EditSession;
use super::machine::{ConflictWith, Input, SUB_APPLY, SUB_RESOLVING};
use super::merge::repo_lock;
use super::prompt;
use super::{Run, Ticket};
use crate::eventlog;

/// One attempt at one clash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MergeRow {
    pub id: i64,
    pub project_id: String,
    pub ticket_id: u32,
    pub run_id: i64,
    pub with: ConflictWith,
    pub paths: Vec<String>,
    pub attempt: u32,
    pub level: Option<u32>,
    pub report: String,
    pub status: String,
    pub land_id: Option<String>,
    pub agent_id: Option<String>,
    pub work: Work,
    pub created_ms: u64,
    pub ended_ms: Option<u64>,
}

/// Where the attempt happens and what it started from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub base_tip: String,
    pub tip: String,
    /// The worktree the merger edits.
    pub dir: PathBuf,
    /// What it reads, and the file versions it started from and ended with.
    pub context: PathBuf,
}

pub const WORKING: &str = "working";
pub const WAITING_OWNER: &str = "waiting_owner";
/// The resolution stands: landed, or to be landed by the merge.
pub const APPLIED: &str = "applied";
pub const REJECTED: &str = "rejected";
pub const FAILED: &str = "failed";
/// Overtaken (files changed, hmux restarted): not counted as an attempt.
pub const SUPERSEDED: &str = "superseded";

pub const UNDONE: &str = "undone";

/// One file of a merger's result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MergeFile {
    pub path: String,
    /// Unified diff from the version before to the merger's.
    pub diff: String,
}

/// A merger's result as the ticket shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeView {
    pub id: i64,
    pub with: ConflictWith,
    pub status: String,
    pub level: Option<u32>,
    pub report: String,
    pub files: Vec<MergeFile>,
    /// Waits for Apply or Send back.
    pub waiting: bool,
    pub can_undo: bool,
    pub ended_ms: Option<u64>,
}

/// The line a merger's context says instead of a private chat.
const PRIVATE_EDIT: &str = "a private chat edited this";

const COLS: &str = "id, project_id, ticket_id, run_id, with_kind, paths, attempt, level, report, \
     status, land_id, agent_id, work, created_ms, ended_ms";

fn row(r: &Row) -> rusqlite::Result<MergeRow> {
    let json = |i: usize| r.get::<_, String>(i);
    Ok(MergeRow {
        id: r.get(0)?,
        project_id: r.get(1)?,
        ticket_id: r.get(2)?,
        run_id: r.get(3)?,
        with: ConflictWith::parse(&json(4)?),
        paths: serde_json::from_str(&json(5)?).unwrap_or_default(),
        attempt: r.get(6)?,
        level: r.get(7)?,
        report: r.get(8)?,
        status: r.get(9)?,
        land_id: r.get(10)?,
        agent_id: r.get(11)?,
        work: serde_json::from_str(&json(12)?).unwrap_or_default(),
        created_ms: r.get::<_, i64>(13)? as u64,
        ended_ms: r.get::<_, Option<i64>>(14)?.map(|v| v as u64),
    })
}

impl Db {
    /// Insert `m` (its `id` is ignored) and return the new id.
    pub(super) fn add_merge(&mut self, m: &MergeRow) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO ticket_merges (project_id, ticket_id, run_id, with_kind, paths, attempt, \
             level, report, status, land_id, agent_id, work, created_ms, ended_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                m.project_id,
                m.ticket_id,
                m.run_id,
                m.with.as_str(),
                serde_json::to_string(&m.paths)?,
                m.attempt,
                m.level,
                m.report,
                m.status,
                m.land_id,
                m.agent_id,
                serde_json::to_string(&m.work)?,
                m.created_ms as i64,
                m.ended_ms.map(|v| v as i64),
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub(super) fn save_merge(&mut self, m: &MergeRow) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_merges SET level = ?2, report = ?3, status = ?4, land_id = ?5, \
             agent_id = ?6, work = ?7, ended_ms = ?8 WHERE id = ?1",
            params![
                m.id,
                m.level,
                m.report,
                m.status,
                m.land_id,
                m.agent_id,
                serde_json::to_string(&m.work)?,
                m.ended_ms.map(|v| v as i64),
            ],
        )?;
        Ok(())
    }

    /// A ticket's attempts, oldest first.
    pub fn merges(&self, project: &str, ticket: u32) -> Result<Vec<MergeRow>> {
        let mut q = self.conn.prepare(&format!(
            "SELECT {COLS} FROM ticket_merges WHERE project_id = ?1 AND ticket_id = ?2 ORDER BY id"
        ))?;
        let rows = q.query_map(params![project, ticket], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every attempt of a project, newest first.
    fn project_merges(&self, project: &str) -> Result<Vec<MergeRow>> {
        let mut q = self.conn.prepare(&format!(
            "SELECT {COLS} FROM ticket_merges WHERE project_id = ?1 ORDER BY id DESC LIMIT 500"
        ))?;
        let rows = q.query_map(params![project], row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The attempt the tab `agent_id` is working on or worked on.
    pub(super) fn merge_of_agent(&self, agent_id: &str) -> Result<Option<MergeRow>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM ticket_merges WHERE agent_id = ?1"),
                params![agent_id],
                row,
            )
            .optional()?)
    }
}

/// True when the merger has had its attempts at `run`'s clashes.
fn spent(rows: &[MergeRow], run: i64, cfg: &BoardConfig) -> bool {
    let tried = rows
        .iter()
        .filter(|m| m.run_id == run && matches!(m.status.as_str(), FAILED | REJECTED))
        .count();
    tried >= cfg.merger_max_attempts as usize
}

/// Lines a resolved file must not have.
fn has_markers(bytes: &[u8]) -> bool {
    String::from_utf8_lossy(bytes)
        .lines()
        .any(|l| l.starts_with("<<<<<<< ") || l.starts_with(">>>>>>> "))
}

impl TicketEngine {
    /// Whether a clash of `kind` goes to the merger now, or waits.
    pub(super) fn merger_takes(
        &self,
        project: &str,
        ticket: &Ticket,
        run: i64,
        cfg: &BoardConfig,
        kind: ConflictWith,
    ) -> Result<bool> {
        let on = match cfg.merger_for {
            MergerFor::All => true,
            MergerFor::Committed => kind == ConflictWith::Base,
            MergerFor::Off => false,
        };
        if !on || ticket.parent_id.is_some() {
            return Ok(false);
        }
        let rows = self.with_db(|db| db.merges(project, ticket.id))?;
        Ok(!spent(&rows, run, cfg))
    }

    /// Whether the merger can settle these clashes with the checkout: text files
    /// it can edit and hmux can land, left alone for long enough.
    pub(super) fn ready_for_merger(
        &self,
        checkout: &Path,
        clashes: &[Clash],
        cfg: &BoardConfig,
    ) -> bool {
        if !cfg.combine_local_edits || clashes.iter().any(|c| c.why != ClashWhy::Overlap) {
            return false;
        }
        let quiet_ms = u64::from(cfg.merger_quiet_mins) * 60_000;
        let now = self.host().now_ms();
        clashes.iter().all(|c| {
            let changed = fs::metadata(checkout.join(&c.path))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64);
            quiet_ms == 0 || now.saturating_sub(changed) >= quiet_ms
        })
    }

    /// The merger's versions of files that still are as it found them, for a
    /// merge of `tip` into `base_tip`.
    pub(super) fn resolution(
        &self,
        project: &str,
        id: u32,
        base_tip: &str,
        tip: &str,
    ) -> Vec<Combined> {
        let rows = self
            .with_db(|db| db.merges(project, id))
            .unwrap_or_default();
        let Some(m) = rows.iter().rev().find(|m| {
            m.with == ConflictWith::LocalEdits
                && m.status == APPLIED
                && m.land_id.is_none()
                && m.work.base_tip == base_tip
                && m.work.tip == tip
        }) else {
            return Vec::new();
        };
        let read = |kind: &str, n: usize| fs::read(m.work.context.join(kind).join(n.to_string()));
        let files = m.paths.iter().enumerate().filter_map(|(n, path)| {
            Some(Combined {
                path: path.clone(),
                local: read("local", n).ok()?,
                result: read("result", n).ok()?,
            })
        });
        files.collect()
    }

    /// The merge landed the resolution: remember its journal, tell the sessions
    /// whose edits it changed, and drop the merger's folders.
    pub(super) fn resolution_landed(&self, project: &str, id: u32, land_id: &str) {
        let rows = self
            .with_db(|db| db.merges(project, id))
            .unwrap_or_default();
        let Some(mut m) = rows.into_iter().rev().find(|m| {
            m.with == ConflictWith::LocalEdits && m.status == APPLIED && m.land_id.is_none()
        }) else {
            return;
        };
        m.land_id = Some(land_id.to_string());
        if let Err(e) = self.with_db(|db| db.save_merge(&m)) {
            eventlog::log(format!("merger record {project}/T-{id}: {e:#}"));
        }
        let note = format!(
            "hmux merged ticket T-{id} into the files you edited ({}); they now hold both \
             changes, still uncommitted. Read them again before editing. The merger's report:\n{}",
            m.paths.join(", "),
            m.report
        );
        for s in self.host().sessions_that_edited(project, &m.paths) {
            self.host().note_agent(&s.agent_id, &note);
        }
        self.remove_merger_dirs(project, &m);
        self.sweep_merges(project);
    }

    /// Drop what is older than `merger_undo_days`: saved versions and merger
    /// folders.
    pub(super) fn sweep_merges(&self, project: &str) {
        let Ok((cfg, rows)) = self.with_db(|db| {
            Ok::<_, anyhow::Error>((config::load(db, project)?, db.project_merges(project)?))
        }) else {
            return;
        };
        let now = self.host().now_ms();
        let keep_ms = u64::from(cfg.merger_undo_days) * 24 * 60 * 60 * 1000;
        for m in rows {
            if m.ended_ms.is_some_and(|t| now > t + keep_ms) {
                let _ = fs::remove_dir_all(&m.work.context);
            }
        }
        if let Some(dir) = self.host().project_dir(project) {
            combine::sweep(&dir, now, cfg.merger_undo_days);
        }
    }

    /// Worker: set up the folder, write the context and start the merger's tab.
    pub(super) fn start_merger(
        &self,
        project: &str,
        id: u32,
        with: ConflictWith,
        paths: &[String],
    ) -> Result<()> {
        if let Err(e) = self.try_start_merger(project, id, with, paths) {
            eventlog::log(format!("merger start {project}/T-{id} failed: {e:#}"));
            self.merger_over(
                project,
                id,
                FAILED,
                &format!("The merger could not start: {e:#}"),
            );
        }
        Ok(())
    }

    fn try_start_merger(
        &self,
        project: &str,
        id: u32,
        with: ConflictWith,
        paths: &[String],
    ) -> Result<()> {
        let (ticket, run, rows) = self.with_db(|db| {
            let t = db
                .ticket(project, id)?
                .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
            Ok::<_, anyhow::Error>((t, db.active_run(project, id)?, db.merges(project, id)?))
        })?;
        let Some(run) = run.filter(|_| ticket.sub_status.as_deref() == Some(SUB_RESOLVING)) else {
            return Ok(());
        };
        let mut cfg = snapshot(&run).ok_or_else(|| anyhow!("run config snapshot unreadable"))?;
        cfg.take_live_merger(&self.with_db(|db| config::load(db, project))?);
        let repo = self
            .repo_of(project)
            .ok_or_else(|| anyhow!("needs a git repo"))?;
        let base = cfg
            .base_branch
            .clone()
            .ok_or_else(|| anyhow!("no base branch"))?;
        let base_tip = git::rev(&repo, &format!("refs/heads/{base}"))?;
        let tip = git::rev(&repo, &format!("refs/heads/{}", run.branch))?;
        let mut m = MergeRow {
            id: 0,
            project_id: project.to_string(),
            ticket_id: id,
            run_id: run.id,
            with,
            paths: paths.to_vec(),
            attempt: rows.iter().filter(|m| m.run_id == run.id).count() as u32 + 1,
            level: None,
            report: String::new(),
            status: WORKING.to_string(),
            land_id: None,
            agent_id: None,
            work: Work {
                base_tip: base_tip.clone(),
                tip: tip.clone(),
                ..Work::default()
            },
            created_ms: self.host().now_ms(),
            ended_ms: None,
        };
        m.id = self.with_db(|db| db.add_merge(&m))?;
        let root = run
            .worktree_path
            .parent()
            .ok_or_else(|| anyhow!("the worktree has no parent folder"))?;
        m.work.context = root.join(format!("t{id}-merge-{}-context", m.id));
        m.work.dir = match with {
            ConflictWith::Base => run.worktree_path.clone(),
            ConflictWith::LocalEdits => root.join(format!("t{id}-merge-{}", m.id)),
        };
        self.with_db(|db| db.save_merge(&m))?;
        fs::create_dir_all(&m.work.context)?;
        let message = format!("Merge branch '{base}' into {}", run.branch);
        match with {
            ConflictWith::Base => {
                match git::merge_into_worktree(&m.work.dir, &run.branch, &base, &message)? {
                    // Clean after all: nothing for an agent to do.
                    WorktreeMerge::Merged(_) => return self.merger_done(project, id, m, 1, None),
                    WorktreeMerge::Conflicts(c) => m.paths = c,
                    WorktreeMerge::Dirty(_) => {
                        return Err(anyhow!("{} has uncommitted changes", run.branch))
                    }
                    WorktreeMerge::WrongBranch(on) => {
                        return Err(anyhow!("the ticket's worktree is on {on}"))
                    }
                    WorktreeMerge::Locked(lock) => {
                        return Err(anyhow!("git is locked: {} exists", lock.display()))
                    }
                }
            }
            ConflictWith::LocalEdits => {
                let checkout = git::checked_out_at(&repo, &base)
                    .ok_or_else(|| anyhow!("{base} is not checked out"))?;
                let guard = repo_lock(&repo);
                let _one = lock(&guard);
                let style = cfg.merge_style;
                prepare_local(&repo, &checkout, &base, &tip, style, &m)?;
            }
        }
        self.with_db(|db| db.save_merge(&m))?;
        let editors = self.host().sessions_that_edited(project, &m.paths);
        self.write_context(&ticket, &run, &m, &repo, &editors)?;
        let name = format!("{} merger", ticket.label());
        let mut picks = cfg.clone();
        picks.merger_model = Some(
            cfg.merger_model
                .clone()
                .unwrap_or_else(|| cfg.advisor_model.clone()),
        );
        let agent =
            self.host()
                .create_merger_tab(project, &name, &m.work.dir, &picks, &run.agent_id)?;
        // Recorded before its first prompt, so `session/new` offers it the
        // `merge` tools and nothing else.
        m.agent_id = Some(agent.clone());
        self.with_db(|db| db.save_merge(&m))?;
        let mut askable = vec![run.agent_id.clone()];
        askable.extend(
            editors
                .iter()
                .filter(|s| !s.private)
                .map(|s| s.agent_id.clone()),
        );
        self.host().allow_asks(&agent, &askable);
        let v = vars(&ticket, Some(&run), &cfg, "", "");
        let text = format!(
            "{}\n\n{}",
            prompt::render(template(&cfg, "merger_prompt")?, &v).trim_end(),
            prompt::full_run_note(prompt::TestRunner::Merger(with), &cfg.check_command)
        );
        self.host().prompt(&agent, &text, &[])?;
        Ok(())
    }

    fn write_context(
        &self,
        ticket: &Ticket,
        run: &Run,
        m: &MergeRow,
        repo: &Path,
        editors: &[EditSession],
    ) -> Result<()> {
        let project = m.project_id.as_str();
        let dir = &m.work.context;
        let (events, earlier) = self.with_db(|db| {
            Ok::<_, anyhow::Error>((db.events(project, ticket.id)?, db.project_merges(project)?))
        })?;
        let mut about = format!(
            "# {}: {}\n\n{}\n\n## Acceptance\n\n{}\n",
            ticket.label(),
            ticket.title,
            ticket.description,
            ticket.acceptance
        );
        if !ticket.plan.is_empty() {
            about.push_str("\n## Plan\n\n");
            for s in &ticket.plan {
                let _ = writeln!(about, "- {}", s.title);
            }
        }
        about.push_str("\n## History\n\n");
        for e in events.iter().filter(|e| {
            matches!(
                e.kind.as_str(),
                "ask"
                    | "answered"
                    | "decided"
                    | "submit"
                    | "send_back"
                    | "review_pass"
                    | "review_send_back"
                    | "plan_change_applied"
            )
        }) {
            let mut said = e.payload.clone();
            if let Some(o) = said.as_object_mut() {
                o.remove("agent");
                o.remove("mark");
            }
            let _ = writeln!(about, "- {}: {said}", e.kind);
        }
        fs::write(dir.join("ticket.md"), about)?;
        if let Some(chat) = self.host().chat_copy(&run.agent_id) {
            fs::write(dir.join("ticket-chat.md"), chat)?;
        }

        let mut other = String::from("# The other side\n\n");
        let mut paths = vec!["--"];
        paths.extend(m.paths.iter().map(String::as_str));
        match m.with {
            ConflictWith::Base => {
                let range = format!("{}..{}", m.work.tip, m.work.base_tip);
                let mut args = vec!["log", "--format=## %h %s%n%n%b", range.as_str()];
                args.extend(&paths);
                other.push_str("Commits on the base branch that touch the clashing files:\n\n");
                other.push_str(&git::output(repo, &args)?);
            }
            ConflictWith::LocalEdits => {
                let base = run_base(run).unwrap_or_default();
                if let Some(checkout) = git::checked_out_at(repo, &base) {
                    let mut args = vec!["diff", "HEAD"];
                    args.extend(&paths);
                    other.push_str("Uncommitted edits in the checkout:\n\n```diff\n");
                    other.push_str(&git::output(&checkout, &args)?);
                    other.push_str("\n```\n");
                }
                for s in editors {
                    if s.private {
                        let _ = writeln!(other, "\nAt {} ms, {PRIVATE_EDIT}.", s.last_ms);
                    } else {
                        let _ = writeln!(
                            other,
                            "\n\"{}\" (id {}) last edited at {} ms.",
                            s.name, s.agent_id, s.last_ms
                        );
                    }
                }
            }
        }
        fs::write(dir.join("other-side.md"), other)?;
        for (n, s) in editors.iter().filter(|s| !s.private).enumerate() {
            if let Some(chat) = self.host().chat_copy(&s.agent_id) {
                fs::write(dir.join(format!("chat-{}.md", n + 1)), chat)?;
            }
        }

        let notes: String = earlier
            .iter()
            .filter(|p| p.ticket_id == ticket.id && p.run_id == run.id && p.status == REJECTED)
            .map(|p| format!("{}\n\n", p.report))
            .collect();
        if !notes.is_empty() {
            let head = "# The owner sent an earlier result back\n\n";
            fs::write(dir.join("owner-notes.md"), format!("{head}{notes}"))?;
        }

        let past: String = earlier
            .iter()
            .filter(|p| p.id != m.id && !p.report.is_empty())
            .filter(|p| p.paths.iter().any(|x| m.paths.contains(x)))
            .take(10)
            .map(|p| format!("## T-{} ({})\n\n{}\n\n", p.ticket_id, p.status, p.report))
            .collect();
        if !past.is_empty() {
            fs::write(dir.join("past-merges.md"), past)?;
        }
        Ok(())
    }

    /// The attempt `agent_id` is working on now.
    fn working_merge(&self, agent_id: &str) -> Result<MergeRow, String> {
        let found = self
            .with_db(|db| db.merge_of_agent(agent_id))
            .map_err(|e| {
                eventlog::log(format!("merge tool lookup {agent_id} failed: {e:#}"));
                "internal error".to_string()
            })?;
        found
            .filter(|m| m.status == WORKING)
            .ok_or_else(|| "This conflict is no longer yours; nothing was used.".to_string())
    }

    pub(super) fn merger_call(
        &self,
        agent_id: &str,
        tool: &str,
        args: &Value,
    ) -> Result<String, String> {
        let m = self.working_merge(agent_id)?;
        let text = |key: &str| args[key].as_str().unwrap_or("").trim().to_string();
        let (project, id) = (m.project_id.clone(), m.ticket_id);
        match tool {
            "merge_context" => {
                let mut files: Vec<PathBuf> = fs::read_dir(&m.work.context)
                    .map_err(|e| e.to_string())?
                    .flatten()
                    .map(|f| f.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "md"))
                    .collect();
                files.sort();
                let mut out = format!("Clashing files in {}:\n", m.work.dir.display());
                for p in &m.paths {
                    let _ = writeln!(out, "* {p}");
                }
                out.push_str("\nRead all of these:\n");
                for f in files {
                    let _ = writeln!(out, "- {}", f.display());
                }
                Ok(out)
            }
            "merge_give_up" => {
                let report = text("report");
                if report.is_empty() {
                    return Err("merge_give_up needs a report".into());
                }
                self.merger_over(&project, id, FAILED, &report);
                Ok("Recorded. You are done.".into())
            }
            "merge_resolved" => {
                let report = text("report");
                let level = args["level"].as_u64().filter(|l| (1..=10).contains(l));
                let (false, Some(level)) = (report.is_empty(), level) else {
                    return Err("merge_resolved needs a report and a level from 1 to 10".into());
                };
                self.merger_resolved(m, report, level as u32)
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    fn merger_resolved(
        &self,
        mut m: MergeRow,
        report: String,
        level: u32,
    ) -> Result<String, String> {
        let say = |e: anyhow::Error| format!("{e:#}");
        let (project, id) = (m.project_id.clone(), m.ticket_id);
        let marked: Vec<&str> = m
            .paths
            .iter()
            .filter(|p| fs::read(m.work.dir.join(p)).is_ok_and(|b| has_markers(&b)))
            .map(String::as_str)
            .collect();
        if !marked.is_empty() {
            return Err(format!(
                "Conflict markers are left in {}.",
                marked.join(", ")
            ));
        }
        m.report = report;
        m.level = Some(level);
        let asked = m.with;
        match asked {
            ConflictWith::Base => {
                let mut add = vec!["add", "-A", "--"];
                add.extend(m.paths.iter().map(String::as_str));
                git::output(&m.work.dir, &add).map_err(say)?;
                git::output(&m.work.dir, &["add", "-u"]).map_err(say)?;
                git::output(&m.work.dir, &["commit", "--no-edit", "--quiet"]).map_err(say)?;
                save_diffs(&m).map_err(say)?;
            }
            ConflictWith::LocalEdits => {
                let mut changed = Vec::new();
                for args in [
                    &["diff", "--name-only", "--no-renames", "HEAD"][..],
                    &["ls-files", "--others", "--exclude-standard"][..],
                ] {
                    changed.push(git::output(&m.work.dir, args).map_err(say)?);
                }
                let extra: Vec<&str> = changed
                    .iter()
                    .flat_map(|out| out.lines())
                    .filter(|p| !m.paths.iter().any(|x| x == p))
                    .collect();
                if !extra.is_empty() {
                    return Err(format!(
                        "Only the clashing files may change. Put these back: {}.",
                        extra.join(", ")
                    ));
                }
                if self.local_edits_moved(&m) {
                    self.merger_over(&project, id, SUPERSEDED, &m.report);
                    return Ok("The files changed while you worked, so this was not used. \
                               A new merger starts from the new version. You are done."
                        .into());
                }
                let results = m.work.context.join("result");
                fs::create_dir_all(&results).map_err(|e| e.to_string())?;
                for (n, path) in m.paths.iter().enumerate() {
                    fs::copy(m.work.dir.join(path), results.join(n.to_string()))
                        .map_err(|e| format!("{path}: {e}"))?;
                }
                save_diffs(&m).map_err(say)?;
            }
        }
        let run = self
            .with_db(|db| db.active_run(&project, id))
            .map_err(say)?
            .ok_or("This ticket is no longer being merged.")?;
        let mut cfg = snapshot(&run).unwrap_or_default();
        cfg.take_live_merger(&self.with_db(|db| config::load(db, &project)).map_err(say)?);
        let limit = cfg.clone().resolved().merger_limit();
        let show = cfg.merger_show_first && m.with == ConflictWith::LocalEdits;
        // The merger's scale is its own: 10 is work that can't be undone.
        if level > limit || level >= 10 || show {
            m.status = WAITING_OWNER.into();
            self.with_db(|db| db.save_merge(&m)).map_err(say)?;
            let why = if show {
                "you asked to see its result first".to_string()
            } else {
                format!("it rated it {level}, above {limit}")
            };
            let why = format!("The merger's result waits for you: {why}.\n{}", m.report);
            self.input(&project, id, Input::MergerHeld { why })
                .map_err(|e| e.to_string())?;
            return Ok("Recorded. The owner will look at it. You are done.".into());
        }
        self.merger_done(&project, id, m, level, None)
            .map_err(say)?;
        Ok("Recorded. hmux takes it from here. You are done.".into())
    }

    fn merger_done(
        &self,
        project: &str,
        id: u32,
        mut m: MergeRow,
        level: u32,
        owner: Option<String>,
    ) -> Result<()> {
        m.status = APPLIED.into();
        m.level = Some(level);
        m.ended_ms = Some(self.host().now_ms());
        self.with_db(|db| db.save_merge(&m))?;
        let with = m.with;
        if with == ConflictWith::Base {
            // What checks and review now look at is the merged branch.
            let tip = git::rev(&m.work.dir, "HEAD")?;
            self.with_db(|db| db.set_submitted_sha(m.run_id, &tip))?;
        }
        self.input(project, id, Input::MergerDone { with, owner })?;
        Ok(())
    }

    /// True when a clashing file in the checkout is no longer as the merger
    /// found it.
    fn local_edits_moved(&self, m: &MergeRow) -> bool {
        let Some(repo) = self.repo_of(&m.project_id) else {
            return true;
        };
        let run = self.with_db(|db| db.active_run(&m.project_id, m.ticket_id));
        let base = run.ok().flatten().as_ref().and_then(run_base);
        let Some(checkout) = base.and_then(|b| git::checked_out_at(&repo, &b)) else {
            return true;
        };
        m.paths.iter().enumerate().any(|(n, path)| {
            fs::read(checkout.join(path)).ok()
                != fs::read(m.work.context.join("local").join(n.to_string())).ok()
        })
    }

    /// End the working attempt without a resolution and hand the ticket back
    /// to the merge, which tries the merger again or waits.
    pub(super) fn merger_over(&self, project: &str, id: u32, status: &str, report: &str) {
        let done = (|| -> Result<()> {
            let (rows, run) = self.with_db(|db| {
                Ok::<_, anyhow::Error>((db.merges(project, id)?, db.active_run(project, id)?))
            })?;
            let working = rows.into_iter().rev().find(|m| m.status == WORKING);
            if let Some(mut m) = working {
                m.status = status.into();
                m.report = report.to_string();
                m.ended_ms = Some(self.host().now_ms());
                self.with_db(|db| db.save_merge(&m))?;
                if m.with == ConflictWith::Base {
                    // Leave the branch as it was.
                    let _ = git::output(&m.work.dir, &["merge", "--abort"]);
                }
                self.remove_merger_dirs(project, &m);
            }
            let mut alert = None;
            if let Some(run) = run {
                let mut cfg = snapshot(&run).unwrap_or_default();
                cfg.take_live_merger(&self.with_db(|db| config::load(db, project))?);
                let rows = self.with_db(|db| db.merges(project, id))?;
                if status == FAILED && spent(&rows, run.id, &cfg) {
                    alert = Some(format!("The merger could not settle it.\n{report}"));
                }
            }
            let owner = None;
            self.input(project, id, Input::MergerFailed { alert, owner })?;
            Ok(())
        })();
        if let Err(e) = done {
            eventlog::log(format!("merger end {project}/T-{id}: {e:#}"));
        }
    }

    /// Remove the merger's own worktree. Its context folder holds what the
    /// ticket shows, so it goes later (`sweep_merges`).
    fn remove_merger_dirs(&self, project: &str, m: &MergeRow) {
        if m.with == ConflictWith::LocalEdits {
            if let Some(repo) = self.repo_of(project) {
                let dir = m.work.dir.to_string_lossy();
                let _ = git::output(&repo, &["worktree", "remove", "--force", &dir]);
            }
        }
    }

    /// The ticket's newest merger result, as its page shows it.
    pub fn merge_view(&self, project: &str, id: u32) -> Result<Option<MergeView>> {
        let (rows, ticket) = self.with_db(|db| {
            Ok::<_, anyhow::Error>((db.merges(project, id)?, db.ticket(project, id)?))
        })?;
        let Some(m) = rows
            .into_iter()
            .rev()
            .find(|m| matches!(m.status.as_str(), WAITING_OWNER | APPLIED | UNDONE))
        else {
            return Ok(None);
        };
        let waiting = m.status == WAITING_OWNER
            && ticket.is_some_and(|t| t.sub_status.as_deref() == Some(SUB_APPLY));
        let can_undo = m.status == APPLIED
            && m.land_id.as_deref().is_some_and(|land| {
                self.host()
                    .project_dir(project)
                    .is_some_and(|d| combine::can_undo(&d, land))
            });
        let files = m.paths.iter().enumerate().map(|(n, path)| MergeFile {
            path: path.clone(),
            diff: fs::read_to_string(m.work.context.join("diff").join(n.to_string()))
                .unwrap_or_default(),
        });
        Ok(Some(MergeView {
            id: m.id,
            with: m.with,
            status: m.status.clone(),
            level: m.level,
            report: m.report.clone(),
            files: files.collect(),
            waiting,
            can_undo,
            ended_ms: m.ended_ms,
        }))
    }

    /// The result waiting for the owner on ticket `id`.
    fn waiting_merge(&self, project: &str, id: u32) -> Result<MergeRow> {
        let (rows, ticket) = self.with_db(|db| {
            Ok::<_, anyhow::Error>((db.merges(project, id)?, db.ticket(project, id)?))
        })?;
        rows.into_iter()
            .next_back()
            .filter(|m| m.status == WAITING_OWNER)
            .filter(|_| ticket.is_some_and(|t| t.sub_status.as_deref() == Some(SUB_APPLY)))
            .ok_or_else(|| anyhow!("Nothing is waiting to be applied."))
    }

    /// Apply the result the owner was shown. If the files changed since, it is
    /// not used: a new merger starts from the new version.
    pub fn merge_accept(&self, project: &str, id: u32) -> Result<()> {
        let mut m = self.waiting_merge(project, id)?;
        if m.with == ConflictWith::LocalEdits && self.local_edits_moved(&m) {
            m.status = SUPERSEDED.into();
            m.ended_ms = Some(self.host().now_ms());
            self.with_db(|db| db.save_merge(&m))?;
            self.remove_merger_dirs(project, &m);
            let owner = Some("applied it after the files changed: settling it again".into());
            self.input(project, id, Input::MergerFailed { alert: None, owner })?;
            return Ok(());
        }
        let level = m.level.unwrap_or(10);
        let owner = Some("applied the merger's result".into());
        self.merger_done(project, id, m, level, owner)
    }

    /// Refuse the result; the next merger gets `notes`. Counts as an attempt.
    pub fn merge_send_back(&self, project: &str, id: u32, notes: &str) -> Result<()> {
        let mut m = self.waiting_merge(project, id)?;
        if notes.trim().is_empty() {
            return Err(anyhow!("Say what to change."));
        }
        if m.with == ConflictWith::Base {
            // The merger committed on the ticket's branch: take that back.
            if git::is_dirty(&m.work.dir) {
                return Err(anyhow!("the ticket's worktree has uncommitted changes"));
            }
            git::output(&m.work.dir, &["reset", "--hard", "--quiet", &m.work.tip])?;
        }
        m.status = REJECTED.into();
        m.report = format!("{}\n\nThe owner sent it back: {}", m.report, notes.trim());
        m.ended_ms = Some(self.host().now_ms());
        self.with_db(|db| db.save_merge(&m))?;
        self.remove_merger_dirs(project, &m);
        let run = self
            .with_db(|db| db.active_run(project, id))?
            .ok_or_else(|| anyhow!("T-{id} has no run"))?;
        let mut cfg = snapshot(&run).unwrap_or_default();
        cfg.take_live_merger(&self.with_db(|db| config::load(db, project))?);
        let rows = self.with_db(|db| db.merges(project, id))?;
        let alert = spent(&rows, run.id, &cfg)
            .then(|| "The merger has no attempts left. Settle it yourself.".to_string());
        let owner = Some(format!("sent back: {}", notes.trim()));
        self.input(project, id, Input::MergerFailed { alert, owner })?;
        Ok(())
    }

    /// Put the owner's versions from before a landed result back.
    pub fn merge_undo(&self, project: &str, merge_id: i64) -> Result<()> {
        let rows = self.with_db(|db| db.project_merges(project))?;
        let mut m = rows
            .into_iter()
            .find(|m| m.id == merge_id && m.status == APPLIED)
            .ok_or_else(|| anyhow!("Nothing to undo."))?;
        let land = m
            .land_id
            .clone()
            .ok_or_else(|| anyhow!("Nothing to undo."))?;
        let dir = self
            .host()
            .project_dir(project)
            .ok_or_else(|| anyhow!("needs a git repo"))?;
        combine::undo(&dir, &land).map_err(|e| anyhow!("{e}"))?;
        m.status = UNDONE.into();
        self.with_db(|db| {
            db.save_merge(&m)?;
            db.add_event(
                project,
                m.ticket_id,
                "merger_undone",
                &serde_json::json!({ "paths": m.paths }),
                self.host().now_ms(),
            )
        })?;
        self.host().board_changed(project);
        Ok(())
    }

    /// Take the merger's tab down (on a worker: the caller may be its own tool
    /// call).
    pub(super) fn stop_merger(&self, project: &str, id: u32) {
        let rows = self
            .with_db(|db| db.merges(project, id))
            .unwrap_or_default();
        let Some(agent) = rows.last().and_then(|m| m.agent_id.clone()) else {
            return;
        };
        lock(&self.inner.perms).1.remove(&agent);
        let spawned = self.spawn_worker(project, id, move |eng| {
            eng.host().archive_tab(&agent);
            Ok(())
        });
        if let Err(e) = spawned {
            eventlog::log(format!("stop merger {project}/T-{id} failed: {e:#}"));
        }
    }

    /// An event from a merger's tab (any other agent is ignored).
    pub(super) fn on_merger_event(&self, agent_id: &str, ev: AgentEvent) {
        let Ok(m) = self.working_merge(agent_id) else {
            return;
        };
        let error = match ev {
            AgentEvent::PermissionOpened | AgentEvent::PermissionClosed => return,
            AgentEvent::WorkLost => {
                return self.tell_lost(agent_id, "Finish resolving the conflict and report it.")
            }
            AgentEvent::TurnEnded => "The merger finished without a result.".to_string(),
            AgentEvent::OwnerStopped => "The merger was stopped.".to_string(),
            AgentEvent::Exited { error } => {
                error.unwrap_or_else(|| "The merger's tab exited.".to_string())
            }
        };
        self.merger_over(&m.project_id, m.ticket_id, FAILED, &error);
    }

    /// Restart: a ticket left resolving has no running merger unless its tab is
    /// still connected.
    pub(super) fn reconcile_resolving(&self, project: &str, id: u32) {
        let rows = self
            .with_db(|db| db.merges(project, id))
            .unwrap_or_default();
        let agent = rows
            .iter()
            .rev()
            .find(|m| m.status == WORKING)
            .and_then(|m| m.agent_id.as_deref());
        let live = agent.is_some_and(|a| {
            let h = self.host();
            h.tab_alive(a) || (h.recovering() && h.resume(a))
        });
        if !live {
            self.merger_over(project, id, SUPERSEDED, "hmux restarted while merging");
        }
    }
}

/// Each clashing file's change, saved for the ticket to show: your version (or
/// the ticket's) against the merger's.
fn save_diffs(m: &MergeRow) -> Result<()> {
    let out = m.work.context.join("diff");
    fs::create_dir_all(&out)?;
    for (n, path) in m.paths.iter().enumerate() {
        let diff = match m.with {
            ConflictWith::Base => {
                git::output(&m.work.dir, &["diff", &m.work.tip, "HEAD", "--", path])?
            }
            ConflictWith::LocalEdits => {
                let side = |kind: &str| m.work.context.join(kind).join(n.to_string());
                // Exit 1 only says they differ.
                let o = std::process::Command::new("git")
                    .args(["diff", "--no-index", "--"])
                    .arg(side("local"))
                    .arg(side("result"))
                    .output()?;
                String::from_utf8_lossy(&o.stdout).into_owned()
            }
        };
        let hunks = diff.find("@@").map_or("", |at| &diff[at..]);
        fs::write(out.join(n.to_string()), hunks)?;
    }
    Ok(())
}

fn run_base(run: &Run) -> Option<String> {
    snapshot(run)?.base_branch
}

/// A detached worktree of the merge commit, with the clashing files holding
/// both sides between conflict markers, and the versions they started from.
fn prepare_local(
    repo: &Path,
    checkout: &Path,
    base: &str,
    tip: &str,
    style: MergeStyle,
    m: &MergeRow,
) -> Result<()> {
    let old = &m.work.base_tip;
    let message = "hmux merger workspace";
    let new = git::build_merge_commit(repo, base, old, tip, style, message)
        .map_err(|e| anyhow!("{e}"))?;
    let dir = m.work.dir.to_string_lossy();
    git::output(
        repo,
        &["worktree", "add", "--quiet", "--detach", &dir, &new],
    )?;
    let locals = m.work.context.join("local");
    fs::create_dir_all(&locals)?;
    let sides = m.work.context.join("sides");
    fs::create_dir_all(&sides)?;
    for (n, path) in m.paths.iter().enumerate() {
        let local = fs::read(checkout.join(path))?;
        fs::write(locals.join(n.to_string()), &local)?;
        fs::write(
            m.work.dir.join(path),
            combine::marked(checkout, old, &new, path, &local, &sides)?,
        )?;
    }
    fs::remove_dir_all(&sides)?;
    Ok(())
}
