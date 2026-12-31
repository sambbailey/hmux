//! The stop log: every time a ticket stopped, why, for how long and who
//! settled it. A stop opens and closes with the ticket's own transitions
//! (`settle`), and outlives a deleted ticket.

use anyhow::{anyhow, Result};
use jiff::Timestamp;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::db::Db;
use super::engine::TicketEngine;
use super::machine::{
    block_kind, checks_pending, Input, BLOCK_ASK, BLOCK_CHECKS, BLOCK_ERROR, BLOCK_MERGE,
    BLOCK_PERMISSION, BLOCK_STOPPED, SUB_APPLY, SUB_MERGE_WAIT, SUB_MERGING, SUB_PROVING,
    SUB_REVIEWING, SUB_WAITING_SLOT,
};
use super::{Ticket, TicketState};

/// Most stops one workspace's list returns.
const LIST_MAX: u32 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopKind {
    Question,
    Permission,
    Stopped,
    /// The agent's tab exited, or something it needed failed (`reason`).
    TabExited,
    Checks,
    ReviewRounds,
    ReviewerFailed,
    ProofRounds,
    /// Proof couldn't run.
    ProofFailed,
    /// Proof waits for the owner.
    ProofHeld,
    MergeWaiting,
    MergeFailed,
    /// The merger's result waits for the owner to apply it.
    MergerResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndedBy {
    Owner,
    Agent,
    Hmux,
}

impl StopKind {
    const ALL: [StopKind; 13] = [
        StopKind::Question,
        StopKind::Permission,
        StopKind::Stopped,
        StopKind::TabExited,
        StopKind::Checks,
        StopKind::ReviewRounds,
        StopKind::ReviewerFailed,
        StopKind::ProofRounds,
        StopKind::ProofFailed,
        StopKind::ProofHeld,
        StopKind::MergeWaiting,
        StopKind::MergeFailed,
        StopKind::MergerResult,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            StopKind::Question => "question",
            StopKind::Permission => "permission",
            StopKind::Stopped => "stopped",
            StopKind::TabExited => "tab_exited",
            StopKind::Checks => "checks",
            StopKind::ReviewRounds => "review_rounds",
            StopKind::ReviewerFailed => "reviewer_failed",
            StopKind::ProofRounds => "proof_rounds",
            StopKind::ProofFailed => "proof_failed",
            StopKind::ProofHeld => "proof_held",
            StopKind::MergeWaiting => "merge_waiting",
            StopKind::MergeFailed => "merge_failed",
            StopKind::MergerResult => "merger_result",
        }
    }

    fn parse(s: &str) -> Option<StopKind> {
        StopKind::ALL.into_iter().find(|k| k.as_str() == s)
    }

    fn of_block(kind: &str) -> StopKind {
        match kind {
            BLOCK_ASK => StopKind::Question,
            BLOCK_PERMISSION => StopKind::Permission,
            BLOCK_STOPPED => StopKind::Stopped,
            BLOCK_CHECKS => StopKind::Checks,
            BLOCK_MERGE => StopKind::MergeFailed,
            _ => StopKind::TabExited,
        }
    }

    /// Whether `t` is still in the state this stop describes.
    fn holds(self, t: &Ticket) -> bool {
        let blocked = |kind: &str| {
            t.state == TicketState::Blocked
                && t.blocked_reason.as_deref().map(block_kind) == Some(kind)
        };
        let sub = t.sub_status.as_deref();
        let review = t.state == TicketState::Review;
        let merging = matches!(sub, Some(SUB_MERGING | SUB_MERGE_WAIT));
        // Sent back and waiting for a slot: nothing for the owner to do.
        let back = sub == Some(SUB_WAITING_SLOT);
        let checking = checks_pending(t);
        let waits_in_review = review
            && !merging
            && !back
            && !checking
            && sub != Some(SUB_REVIEWING)
            && sub != Some(SUB_PROVING);
        match self {
            StopKind::Question => blocked(BLOCK_ASK),
            StopKind::Permission => blocked(BLOCK_PERMISSION),
            StopKind::Stopped => blocked(BLOCK_STOPPED),
            StopKind::TabExited => blocked(BLOCK_ERROR),
            StopKind::Checks => blocked(BLOCK_CHECKS),
            StopKind::MergeWaiting => review && merging,
            StopKind::MergeFailed => {
                blocked(BLOCK_MERGE) || (review && !merging && !back && !checking)
            }
            StopKind::ReviewRounds
            | StopKind::ReviewerFailed
            | StopKind::ProofRounds
            | StopKind::ProofFailed
            | StopKind::ProofHeld => waits_in_review,
            StopKind::MergerResult => review && sub == Some(SUB_APPLY),
        }
    }
}

impl EndedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            EndedBy::Owner => "owner",
            EndedBy::Agent => "agent",
            EndedBy::Hmux => "hmux",
        }
    }

    fn parse(s: &str) -> Option<EndedBy> {
        [EndedBy::Owner, EndedBy::Agent, EndedBy::Hmux]
            .into_iter()
            .find(|b| b.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stop {
    pub id: i64,
    pub project_id: String,
    pub ticket_id: u32,
    pub title: String,
    /// The ticket is gone; its history stays.
    pub deleted: bool,
    pub run_id: Option<i64>,
    pub kind: StopKind,
    pub level: Option<u32>,
    pub reason: String,
    pub tries: u32,
    pub agent_id: Option<String>,
    pub chat_mark: Option<String>,
    pub opened_ms: u64,
    pub closed_ms: Option<u64>,
    pub ended_by: Option<EndedBy>,
    pub outcome: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewStop {
    pub project_id: String,
    pub ticket_id: u32,
    pub title: String,
    pub run_id: Option<i64>,
    pub kind: StopKind,
    pub level: Option<u32>,
    pub reason: String,
    pub agent_id: Option<String>,
    pub chat_mark: Option<String>,
    pub now_ms: u64,
}

/// Who an input speaks for, and what it says happened.
pub(super) fn ender(input: &Input) -> (EndedBy, String) {
    let owner = |o: &str| (EndedBy::Owner, o.to_string());
    let agent = |o: &str| (EndedBy::Agent, o.to_string());
    let hmux = |o: &str| (EndedBy::Hmux, o.to_string());
    match input {
        Input::Answered { answer, .. } => owner(answer),
        Input::OwnerReply { text, .. } => owner(text),
        Input::SendBack { notes } => owner(&format!("sent back: {notes}")),
        Input::Resume { .. } => owner("resumed"),
        Input::Approve => owner("approved"),
        Input::ManualMove { .. } => owner("moved"),
        Input::ResetToBacklog | Input::ResetWithEpic => owner("reset"),
        Input::OwnerStopped => owner("stopped"),
        Input::Submit { .. } => agent("submitted"),
        Input::Ask { .. } => agent("asked a question"),
        Input::Decided { .. } => agent("carried on"),
        Input::NothingToDo { .. } => agent("nothing to do"),
        Input::LeadMerge => agent("merged by the lead"),
        Input::MergeOk => hmux("merged"),
        Input::MergerDone { owner: Some(o), .. } | Input::MergerFailed { owner: Some(o), .. } => {
            owner(o)
        }
        _ => hmux("carried on"),
    }
}

/// What a transition did, for the stops it closes and opens.
pub(super) struct Change<'a> {
    pub before: &'a Ticket,
    pub after: &'a Ticket,
    pub events: &'a [(String, Value)],
    pub by: EndedBy,
    pub outcome: &'a str,
    pub run_id: Option<i64>,
    pub agent_id: Option<&'a str>,
    pub chat_mark: Option<&'a str>,
    pub now_ms: u64,
}

/// Close the ticket's stops that no longer hold, then open the new ones.
pub(super) fn settle(db: &mut Db, c: Change) -> Result<()> {
    let (project, id) = (c.after.project_id.as_str(), c.after.id);
    for s in db.open_stops(project, id)? {
        if !s.kind.holds(c.after) {
            db.close_stop(s.id, c.by, c.outcome, c.now_ms)?;
        }
    }
    let new = |kind: StopKind, level: Option<u32>, reason: &str| NewStop {
        project_id: project.to_string(),
        ticket_id: id,
        title: c.after.title.clone(),
        run_id: c.run_id,
        kind,
        level,
        reason: reason.to_string(),
        agent_id: c.agent_id.map(String::from),
        chat_mark: c.chat_mark.map(String::from),
        now_ms: c.now_ms,
    };
    for (event, p) in c.events {
        let text = |key: &str| p[key].as_str().unwrap_or_default();
        let stop = match event.as_str() {
            "ask" => {
                let level = p["level"].as_u64().map(|l| l as u32);
                new(StopKind::Question, level, text("question"))
            }
            "merge_waiting" => new(StopKind::MergeWaiting, None, text("error")),
            "merge_error" => new(StopKind::MergeFailed, None, text("error")),
            "merger_held" => new(StopKind::MergerResult, None, text("why")),
            "review_gave_up" => new(StopKind::ReviewRounds, None, text("notes")),
            "reviewer_failed" => new(StopKind::ReviewerFailed, None, text("error")),
            "proof_gave_up" => new(StopKind::ProofRounds, None, text("notes")),
            "proof_failed" => new(StopKind::ProofFailed, None, text("error")),
            "proof_held" => new(StopKind::ProofHeld, None, text("why")),
            "recovered" => {
                // Settled by hmux at once: a closed stop with its try number.
                let Some(kind) = StopKind::parse(text("kind")) else {
                    continue;
                };
                let sid = db.open_stop(new(kind, None, text("reason")))?;
                db.set_stop_tries(sid, p["try"].as_u64().unwrap_or(1) as u32)?;
                db.close_stop(sid, EndedBy::Hmux, "retried", c.now_ms)?;
                continue;
            }
            _ => continue,
        };
        db.open_stop(stop)?;
    }
    if c.after.state == TicketState::Blocked {
        let reason = c.after.blocked_reason.as_deref().unwrap_or_default();
        let kind = block_kind(reason);
        let was = c.before.blocked_reason.as_deref().map(block_kind);
        // A question has its own event, with the level.
        if kind != BLOCK_ASK && (c.before.state != TicketState::Blocked || was != Some(kind)) {
            let detail = reason.split_once(": ").map_or(reason, |(_, d)| d);
            db.open_stop(new(StopKind::of_block(kind), None, detail))?;
        }
    }
    Ok(())
}

const COLS: &str = "id, project_id, ticket_id, title, run_id, kind, level, reason, tries, \
     agent_id, chat_mark, opened_ms, closed_ms, ended_by, outcome, \
     NOT EXISTS (SELECT 1 FROM tickets t WHERE t.project_id = ticket_stops.project_id \
     AND t.id = ticket_stops.ticket_id)";

fn row_stop(r: &Row) -> rusqlite::Result<Stop> {
    let kind: String = r.get(5)?;
    let ended_by: Option<String> = r.get(13)?;
    Ok(Stop {
        id: r.get(0)?,
        project_id: r.get(1)?,
        ticket_id: r.get(2)?,
        title: r.get(3)?,
        run_id: r.get(4)?,
        // A kind written by a newer build still lists.
        kind: StopKind::parse(&kind).unwrap_or(StopKind::TabExited),
        level: r.get(6)?,
        reason: r.get(7)?,
        tries: r.get(8)?,
        agent_id: r.get(9)?,
        chat_mark: r.get(10)?,
        opened_ms: r.get(11)?,
        closed_ms: r.get(12)?,
        ended_by: ended_by.as_deref().and_then(EndedBy::parse),
        outcome: r.get(14)?,
        deleted: r.get(15)?,
    })
}

impl Db {
    /// Open a stop; a ticket's open stop of the same kind counts another try
    /// instead. Returns its id.
    pub fn open_stop(&mut self, s: NewStop) -> Result<i64> {
        let open: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM ticket_stops WHERE project_id = ?1 AND ticket_id = ?2 \
                 AND kind = ?3 AND closed_ms IS NULL",
                params![s.project_id, s.ticket_id, s.kind.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = open {
            self.conn.execute(
                "UPDATE ticket_stops SET tries = tries + 1, reason = ?2 WHERE id = ?1",
                params![id, s.reason],
            )?;
            return Ok(id);
        }
        self.conn.execute(
            "INSERT INTO ticket_stops (project_id, ticket_id, title, run_id, kind, level, \
             reason, tries, agent_id, chat_mark, opened_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, ?8, ?9, ?10)",
            params![
                s.project_id,
                s.ticket_id,
                s.title,
                s.run_id,
                s.kind.as_str(),
                s.level,
                s.reason,
                s.agent_id,
                s.chat_mark,
                s.now_ms
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    fn set_stop_tries(&mut self, id: i64, tries: u32) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_stops SET tries = ?2 WHERE id = ?1",
            params![id, tries],
        )?;
        Ok(())
    }

    fn close_stop(&mut self, id: i64, by: EndedBy, outcome: &str, now: u64) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_stops SET closed_ms = ?2, ended_by = ?3, outcome = ?4 WHERE id = ?1",
            params![id, now, by.as_str(), outcome],
        )?;
        Ok(())
    }

    /// Close every open stop of the ticket.
    pub fn close_stops(
        &mut self,
        project: &str,
        ticket: u32,
        by: EndedBy,
        outcome: &str,
        now: u64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_stops SET closed_ms = ?3, ended_by = ?4, outcome = ?5 \
             WHERE project_id = ?1 AND ticket_id = ?2 AND closed_ms IS NULL",
            params![project, ticket, now, by.as_str(), outcome],
        )?;
        Ok(())
    }

    /// Say who settled the ticket's latest stop of `kind`.
    pub fn set_stop_ender(
        &mut self,
        project: &str,
        ticket: u32,
        kind: StopKind,
        by: EndedBy,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE ticket_stops SET ended_by = ?4 WHERE id = (SELECT MAX(id) FROM ticket_stops \
             WHERE project_id = ?1 AND ticket_id = ?2 AND kind = ?3 AND closed_ms IS NOT NULL)",
            params![project, ticket, kind.as_str(), by.as_str()],
        )?;
        Ok(())
    }

    pub(super) fn open_stops(&self, project: &str, ticket: u32) -> Result<Vec<Stop>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLS} FROM ticket_stops WHERE project_id = ?1 AND ticket_id = ?2 \
             AND closed_ms IS NULL ORDER BY id"
        ))?;
        let rows = st.query_map(params![project, ticket], row_stop)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The workspace's stops: open first, then newest first.
    pub fn stops(&self, project: &str) -> Result<Vec<Stop>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLS} FROM ticket_stops WHERE project_id = ?1 \
             ORDER BY closed_ms IS NOT NULL, opened_ms DESC, id DESC LIMIT {LIST_MAX}"
        ))?;
        let rows = st.query_map([project], row_stop)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// One ticket's stops, oldest first.
    fn ticket_stops(&self, project: &str, ticket: u32) -> Result<Vec<Stop>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLS} FROM ticket_stops WHERE project_id = ?1 AND ticket_id = ?2 ORDER BY id"
        ))?;
        let rows = st.query_map(params![project, ticket], row_stop)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// One ticket's whole history as text, for pasting into a bug report. Works
/// for a deleted ticket too.
pub fn debug_report(eng: &TicketEngine, project: &str, id: u32) -> Result<String> {
    let zone = eng.host().time_zone();
    let at = |ms: u64| match Timestamp::from_millisecond(ms as i64) {
        Ok(t) => t
            .to_zoned_datetime(zone.clone())
            .strftime("%Y-%m-%d %H:%M:%S")
            .to_string(),
        Err(_) => ms.to_string(),
    };
    eng.with_db(|db| {
        let ticket = db.ticket(project, id)?;
        let runs = db.runs(project, id)?;
        let events = db.events(project, id)?;
        let stops = db.ticket_stops(project, id)?;
        if ticket.is_none() && events.is_empty() && stops.is_empty() {
            return Err(anyhow!("no ticket T-{id}"));
        }
        let mut out = match &ticket {
            Some(t) => format!(
                "{} {}\nState: {} {}\n{}\n\n{}\n\nAcceptance:\n{}\n",
                t.label(),
                t.title,
                t.state.as_str(),
                t.sub_status.as_deref().unwrap_or_default(),
                t.blocked_reason.as_deref().unwrap_or_default(),
                t.description,
                t.acceptance,
            ),
            None => {
                let deleted = events.iter().rev().find(|e| e.kind == "deleted");
                let title = deleted.and_then(|e| e.payload["title"].as_str());
                format!("T-{id} {} (deleted)\n", title.unwrap_or_default())
            }
        };
        out.push_str("\nRuns\n");
        for r in &runs {
            let ended = r.ended_ms.map_or("running".to_string(), at);
            out.push_str(&format!(
                "#{} {} to {ended}, {}, agent {}, branch {}, base {}\n",
                r.id,
                at(r.started_ms),
                r.outcome.as_deref().unwrap_or("no outcome"),
                r.agent_id,
                r.branch,
                r.base_sha,
            ));
        }
        out.push_str("\nEvents\n");
        for e in &events {
            out.push_str(&format!("{} {} {}\n", at(e.ms), e.kind, e.payload));
        }
        out.push_str("\nChecks\n");
        for r in &runs {
            for c in db.checks(r.id)? {
                let exit = match c.exit_code {
                    _ if c.timed_out => "timed out".to_string(),
                    Some(code) => format!("exit {code}"),
                    None => "no exit code".to_string(),
                };
                out.push_str(&format!(
                    "{} to {}, run #{}, {exit}: {}\n{}\n",
                    at(c.started_ms),
                    at(c.ended_ms),
                    r.id,
                    c.command,
                    c.output_tail,
                ));
            }
        }
        out.push_str("\nStops\n");
        for s in &stops {
            let end = match (s.closed_ms, s.ended_by) {
                (Some(ms), by) => format!(
                    "to {}, ended by {}: {}",
                    at(ms),
                    by.map_or("hmux", EndedBy::as_str),
                    s.outcome.as_deref().unwrap_or_default()
                ),
                (None, _) => "still open".to_string(),
            };
            let level = s.level.map_or(String::new(), |l| format!(" level {l}"));
            out.push_str(&format!(
                "{} {}{level}, {} tries, {}, {end}\n",
                at(s.opened_ms),
                s.kind.as_str(),
                s.tries,
                s.reason,
            ));
        }
        Ok(out)
    })
}

#[cfg(test)]
mod proof_tests {
    use super::*;
    use crate::tickets::{CreatedBy, NewTicket, TicketKind};

    #[test]
    fn each_proof_stop_opens_and_closes() {
        for (event, payload, kind) in [
            ("proof_gave_up", "notes", StopKind::ProofRounds),
            ("proof_failed", "error", StopKind::ProofFailed),
            ("proof_held", "why", StopKind::ProofHeld),
        ] {
            let mut db = Db::open_in_memory().unwrap();
            db.create_ticket(
                "A",
                NewTicket {
                    title: "one".into(),
                    description: String::new(),
                    acceptance: String::new(),
                    created_by: CreatedBy::User,
                    proposed: false,
                    screenshots: Vec::new(),
                    starts_after: Vec::new(),
                    kind: TicketKind::Task,
                    parent_id: None,
                },
                1,
            )
            .unwrap();
            let before = db.ticket("A", 1).unwrap().unwrap();
            let mut after = before.clone();
            after.state = TicketState::Review;
            after.sub_status = None;
            let events = [(event.to_string(), serde_json::json!({ payload: "because" }))];
            let change = |before, after, events| Change {
                before,
                after,
                events,
                by: EndedBy::Owner,
                outcome: "approved",
                run_id: None,
                agent_id: None,
                chat_mark: None,
                now_ms: 5,
            };
            settle(&mut db, change(&before, &after, &events)).unwrap();
            let open = db.open_stops("A", 1).unwrap();
            assert_eq!((open.len(), open[0].kind), (1, kind));
            assert_eq!(open[0].reason, "because");
            // Proving again: nothing waits for the owner.
            let mut proving = after.clone();
            proving.sub_status = Some(SUB_PROVING.into());
            settle(&mut db, change(&after, &proving, &[])).unwrap();
            assert!(db.open_stops("A", 1).unwrap().is_empty(), "{kind:?}");
        }
    }
}
