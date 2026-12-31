//! SQLite store for the ticket board. Lives in `Paths.data_dir/hmux.db`.
//! Every state change goes through [`Db::transition`]: one transaction that
//! also appends `ticket_events` rows.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::Serialize;
use serde_json::Value;

use super::autoplan::{AutoPlan, Phase};
#[cfg(test)]
use super::autoplan::{PlanChoice, PlanQuestion};
use super::proof::{Criterion, ProofReport};
use super::proof_replay::Submission;
use super::trigger::{Fired, Trigger, TriggerInput};
use super::{
    CheckRecord, CreatedBy, EventRow, ModelPick, NewTicket, PlanChange, PlanStep, Run, Ticket,
    TicketKind, TicketState, Wait,
};
use crate::eventlog;

/// Ordered, forward-only. Index + 1 is the schema version.
const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE tickets (
    project_id     TEXT NOT NULL,
    id             INTEGER NOT NULL,
    title          TEXT NOT NULL,
    description    TEXT NOT NULL,
    acceptance     TEXT NOT NULL,
    state          TEXT NOT NULL,
    sub_status     TEXT,
    position       INTEGER NOT NULL,
    blocked_reason TEXT,
    created_by     TEXT NOT NULL,
    proposed       INTEGER NOT NULL,
    progress       TEXT,
    behind_base    INTEGER NOT NULL,
    created_ms     INTEGER NOT NULL,
    updated_ms     INTEGER NOT NULL,
    PRIMARY KEY (project_id, id)
);
CREATE TABLE ticket_counters (
    project_id TEXT PRIMARY KEY,
    next_id    INTEGER NOT NULL
);
CREATE TABLE ticket_runs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id    TEXT NOT NULL,
    ticket_id     INTEGER NOT NULL,
    agent_id      TEXT NOT NULL,
    branch        TEXT NOT NULL,
    worktree_path TEXT NOT NULL,
    base_sha      TEXT NOT NULL,
    config_json   TEXT NOT NULL,
    started_ms    INTEGER NOT NULL,
    ended_ms      INTEGER,
    outcome       TEXT,
    nudges        INTEGER NOT NULL,
    check_failures INTEGER NOT NULL,
    created_count INTEGER NOT NULL,
    reviewed_sha  TEXT
);
CREATE INDEX ticket_runs_ticket ON ticket_runs(project_id, ticket_id);
CREATE INDEX ticket_runs_agent ON ticket_runs(agent_id);
CREATE TABLE ticket_checks (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id      INTEGER NOT NULL,
    command     TEXT NOT NULL,
    exit_code   INTEGER,
    timed_out   INTEGER NOT NULL,
    output_tail TEXT NOT NULL,
    started_ms  INTEGER NOT NULL,
    ended_ms    INTEGER NOT NULL
);
CREATE INDEX ticket_checks_run ON ticket_checks(run_id);
CREATE TABLE ticket_events (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id   TEXT NOT NULL,
    ticket_id    INTEGER NOT NULL,
    run_id       INTEGER,
    ms           INTEGER NOT NULL,
    kind         TEXT NOT NULL,
    payload_json TEXT NOT NULL
);
CREATE INDEX ticket_events_ticket ON ticket_events(project_id, ticket_id);
CREATE TABLE board_config (
    project_id TEXT PRIMARY KEY,
    json       TEXT NOT NULL,
    updated_ms INTEGER NOT NULL
);
"#,
    r#"
ALTER TABLE tickets ADD COLUMN screenshots TEXT NOT NULL DEFAULT '[]';
"#,
    r#"
ALTER TABLE tickets ADD COLUMN base_conflicts TEXT NOT NULL DEFAULT '[]';
"#,
    r#"
ALTER TABLE tickets ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
"#,
    r#"
ALTER TABLE tickets ADD COLUMN starts_after INTEGER;
"#,
    r#"
ALTER TABLE ticket_runs ADD COLUMN review_rounds INTEGER NOT NULL DEFAULT 0;
ALTER TABLE ticket_runs ADD COLUMN review_agent_id TEXT;
ALTER TABLE ticket_runs ADD COLUMN review_raised INTEGER NOT NULL DEFAULT 0;
"#,
    r#"
ALTER TABLE tickets ADD COLUMN rebase_status TEXT;
ALTER TABLE tickets ADD COLUMN rebase_at INTEGER;
"#,
    r#"
ALTER TABLE tickets ADD COLUMN kind TEXT NOT NULL DEFAULT 'task';
ALTER TABLE tickets ADD COLUMN parent_id INTEGER;
ALTER TABLE ticket_runs ADD COLUMN conflict_attempts INTEGER NOT NULL DEFAULT 0;
"#,
    r#"
ALTER TABLE tickets ADD COLUMN sub_no INTEGER;
UPDATE tickets SET sub_no = (
    SELECT COUNT(*) FROM tickets s
    WHERE s.project_id = tickets.project_id AND s.parent_id = tickets.parent_id
      AND s.id <= tickets.id
) WHERE parent_id IS NOT NULL;
CREATE TABLE subtask_counters (
    project_id TEXT NOT NULL,
    parent_id  INTEGER NOT NULL,
    next_no    INTEGER NOT NULL,
    PRIMARY KEY (project_id, parent_id)
);
INSERT INTO subtask_counters (project_id, parent_id, next_no)
    SELECT project_id, parent_id, MAX(sub_no) + 1 FROM tickets
    WHERE parent_id IS NOT NULL GROUP BY project_id, parent_id;
"#,
    r#"
CREATE TABLE ticket_plans (
    project_id TEXT NOT NULL,
    ticket_id  INTEGER NOT NULL,
    agent_id   TEXT NOT NULL,
    PRIMARY KEY (project_id, ticket_id)
);
CREATE INDEX ticket_plans_agent ON ticket_plans (agent_id);
"#,
    r#"
ALTER TABLE tickets ADD COLUMN design TEXT NOT NULL DEFAULT '';
ALTER TABLE tickets ADD COLUMN plan TEXT NOT NULL DEFAULT '[]';
ALTER TABLE tickets ADD COLUMN plan_approved_ms INTEGER;
ALTER TABLE tickets ADD COLUMN plan_change TEXT;
"#,
    r#"
ALTER TABLE ticket_runs ADD COLUMN submitted_sha TEXT;
"#,
    r#"
CREATE TABLE triggers (
    id INTEGER PRIMARY KEY AUTOINCREMENT, project_id TEXT NOT NULL, name TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'schedule', spec TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '', acceptance TEXT NOT NULL DEFAULT '',
    enabled INTEGER NOT NULL DEFAULT 1, next_run_ms INTEGER,
    last_ticket_id INTEGER, last_ms INTEGER, skipped_ms INTEGER
);
CREATE INDEX triggers_project ON triggers (project_id);
"#,
    r#"
ALTER TABLE tickets ADD COLUMN merge_sha TEXT;
"#,
    r#"
ALTER TABLE tickets ADD COLUMN merge_in TEXT;
"#,
    r#"
CREATE TABLE ticket_stops (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id TEXT NOT NULL,
    ticket_id  INTEGER NOT NULL,
    title      TEXT NOT NULL,
    run_id     INTEGER,
    kind       TEXT NOT NULL,
    level      INTEGER,
    reason     TEXT NOT NULL,
    tries      INTEGER NOT NULL,
    agent_id   TEXT,
    chat_mark  TEXT,
    opened_ms  INTEGER NOT NULL,
    closed_ms  INTEGER,
    ended_by   TEXT,
    outcome    TEXT
);
CREATE INDEX ticket_stops_ticket ON ticket_stops(project_id, ticket_id);
"#,
    "CREATE TABLE ticket_merges (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        project_id TEXT NOT NULL,
        ticket_id INTEGER NOT NULL,
        run_id INTEGER NOT NULL,
        with_kind TEXT NOT NULL,
        paths TEXT NOT NULL,
        attempt INTEGER NOT NULL,
        level INTEGER,
        report TEXT NOT NULL,
        status TEXT NOT NULL,
        land_id TEXT,
        agent_id TEXT,
        work TEXT NOT NULL,
        created_ms INTEGER NOT NULL,
        ended_ms INTEGER
    );
    CREATE INDEX ticket_merges_ticket ON ticket_merges (project_id, ticket_id);",
    "ALTER TABLE ticket_runs ADD COLUMN recoveries TEXT NOT NULL DEFAULT '{}';",
    "ALTER TABLE ticket_runs ADD COLUMN level_scale INTEGER NOT NULL DEFAULT 10;",
    "CREATE TABLE ticket_autoplans (
        project_id     TEXT NOT NULL,
        ticket_id      INTEGER NOT NULL,
        phase          TEXT NOT NULL,
        attempts       INTEGER NOT NULL DEFAULT 0,
        chat           TEXT,
        question       TEXT,
        checker        TEXT,
        checks         INTEGER NOT NULL DEFAULT 0,
        check_failures INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (project_id, ticket_id)
    );",
    "ALTER TABLE ticket_autoplans ADD COLUMN asks TEXT NOT NULL DEFAULT '[]';",
    "ALTER TABLE ticket_runs ADD COLUMN proof_agent_id TEXT;
    ALTER TABLE ticket_runs ADD COLUMN proof_rounds INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE ticket_runs ADD COLUMN proved_sha TEXT;
    CREATE TABLE ticket_proofs (
        id INTEGER PRIMARY KEY,
        project_id TEXT NOT NULL,
        ticket_id INTEGER NOT NULL,
        run_id INTEGER NOT NULL,
        title TEXT NOT NULL,
        sha TEXT NOT NULL,
        base_sha TEXT NOT NULL,
        dir TEXT NOT NULL,
        outcome TEXT NOT NULL,
        report TEXT NOT NULL,
        submission TEXT NOT NULL,
        started_ms INTEGER NOT NULL,
        ended_ms INTEGER NOT NULL
    );
    CREATE INDEX ticket_proofs_ticket ON ticket_proofs (project_id, ticket_id);",
    "ALTER TABLE ticket_runs ADD COLUMN checked_sha TEXT;",
    "ALTER TABLE tickets ADD COLUMN model_pick TEXT;",
    "ALTER TABLE ticket_runs ADD COLUMN diff_sha TEXT;
    ALTER TABLE ticket_runs ADD COLUMN diff_stat TEXT;",
    // Tickets moving between a linked pair: one row per move and direction.
    r#"
CREATE TABLE ticket_moves (
    project_id TEXT NOT NULL,
    key        TEXT NOT NULL,
    dir        TEXT NOT NULL,
    status     TEXT NOT NULL,
    machine    TEXT NOT NULL,
    ticket_id  INTEGER,
    updated_ms INTEGER NOT NULL,
    PRIMARY KEY (project_id, key, dir)
);
"#,
    // "Start after" holds a list. `starts_after` is no longer read.
    r#"
ALTER TABLE tickets ADD COLUMN waits TEXT NOT NULL DEFAULT '[]';
UPDATE tickets SET waits = '[{"ticket":' || starts_after || '}]' WHERE starts_after IS NOT NULL;
"#,
    // When the progress line was set, so a later commit can take its place.
    r#"
ALTER TABLE tickets ADD COLUMN progress_ms INTEGER;
ALTER TABLE tickets ADD COLUMN progress_tip TEXT;
ALTER TABLE tickets ADD COLUMN progress_commit TEXT;
UPDATE tickets SET progress_ms = (
    SELECT MAX(e.ms) FROM ticket_events e
    WHERE e.project_id = tickets.project_id AND e.ticket_id = tickets.id
      AND e.kind IN ('progress', 'step_done')
) WHERE progress IS NOT NULL;
"#,
];

const AUTO_PLAN_COLS: &str =
    "phase, attempts, chat, question, checker, checks, check_failures, asks";

fn auto_plan_row(r: &rusqlite::Row) -> rusqlite::Result<AutoPlan> {
    Ok(AutoPlan {
        phase: Phase::parse(&r.get::<_, String>(0)?),
        attempts: r.get(1)?,
        chat: r.get(2)?,
        question: r.get(3)?,
        checker: r.get(4)?,
        checks: r.get(5)?,
        check_failures: r.get(6)?,
        asks: serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default(),
    })
}

fn write_auto_plan(conn: &Connection, project: &str, id: u32, a: &AutoPlan) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT OR REPLACE INTO ticket_autoplans (project_id, ticket_id, {AUTO_PLAN_COLS}) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
        ),
        params![
            project,
            id,
            a.phase.as_str(),
            a.attempts,
            a.chat,
            a.question,
            a.checker,
            a.checks,
            a.check_failures,
            serde_json::to_string(&a.asks)?
        ],
    )?;
    Ok(())
}

/// A move of a ticket to (`out`) or from (`in`) `machine`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveRow {
    pub key: String,
    /// `out` or `in`.
    pub dir: String,
    /// `held`, then `moved` or `kept` for out, `settled` or `refused` for in.
    pub status: String,
    pub machine: String,
    pub ticket_id: Option<u32>,
}

/// One ticket of a move, to create here. `new.parent_id`, `new.starts_after`
/// and the plan's `sub` hold the ids it had there.
#[derive(Debug, Clone)]
pub struct MovedRow {
    pub old_id: u32,
    pub new: NewTicket,
    pub design: String,
    pub plan: Vec<PlanStep>,
    pub plan_approved_ms: Option<u64>,
    pub model_pick: Option<ModelPick>,
    pub phase: Option<Phase>,
    /// It lost the ticket it started after: it waits as a draft.
    pub park: bool,
}

const MOVE_COLS: &str = "key, dir, status, machine, ticket_id";

fn row_move(r: &Row) -> rusqlite::Result<MoveRow> {
    Ok(MoveRow {
        key: r.get(0)?,
        dir: r.get(1)?,
        status: r.get(2)?,
        machine: r.get(3)?,
        ticket_id: r.get(4)?,
    })
}

fn load_move(conn: &Connection, project: &str, key: &str, dir: &str) -> Result<Option<MoveRow>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {MOVE_COLS} FROM ticket_moves \
                 WHERE project_id = ?1 AND key = ?2 AND dir = ?3"
            ),
            params![project, key, dir],
            row_move,
        )
        .optional()?)
}

fn write_move(conn: &Connection, project: &str, row: &MoveRow, now_ms: u64) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO ticket_moves \
         (project_id, key, dir, status, machine, ticket_id, updated_ms) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            project,
            row.key,
            row.dir,
            row.status,
            row.machine,
            row.ticket_id,
            now_ms
        ],
    )?;
    Ok(())
}

/// `board_config.project_id` value for the global defaults row.
const GLOBAL_CONFIG_KEY: &str = "";

const TICKET_COLS: &str = "project_id, id, title, description, acceptance, state, sub_status, \
     position, blocked_reason, created_by, proposed, progress, behind_base, created_ms, updated_ms, screenshots, \
     base_conflicts, waits, rebase_status, rebase_at, kind, parent_id, sub_no, design, plan, plan_approved_ms, plan_change, merge_sha, merge_in, model_pick, progress_ms, progress_tip, progress_commit";

const RUN_COLS: &str = "id, ticket_id, project_id, agent_id, branch, worktree_path, base_sha, \
     config_json, started_ms, ended_ms, outcome, nudges, check_failures, created_count, \
     reviewed_sha, review_rounds, review_agent_id, review_raised, conflict_attempts, submitted_sha, recoveries, level_scale, \
     proof_agent_id, proof_rounds, proved_sha";

const TRIGGER_COLS: &str = "id, project_id, name, spec, description, acceptance, enabled, \
     next_run_ms, last_ticket_id, last_ms, skipped_ms";

const PROOF_COLS: &str = "id, project_id, ticket_id, run_id, title, sha, base_sha, dir, \
     report, submission, started_ms, ended_ms";

/// A Proof run to store.
#[derive(Debug, Clone)]
pub struct NewProof {
    pub project_id: String,
    pub ticket_id: u32,
    pub run_id: i64,
    /// The ticket's title then, for a list that outlives the ticket.
    pub title: String,
    pub sha: String,
    pub base_sha: String,
    /// The run's folder, holding its pictures.
    pub dir: PathBuf,
    pub report: ProofReport,
    pub submission: Submission,
    pub started_ms: u64,
    pub ended_ms: u64,
}

#[derive(Debug, Clone)]
pub struct ProofRow {
    pub id: i64,
    pub project_id: String,
    pub ticket_id: u32,
    pub run_id: i64,
    pub title: String,
    pub sha: String,
    pub base_sha: String,
    pub dir: PathBuf,
    pub report: ProofReport,
    pub submission: Submission,
    pub started_ms: u64,
    pub ended_ms: u64,
}

fn row_proof(r: &Row) -> rusqlite::Result<ProofRow> {
    let report: String = r.get(8)?;
    let submission: String = r.get(9)?;
    let dir: String = r.get(7)?;
    Ok(ProofRow {
        id: r.get(0)?,
        project_id: r.get(1)?,
        ticket_id: r.get(2)?,
        run_id: r.get(3)?,
        title: r.get(4)?,
        sha: r.get(5)?,
        base_sha: r.get(6)?,
        dir: PathBuf::from(dir),
        report: serde_json::from_str(&report).map_err(|_| bad("report", &report))?,
        submission: serde_json::from_str(&submission)
            .map_err(|_| bad("submission", &submission))?,
        started_ms: r.get(10)?,
        ended_ms: r.get(11)?,
    })
}

pub struct Db {
    pub(super) conn: Connection,
    /// Unreadable schedule rows already logged.
    bad_triggers: RefCell<HashSet<u32>>,
}

fn bad(col: &str, v: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        format!("bad {col}: {v}").into(),
    )
}

fn row_ticket(r: &Row) -> rusqlite::Result<Ticket> {
    let state: String = r.get(5)?;
    let created_by: String = r.get(9)?;
    let shots: String = r.get(15)?;
    let conflicts: String = r.get(16)?;
    let kind: String = r.get(20)?;
    let plan: String = r.get(24)?;
    let plan_change: Option<String> = r.get(26)?;
    let waits: String = r.get(17)?;
    Ok(Ticket {
        project_id: r.get(0)?,
        id: r.get(1)?,
        title: r.get(2)?,
        description: r.get(3)?,
        acceptance: r.get(4)?,
        state: TicketState::parse(&state).ok_or_else(|| bad("state", &state))?,
        sub_status: r.get(6)?,
        position: r.get(7)?,
        blocked_reason: r.get(8)?,
        created_by: CreatedBy::from_db(&created_by),
        proposed: r.get(10)?,
        progress: r.get(11)?,
        progress_ms: r.get(30)?,
        progress_tip: r.get(31)?,
        progress_commit: r.get(32)?,
        behind_base: r.get(12)?,
        created_ms: r.get(13)?,
        updated_ms: r.get(14)?,
        screenshots: serde_json::from_str(&shots).map_err(|_| bad("screenshots", &shots))?,
        base_conflicts: serde_json::from_str(&conflicts)
            .map_err(|_| bad("base_conflicts", &conflicts))?,
        starts_after: serde_json::from_str(&waits).map_err(|_| bad("waits", &waits))?,
        rebase_status: r.get(18)?,
        rebase_at: r.get(19)?,
        kind: TicketKind::parse(&kind).ok_or_else(|| bad("kind", &kind))?,
        parent_id: r.get(21)?,
        sub_no: r.get(22)?,
        design: r.get(23)?,
        plan: serde_json::from_str(&plan).map_err(|_| bad("plan", &plan))?,
        plan_approved_ms: r.get(25)?,
        plan_change: plan_change
            .map(|c| serde_json::from_str(&c).map_err(|_| bad("plan_change", &c)))
            .transpose()?,
        merge_sha: r.get(27)?,
        merge_in: r.get(28)?,
        // A pick this version can't read is no pick.
        model_pick: r
            .get::<_, Option<String>>(29)?
            .and_then(|p| serde_json::from_str(&p).ok()),
    })
}

fn row_run(r: &Row) -> rusqlite::Result<Run> {
    let wt: String = r.get(5)?;
    Ok(Run {
        id: r.get(0)?,
        ticket_id: r.get(1)?,
        project_id: r.get(2)?,
        agent_id: r.get(3)?,
        branch: r.get(4)?,
        worktree_path: PathBuf::from(wt),
        base_sha: r.get(6)?,
        config_json: r.get(7)?,
        started_ms: r.get(8)?,
        ended_ms: r.get(9)?,
        outcome: r.get(10)?,
        nudges: r.get(11)?,
        check_failures: r.get(12)?,
        created_count: r.get(13)?,
        reviewed_sha: r.get(14)?,
        review_rounds: r.get(15)?,
        review_agent_id: r.get(16)?,
        review_raised: r.get(17)?,
        conflict_attempts: r.get(18)?,
        submitted_sha: r.get(19)?,
        recoveries: serde_json::from_str(&r.get::<_, String>(20)?).unwrap_or_default(),
        level_scale: r.get(21)?,
        proof_agent_id: r.get(22)?,
        proof_rounds: r.get(23)?,
        proved_sha: r.get(24)?,
    })
}

fn update_run_row(conn: &Connection, run: &Run) -> Result<()> {
    let n = conn.execute(
        "UPDATE ticket_runs SET agent_id = ?2, branch = ?3, worktree_path = ?4, \
         base_sha = ?5, config_json = ?6, started_ms = ?7, ended_ms = ?8, outcome = ?9, \
         nudges = ?10, check_failures = ?11, created_count = ?12, reviewed_sha = ?13, \
         review_rounds = ?14, review_agent_id = ?15, review_raised = ?16, \
         conflict_attempts = ?17, submitted_sha = ?18, recoveries = ?19, \
         level_scale = ?20, proof_agent_id = ?21, proof_rounds = ?22, proved_sha = ?23 \
         WHERE id = ?1",
        params![
            run.id,
            run.agent_id,
            run.branch,
            run.worktree_path.to_string_lossy(),
            run.base_sha,
            run.config_json,
            run.started_ms,
            run.ended_ms,
            run.outcome,
            run.nudges,
            run.check_failures,
            run.created_count,
            run.reviewed_sha,
            run.review_rounds,
            run.review_agent_id,
            run.review_raised,
            run.conflict_attempts,
            run.submitted_sha,
            serde_json::to_string(&run.recoveries)?,
            run.level_scale,
            run.proof_agent_id,
            run.proof_rounds,
            run.proved_sha
        ],
    )?;
    if n == 0 {
        bail!("no run {}", run.id);
    }
    Ok(())
}

fn load_ticket(conn: &Connection, project: &str, id: u32) -> Result<Option<Ticket>> {
    Ok(conn
        .query_row(
            &format!("SELECT {TICKET_COLS} FROM tickets WHERE project_id = ?1 AND id = ?2"),
            params![project, id],
            row_ticket,
        )
        .optional()?)
}

fn insert_event(
    conn: &Connection,
    project: &str,
    ticket: u32,
    run_id: Option<i64>,
    ms: u64,
    kind: &str,
    payload: &Value,
) -> Result<()> {
    conn.execute(
        "INSERT INTO ticket_events (project_id, ticket_id, run_id, ms, kind, payload_json) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![project, ticket, run_id, ms, kind, payload.to_string()],
    )?;
    Ok(())
}

fn row_trigger(r: &Row) -> rusqlite::Result<Trigger> {
    let spec: String = r.get(3)?;
    Ok(Trigger {
        id: r.get(0)?,
        project_id: r.get(1)?,
        name: r.get(2)?,
        schedule: serde_json::from_str(&spec).map_err(|_| bad("spec", &spec))?,
        description: r.get(4)?,
        acceptance: r.get(5)?,
        enabled: r.get(6)?,
        next_run_ms: r.get(7)?,
        last_ticket_id: r.get(8)?,
        last_ms: r.get(9)?,
        skipped_ms: r.get(10)?,
    })
}

fn load_trigger(conn: &Connection, id: u32) -> Result<Option<Trigger>> {
    Ok(conn
        .query_row(
            &format!("SELECT {TRIGGER_COLS} FROM triggers WHERE id = ?1"),
            [id],
            row_trigger,
        )
        .optional()?)
}

fn update_trigger_row(conn: &Connection, t: &Trigger) -> Result<()> {
    let n = conn.execute(
        "UPDATE triggers SET name = ?3, spec = ?4, description = ?5, acceptance = ?6, \
         enabled = ?7, next_run_ms = ?8, last_ticket_id = ?9, last_ms = ?10, skipped_ms = ?11 \
         WHERE project_id = ?1 AND id = ?2",
        params![
            t.project_id,
            t.id,
            t.name,
            serde_json::to_string(&t.schedule)?,
            t.description,
            t.acceptance,
            t.enabled,
            t.next_run_ms,
            t.last_ticket_id,
            t.last_ms,
            t.skipped_ms
        ],
    )?;
    if n == 0 {
        bail!("no schedule {}", t.id);
    }
    Ok(())
}

/// The last ticket is finished once it is Done (archived or not) or gone.
fn last_ticket_open(conn: &Connection, t: &Trigger) -> Result<bool> {
    let Some(id) = t.last_ticket_id else {
        return Ok(false);
    };
    Ok(load_ticket(conn, &t.project_id, id)?.is_some_and(|k| k.state != TicketState::Done))
}

/// Create the schedule's ticket and note it on `t`; the caller saves `t`.
fn create_from_trigger(
    conn: &Connection,
    t: &mut Trigger,
    title: &str,
    now_ms: u64,
) -> Result<Ticket> {
    let new = NewTicket {
        title: title.to_string(),
        description: t.description.clone(),
        acceptance: t.acceptance.clone(),
        created_by: CreatedBy::Trigger(t.id),
        proposed: false,
        screenshots: Vec::new(),
        starts_after: Vec::new(),
        kind: TicketKind::Task,
        parent_id: None,
    };
    let ticket = insert_ticket(conn, &t.project_id, new, now_ms)?;
    t.last_ticket_id = Some(ticket.id);
    t.last_ms = Some(now_ms);
    t.skipped_ms = None;
    Ok(ticket)
}

/// Insert a new Backlog ticket and its `created` event. The caller holds the
/// transaction.
fn insert_ticket(conn: &Connection, project: &str, t: NewTicket, now_ms: u64) -> Result<Ticket> {
    // Monotonic per-project counter: ids are never reused after a delete.
    let id: u32 = conn.query_row(
        "INSERT INTO ticket_counters (project_id, next_id) VALUES (?1, 2) \
         ON CONFLICT(project_id) DO UPDATE SET next_id = next_id + 1 \
         RETURNING next_id - 1",
        [project],
        |r| r.get(0),
    )?;
    let position: i64 = conn.query_row(
        "SELECT COALESCE(MAX(position), 0) + 1 FROM tickets \
         WHERE project_id = ?1 AND state = 'backlog'",
        [project],
        |r| r.get(0),
    )?;
    // Stable per-epic sub-task number (the `.n` of `T-18.n`); a counter
    // so a deleted sub-task's number is never handed out again.
    let sub_no: Option<u32> = match t.parent_id {
        Some(parent) => Some(conn.query_row(
            "INSERT INTO subtask_counters (project_id, parent_id, next_no) VALUES (?1, ?2, 2) \
             ON CONFLICT(project_id, parent_id) DO UPDATE SET next_no = next_no + 1 \
             RETURNING next_no - 1",
            params![project, parent],
            |r| r.get(0),
        )?),
        None => None,
    };
    conn.execute(
        "INSERT INTO tickets (project_id, id, title, description, acceptance, state, \
         sub_status, position, blocked_reason, created_by, proposed, progress, behind_base, \
         created_ms, updated_ms, screenshots, waits, kind, parent_id, sub_no) \
         VALUES (?1, ?2, ?3, ?4, ?5, 'backlog', NULL, ?6, NULL, ?7, ?8, NULL, 0, ?9, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            project,
            id,
            t.title,
            t.description,
            t.acceptance,
            position,
            t.created_by.to_db(),
            t.proposed,
            now_ms,
            serde_json::to_string(&t.screenshots)?,
            serde_json::to_string(&t.starts_after)?,
            t.kind.as_str(),
            t.parent_id,
            sub_no
        ],
    )?;
    insert_event(
        conn,
        project,
        id,
        None,
        now_ms,
        "created",
        &serde_json::json!({
            "created_by": t.created_by.to_db(),
            "proposed": t.proposed,
            "screenshots": t.screenshots.len(),
            "starts_after": t.starts_after,
            "kind": t.kind.as_str(),
            "parent_id": t.parent_id,
        }),
    )?;
    load_ticket(conn, project, id)?.ok_or_else(|| anyhow!("ticket vanished after insert"))
}

impl Db {
    pub fn open(path: &Path) -> Result<Db> {
        let conn =
            Connection::open(path).with_context(|| format!("open ticket db {}", path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Db> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Db> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mut db = Db {
            conn,
            bad_triggers: RefCell::default(),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&mut self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL)",
        )?;
        let current: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |r| r.get(0),
        )?;
        let current = usize::try_from(current).unwrap_or(0);
        if current > MIGRATIONS.len() {
            bail!(
                "ticket db schema v{current} is newer than this build (v{})",
                MIGRATIONS.len()
            );
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.execute("DELETE FROM schema_version", [])?;
            tx.execute("INSERT INTO schema_version (version) VALUES (?1)", [i + 1])?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Test hook: break the database to provoke errors.
    #[cfg(test)]
    pub(crate) fn exec(&self, sql: &str) {
        self.conn.execute_batch(sql).unwrap();
    }

    pub fn create_ticket(&mut self, project: &str, t: NewTicket, now_ms: u64) -> Result<Ticket> {
        let tx = self.conn.transaction()?;
        let ticket = insert_ticket(&tx, project, t, now_ms)?;
        tx.commit()?;
        Ok(ticket)
    }

    pub fn ticket(&self, project: &str, id: u32) -> Result<Option<Ticket>> {
        load_ticket(&self.conn, project, id)
    }

    /// The id the next ticket gets.
    pub fn next_id(&self, project: &str) -> Result<u32> {
        Ok(self
            .conn
            .query_row(
                "SELECT next_id FROM ticket_counters WHERE project_id = ?1",
                [project],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(1))
    }

    /// Raise the counter to at least `at_least`; returns it.
    pub fn raise_next_id(&mut self, project: &str, at_least: u32) -> Result<u32> {
        Ok(self.conn.query_row(
            "INSERT INTO ticket_counters (project_id, next_id) VALUES (?1, MAX(?2, 1)) \
             ON CONFLICT(project_id) DO UPDATE SET next_id = MAX(next_id, ?2) \
             RETURNING next_id",
            params![project, at_least],
            |r| r.get(0),
        )?)
    }

    pub fn moves(&self, project: &str) -> Result<Vec<MoveRow>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {MOVE_COLS} FROM ticket_moves WHERE project_id = ?1 ORDER BY updated_ms, rowid"
        ))?;
        let rows = stmt.query_map([project], row_move)?;
        rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
    }

    pub fn move_row(&self, project: &str, key: &str, dir: &str) -> Result<Option<MoveRow>> {
        load_move(&self.conn, project, key, dir)
    }

    pub fn set_move(&mut self, project: &str, row: &MoveRow, now_ms: u64) -> Result<()> {
        write_move(&self.conn, project, row, now_ms)
    }

    /// Take back an arrival that hasn't happened: `insert_moved` with this key
    /// fails from now on. An arrival that got here first is returned as it is.
    pub fn refuse_move(&mut self, project: &str, key: &str, now_ms: u64) -> Result<MoveRow> {
        if let Some(row) = load_move(&self.conn, project, key, "in")? {
            return Ok(row);
        }
        let row = MoveRow {
            key: key.to_string(),
            dir: "in".into(),
            status: "refused".into(),
            machine: String::new(),
            ticket_id: None,
        };
        write_move(&self.conn, project, &row, now_ms)?;
        Ok(row)
    }

    /// Store how a held move ended. One that already ended is returned as it is.
    pub fn end_held(&mut self, project: &str, row: &MoveRow, now_ms: u64) -> Result<MoveRow> {
        if let Some(old) = load_move(&self.conn, project, &row.key, &row.dir)? {
            if old.status != "held" {
                return Ok(old);
            }
        }
        write_move(&self.conn, project, row, now_ms)?;
        Ok(row.clone())
    }

    /// The held move of this ticket, or of its epic.
    pub fn held_move(&self, project: &str, id: u32) -> Result<Option<MoveRow>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {MOVE_COLS} FROM ticket_moves \
                     WHERE project_id = ?1 AND status = 'held' AND (ticket_id = ?2 OR ticket_id = \
                     (SELECT parent_id FROM tickets WHERE project_id = ?1 AND id = ?2))"
                ),
                params![project, id],
                row_move,
            )
            .optional()?)
    }

    /// Create the tickets of an incoming move (the top one first) and hold
    /// them, all or nothing; returns the top one's id. A key already in
    /// returns its ticket, a refused one fails. `before_commit` gets the
    /// (old, new) ids.
    pub fn insert_moved(
        &mut self,
        project: &str,
        row: &MoveRow,
        tickets: &[MovedRow],
        now_ms: u64,
        before_commit: impl FnOnce(&[(u32, u32)]) -> Result<()>,
    ) -> Result<u32> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(old) = load_move(&tx, project, &row.key, "in")? {
            match old.ticket_id {
                Some(id) if old.status != "refused" => return Ok(id),
                _ => bail!("this move was taken back"),
            }
        }
        let mut ids: Vec<(u32, u32)> = Vec::with_capacity(tickets.len());
        let new_id =
            |ids: &[(u32, u32)], old: u32| ids.iter().find(|(o, _)| *o == old).map(|(_, n)| *n);
        for m in tickets {
            let mut new = m.new.clone();
            new.parent_id = new.parent_id.and_then(|old| new_id(&ids, old));
            // A sibling may come later: set once every id is known.
            new.starts_after = Vec::new();
            let t = insert_ticket(&tx, project, new, now_ms)?;
            ids.push((m.old_id, t.id));
        }
        for (m, &(_, id)) in tickets.iter().zip(&ids) {
            let mut plan = m.plan.clone();
            for step in &mut plan {
                step.sub = step.sub.and_then(|old| new_id(&ids, old));
            }
            let pick = m
                .model_pick
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?;
            tx.execute(
                "UPDATE tickets SET waits = ?3, design = ?4, plan = ?5, \
                 plan_approved_ms = ?6, model_pick = ?7 WHERE project_id = ?1 AND id = ?2",
                params![
                    project,
                    id,
                    serde_json::to_string(
                        &m.new
                            .starts_after
                            .iter()
                            .filter_map(|w| match w {
                                Wait::Ticket(old) => new_id(&ids, *old).map(Wait::Ticket),
                                branch => Some(branch.clone()),
                            })
                            .collect::<Vec<_>>()
                    )?,
                    m.design,
                    serde_json::to_string(&plan)?,
                    m.plan_approved_ms,
                    pick
                ],
            )?;
            if let Some(phase) = m.phase {
                write_auto_plan(&tx, project, id, &AutoPlan::new(phase))?;
            }
            insert_event(
                &tx,
                project,
                id,
                None,
                now_ms,
                "moved_in",
                &serde_json::json!({ "from": row.machine, "old": m.old_id }),
            )?;
            if m.park {
                let kind = super::commands::PARKED_EVENT;
                insert_event(&tx, project, id, None, now_ms, kind, &serde_json::json!({}))?;
            }
        }
        let top = ids.first().ok_or_else(|| anyhow!("nothing to move"))?.1;
        let held = MoveRow {
            dir: "in".into(),
            status: "held".into(),
            ticket_id: Some(top),
            ..row.clone()
        };
        write_move(&tx, project, &held, now_ms)?;
        before_commit(&ids)?;
        tx.commit()?;
        Ok(top)
    }

    /// Record an event outside a transition (against the active run, if any).
    pub fn add_event(
        &self,
        project: &str,
        id: u32,
        kind: &str,
        payload: &Value,
        ms: u64,
    ) -> Result<()> {
        let run_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM ticket_runs WHERE project_id = ?1 AND ticket_id = ?2 \
                 AND ended_ms IS NULL ORDER BY id DESC LIMIT 1",
                params![project, id],
                |r| r.get(0),
            )
            .optional()?;
        insert_event(&self.conn, project, id, run_id, ms, kind, payload)
    }

    /// Set the rebase-message delivery status (None clears it).
    pub fn set_rebase(
        &self,
        project: &str,
        id: u32,
        status: Option<&str>,
        at: Option<u64>,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE tickets SET rebase_status = ?3, rebase_at = ?4 \
             WHERE project_id = ?1 AND id = ?2",
            params![project, id, status, at],
        )?;
        Ok(())
    }

    /// Mark the rebase message sent unless it already was. True when this
    /// caller won the right to send it (the turn-end hook and the steer timer
    /// can race).
    pub fn claim_rebase_send(&self, project: &str, id: u32, at: u64) -> Result<bool> {
        let n = self.conn.execute(
            "UPDATE tickets SET rebase_status = 'sent', rebase_at = ?3 \
             WHERE project_id = ?1 AND id = ?2 \
             AND (rebase_status IS NULL OR rebase_status = 'queued')",
            params![project, id, at],
        )?;
        Ok(n > 0)
    }

    /// Every project that has at least one ticket.
    pub fn projects(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT project_id FROM tickets ORDER BY project_id")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The board's tickets: everything not archived. Done tickets list newest
    /// first (by `updated_ms`); the other states keep their `position` order.
    pub fn tickets(&self, project: &str) -> Result<Vec<Ticket>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TICKET_COLS} FROM tickets WHERE project_id = ?1 AND archived = 0 \
             ORDER BY CASE state \
             WHEN 'backlog' THEN 0 WHEN 'in_progress' THEN 1 WHEN 'blocked' THEN 2 \
             WHEN 'review' THEN 3 ELSE 4 END, \
             CASE WHEN state = 'done' THEN -updated_ms ELSE position END, id"
        ))?;
        let rows = stmt.query_map([project], row_ticket)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Sub-task number `no` of epic `parent`, as in `T-18.1`.
    pub fn subtask(&self, project: &str, parent: u32, no: u32) -> Result<Option<Ticket>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {TICKET_COLS} FROM tickets \
                     WHERE project_id = ?1 AND parent_id = ?2 AND sub_no = ?3"
                ),
                params![project, parent, no],
                row_ticket,
            )
            .optional()?)
    }

    /// Sub-tasks of an epic (archived ones included), in id order.
    pub fn children(&self, project: &str, parent: u32) -> Result<Vec<Ticket>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TICKET_COLS} FROM tickets WHERE project_id = ?1 AND parent_id = ?2 \
             ORDER BY id"
        ))?;
        let rows = stmt.query_map(params![project, parent], row_ticket)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Load, mutate, save and append events in one transaction. The closure
    /// should set `updated_ms`; event rows are stamped with the ticket's
    /// resulting `updated_ms`. On `Err` nothing is written.
    pub fn transition(
        &mut self,
        project: &str,
        id: u32,
        f: impl FnOnce(&mut Ticket) -> Result<Vec<(String, Value)>>,
    ) -> Result<Ticket> {
        self.transition_with_run(project, id, f, None)
    }

    /// Like `transition`, and also writes `run_update` (an existing run row)
    /// in the same transaction, after the events so they keep the run id of
    /// the run active at the time. On `Err` neither ticket nor run changes.
    pub fn transition_with_run(
        &mut self,
        project: &str,
        id: u32,
        f: impl FnOnce(&mut Ticket) -> Result<Vec<(String, Value)>>,
        run_update: Option<&Run>,
    ) -> Result<Ticket> {
        let tx = self.conn.transaction()?;
        let mut t = load_ticket(&tx, project, id)?.ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        let events = f(&mut t)?;
        tx.execute(
            "UPDATE tickets SET title = ?3, description = ?4, acceptance = ?5, state = ?6, \
             sub_status = ?7, position = ?8, blocked_reason = ?9, proposed = ?10, progress = ?11, \
             behind_base = ?12, updated_ms = ?13, base_conflicts = ?14, waits = ?15, \
             rebase_status = ?16, rebase_at = ?17, plan_approved_ms = ?18, plan = ?19, \
             screenshots = ?20, progress_ms = ?21, progress_tip = ?22, progress_commit = ?23 \
             WHERE project_id = ?1 AND id = ?2",
            params![
                project,
                id,
                t.title,
                t.description,
                t.acceptance,
                t.state.as_str(),
                t.sub_status,
                t.position,
                t.blocked_reason,
                t.proposed,
                t.progress,
                t.behind_base,
                t.updated_ms,
                serde_json::to_string(&t.base_conflicts)?,
                serde_json::to_string(&t.starts_after)?,
                t.rebase_status,
                t.rebase_at,
                t.plan_approved_ms,
                serde_json::to_string(&t.plan)?,
                serde_json::to_string(&t.screenshots)?,
                t.progress_ms,
                t.progress_tip,
                t.progress_commit
            ],
        )?;
        let run_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM ticket_runs WHERE project_id = ?1 AND ticket_id = ?2 \
                 AND ended_ms IS NULL ORDER BY id DESC LIMIT 1",
                params![project, id],
                |r| r.get(0),
            )
            .optional()?;
        for (kind, payload) in &events {
            insert_event(&tx, project, id, run_id, t.updated_ms, kind, payload)?;
        }
        if let Some(run) = run_update {
            update_run_row(&tx, run)?;
        }
        tx.commit()?;
        Ok(t)
    }

    /// Set backlog order to `ids` (first = top). Ids not in backlog are
    /// ignored; backlog tickets not listed keep their relative order below.
    pub fn reorder_backlog(&mut self, project: &str, ids: &[u32]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let mut rest: Vec<u32> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM tickets WHERE project_id = ?1 AND state = 'backlog' \
                 ORDER BY position, id",
            )?;
            let rows = stmt.query_map([project], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<Vec<u32>>>()?
        };
        let mut order: Vec<u32> = Vec::with_capacity(rest.len());
        for id in ids {
            if let Some(i) = rest.iter().position(|r| r == id) {
                order.push(rest.remove(i));
            }
        }
        order.extend(rest);
        for (i, id) in order.iter().enumerate() {
            tx.execute(
                "UPDATE tickets SET position = ?3 WHERE project_id = ?1 AND id = ?2",
                params![project, id, i as i64 + 1],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Hide every Done ticket from the board (rows, runs and history stay).
    /// Returns how many were archived.
    pub fn archive_done(&mut self, project: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE tickets SET archived = 1 \
             WHERE project_id = ?1 AND state = 'done' AND archived = 0",
            [project],
        )?)
    }

    /// Hide one Done ticket from the board, like `archive_done`.
    pub fn archive_ticket(&mut self, project: &str, id: u32) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE tickets SET archived = 1 \
             WHERE project_id = ?1 AND id = ?2 AND state = 'done'",
            params![project, id],
        )?;
        if n == 0 {
            bail!("no Done ticket T-{id}");
        }
        Ok(())
    }

    /// Show an archived ticket on the board again (an archived Done sub-task
    /// reset with its epic).
    pub fn unarchive(&mut self, project: &str, id: u32) -> Result<()> {
        self.conn.execute(
            "UPDATE tickets SET archived = 0 WHERE project_id = ?1 AND id = ?2",
            params![project, id],
        )?;
        Ok(())
    }

    /// Remove a ticket and all its rows (runs, checks, events). Storage only:
    /// whether a ticket may go, and tearing down its run, is the engine's call.
    pub fn delete_ticket(&mut self, project: &str, id: u32, now_ms: u64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let t = load_ticket(&tx, project, id)?.ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        // Runs, checks, events and stops stay: they are the ticket's history.
        insert_event(
            &tx,
            project,
            id,
            None,
            now_ms,
            "deleted",
            &serde_json::json!({ "title": t.title }),
        )?;
        tx.execute(
            "UPDATE ticket_runs SET ended_ms = ?3, outcome = 'deleted', review_agent_id = NULL, \
             proof_agent_id = NULL \
             WHERE project_id = ?1 AND ticket_id = ?2 AND ended_ms IS NULL",
            params![project, id, now_ms],
        )?;
        tx.execute(
            "DELETE FROM ticket_plans WHERE project_id = ?1 AND ticket_id = ?2",
            params![project, id],
        )?;
        tx.execute(
            "DELETE FROM ticket_autoplans WHERE project_id = ?1 AND ticket_id = ?2",
            params![project, id],
        )?;
        // Whatever waited for it now waits for what it waited for, so
        // deleting a link does not start the rest of a chain early.
        let waiting: Vec<(u32, String)> = {
            let mut stmt = tx
                .prepare("SELECT id, waits FROM tickets WHERE project_id = ?1 AND waits != '[]'")?;
            let rows = stmt.query_map([project], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let gone = Wait::Ticket(id);
        for (other, json) in waiting {
            let waits: Vec<Wait> = serde_json::from_str(&json).map_err(|_| bad("waits", &json))?;
            if !waits.contains(&gone) {
                continue;
            }
            let mut next: Vec<Wait> = Vec::new();
            let handed = waits.iter().flat_map(|w| {
                if *w == gone {
                    t.starts_after.as_slice()
                } else {
                    std::slice::from_ref(w)
                }
            });
            for w in handed {
                if w.ticket() != Some(other) && !next.iter().any(|n| n.same(w)) {
                    next.push(w.clone());
                }
            }
            tx.execute(
                "UPDATE tickets SET waits = ?3 WHERE project_id = ?1 AND id = ?2",
                params![project, other, serde_json::to_string(&next)?],
            )?;
        }
        tx.execute(
            "DELETE FROM tickets WHERE project_id = ?1 AND id = ?2",
            params![project, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Insert a run; the `id` field of `run` is ignored. Returns the new id.
    pub fn insert_run(&mut self, run: &Run) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO ticket_runs (project_id, ticket_id, agent_id, branch, worktree_path, \
             base_sha, config_json, started_ms, ended_ms, outcome, nudges, check_failures, \
             created_count, reviewed_sha, review_rounds, review_agent_id, review_raised, \
             conflict_attempts, submitted_sha, recoveries, level_scale) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
            params![
                run.project_id,
                run.ticket_id,
                run.agent_id,
                run.branch,
                run.worktree_path.to_string_lossy(),
                run.base_sha,
                run.config_json,
                run.started_ms,
                run.ended_ms,
                run.outcome,
                run.nudges,
                run.check_failures,
                run.created_count,
                run.reviewed_sha,
                run.review_rounds,
                run.review_agent_id,
                run.review_raised,
                run.conflict_attempts,
                run.submitted_sha,
                serde_json::to_string(&run.recoveries)?,
            run.level_scale,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Every run of the ticket, oldest first.
    pub fn runs(&self, project: &str, ticket: u32) -> Result<Vec<Run>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {RUN_COLS} FROM ticket_runs WHERE project_id = ?1 AND ticket_id = ?2 ORDER BY id"
        ))?;
        let rows = st.query_map(params![project, ticket], row_run)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Latest run of the ticket, ended or not.
    pub fn last_run(&self, project: &str, ticket: u32) -> Result<Option<Run>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {RUN_COLS} FROM ticket_runs WHERE project_id = ?1 AND ticket_id = ?2 \
                     ORDER BY id DESC LIMIT 1"
                ),
                params![project, ticket],
                row_run,
            )
            .optional()?)
    }

    /// Latest run of the ticket that has not ended.
    pub fn active_run(&self, project: &str, ticket: u32) -> Result<Option<Run>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {RUN_COLS} FROM ticket_runs WHERE project_id = ?1 AND ticket_id = ?2 \
                     AND ended_ms IS NULL ORDER BY id DESC LIMIT 1"
                ),
                params![project, ticket],
                row_run,
            )
            .optional()?)
    }

    pub fn update_run(&mut self, run: &Run) -> Result<()> {
        update_run_row(&self.conn, run)
    }

    /// Record the base's tip right after the ticket merged.
    pub fn set_merge_sha(&mut self, project: &str, id: u32, sha: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE tickets SET merge_sha = ?3 WHERE project_id = ?1 AND id = ?2",
            params![project, id, sha],
        )?;
        Ok(())
    }

    /// Top-level Done tickets with a recorded merge (archived ones included),
    /// newest first.
    pub fn merged_tickets(&self, project: &str, limit: u32) -> Result<Vec<Ticket>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TICKET_COLS} FROM tickets WHERE project_id = ?1 AND state = 'done' \
             AND parent_id IS NULL AND merge_sha IS NOT NULL \
             ORDER BY updated_ms DESC, id DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![project, limit], row_ticket)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn set_merge_in(&mut self, project: &str, id: u32, sha: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE tickets SET merge_in = ?3 WHERE project_id = ?1 AND id = ?2",
            params![project, id, sha],
        )?;
        Ok(())
    }

    /// The ticket still working on a merge-in, if any.
    pub fn open_merge_in_ticket(&self, project: &str) -> Result<Option<u32>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM tickets WHERE project_id = ?1 AND merge_in IS NOT NULL \
                 AND state != 'done' AND archived = 0 ORDER BY id DESC LIMIT 1",
                [project],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Record the commit an approve of this run may land.
    pub fn set_submitted_sha(&mut self, run: i64, sha: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_runs SET submitted_sha = ?2 WHERE id = ?1",
            params![run, sha],
        )?;
        Ok(())
    }

    /// Record the commit the checks passed on. Kept out of `Run`, so a
    /// stale one can never overwrite it.
    pub fn set_checked_sha(&mut self, run: i64, sha: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_runs SET checked_sha = ?2 WHERE id = ?1",
            params![run, sha],
        )?;
        Ok(())
    }

    /// Used when checks start again.
    pub fn clear_checked_sha(&mut self, run: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_runs SET checked_sha = NULL WHERE id = ?1",
            [run],
        )?;
        Ok(())
    }

    pub fn checked_sha(&self, run: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT checked_sha FROM ticket_runs WHERE id = ?1",
                [run],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// The unended runs of the project's Review tickets.
    pub fn review_runs(&self, project: &str) -> Result<Vec<Run>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {RUN_COLS} FROM ticket_runs WHERE project_id = ?1 AND ended_ms IS NULL \
             AND ticket_id IN (SELECT id FROM tickets WHERE project_id = ?1 AND state = 'review') \
             ORDER BY id"
        ))?;
        let rows = st.query_map([project], row_run)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Store the size of the run's diff (`[files, additions, deletions]`) at
    /// commit `sha`. Kept out of `Run`, as `checked_sha` is.
    pub fn set_run_diff(&mut self, run: i64, sha: &str, stat: [u32; 3]) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_runs SET diff_sha = ?2, diff_stat = ?3 WHERE id = ?1",
            params![run, sha, serde_json::to_string(&stat)?],
        )?;
        Ok(())
    }

    /// The stored diff size and the commit it was measured at.
    pub fn run_diff(&self, run: i64) -> Result<Option<(String, [u32; 3])>> {
        let row: Option<(Option<String>, Option<String>)> = self
            .conn
            .query_row(
                "SELECT diff_sha, diff_stat FROM ticket_runs WHERE id = ?1",
                [run],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((Some(sha), Some(stat))) => serde_json::from_str(&stat).ok().map(|s| (sha, s)),
            _ => None,
        })
    }

    /// Latest unended run owned by this agent (tab) id.
    pub fn run_by_agent(&self, agent_id: &str) -> Result<Option<Run>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {RUN_COLS} FROM ticket_runs WHERE agent_id = ?1 \
                     AND ended_ms IS NULL ORDER BY id DESC LIMIT 1"
                ),
                [agent_id],
                row_run,
            )
            .optional()?)
    }

    /// Set (or clear) the live reviewer tab of a run.
    pub fn set_review_agent(&mut self, project: &str, id: u32, agent: Option<&str>) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE ticket_runs SET review_agent_id = ?3 WHERE id = (SELECT id FROM ticket_runs \
             WHERE project_id = ?1 AND ticket_id = ?2 ORDER BY id DESC LIMIT 1)",
            params![project, id, agent],
        )?;
        if n == 0 {
            bail!("no run for T-{id}");
        }
        Ok(())
    }

    /// Replace a ticket's design text. Storage only: the caller checks it may.
    pub fn set_design(&self, project: &str, id: u32, design: &str) -> Result<()> {
        self.update_plan_col(project, id, "design", design)
    }

    /// Replace a ticket's step plan (order is kept). Storage only.
    pub fn set_plan(&self, project: &str, id: u32, plan: &[PlanStep]) -> Result<()> {
        self.update_plan_col(project, id, "plan", &serde_json::to_string(plan)?)
    }

    /// Set or clear the open plan-change request. Storage only.
    pub fn set_plan_change(
        &self,
        project: &str,
        id: u32,
        change: Option<&PlanChange>,
    ) -> Result<()> {
        let json = change.map(serde_json::to_string).transpose()?;
        self.update_plan_col(project, id, "plan_change", json.as_deref())
    }

    /// Set or clear the ticket's model pick. Storage only.
    pub fn set_model_pick(&self, project: &str, id: u32, pick: Option<&ModelPick>) -> Result<()> {
        let json = pick.map(serde_json::to_string).transpose()?;
        self.update_plan_col(project, id, "model_pick", json.as_deref())
    }

    fn update_plan_col(
        &self,
        project: &str,
        id: u32,
        col: &str,
        v: impl rusqlite::ToSql,
    ) -> Result<()> {
        let n = self.conn.execute(
            &format!("UPDATE tickets SET {col} = ?3 WHERE project_id = ?1 AND id = ?2"),
            params![project, id, v],
        )?;
        if n == 0 {
            bail!("no ticket T-{id}");
        }
        Ok(())
    }

    /// Unended run whose live reviewer tab is `agent_id`.
    /// Change a ticket's kind (task ⇄ epic). Storage only: the caller checks it may.
    pub fn set_kind(&mut self, project: &str, id: u32, kind: TicketKind) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE tickets SET kind = ?3 WHERE project_id = ?1 AND id = ?2",
            params![project, id, kind.as_str()],
        )?;
        if n == 0 {
            bail!("no ticket T-{id}");
        }
        Ok(())
    }

    /// Record `agent` as the planning chat for a ticket (replacing any earlier one).
    pub fn set_plan_agent(&mut self, project: &str, ticket: u32, agent: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO ticket_plans (project_id, ticket_id, agent_id) VALUES (?1, ?2, ?3) \
             ON CONFLICT (project_id, ticket_id) DO UPDATE SET agent_id = excluded.agent_id",
            params![project, ticket, agent],
        )?;
        Ok(())
    }

    /// The planning chat's agent for a ticket, if it has one.
    pub fn plan_agent(&self, project: &str, ticket: u32) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT agent_id FROM ticket_plans WHERE project_id = ?1 AND ticket_id = ?2",
                params![project, ticket],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The ticket an agent is the planning chat of: `(project, ticket)`.
    pub fn plan_by_agent(&self, agent: &str) -> Result<Option<(String, u32)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT project_id, ticket_id FROM ticket_plans WHERE agent_id = ?1",
                [agent],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn clear_plan(&mut self, project: &str, ticket: u32) -> Result<()> {
        self.conn.execute(
            "DELETE FROM ticket_plans WHERE project_id = ?1 AND ticket_id = ?2",
            params![project, ticket],
        )?;
        Ok(())
    }

    pub fn auto_plan(&self, project: &str, id: u32) -> Result<Option<AutoPlan>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {AUTO_PLAN_COLS} FROM ticket_autoplans \
                     WHERE project_id = ?1 AND ticket_id = ?2"
                ),
                params![project, id],
                auto_plan_row,
            )
            .optional()?)
    }

    pub fn auto_plans(&self, project: &str) -> Result<HashMap<u32, AutoPlan>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {AUTO_PLAN_COLS}, ticket_id FROM ticket_autoplans WHERE project_id = ?1"
        ))?;
        let rows = stmt.query_map([project], |r| Ok((r.get(8)?, auto_plan_row(r)?)))?;
        rows.collect::<rusqlite::Result<_>>().map_err(Into::into)
    }

    pub fn set_auto_plan(&mut self, project: &str, id: u32, a: &AutoPlan) -> Result<()> {
        write_auto_plan(&self.conn, project, id, a)
    }

    /// The ticket `agent` is checking the plan of: `(project, ticket)`.
    pub fn auto_plan_by_checker(&self, agent: &str) -> Result<Option<(String, u32)>> {
        Ok(self
            .conn
            .query_row(
                "SELECT project_id, ticket_id FROM ticket_autoplans WHERE checker = ?1",
                [agent],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// The chat that was making these epics is done: they can be planned.
    /// Returns the projects touched.
    pub fn release_auto_plan_chat(&mut self, chat: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "UPDATE ticket_autoplans SET chat = NULL WHERE chat = ?1 RETURNING project_id",
        )?;
        let rows = stmt.query_map([chat], |r| r.get::<_, String>(0))?;
        let mut projects = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        projects.sort();
        projects.dedup();
        Ok(projects)
    }

    pub fn run_by_review_agent(&self, agent_id: &str) -> Result<Option<Run>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {RUN_COLS} FROM ticket_runs WHERE review_agent_id = ?1 \
                     AND ended_ms IS NULL ORDER BY id DESC LIMIT 1"
                ),
                [agent_id],
                row_run,
            )
            .optional()?)
    }

    /// Set (or clear) the live Proof agent's tab of a ticket's latest run.
    pub fn set_proof_agent(&mut self, project: &str, id: u32, agent: Option<&str>) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE ticket_runs SET proof_agent_id = ?3 WHERE id = (SELECT id FROM ticket_runs \
             WHERE project_id = ?1 AND ticket_id = ?2 ORDER BY id DESC LIMIT 1)",
            params![project, id, agent],
        )?;
        if n == 0 {
            bail!("no run for T-{id}");
        }
        Ok(())
    }

    /// Unended run whose live Proof agent is `agent_id`.
    pub fn run_by_proof_agent(&self, agent_id: &str) -> Result<Option<Run>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {RUN_COLS} FROM ticket_runs WHERE proof_agent_id = ?1 \
                     AND ended_ms IS NULL ORDER BY id DESC LIMIT 1"
                ),
                [agent_id],
                row_run,
            )
            .optional()?)
    }

    /// Unended runs of tickets being proved, oldest first.
    pub fn proving_runs(&self, project: &str) -> Result<Vec<Run>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {RUN_COLS} FROM ticket_runs WHERE project_id = ?1 AND ended_ms IS NULL \
             AND ticket_id IN (SELECT id FROM tickets WHERE project_id = ?1 \
             AND state = 'review' AND sub_status = 'proving') ORDER BY id"
        ))?;
        let rows = st.query_map([project], row_run)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_proved_sha(&mut self, run_id: i64, sha: Option<&str>) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE ticket_runs SET proved_sha = ?2 WHERE id = ?1",
            params![run_id, sha],
        )?;
        if n == 0 {
            bail!("no run {run_id}");
        }
        Ok(())
    }

    /// Store a Proof run. Proofs outlive the ticket they are about.
    pub fn add_proof(&mut self, p: &NewProof) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO ticket_proofs (project_id, ticket_id, run_id, title, sha, base_sha, \
             dir, outcome, report, submission, started_ms, ended_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                p.project_id,
                p.ticket_id,
                p.run_id,
                p.title,
                p.sha,
                p.base_sha,
                p.dir.to_string_lossy(),
                p.report.outcome.as_str(),
                serde_json::to_string(&p.report)?,
                serde_json::to_string(&p.submission)?,
                p.started_ms,
                p.ended_ms
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn last_proof(&self, project: &str, ticket: u32) -> Result<Option<ProofRow>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "SELECT {PROOF_COLS} FROM ticket_proofs \
                     WHERE project_id = ?1 AND ticket_id = ?2 ORDER BY id DESC LIMIT 1"
                ),
                params![project, ticket],
                row_proof,
            )
            .optional()?)
    }

    /// Each ticket's last proof that has a criterion for a Mac or the owner
    /// which nobody has said "Looks right" to, newest first.
    pub fn open_looks(&self, project: &str) -> Result<Vec<ProofRow>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {PROOF_COLS} FROM ticket_proofs WHERE id IN \
             (SELECT MAX(id) FROM ticket_proofs WHERE project_id = ?1 GROUP BY ticket_id) \
             ORDER BY ended_ms DESC, id DESC"
        ))?;
        let rows = st.query_map([project], row_proof)?;
        let all: Vec<ProofRow> = rows.collect::<rusqlite::Result<_>>()?;
        Ok(all
            .into_iter()
            .filter(|p| p.report.criteria.iter().any(Criterion::waits_for_a_look))
            .collect())
    }

    /// Mark criterion `index` of a proof as looked at.
    pub fn set_looked(&mut self, proof_id: i64, index: usize, now: u64) -> Result<()> {
        let text: String = self.conn.query_row(
            "SELECT report FROM ticket_proofs WHERE id = ?1",
            [proof_id],
            |r| r.get(0),
        )?;
        let mut report: ProofReport = serde_json::from_str(&text)?;
        let criterion = report
            .criteria
            .get_mut(index)
            .ok_or_else(|| anyhow!("no criterion {index} in that proof"))?;
        criterion.looked_ms = Some(now);
        self.set_report(proof_id, &report)
    }

    /// Replace a proof's report (the outcome column follows it).
    pub fn set_report(&mut self, proof_id: i64, report: &ProofReport) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_proofs SET report = ?2, outcome = ?3 WHERE id = ?1",
            params![
                proof_id,
                serde_json::to_string(report)?,
                report.outcome.as_str()
            ],
        )?;
        Ok(())
    }

    /// Unended runs of tickets waiting in Review on a reviewer, oldest first.
    pub fn reviewing_runs(&self, project: &str) -> Result<Vec<Run>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {RUN_COLS} FROM ticket_runs WHERE project_id = ?1 AND ended_ms IS NULL \
             AND ticket_id IN (SELECT id FROM tickets WHERE project_id = ?1 \
             AND state = 'review' AND sub_status IN ('reviewing', 'checking and reviewing')) \
             ORDER BY id"
        ))?;
        let rows = st.query_map([project], row_run)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Every tab that ever ran a ticket, with the label of its latest one.
    pub fn ticket_tabs(&self) -> Result<Vec<(String, String)>> {
        let mut st = self.conn.prepare(
            "SELECT r.agent_id, t.id, t.parent_id, t.sub_no FROM ticket_runs r \
             JOIN tickets t ON t.project_id = r.project_id AND t.id = r.ticket_id \
             WHERE r.id IN (SELECT MAX(id) FROM ticket_runs GROUP BY agent_id) ORDER BY r.id",
        )?;
        let rows = st.query_map([], |r| {
            let (id, parent, no): (u32, Option<u32>, Option<u32>) =
                (r.get(1)?, r.get(2)?, r.get(3)?);
            Ok((r.get(0)?, super::label_of(id, parent, no)))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Whether `agent_id` ever ran a ticket, ended or not.
    pub fn any_run_by_agent(&self, agent_id: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM ticket_runs WHERE agent_id = ?1 LIMIT 1",
                [agent_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn add_check(&mut self, c: &CheckRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO ticket_checks (run_id, command, exit_code, timed_out, output_tail, \
             started_ms, ended_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                c.run_id,
                c.command,
                c.exit_code,
                c.timed_out,
                c.output_tail,
                c.started_ms,
                c.ended_ms
            ],
        )?;
        Ok(())
    }

    pub fn checks(&self, run_id: i64) -> Result<Vec<CheckRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT run_id, command, exit_code, timed_out, output_tail, started_ms, ended_ms \
             FROM ticket_checks WHERE run_id = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map([run_id], |r| {
            Ok(CheckRecord {
                run_id: r.get(0)?,
                command: r.get(1)?,
                exit_code: r.get(2)?,
                timed_out: r.get(3)?,
                output_tail: r.get(4)?,
                started_ms: r.get(5)?,
                ended_ms: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Ids of the project's tickets that have a `plan_edit` event (the planner
    /// has edited them), in one query.
    pub fn planner_edited_ids(&self, project: &str) -> Result<std::collections::HashSet<u32>> {
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT ticket_id FROM ticket_events \
             WHERE project_id = ?1 AND kind = 'plan_edit'",
        )?;
        let ids = stmt
            .query_map(params![project], |r| r.get::<_, u32>(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Per ticket, the title recorded by its latest `naming` event.
    pub fn naming_titles(&self, project: &str) -> Result<std::collections::HashMap<u32, String>> {
        let mut stmt = self.conn.prepare(
            "SELECT ticket_id, payload_json FROM ticket_events \
             WHERE project_id = ?1 AND kind = 'naming' ORDER BY id",
        )?;
        let rows = stmt.query_map(params![project], |r| {
            Ok((r.get::<_, u32>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (id, payload) = row?;
            let v: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            if let Some(t) = v["title"].as_str() {
                out.insert(id, t.to_string());
            }
        }
        Ok(out)
    }

    /// Every question and answer of a project's tickets, by ticket, oldest
    /// first.
    pub fn question_events(&self, project: &str) -> Result<Vec<EventRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, ticket_id, run_id, ms, kind, payload_json FROM ticket_events \
             WHERE project_id = ?1 AND kind IN ('plan_question', 'plan_answer', 'ask', 'answer') \
             ORDER BY ticket_id, id",
        )?;
        let rows = stmt.query_map(params![project], |r| {
            let payload: String = r.get(5)?;
            Ok(EventRow {
                id: r.get(0)?,
                ticket_id: r.get(1)?,
                run_id: r.get(2)?,
                ms: r.get(3)?,
                kind: r.get(4)?,
                payload: serde_json::from_str(&payload).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        5,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn events(&self, project: &str, id: u32) -> Result<Vec<EventRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, ticket_id, run_id, ms, kind, payload_json FROM ticket_events \
             WHERE project_id = ?1 AND ticket_id = ?2 ORDER BY id",
        )?;
        let rows = stmt.query_map(params![project, id], |r| {
            let payload: String = r.get(5)?;
            Ok(EventRow {
                id: r.get(0)?,
                ticket_id: r.get(1)?,
                run_id: r.get(2)?,
                ms: r.get(3)?,
                kind: r.get(4)?,
                payload: serde_json::from_str(&payload).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        5,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// A workspace's schedules, by id.
    pub fn triggers(&self, project: &str) -> Result<Vec<Trigger>> {
        self.read_triggers("WHERE project_id = ?1", [project])
    }

    pub fn all_triggers(&self) -> Result<Vec<Trigger>> {
        self.read_triggers("", [])
    }

    /// An unreadable or invalid row is left out, so it cannot stop the other schedules.
    fn read_triggers(&self, filter: &str, p: impl rusqlite::Params) -> Result<Vec<Trigger>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {TRIGGER_COLS} FROM triggers {filter} ORDER BY id"
        ))?;
        let rows = stmt.query_map(p, |r| Ok((r.get::<_, u32>(0)?, row_trigger(r))))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, row) = row?;
            match row
                .map_err(anyhow::Error::from)
                .and_then(|t| t.schedule.validate().map(|()| t))
            {
                Ok(t) => out.push(t),
                // Once per row: the schedule tick reads every 2 seconds.
                Err(e) => {
                    if self.bad_triggers.borrow_mut().insert(id) {
                        eventlog::log(format!("schedule {id} is unreadable, skipped: {e}"));
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn trigger(&self, project: &str, id: u32) -> Result<Option<Trigger>> {
        Ok(load_trigger(&self.conn, id)?.filter(|t| t.project_id == project))
    }

    pub fn create_trigger(
        &mut self,
        project: &str,
        i: &TriggerInput,
        next_ms: Option<u64>,
    ) -> Result<Trigger> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO triggers (project_id, name, spec, description, acceptance, enabled, \
             next_run_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                project,
                i.name,
                serde_json::to_string(&i.schedule)?,
                i.description,
                i.acceptance,
                i.enabled,
                next_ms
            ],
        )?;
        let id = u32::try_from(tx.last_insert_rowid())?;
        let trigger =
            load_trigger(&tx, id)?.ok_or_else(|| anyhow!("schedule vanished after insert"))?;
        tx.commit()?;
        Ok(trigger)
    }

    pub fn update_trigger(&mut self, t: &Trigger) -> Result<()> {
        update_trigger_row(&self.conn, t)
    }

    /// Remove a schedule. The tickets it created stay.
    pub fn delete_trigger(&mut self, project: &str, id: u32) -> Result<()> {
        let n = self.conn.execute(
            "DELETE FROM triggers WHERE project_id = ?1 AND id = ?2",
            params![project, id],
        )?;
        if n == 0 {
            bail!("no such schedule");
        }
        Ok(())
    }

    /// Fire a due schedule, in one transaction. Not due any more (or off, or
    /// gone): `NotDue`. Last ticket still open: note the skip and move on to
    /// `next_ms`. Else create the ticket and move on.
    pub fn fire_trigger(
        &mut self,
        id: u32,
        title: &str,
        now_ms: u64,
        next_ms: u64,
    ) -> Result<Fired> {
        // Immediate: the due check and the writes must see the same data.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let due = load_trigger(&tx, id)?
            .filter(|t| t.enabled && t.next_run_ms.is_some_and(|n| n <= now_ms));
        let Some(mut t) = due else {
            return Ok(Fired::NotDue);
        };
        let fired = if last_ticket_open(&tx, &t)? {
            t.skipped_ms = Some(now_ms);
            Fired::Skipped
        } else {
            Fired::Created(create_from_trigger(&tx, &mut t, title, now_ms)?)
        };
        t.next_run_ms = Some(next_ms);
        update_trigger_row(&tx, &t)?;
        tx.commit()?;
        Ok(fired)
    }

    /// Like `fire_trigger`, but whether or not it is due or on, and without
    /// moving the due time. Last ticket still open: `Skipped`, nothing written.
    pub fn run_trigger_now(&mut self, id: u32, title: &str, now_ms: u64) -> Result<Fired> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut t = load_trigger(&tx, id)?.ok_or_else(|| anyhow!("no schedule {id}"))?;
        if last_ticket_open(&tx, &t)? {
            return Ok(Fired::Skipped);
        }
        let ticket = create_from_trigger(&tx, &mut t, title, now_ms)?;
        update_trigger_row(&tx, &t)?;
        tx.commit()?;
        Ok(Fired::Created(ticket))
    }

    /// Raw stored board config JSON. `None` project = global defaults.
    pub fn config_raw(&self, project: Option<&str>) -> Result<Option<Value>> {
        let key = project.unwrap_or(GLOBAL_CONFIG_KEY);
        let s: Option<String> = self
            .conn
            .query_row(
                "SELECT json FROM board_config WHERE project_id = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        s.map(|s| serde_json::from_str(&s).context("parse stored board config"))
            .transpose()
    }

    pub fn set_config_raw(&mut self, project: Option<&str>, v: &Value) -> Result<()> {
        let key = project.unwrap_or(GLOBAL_CONFIG_KEY);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.conn.execute(
            "INSERT INTO board_config (project_id, json, updated_ms) VALUES (?1, ?2, ?3) \
             ON CONFLICT(project_id) DO UPDATE SET json = ?2, updated_ms = ?3",
            params![key, v.to_string(), now],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tickets::proof::{CriterionResult, ProofOutcome};
    use crate::tickets::trigger::Schedule;
    use crate::tickets::StepStatus;
    use crate::tickets::{ModelTier, PickedBy};
    use hmux_core::must_ask::{LEVEL_SCALE, OLD_LEVEL_SCALE};
    use serde_json::json;

    fn nt(title: &str) -> NewTicket {
        NewTicket {
            title: title.into(),
            description: String::new(),
            acceptance: String::new(),
            created_by: CreatedBy::User,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: Vec::new(),
            kind: TicketKind::Task,
            parent_id: None,
        }
    }

    fn to_state(db: &mut Db, id: u32, s: TicketState) {
        db.transition("A", id, |t| {
            t.state = s;
            Ok(vec![])
        })
        .unwrap();
    }

    fn step(n: u32, title: &str) -> PlanStep {
        PlanStep {
            n,
            title: title.into(),
            files: vec!["src/a.rs".into(), "src/new.rs".into()],
            new_files: vec!["src/new.rs".into()],
            change: "do it".into(),
            check: "cargo test".into(),
            sub: None,
            status: StepStatus::Todo,
            note: String::new(),
        }
    }

    #[test]
    fn design_and_plan_round_trip() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let plan = vec![step(2, "second"), step(1, "first"), step(3, "third")];
        db.set_design("A", 1, "the design").unwrap();
        db.set_plan("A", 1, &plan).unwrap();
        let t = db.ticket("A", 1).unwrap().unwrap();
        assert_eq!(t.design, "the design");
        assert_eq!(t.plan, plan);
        assert!(db.set_design("A", 9, "x").is_err());
    }

    #[test]
    fn plan_stage_order() {
        use super::super::plan_stage;
        let mut db = Db::open_in_memory().unwrap();
        let mut t = db.create_ticket("A", nt("one"), 1).unwrap();
        assert_eq!(plan_stage(&t, false), "talk");
        assert_eq!(plan_stage(&t, true), "design");
        t.design = "d".into();
        assert_eq!(plan_stage(&t, false), "plan");
        t.design.clear();
        t.plan.push(step(1, "s"));
        assert_eq!(plan_stage(&t, false), "approve");
        t.plan_approved_ms = Some(1);
        assert_eq!(plan_stage(&t, true), "approved");
    }

    #[test]
    fn plan_change_round_trips_and_clears() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let c = PlanChange {
            n: 2,
            reason: "api differs".into(),
            after: step(2, "revised"),
        };
        db.set_plan_change("A", 1, Some(&c)).unwrap();
        assert_eq!(db.ticket("A", 1).unwrap().unwrap().plan_change, Some(c));
        db.set_plan_change("A", 1, None).unwrap();
        assert_eq!(db.ticket("A", 1).unwrap().unwrap().plan_change, None);
    }

    #[test]
    fn plan_approved_ms_written_by_transition() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        db.transition("A", 1, |t| {
            t.plan_approved_ms = Some(77);
            Ok(vec![])
        })
        .unwrap();
        assert_eq!(
            db.ticket("A", 1).unwrap().unwrap().plan_approved_ms,
            Some(77)
        );
    }

    #[test]
    fn old_rows_read_empty_plan() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            for m in &MIGRATIONS[..MIGRATIONS.len() - 1] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [(MIGRATIONS.len() - 1) as i64],
            )
            .unwrap();
            conn.execute_batch(
                "INSERT INTO tickets (project_id, id, title, description, acceptance, state, \
                 position, created_by, proposed, behind_base, created_ms, updated_ms) \
                 VALUES ('A', 1, 'old', '', '', 'backlog', 1, 'user', 0, 0, 1, 1);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        let t = db.ticket("A", 1).unwrap().unwrap();
        assert_eq!(t.design, "");
        assert!(t.plan.is_empty());
        assert_eq!(t.plan_approved_ms, None);
        assert_eq!(t.plan_change, None);
    }

    #[test]
    fn model_pick_round_trips_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        let pick = ModelPick {
            tier: ModelTier::Stronger,
            reason: "Changes merging.".into(),
            by: PickedBy::Planner,
        };
        {
            let mut db = Db::open(&p).unwrap();
            db.create_ticket("A", nt("one"), 1).unwrap();
            assert_eq!(db.ticket("A", 1).unwrap().unwrap().model_pick, None);
            db.set_model_pick("A", 1, Some(&pick)).unwrap();
            db.set_plan("A", 1, &[]).unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert_eq!(db.ticket("A", 1).unwrap().unwrap().model_pick, Some(pick));
        db.set_model_pick("A", 1, None).unwrap();
        assert_eq!(db.ticket("A", 1).unwrap().unwrap().model_pick, None);
    }

    #[test]
    fn an_older_ticket_has_no_model_pick() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            for m in &MIGRATIONS[..22] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute("INSERT INTO schema_version (version) VALUES (22)", [])
                .unwrap();
            conn.execute_batch(
                "INSERT INTO tickets (project_id, id, title, description, acceptance, state, \
                 position, created_by, proposed, behind_base, created_ms, updated_ms) \
                 VALUES ('A', 1, 'old', '', '', 'backlog', 1, 'user', 0, 0, 1, 1);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert_eq!(db.ticket("A", 1).unwrap().unwrap().model_pick, None);
    }

    #[test]
    fn auto_plan_round_trips_every_phase() {
        let mut db = Db::open_in_memory().unwrap();
        let t = db.create_ticket("A", nt("one"), 1).unwrap();
        assert_eq!(db.auto_plan("A", t.id).unwrap(), None);
        for phase in Phase::ALL {
            let a = AutoPlan {
                phase,
                attempts: 1,
                chat: Some("c".into()),
                question: Some("q".into()),
                checker: Some("k".into()),
                checks: 2,
                check_failures: 1,
                asks: vec![PlanQuestion {
                    question: "q".into(),
                    detail: "d".into(),
                    choices: vec![PlanChoice {
                        name: "a".into(),
                        line: "l".into(),
                    }],
                }],
            };
            db.set_auto_plan("A", t.id, &a).unwrap();
            assert_eq!(db.auto_plan("A", t.id).unwrap(), Some(a.clone()));
            assert_eq!(db.auto_plans("A").unwrap().get(&t.id), Some(&a));
        }
        db.exec("UPDATE ticket_autoplans SET phase = 'from_the_future'");
        assert_eq!(
            db.auto_plan("A", t.id).unwrap().unwrap().phase,
            Phase::Manual
        );
    }

    #[test]
    fn auto_plan_row_goes_with_its_ticket() {
        let mut db = Db::open_in_memory().unwrap();
        let t = db.create_ticket("A", nt("one"), 1).unwrap();
        db.set_auto_plan("A", t.id, &AutoPlan::new(Phase::Queued))
            .unwrap();
        db.delete_ticket("A", t.id, 2).unwrap();
        assert_eq!(db.auto_plan("A", t.id).unwrap(), None);
    }

    #[test]
    fn auto_plan_chat_release_clears_only_its_rows() {
        let mut db = Db::open_in_memory().unwrap();
        for (p, chat) in [("A", "c1"), ("A", "c2"), ("B", "c1")] {
            let id = db.create_ticket(p, nt("e"), 1).unwrap().id;
            let a = AutoPlan {
                chat: Some(chat.into()),
                ..AutoPlan::new(Phase::Queued)
            };
            db.set_auto_plan(p, id, &a).unwrap();
        }
        assert_eq!(db.release_auto_plan_chat("c1").unwrap(), ["A", "B"]);
        assert_eq!(db.auto_plan("A", 1).unwrap().unwrap().chat, None);
        assert_eq!(
            db.auto_plan("A", 2).unwrap().unwrap().chat.as_deref(),
            Some("c2")
        );
    }

    #[test]
    fn auto_plan_table_reaches_an_older_db() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            for m in &MIGRATIONS[..MIGRATIONS.len() - 2] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [(MIGRATIONS.len() - 2) as i64],
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert!(db.auto_plans("A").unwrap().is_empty());
    }

    #[test]
    fn plan_agent_round_trips() {
        let mut db = Db::open_in_memory().unwrap();
        let t = db.create_ticket("A", nt("one"), 1).unwrap();
        db.set_plan_agent("A", t.id, "p1").unwrap();
        assert_eq!(db.plan_agent("A", t.id).unwrap().as_deref(), Some("p1"));
        assert_eq!(
            db.plan_by_agent("p1").unwrap(),
            Some(("A".to_string(), t.id))
        );
        db.clear_plan("A", t.id).unwrap();
        assert_eq!(db.plan_agent("A", t.id).unwrap(), None);
    }

    #[test]
    fn set_plan_agent_replaces() {
        let mut db = Db::open_in_memory().unwrap();
        let t = db.create_ticket("A", nt("one"), 1).unwrap();
        db.set_plan_agent("A", t.id, "p1").unwrap();
        db.set_plan_agent("A", t.id, "p2").unwrap();
        assert_eq!(db.plan_agent("A", t.id).unwrap().as_deref(), Some("p2"));
        assert_eq!(db.plan_by_agent("p1").unwrap(), None);
    }

    #[test]
    fn plan_by_agent_unknown_is_none() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.plan_by_agent("nope").unwrap(), None);
    }

    #[test]
    fn deleting_ticket_clears_plan() {
        let mut db = Db::open_in_memory().unwrap();
        let t = db.create_ticket("A", nt("one"), 1).unwrap();
        db.set_plan_agent("A", t.id, "p1").unwrap();
        db.delete_ticket("A", t.id, 9).unwrap();
        assert_eq!(db.plan_by_agent("p1").unwrap(), None);
    }

    #[test]
    fn ids_are_per_project_and_sequential() {
        let mut db = Db::open_in_memory().unwrap();
        let a1 = db.create_ticket("A", nt("one"), 1).unwrap();
        let b1 = db.create_ticket("B", nt("x"), 1).unwrap();
        let a2 = db.create_ticket("A", nt("two"), 2).unwrap();
        assert_eq!((a1.id, b1.id, a2.id), (1, 1, 2));
        assert_eq!(a2.state, TicketState::Backlog);
        assert!(a2.position > a1.position);
    }

    #[test]
    fn ids_never_reused_after_delete() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        db.create_ticket("A", nt("two"), 2).unwrap();
        to_state(&mut db, 2, TicketState::Done);
        db.delete_ticket("A", 2, 9).unwrap();
        assert_eq!(db.create_ticket("A", nt("three"), 3).unwrap().id, 3);
    }

    #[test]
    fn transition_writes_event_atomically() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let r = db.transition("A", 1, |_| anyhow::bail!("nope"));
        assert!(r.is_err());
        assert_eq!(
            db.ticket("A", 1).unwrap().unwrap().state,
            TicketState::Backlog
        );
        assert_eq!(db.events("A", 1).unwrap().len(), 1);
        db.transition("A", 1, |t| {
            t.state = TicketState::InProgress;
            Ok(vec![("state".into(), json!({"to":"in_progress"}))])
        })
        .unwrap();
        assert_eq!(db.events("A", 1).unwrap().last().unwrap().kind, "state");
    }

    #[test]
    fn transition_with_run_is_atomic() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let mut run = Run {
            id: 0,
            ticket_id: 1,
            project_id: "A".into(),
            agent_id: "agent-1".into(),
            branch: "b".into(),
            worktree_path: PathBuf::from("/w"),
            base_sha: "s".into(),
            config_json: "{}".into(),
            started_ms: 1,
            ended_ms: None,
            outcome: None,
            nudges: 0,
            check_failures: 0,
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
        };
        run.id = db.insert_run(&run).unwrap();
        let mut bumped = run.clone();
        bumped.nudges = 5;
        bumped.ended_ms = Some(9);
        bumped.outcome = Some("reset".into());
        // closure error: neither the ticket nor the run changes
        let r = db.transition_with_run("A", 1, |_| anyhow::bail!("nope"), Some(&bumped));
        assert!(r.is_err());
        assert_eq!(db.active_run("A", 1).unwrap().unwrap().nudges, 0);
        // success: ticket, event and run land together; event keeps the run id
        db.transition_with_run(
            "A",
            1,
            |t| {
                t.state = TicketState::InProgress;
                Ok(vec![("state".into(), json!({"to": "in_progress"}))])
            },
            Some(&bumped),
        )
        .unwrap();
        assert_eq!(
            db.ticket("A", 1).unwrap().unwrap().state,
            TicketState::InProgress
        );
        assert!(db.active_run("A", 1).unwrap().is_none());
        let ev = db.events("A", 1).unwrap();
        assert_eq!(ev.last().unwrap().run_id, Some(run.id));
        let got = db.run_by_agent("agent-1").unwrap();
        assert!(got.is_none(), "ended run is no longer active");
        assert!(
            db.any_run_by_agent("agent-1").unwrap(),
            "but it is still history"
        );
        assert!(!db.any_run_by_agent("agent-9").unwrap());
    }

    #[test]
    fn delete_removes_ticket_in_any_state() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        to_state(&mut db, 1, TicketState::InProgress);
        db.delete_ticket("A", 1, 9).unwrap();
        assert!(db.ticket("A", 1).unwrap().is_none());
        let events = db.events("A", 1).unwrap();
        assert_eq!(events.last().unwrap().kind, "deleted", "history is kept");
        assert!(db.delete_ticket("A", 1, 9).is_err(), "already gone");
    }

    #[test]
    fn reopen_keeps_data_and_schema_version() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let mut db = Db::open(&p).unwrap();
            db.create_ticket("A", nt("one"), 1).unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert_eq!(db.ticket("A", 1).unwrap().unwrap().title, "one");
        let v: i64 = db
            .conn
            .query_row("SELECT version FROM schema_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }

    #[test]
    fn created_by_ticket_roundtrips() {
        let mut db = Db::open_in_memory().unwrap();
        let mut n = nt("child");
        n.created_by = CreatedBy::Ticket(7);
        n.proposed = true;
        db.create_ticket("A", n, 1).unwrap();
        let t = db.ticket("A", 1).unwrap().unwrap();
        assert_eq!(t.created_by, CreatedBy::Ticket(7));
        assert!(t.proposed);
    }

    #[test]
    fn screenshots_roundtrip() {
        let mut db = Db::open_in_memory().unwrap();
        let mut n = nt("shots");
        n.screenshots = vec!["/d/a.png".into(), "/d/b.jpg".into()];
        db.create_ticket("A", n, 1).unwrap();
        db.create_ticket("A", nt("none"), 1).unwrap();
        let t = db.ticket("A", 1).unwrap().unwrap();
        assert_eq!(t.screenshots, vec!["/d/a.png", "/d/b.jpg"]);
        assert!(db.ticket("A", 2).unwrap().unwrap().screenshots.is_empty());
    }

    #[test]
    fn v1_db_migrates_with_no_screenshots() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.execute_batch(
                "CREATE TABLE schema_version (version INTEGER NOT NULL); \
                 INSERT INTO schema_version (version) VALUES (1); \
                 INSERT INTO tickets VALUES ('A', 1, 'old', '', '', 'backlog', NULL, 1, NULL, \
                 'user', 0, NULL, 0, 1, 1);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        let t = db.ticket("A", 1).unwrap().unwrap();
        assert_eq!(t.title, "old");
        assert!(t.screenshots.is_empty());
    }

    #[test]
    fn old_db_migrates_kind_task() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            for m in &MIGRATIONS[..MIGRATIONS.len() - 1] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [(MIGRATIONS.len() - 1) as i64],
            )
            .unwrap();
            conn.execute_batch(
                "INSERT INTO tickets (project_id, id, title, description, acceptance, state, \
                 position, created_by, proposed, behind_base, created_ms, updated_ms) \
                 VALUES ('A', 1, 'old', '', '', 'backlog', 1, 'user', 0, 0, 1, 1); \
                 INSERT INTO ticket_runs (project_id, ticket_id, agent_id, branch, worktree_path, \
                 base_sha, config_json, started_ms, nudges, check_failures, created_count) \
                 VALUES ('A', 1, 'old', 'b', '/w', 's', '{}', 1, 0, 0, 0);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        let t = db.ticket("A", 1).unwrap().unwrap();
        assert_eq!(t.kind, TicketKind::Task);
        assert_eq!(t.parent_id, None);
        assert_eq!(db.last_run("A", 1).unwrap().unwrap().conflict_attempts, 0);
    }

    #[test]
    fn children_lists_by_parent_in_id_order() {
        let mut db = Db::open_in_memory().unwrap();
        let mut epic = nt("epic");
        epic.kind = TicketKind::Epic;
        db.create_ticket("A", epic, 1).unwrap();
        for (title, parent) in [("c1", Some(1)), ("loose", None), ("c2", Some(1))] {
            let mut n = nt(title);
            n.parent_id = parent;
            db.create_ticket("A", n, 1).unwrap();
        }
        let mut other = nt("other project");
        other.parent_id = Some(1);
        db.create_ticket("B", other, 1).unwrap();
        let kids = db.children("A", 1).unwrap();
        assert_eq!(kids.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2, 4]);
        assert!(kids.iter().all(|t| t.parent_id == Some(1)));
        assert_eq!(db.ticket("A", 1).unwrap().unwrap().kind, TicketKind::Epic);
        assert!(db.children("A", 2).unwrap().is_empty());
    }

    #[test]
    fn sub_no_backfills_existing_subtasks() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            // Everything before the sub_no migration (later ones run on open).
            let sub_no = MIGRATIONS
                .iter()
                .position(|m| m.contains("ADD COLUMN sub_no"))
                .unwrap();
            for m in &MIGRATIONS[..sub_no] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [sub_no as i64],
            )
            .unwrap();
            // epic 1, flat 2, subs 3,5 of epic 1, epic 4, sub 6 of epic 4,
            // and a sub of epic 1 in another project.
            let rows = [
                ("A", 1, "epic", "NULL"),
                ("A", 2, "task", "NULL"),
                ("A", 3, "task", "1"),
                ("A", 4, "epic", "NULL"),
                ("A", 5, "task", "1"),
                ("A", 6, "task", "4"),
                ("B", 7, "task", "1"),
            ];
            for (proj, id, kind, parent) in rows {
                conn.execute_batch(&format!(
                    "INSERT INTO tickets (project_id, id, title, description, acceptance, state, \
                     position, created_by, proposed, behind_base, created_ms, updated_ms, kind, parent_id) \
                     VALUES ('{proj}', {id}, 't', '', '', 'backlog', {id}, 'user', 0, 0, 1, 1, '{kind}', {parent});"
                ))
                .unwrap();
            }
        }
        let db = Db::open(&p).unwrap();
        let no = |proj: &str, id| db.ticket(proj, id).unwrap().unwrap().sub_no;
        assert_eq!(no("A", 1), None);
        assert_eq!(no("A", 2), None);
        assert_eq!(no("A", 3), Some(1));
        assert_eq!(no("A", 5), Some(2));
        assert_eq!(no("A", 6), Some(1));
        assert_eq!(no("B", 7), Some(1));
    }

    #[test]
    fn sub_no_never_reused_after_delete() {
        let mut db = Db::open_in_memory().unwrap();
        let mut epic = nt("epic");
        epic.kind = TicketKind::Epic;
        db.create_ticket("A", epic, 1).unwrap();
        let mut ids = vec![];
        for title in ["a", "b", "c"] {
            let mut n = nt(title);
            n.parent_id = Some(1);
            ids.push(db.create_ticket("A", n, 1).unwrap());
        }
        assert_eq!(
            ids.iter().map(|t| t.sub_no).collect::<Vec<_>>(),
            vec![Some(1), Some(2), Some(3)]
        );
        assert_eq!(db.create_ticket("A", nt("flat"), 1).unwrap().sub_no, None);
        db.conn
            .execute(
                "DELETE FROM tickets WHERE project_id = 'A' AND id = ?1",
                [ids[2].id],
            )
            .unwrap();
        let mut n = nt("d");
        n.parent_id = Some(1);
        assert_eq!(db.create_ticket("A", n, 1).unwrap().sub_no, Some(4));
    }

    #[test]
    fn conflict_attempts_roundtrips() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let mut run = run_for("A", 1, "ag");
        run.id = db.insert_run(&run).unwrap();
        run.conflict_attempts = 2;
        db.update_run(&run).unwrap();
        assert_eq!(db.last_run("A", 1).unwrap().unwrap().conflict_attempts, 2);
    }

    #[test]
    fn starts_after_roundtrips() {
        let mut db = Db::open_in_memory().unwrap();
        let mut n = nt("child");
        n.starts_after = vec![Wait::Ticket(7), branch("planning-page")];
        db.create_ticket("A", n.clone(), 1).unwrap();
        assert_eq!(
            db.ticket("A", 1).unwrap().unwrap().starts_after,
            n.starts_after
        );
        db.transition("A", 1, |t| {
            t.starts_after = Vec::new();
            Ok(vec![])
        })
        .unwrap();
        assert!(db.ticket("A", 1).unwrap().unwrap().starts_after.is_empty());
    }

    fn branch(name: &str) -> Wait {
        Wait::Branch(crate::tickets::BranchWait {
            name: name.into(),
            tip: Some("abc".into()),
            own: true,
            state: crate::tickets::BranchState::Open,
        })
    }

    #[test]
    fn old_single_start_after_becomes_a_list() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL)")
                .unwrap();
            let waits = MIGRATIONS
                .iter()
                .position(|m| m.contains("ADD COLUMN waits"))
                .unwrap();
            for m in &MIGRATIONS[..waits] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute("INSERT INTO schema_version (version) VALUES (?1)", [waits])
                .unwrap();
            conn.execute_batch(
                "INSERT INTO tickets (project_id, id, title, description, acceptance, state, \
                 position, created_by, proposed, behind_base, created_ms, updated_ms, starts_after) \
                 VALUES ('A', 1, 't', '', '', 'backlog', 1, 'user', 0, 0, 1, 1, 3), \
                        ('A', 2, 'u', '', '', 'backlog', 2, 'user', 0, 0, 1, 1, NULL)",
            )
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let waits = |id| db.ticket("A", id).unwrap().unwrap().starts_after;
        assert_eq!(waits(1), [Wait::Ticket(3)]);
        assert!(waits(2).is_empty());
    }

    #[test]
    fn deleting_a_ticket_hands_its_waits_on() {
        let mut db = Db::open_in_memory().unwrap();
        let mut add = |waits: Vec<Wait>| {
            let mut n = nt("t");
            n.starts_after = waits;
            db.create_ticket("A", n, 1).unwrap().id
        };
        let first = add(vec![]);
        let middle = add(vec![Wait::Ticket(first), branch("b")]);
        let last = add(vec![Wait::Ticket(middle), Wait::Ticket(first)]);
        db.delete_ticket("A", middle, 2).unwrap();
        assert_eq!(
            db.ticket("A", last).unwrap().unwrap().starts_after,
            [Wait::Ticket(first), branch("b")]
        );
    }

    fn run_for(project: &str, ticket: u32, agent: &str) -> Run {
        Run {
            id: 0,
            ticket_id: ticket,
            project_id: project.into(),
            agent_id: agent.into(),
            branch: "b".into(),
            worktree_path: PathBuf::from("/w"),
            base_sha: "s".into(),
            config_json: "{}".into(),
            started_ms: 1,
            ended_ms: None,
            outcome: None,
            nudges: 0,
            check_failures: 0,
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

    #[test]
    fn ticket_tabs_name_the_latest_ticket_of_each_tab() {
        let mut db = Db::open_in_memory().unwrap();
        for t in ["one", "two", "three"] {
            db.create_ticket("A", nt(t), 1).unwrap();
        }
        assert!(db.ticket_tabs().unwrap().is_empty());
        db.insert_run(&run_for("A", 1, "ag")).unwrap();
        db.insert_run(&run_for("A", 2, "other")).unwrap();
        db.insert_run(&run_for("A", 3, "ag")).unwrap();
        db.conn
            .execute(
                "UPDATE tickets SET parent_id = 1, sub_no = 4 WHERE id = 2",
                [],
            )
            .unwrap();
        assert_eq!(
            db.ticket_tabs().unwrap(),
            [("other", "T-1.4"), ("ag", "T-3")].map(|(a, l)| (a.to_string(), l.to_string()))
        );
    }

    #[test]
    fn migration_adds_review_columns() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let id = db.insert_run(&run_for("A", 1, "ag")).unwrap();
        let r = db.active_run("A", 1).unwrap().unwrap();
        assert_eq!((r.id, r.review_rounds, r.review_raised), (id, 0, 0));
        assert_eq!(r.review_agent_id, None);
        // An upgraded DB (before the migration) gets the same defaults.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            for m in &MIGRATIONS[..MIGRATIONS.len() - 1] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [(MIGRATIONS.len() - 1) as i64],
            )
            .unwrap();
            conn.execute_batch(
                "INSERT INTO ticket_runs (project_id, ticket_id, agent_id, branch, worktree_path, \
                 base_sha, config_json, started_ms, nudges, check_failures, created_count) \
                 VALUES ('A', 1, 'old', 'b', '/w', 's', '{}', 1, 0, 0, 0);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        let r = db.last_run("A", 1).unwrap().unwrap();
        assert_eq!((r.review_rounds, r.review_raised), (0, 0));
        assert_eq!(r.review_agent_id, None);
    }

    #[test]
    fn set_review_agent_round_trips() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        db.insert_run(&run_for("A", 1, "ag")).unwrap();
        db.set_review_agent("A", 1, Some("rv-1")).unwrap();
        let r = db.run_by_review_agent("rv-1").unwrap().unwrap();
        assert_eq!(r.review_agent_id.as_deref(), Some("rv-1"));
        assert_eq!(r.agent_id, "ag", "ticket agent untouched");
        assert!(db.run_by_review_agent("other").unwrap().is_none());
        db.set_review_agent("A", 1, None).unwrap();
        assert!(db.run_by_review_agent("rv-1").unwrap().is_none());
        assert!(db.set_review_agent("A", 9, Some("x")).is_err());
    }

    fn a_proof(ticket: u32, result: CriterionResult) -> NewProof {
        NewProof {
            project_id: "A".into(),
            ticket_id: ticket,
            run_id: 1,
            title: "one".into(),
            sha: "s".into(),
            base_sha: "b".into(),
            dir: "/proofs/1".into(),
            report: ProofReport {
                outcome: ProofOutcome::Partly,
                reason: None,
                criteria: vec![Criterion {
                    text: "feels fast".into(),
                    own_reading: false,
                    result,
                    saw: "quick".into(),
                    expected: None,
                    script: None,
                    keeps: false,
                    shots: vec![],
                    output: String::new(),
                    looked_ms: None,
                }],
                findings: vec![],
                notes: vec!["n".into()],
            },
            submission: Submission::default(),
            started_ms: 1,
            ended_ms: 2,
        }
    }

    #[test]
    fn a_database_from_before_proof_migrates_and_reads() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            let proof = MIGRATIONS
                .iter()
                .position(|m| m.contains("ADD COLUMN proof_agent_id"))
                .unwrap();
            for m in &MIGRATIONS[..proof] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [proof as i64],
            )
            .unwrap();
            conn.execute_batch(
                "INSERT INTO ticket_runs (project_id, ticket_id, agent_id, branch, worktree_path, \
                 base_sha, config_json, started_ms, nudges, check_failures, created_count) \
                 VALUES ('A', 1, 'old', 'b', '/w', 's', '{}', 1, 0, 0, 0);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        let r = db.last_run("A", 1).unwrap().unwrap();
        assert_eq!(
            (r.proof_rounds, r.proof_agent_id, r.proved_sha),
            (0, None, None)
        );
        assert!(db.last_proof("A", 1).unwrap().is_none());
    }

    #[test]
    fn checked_sha_round_trips_and_survives_update_run() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let run = db.insert_run(&run_for("A", 1, "ag")).unwrap();
        assert_eq!(db.checked_sha(run).unwrap(), None);
        db.set_checked_sha(run, "abc").unwrap();
        let r = db.active_run("A", 1).unwrap().unwrap();
        db.update_run(&r).unwrap();
        assert_eq!(db.checked_sha(run).unwrap().as_deref(), Some("abc"));
    }

    #[test]
    fn run_diff_round_trips_and_survives_update_run() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let run = db.insert_run(&run_for("A", 1, "ag")).unwrap();
        assert_eq!(db.run_diff(run).unwrap(), None);
        db.set_run_diff(run, "abc", [2, 4, 1]).unwrap();
        let r = db.active_run("A", 1).unwrap().unwrap();
        db.update_run(&r).unwrap();
        assert_eq!(db.run_diff(run).unwrap(), Some(("abc".into(), [2, 4, 1])));
    }

    #[test]
    fn proof_fields_and_proofs_round_trip() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let run = db.insert_run(&run_for("A", 1, "ag")).unwrap();
        db.set_proof_agent("A", 1, Some("pv-1")).unwrap();
        assert_eq!(
            db.run_by_proof_agent("pv-1").unwrap().unwrap().agent_id,
            "ag"
        );
        db.set_proved_sha(run, Some("abc")).unwrap();
        let mut r = db.active_run("A", 1).unwrap().unwrap();
        assert_eq!(r.proved_sha.as_deref(), Some("abc"));
        r.proof_rounds = 2;
        db.update_run(&r).unwrap();
        assert_eq!(db.active_run("A", 1).unwrap().unwrap().proof_rounds, 2);
        assert!(db.proving_runs("A").unwrap().is_empty());
        db.conn
            .execute(
                "UPDATE tickets SET state = 'review', sub_status = 'proving'",
                [],
            )
            .unwrap();
        assert_eq!(db.proving_runs("A").unwrap().len(), 1);
        let new = a_proof(1, CriterionResult::Proved);
        let id = db.add_proof(&new).unwrap();
        let got = db.last_proof("A", 1).unwrap().unwrap();
        assert_eq!((got.id, &got.report), (id, &new.report));
        assert_eq!(got.dir, new.dir);
        db.delete_ticket("A", 1, 9).unwrap();
        assert!(db.run_by_proof_agent("pv-1").unwrap().is_none());
        assert!(db.last_proof("A", 1).unwrap().is_some(), "proofs stay");
    }

    #[test]
    fn open_looks_uses_the_last_proof_and_drops_a_looked_at_one() {
        let mut db = Db::open_in_memory().unwrap();
        db.add_proof(&a_proof(1, CriterionResult::NeedsYou))
            .unwrap();
        db.add_proof(&a_proof(1, CriterionResult::Proved)).unwrap();
        db.add_proof(&a_proof(2, CriterionResult::Proved)).unwrap();
        let second = db
            .add_proof(&a_proof(2, CriterionResult::NeedsMac))
            .unwrap();
        let open: Vec<i64> = db.open_looks("A").unwrap().iter().map(|p| p.id).collect();
        assert_eq!(open, [second]);
        db.set_looked(second, 0, 5).unwrap();
        assert!(db.open_looks("A").unwrap().is_empty());
        assert!(db.set_looked(second, 3, 5).is_err());
    }

    #[test]
    fn old_database_without_column_migrates() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            for m in &MIGRATIONS[..MIGRATIONS.len() - 1] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [(MIGRATIONS.len() - 1) as i64],
            )
            .unwrap();
            conn.execute_batch(
                "INSERT INTO tickets (project_id, id, title, description, acceptance, state, \
                 position, created_by, proposed, behind_base, created_ms, updated_ms) \
                 VALUES ('A', 1, 'old', '', '', 'backlog', 1, 'user', 0, 0, 1, 1);",
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert!(db.ticket("A", 1).unwrap().unwrap().starts_after.is_empty());
        let v: i64 = db
            .conn
            .query_row("SELECT version FROM schema_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v as usize, MIGRATIONS.len());
    }

    #[test]
    fn archive_done_hides_only_done_tickets() {
        let mut db = Db::open_in_memory().unwrap();
        for t in ["a", "b", "c"] {
            db.create_ticket("A", nt(t), 1).unwrap();
        }
        to_state(&mut db, 1, TicketState::Done);
        to_state(&mut db, 2, TicketState::Done);
        assert_eq!(db.archive_done("A").unwrap(), 2);
        let ids: Vec<u32> = db.tickets("A").unwrap().iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![3]);
        // Still loadable by id; a second archive finds nothing.
        assert!(db.ticket("A", 1).unwrap().is_some());
        assert_eq!(db.archive_done("A").unwrap(), 0);
        // Other projects are untouched.
        db.create_ticket("B", nt("x"), 1).unwrap();
        db.transition("B", 1, |t| {
            t.state = TicketState::Done;
            Ok(vec![])
        })
        .unwrap();
        assert_eq!(db.archive_done("A").unwrap(), 0);
        assert_eq!(db.tickets("B").unwrap().len(), 1);
    }

    #[test]
    fn done_tickets_list_newest_first() {
        let mut db = Db::open_in_memory().unwrap();
        for t in ["a", "b", "c"] {
            db.create_ticket("A", nt(t), 1).unwrap();
        }
        for (id, ms) in [(1, 30), (2, 10), (3, 20)] {
            db.transition("A", id, |t| {
                t.state = TicketState::Done;
                t.updated_ms = ms;
                Ok(vec![])
            })
            .unwrap();
        }
        let ids: Vec<u32> = db.tickets("A").unwrap().iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![1, 3, 2]);
    }

    #[test]
    fn reorder_backlog_and_listing_order() {
        let mut db = Db::open_in_memory().unwrap();
        for n in ["a", "b", "c"] {
            db.create_ticket("A", nt(n), 1).unwrap();
        }
        to_state(&mut db, 1, TicketState::Review);
        db.reorder_backlog("A", &[3, 2]).unwrap();
        let ids: Vec<u32> = db.tickets("A").unwrap().iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![3, 2, 1]);
    }

    #[test]
    fn runs_and_checks_roundtrip() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let mut run = Run {
            id: 0,
            ticket_id: 1,
            project_id: "A".into(),
            agent_id: "tab1".into(),
            branch: "b".into(),
            worktree_path: "/tmp/w".into(),
            base_sha: "abc".into(),
            config_json: "{}".into(),
            started_ms: 5,
            ended_ms: None,
            outcome: None,
            nudges: 0,
            check_failures: 0,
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
        };
        run.id = db.insert_run(&run).unwrap();
        assert_eq!(db.active_run("A", 1).unwrap().unwrap(), run);
        assert_eq!(db.run_by_agent("tab1").unwrap().unwrap().id, run.id);
        run.nudges = 1;
        run.ended_ms = Some(9);
        db.update_run(&run).unwrap();
        assert!(db.active_run("A", 1).unwrap().is_none());
        let c = CheckRecord {
            run_id: run.id,
            command: "make".into(),
            exit_code: Some(1),
            timed_out: false,
            output_tail: "boom".into(),
            started_ms: 1,
            ended_ms: 2,
        };
        db.add_check(&c).unwrap();
        assert_eq!(db.checks(run.id).unwrap(), vec![c]);
    }

    #[test]
    fn config_raw_global_and_project() {
        let mut db = Db::open_in_memory().unwrap();
        assert!(db.config_raw(None).unwrap().is_none());
        db.set_config_raw(None, &json!({"a":1})).unwrap();
        db.set_config_raw(Some("A"), &json!({"a":2})).unwrap();
        db.set_config_raw(Some("A"), &json!({"a":3})).unwrap();
        assert_eq!(db.config_raw(None).unwrap().unwrap(), json!({"a":1}));
        assert_eq!(db.config_raw(Some("A")).unwrap().unwrap(), json!({"a":3}));
    }

    fn input(name: &str) -> TriggerInput {
        TriggerInput {
            name: name.into(),
            schedule: Schedule::Hours { n: 6 },
            description: "run the checks".into(),
            acceptance: "all green".into(),
            enabled: true,
        }
    }

    /// A schedule in project "A" due at 100.
    fn due_trigger(db: &mut Db) -> u32 {
        db.create_trigger("A", &input("QA"), Some(100)).unwrap().id
    }

    fn get_trigger(db: &Db, id: u32) -> Trigger {
        db.trigger("A", id).unwrap().unwrap()
    }

    fn created(f: Fired) -> Ticket {
        match f {
            Fired::Created(t) => t,
            other => panic!("expected a ticket, got {other:?}"),
        }
    }

    #[test]
    fn trigger_round_trips() {
        let mut db = Db::open_in_memory().unwrap();
        let a = db.create_trigger("A", &input("one"), Some(100)).unwrap();
        let mut off = input("two");
        off.enabled = false;
        off.schedule = Schedule::Days {
            days: vec![1, 5],
            at: "02:00".into(),
        };
        let b = db.create_trigger("B", &off, None).unwrap();
        assert_eq!(
            a,
            Trigger {
                id: a.id,
                project_id: "A".into(),
                name: "one".into(),
                schedule: Schedule::Hours { n: 6 },
                description: "run the checks".into(),
                acceptance: "all green".into(),
                enabled: true,
                next_run_ms: Some(100),
                last_ticket_id: None,
                last_ms: None,
                skipped_ms: None,
            }
        );
        assert_eq!((&b.schedule, b.enabled), (&off.schedule, false));
        assert_eq!(db.triggers("A").unwrap(), vec![a.clone()]);
        assert_eq!(db.all_triggers().unwrap(), vec![a.clone(), b.clone()]);
        assert_eq!(db.trigger("B", a.id).unwrap(), None, "other project");

        let edited = Trigger {
            name: "new".into(),
            schedule: off.schedule.clone(),
            description: "d".into(),
            acceptance: "a".into(),
            enabled: false,
            next_run_ms: None,
            last_ticket_id: Some(3),
            last_ms: Some(4),
            skipped_ms: Some(5),
            ..a.clone()
        };
        db.update_trigger(&edited).unwrap();
        assert_eq!(get_trigger(&db, a.id), edited);

        assert!(db.delete_trigger("B", a.id).is_err(), "other project");
        db.delete_trigger("A", a.id).unwrap();
        assert_eq!(db.all_triggers().unwrap(), vec![b]);
        assert!(db.update_trigger(&edited).is_err());
    }

    #[test]
    fn fire_creates_ticket_and_moves_due() {
        let mut db = Db::open_in_memory().unwrap();
        let id = due_trigger(&mut db);
        let t = created(db.fire_trigger(id, "QA 27 Dec", 150, 700).unwrap());
        assert_eq!(t.project_id, "A");
        assert_eq!(t.title, "QA 27 Dec");
        assert_eq!(t.description, "run the checks");
        assert_eq!(t.acceptance, "all green");
        assert_eq!(t.created_by, CreatedBy::Trigger(id));
        assert!(!t.proposed);
        assert_eq!(t.state, TicketState::Backlog);
        assert_eq!(db.ticket("A", t.id).unwrap(), Some(t.clone()));
        let tr = get_trigger(&db, id);
        assert_eq!(tr.next_run_ms, Some(700));
        assert_eq!(tr.last_ticket_id, Some(t.id));
        assert_eq!(tr.last_ms, Some(150));
        assert_eq!(tr.skipped_ms, None);
        // Deleting the schedule leaves its ticket.
        db.delete_trigger("A", id).unwrap();
        assert!(db.ticket("A", t.id).unwrap().is_some());
    }

    #[test]
    fn fire_twice_creates_one() {
        let mut db = Db::open_in_memory().unwrap();
        let id = due_trigger(&mut db);
        created(db.fire_trigger(id, "QA", 150, 700).unwrap());
        assert_eq!(db.fire_trigger(id, "QA", 150, 700).unwrap(), Fired::NotDue);
        assert_eq!(db.tickets("A").unwrap().len(), 1);
    }

    #[test]
    fn fire_ignores_off_unscheduled_and_missing() {
        let mut db = Db::open_in_memory().unwrap();
        let mut off = input("off");
        off.enabled = false;
        let off = db.create_trigger("A", &off, Some(100)).unwrap().id;
        let none = db.create_trigger("A", &input("none"), None).unwrap().id;
        for id in [off, none, 99] {
            assert_eq!(db.fire_trigger(id, "QA", 150, 700).unwrap(), Fired::NotDue);
        }
        assert!(db.tickets("A").unwrap().is_empty());
    }

    #[test]
    fn fire_skips_while_last_ticket_open() {
        for state in [TicketState::Backlog, TicketState::Blocked] {
            let mut db = Db::open_in_memory().unwrap();
            let id = due_trigger(&mut db);
            let t = created(db.fire_trigger(id, "QA", 150, 700).unwrap());
            to_state(&mut db, t.id, state);
            assert_eq!(db.fire_trigger(id, "QA", 800, 900).unwrap(), Fired::Skipped);
            let tr = get_trigger(&db, id);
            assert_eq!(tr.skipped_ms, Some(800), "{state:?}");
            assert_eq!(tr.next_run_ms, Some(900));
            assert_eq!((tr.last_ticket_id, tr.last_ms), (Some(t.id), Some(150)));
            assert_eq!(db.tickets("A").unwrap().len(), 1);
            // Once it is Done the next time creates again and clears the skip.
            to_state(&mut db, t.id, TicketState::Done);
            created(db.fire_trigger(id, "QA", 1000, 1100).unwrap());
            assert_eq!(get_trigger(&db, id).skipped_ms, None);
        }
    }

    #[test]
    fn fire_after_last_ticket_deleted_creates() {
        let mut db = Db::open_in_memory().unwrap();
        let id = due_trigger(&mut db);
        let first = created(db.fire_trigger(id, "QA", 150, 700).unwrap());
        db.delete_ticket("A", first.id, 9).unwrap();
        let second = created(db.fire_trigger(id, "QA", 800, 900).unwrap());
        assert_ne!(first.id, second.id);
    }

    #[test]
    fn fire_after_last_ticket_archived_creates() {
        let mut db = Db::open_in_memory().unwrap();
        let id = due_trigger(&mut db);
        let first = created(db.fire_trigger(id, "QA", 150, 700).unwrap());
        to_state(&mut db, first.id, TicketState::Done);
        db.archive_ticket("A", first.id).unwrap();
        assert!(db.tickets("A").unwrap().is_empty());
        created(db.fire_trigger(id, "QA", 800, 900).unwrap());
        assert!(db.archive_ticket("A", 99).is_err());
    }

    #[test]
    fn failed_fire_changes_nothing() {
        let mut db = Db::open_in_memory().unwrap();
        let id = due_trigger(&mut db);
        let before = get_trigger(&db, id);
        db.conn.execute_batch("DROP TABLE tickets").unwrap();
        assert!(db.fire_trigger(id, "QA", 150, 700).is_err());
        assert_eq!(get_trigger(&db, id), before);
    }

    #[test]
    fn run_now_leaves_due_time() {
        let mut db = Db::open_in_memory().unwrap();
        let mut off = input("off");
        off.enabled = false;
        let id = db.create_trigger("A", &off, Some(5000)).unwrap().id;
        let t = created(db.run_trigger_now(id, "QA", 150).unwrap());
        assert_eq!(t.created_by, CreatedBy::Trigger(id));
        let after = get_trigger(&db, id);
        assert_eq!(after.next_run_ms, Some(5000));
        assert_eq!(
            (after.last_ticket_id, after.last_ms),
            (Some(t.id), Some(150))
        );
        // Still open: nothing changes, not even skipped_ms.
        assert_eq!(db.run_trigger_now(id, "QA", 200).unwrap(), Fired::Skipped);
        assert_eq!(get_trigger(&db, id), after);
        assert!(db.run_trigger_now(99, "QA", 200).is_err());
    }

    #[test]
    fn unreadable_spec_row_is_skipped() {
        let mut db = Db::open_in_memory().unwrap();
        let bad = due_trigger(&mut db);
        let good = due_trigger(&mut db);
        db.conn
            .execute("UPDATE triggers SET spec = '{' WHERE id = ?1", [bad])
            .unwrap();
        let ids = |v: Vec<Trigger>| v.iter().map(|t| t.id).collect::<Vec<_>>();
        for _ in 0..2 {
            assert_eq!(ids(db.triggers("A").unwrap()), vec![good]);
            assert_eq!(ids(db.all_triggers().unwrap()), vec![good]);
        }
    }

    #[test]
    fn archive_ticket_takes_only_done() {
        let mut db = Db::open_in_memory().unwrap();
        let t = db.create_ticket("A", nt("open"), 1).unwrap();
        assert!(db.archive_ticket("A", t.id).is_err());
        assert_eq!(db.tickets("A").unwrap().len(), 1);
    }

    #[test]
    fn fire_is_one_transaction() {
        let mut db = Db::open_in_memory().unwrap();
        let id = due_trigger(&mut db);
        let before = get_trigger(&db, id);
        db.conn
            .execute_batch(
                "CREATE TRIGGER no_update BEFORE UPDATE ON triggers \
                 BEGIN SELECT RAISE(ABORT, 'no'); END",
            )
            .unwrap();
        assert!(db.fire_trigger(id, "QA", 150, 700).is_err());
        assert!(db.tickets("A").unwrap().is_empty());
        assert!(db.run_trigger_now(id, "QA", 150).is_err());
        assert!(db.tickets("A").unwrap().is_empty());
        assert_eq!(get_trigger(&db, id), before);
    }

    #[test]
    fn migrates_from_previous_version() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            let triggers = MIGRATIONS
                .iter()
                .position(|m| m.contains("CREATE TABLE triggers"))
                .unwrap();
            for m in &MIGRATIONS[..triggers] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [triggers as i64],
            )
            .unwrap();
        }
        let mut db = Db::open(&p).unwrap();
        assert!(db.all_triggers().unwrap().is_empty());
        due_trigger(&mut db);
    }

    #[test]
    fn invalid_spec_is_skipped_and_noted_once() {
        let mut db = Db::open_in_memory().unwrap();
        let bad = due_trigger(&mut db);
        let good = due_trigger(&mut db);
        db.exec(&format!(
            "UPDATE triggers SET spec = '{{\"every\":\"hours\",\"n\":0}}' WHERE id = {bad}"
        ));
        let ids = |v: Vec<Trigger>| v.iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(db.all_triggers().unwrap()), vec![good]);
        assert_eq!(ids(db.triggers("A").unwrap()), vec![good]);
        assert_eq!(*db.bad_triggers.borrow(), HashSet::from([bad]));
    }

    #[test]
    fn level_scale_round_trips() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("one"), 1).unwrap();
        let mut run = run_for("A", 1, "tab1");
        run.id = db.insert_run(&run).unwrap();
        assert_eq!(
            db.active_run("A", 1).unwrap().unwrap().level_scale,
            LEVEL_SCALE
        );
        run.nudges = 1;
        db.update_run(&run).unwrap();
        assert_eq!(db.active_run("A", 1).unwrap().unwrap(), run);
    }

    #[test]
    fn a_run_from_before_has_the_old_scale() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("hmux.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch("CREATE TABLE schema_version (version INTEGER NOT NULL);")
                .unwrap();
            let added = MIGRATIONS
                .iter()
                .position(|m| m.contains("level_scale"))
                .unwrap();
            for m in &MIGRATIONS[..added] {
                conn.execute_batch(m).unwrap();
            }
            conn.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [added as i64],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO ticket_runs (project_id, ticket_id, agent_id, branch, \
                 worktree_path, base_sha, config_json, started_ms, nudges, check_failures, created_count) \
                 VALUES ('A', 1, 'tab1', 'b', '/tmp/w', 'abc', '{}', 5, 0, 0, 0)",
                [],
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert_eq!(
            db.active_run("A", 1).unwrap().unwrap().level_scale,
            OLD_LEVEL_SCALE
        );
    }

    #[test]
    fn raise_next_id_raises_and_never_lowers() {
        let mut db = Db::open_in_memory().unwrap();
        assert_eq!(db.next_id("A").unwrap(), 1);
        assert_eq!(db.raise_next_id("A", 1000).unwrap(), 1000);
        assert_eq!(db.raise_next_id("A", 5).unwrap(), 1000);
        assert_eq!(db.create_ticket("A", nt("one"), 1).unwrap().id, 1000);
        assert_eq!(db.next_id("A").unwrap(), 1001);
        assert_eq!(db.next_id("B").unwrap(), 1);
    }

    fn moved(old_id: u32, new: NewTicket) -> MovedRow {
        MovedRow {
            old_id,
            new,
            design: String::new(),
            plan: vec![],
            plan_approved_ms: None,
            model_pick: None,
            phase: None,
            park: false,
        }
    }

    fn incoming(key: &str) -> MoveRow {
        MoveRow {
            key: key.into(),
            dir: "in".into(),
            status: "held".into(),
            machine: "This Mac".into(),
            ticket_id: None,
        }
    }

    #[test]
    fn insert_moved_maps_an_epics_ids() {
        let mut db = Db::open_in_memory().unwrap();
        db.create_ticket("A", nt("already here"), 1).unwrap();
        let mut epic = moved(7, nt("epic"));
        epic.new.kind = TicketKind::Epic;
        epic.design = "d".into();
        epic.plan = vec![step(1, "a"), step(2, "b")];
        epic.plan[0].sub = Some(8);
        epic.plan[1].sub = Some(9);
        epic.plan_approved_ms = Some(5);
        epic.phase = Some(Phase::Ready);
        let child = |old, after: Option<u32>| {
            let mut m = moved(old, nt("sub"));
            m.new.parent_id = Some(7);
            m.new.starts_after = after.into_iter().map(Wait::Ticket).collect();
            m
        };
        let mut lost = child(8, Some(9));
        lost.park = true;
        let all = [epic, lost, child(9, None)];
        let mut seen = vec![];
        let top = db
            .insert_moved("A", &incoming("k"), &all, 10, |ids| {
                seen = ids.to_vec();
                Ok(())
            })
            .unwrap();
        assert_eq!(top, 2);
        assert_eq!(seen, [(7, 2), (8, 3), (9, 4)]);
        let t = db.ticket("A", 2).unwrap().unwrap();
        assert_eq!(t.design, "d");
        assert_eq!(
            t.plan.iter().map(|s| s.sub).collect::<Vec<_>>(),
            [Some(3), Some(4)]
        );
        assert_eq!(t.plan_approved_ms, Some(5));
        assert_eq!(db.auto_plan("A", 2).unwrap().unwrap().phase, Phase::Ready);
        let c = db.ticket("A", 3).unwrap().unwrap();
        assert_eq!(
            (c.parent_id, c.starts_after),
            (Some(2), vec![Wait::Ticket(4)])
        );
        let kinds: Vec<_> = db
            .events("A", 3)
            .unwrap()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(kinds, ["created", "moved_in", "parked"]);
        // Held: the epic and, through it, its sub-tasks.
        assert_eq!(db.held_move("A", 3).unwrap().unwrap().ticket_id, Some(2));
        assert_eq!(db.held_move("A", 1).unwrap(), None);
        // The same key again creates nothing.
        let again = db
            .insert_moved("A", &incoming("k"), &all, 11, |_| panic!("no commit"))
            .unwrap();
        assert_eq!(again, 2);
        assert_eq!(db.tickets("A").unwrap().len(), 4);
    }

    #[test]
    fn a_move_that_is_no_longer_held_is_not_overwritten() {
        let mut db = Db::open_in_memory().unwrap();
        let all = [moved(1, nt("one"))];
        let id = db
            .insert_moved("A", &incoming("k"), &all, 1, |_| Ok(()))
            .unwrap();
        let row = db.refuse_move("A", "k", 2).unwrap();
        assert_eq!((row.status.as_str(), row.ticket_id), ("held", Some(id)));
        assert_eq!(db.move_row("A", "k", "in").unwrap(), Some(row.clone()));

        let as_status = |status: &str| MoveRow {
            status: status.into(),
            ..row.clone()
        };
        assert_eq!(
            db.end_held("A", &as_status("settled"), 3).unwrap().status,
            "settled"
        );
        assert_eq!(
            db.end_held("A", &as_status("refused"), 4).unwrap().status,
            "settled"
        );

        assert_eq!(db.refuse_move("A", "new", 5).unwrap().status, "refused");
        let e = db
            .insert_moved("A", &incoming("new"), &all, 6, |_| Ok(()))
            .unwrap_err();
        assert!(e.to_string().contains("taken back"), "{e}");
    }

    #[test]
    fn insert_moved_refuses_a_refused_key_and_rolls_back() {
        let mut db = Db::open_in_memory().unwrap();
        let mut row = incoming("k");
        row.status = "refused".into();
        db.set_move("A", &row, 1).unwrap();
        let all = [moved(1, nt("one"))];
        let e = db.insert_moved("A", &row, &all, 2, |_| Ok(())).unwrap_err();
        assert!(e.to_string().contains("taken back"), "{e}");
        let e = db
            .insert_moved("A", &incoming("j"), &all, 2, |_| bail!("no disk"))
            .unwrap_err();
        assert!(e.to_string().contains("no disk"));
        assert!(db.tickets("A").unwrap().is_empty());
        assert_eq!(db.move_row("A", "j", "in").unwrap(), None);
        assert_eq!(db.next_id("A").unwrap(), 1);
    }
}
