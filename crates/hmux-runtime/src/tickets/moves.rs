//! Moving a ticket that has not started between the two machines of a linked
//! workspace. The page passes the data: the ticket is held here
//! ([`move_out`]), created and held there ([`move_in`]), removed here and only
//! then released there. It is never gone and never on two boards that can
//! start it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};

use super::autoplan::Phase;
use super::db::{Db, MoveRow, MovedRow};
use super::engine::TicketEngine;
use super::{machine, plan, screenshots, Wait};
use super::{CreatedBy, ModelPick, NewTicket, PlanStep, Ticket, TicketKind, TicketState};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedShot {
    /// Counts over the whole package.
    pub n: u32,
    pub name: String,
}

/// One ticket as it travels. Every field a newer or older hmux may leave out
/// has a default.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedTicket {
    pub old_id: u32,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub acceptance: String,
    pub kind: TicketKind,
    #[serde(default)]
    pub parent_id: Option<u32>,
    #[serde(default)]
    pub starts_after: Option<u32>,
    /// The other tickets it starts after. Apart from `starts_after` so that an
    /// older hmux still reads the first. Branches are local and stay behind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_after: Vec<u32>,
    #[serde(default)]
    pub proposed: bool,
    /// It waits as a draft there.
    #[serde(default)]
    pub park: bool,
    #[serde(default)]
    pub by_agent: bool,
    #[serde(default)]
    pub design: String,
    #[serde(default)]
    pub plan: Vec<PlanStep>,
    #[serde(default)]
    pub plan_approved_ms: Option<u64>,
    #[serde(default)]
    pub model_pick: Option<ModelPick>,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub mock: Option<String>,
    #[serde(default)]
    pub shots: Vec<MovedShot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovePackage {
    pub key: String,
    /// The top ticket first.
    pub tickets: Vec<MovedTicket>,
}

/// A screenshot, base64. One travels per call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveFile {
    pub name: String,
    pub data: String,
}

/// The ticket and, for an epic, its sub-tasks in their order.
fn group(db: &Db, project: &str, id: u32) -> Result<Vec<Ticket>> {
    let top = db
        .ticket(project, id)?
        .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
    let mut children = match top.kind {
        TicketKind::Epic => db.children(project, id)?,
        TicketKind::Task => Vec::new(),
    };
    children.sort_by_key(|t| t.sub_no);
    Ok(std::iter::once(top).chain(children).collect())
}

fn may_move(db: &Db, project: &str, group: &[Ticket]) -> Result<()> {
    let top = &group[0];
    if top.parent_id.is_some() {
        bail!("{} runs where its epic runs", top.label());
    }
    for t in group {
        if t.state != TicketState::Backlog || machine::busy(t) {
            bail!("{} has already started", t.label());
        }
        let phase = db.auto_plan(project, t.id)?.map(|a| a.phase);
        if matches!(
            phase,
            Some(Phase::Running | Phase::Checking | Phase::Asking)
        ) {
            bail!(
                "Claude is planning {}. Move it when that is done.",
                t.label()
            );
        }
    }
    Ok(())
}

/// Hold the ticket here and pack it up for `machine`.
pub fn move_out(eng: &TicketEngine, project: &str, id: u32, machine: &str) -> Result<MovePackage> {
    let now = eng.host().now_ms();
    let (key, parts) = eng.with_db(|db| {
        let group = group(db, project, id)?;
        may_move(db, project, &group)?;
        let held = db
            .moves(project)?
            .into_iter()
            .find(|m| m.dir == "out" && m.status == "held" && m.ticket_id == Some(id));
        let key = match held {
            Some(m) => m.key,
            None => {
                not_moving(db, project, id)?;
                let row = MoveRow {
                    key: format!("{now}-{project}-{id}"),
                    dir: "out".into(),
                    status: "held".into(),
                    machine: machine.to_string(),
                    ticket_id: Some(id),
                };
                db.set_move(project, &row, now)?;
                row.key
            }
        };
        let mut parts = Vec::with_capacity(group.len());
        for t in &group {
            let phase = db.auto_plan(project, t.id)?.map(|a| a.phase);
            let owner_parked = db
                .events(project, t.id)?
                .iter()
                .any(|e| e.kind == super::commands::PARKED_EVENT);
            parts.push((t.clone(), phase, owner_parked));
        }
        Ok::<_, anyhow::Error>((key, parts))
    })?;
    let ids: Vec<u32> = parts.iter().map(|(t, ..)| t.id).collect();
    let mocks = eng.host().mocks_root();
    let mut n = 0;
    let tickets = parts
        .into_iter()
        .map(|(t, phase, owner_parked)| {
            // A tie to a ticket that stays behind is lost.
            let lost = loses_a_wait(eng, project, &t, &ids);
            let mut inside = t
                .starts_after
                .iter()
                .filter_map(Wait::ticket)
                .filter(|a| ids.contains(a));
            let first = inside.next();
            let rest: Vec<u32> = inside.collect();
            let shots = t
                .screenshots
                .iter()
                .map(|p| {
                    n += 1;
                    MovedShot {
                        n,
                        name: file_name(Path::new(p)),
                    }
                })
                .collect();
            MovedTicket {
                old_id: t.id,
                title: t.title,
                description: t.description,
                acceptance: t.acceptance,
                kind: t.kind,
                parent_id: t.parent_id,
                starts_after: first,
                also_after: rest,
                proposed: t.proposed,
                park: lost || (t.proposed && owner_parked),
                by_agent: t.created_by != CreatedBy::User,
                design: t.design,
                plan: t.plan,
                plan_approved_ms: t.plan_approved_ms,
                model_pick: t.model_pick,
                phase: phase.map(|p| p.as_str().to_string()),
                mock: std::fs::read_to_string(plan::mock_path(&mocks, project, t.id)).ok(),
                shots,
            }
        })
        .collect();
    // The hold shows at once: the move may be cut off before anything else does.
    eng.host().board_changed(project);
    Ok(MovePackage { key, tickets })
}

/// `t` waits for something unfinished that does not move with it.
fn loses_a_wait(eng: &TicketEngine, project: &str, t: &Ticket, moving: &[u32]) -> bool {
    eng.tickets(project).is_ok_and(|all| {
        t.starts_after.iter().any(|w| {
            !w.ticket().is_some_and(|n| moving.contains(&n)) && !super::wait_done(w, project, &all)
        })
    })
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn held(db: &Db, project: &str, key: &str, dir: &str) -> Result<MoveRow> {
    db.move_row(project, key, dir)?
        .filter(|m| m.status == "held")
        .ok_or_else(|| anyhow!("this move is over"))
}

/// Screenshot `n` of a ticket on its way out.
pub fn move_file(eng: &TicketEngine, project: &str, key: &str, n: u32) -> Result<MoveFile> {
    let shots = eng.with_db(|db| {
        let row = held(db, project, key, "out")?;
        let id = row.ticket_id.ok_or_else(|| anyhow!("this move is over"))?;
        Ok::<_, anyhow::Error>(
            group(db, project, id)?
                .into_iter()
                .flat_map(|t| t.screenshots)
                .collect::<Vec<_>>(),
        )
    })?;
    let path = (n as usize)
        .checked_sub(1)
        .and_then(|i| shots.get(i))
        .ok_or_else(|| anyhow!("no screenshot {n}"))?;
    let path = Path::new(path);
    let bytes = std::fs::read(path).with_context(|| format!("can't read {}", file_name(path)))?;
    Ok(MoveFile {
        name: file_name(path),
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

fn incoming(eng: &TicketEngine, key: &str) -> PathBuf {
    eng.host()
        .screenshots_root()
        .join("incoming")
        .join(screenshots::safe_component(key))
}

/// Keep screenshot `n` of a ticket on its way in, until [`move_in`].
pub fn move_put(
    eng: &TicketEngine,
    project: &str,
    key: &str,
    n: u32,
    file: &MoveFile,
) -> Result<()> {
    let ext = screenshots::image_ext(Path::new(&file.name))
        .ok_or_else(|| anyhow!("{} is not a PNG, JPEG, GIF or WebP image", file.name))?;
    let row = eng.with_db(|db| db.move_row(project, key, "in"))?;
    ensure!(
        !row.is_some_and(|r| r.status == "refused"),
        "this move was taken back"
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&file.data)
        .with_context(|| format!("{} did not arrive whole", file.name))?;
    ensure!(
        bytes.len() as u64 <= screenshots::MAX_BYTES,
        "{} is too large (30 MB max)",
        file.name
    );
    let dir = incoming(eng, key);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(format!("{n}.{ext}")), bytes)?;
    Ok(())
}

/// Create the tickets of `pkg` and hold them; returns the top one's id. A
/// package already in returns its ticket again.
pub fn move_in(eng: &TicketEngine, project: &str, machine: &str, pkg: &MovePackage) -> Result<u32> {
    let old = eng.with_db(|db| db.move_row(project, &pkg.key, "in"))?;
    if let Some(old) = old {
        match old.ticket_id {
            Some(id) if old.status != "refused" => return Ok(id),
            _ => bail!("this move was taken back"),
        }
    }
    ensure!(!pkg.tickets.is_empty(), "nothing to move");
    let root = eng.host().screenshots_root();
    let now = eng.host().now_ms();
    let from = incoming(eng, &pkg.key);
    let mut stored: Vec<String> = Vec::new();
    let done = (|| {
        let mut rows = Vec::with_capacity(pkg.tickets.len());
        for t in &pkg.tickets {
            let paths: Vec<String> = t
                .shots
                .iter()
                .map(|s| {
                    let ext = screenshots::image_ext(Path::new(&s.name)).unwrap_or("png");
                    from.join(format!("{}.{ext}", s.n))
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            let copies = screenshots::store(&root, project, now, &paths)?;
            stored.extend(copies.iter().cloned());
            rows.push(MovedRow {
                old_id: t.old_id,
                new: NewTicket {
                    title: t.title.clone(),
                    description: t.description.clone(),
                    acceptance: t.acceptance.clone(),
                    // Who exactly made it means nothing on this board.
                    created_by: if t.by_agent {
                        CreatedBy::Chat
                    } else {
                        CreatedBy::User
                    },
                    proposed: t.proposed || t.park,
                    screenshots: copies,
                    starts_after: t
                        .starts_after
                        .iter()
                        .chain(&t.also_after)
                        .map(|&n| Wait::Ticket(n))
                        .collect(),
                    kind: t.kind,
                    parent_id: t.parent_id,
                },
                design: t.design.clone(),
                plan: t.plan.clone(),
                plan_approved_ms: t.plan_approved_ms,
                model_pick: t.model_pick.clone(),
                phase: t.phase.as_deref().map(Phase::parse),
                park: t.park,
            });
        }
        let row = MoveRow {
            key: pkg.key.clone(),
            dir: "in".into(),
            status: "held".into(),
            machine: machine.to_string(),
            ticket_id: None,
        };
        let mocks = eng.host().mocks_root();
        eng.with_db(|db| {
            db.insert_moved(project, &row, &rows, now, |ids| {
                for (t, (_, id)) in pkg.tickets.iter().zip(ids) {
                    let Some(html) = &t.mock else { continue };
                    let path = plan::mock_path(&mocks, project, *id);
                    if let Some(dir) = path.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::write(&path, html)?;
                }
                Ok(())
            })
        })
    })();
    let id = done.inspect_err(|_| screenshots::remove(&root, &stored))?;
    let _ = std::fs::remove_dir_all(&from);
    eng.host().board_changed(project);
    Ok(id)
}

/// Refused while the ticket, or its epic, is on its way.
pub(super) fn not_moving(db: &Db, project: &str, id: u32) -> Result<()> {
    let Some(row) = db.held_move(project, id)? else {
        return Ok(());
    };
    if row.dir == "out" {
        bail!("T-{id} is moving to {}", row.machine);
    }
    bail!("T-{id} is still arriving from {}", row.machine)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveEnd {
    /// Source: the ticket arrived; take it off this board.
    Remove,
    /// Either side: this copy stays, whatever the other one does.
    Keep,
    /// Target: the source let go; the ticket is this board's.
    Settle,
    /// Target: the source kept it; throw this copy away.
    Drop,
    /// Target: refuse the move if the ticket has not arrived.
    Refuse,
}

pub fn moves(eng: &TicketEngine, project: &str) -> Result<Vec<MoveRow>> {
    eng.with_db(|db| db.moves(project))
}

/// End this side of a move. A row already past `end` is returned as it is, so
/// every call can be repeated.
pub fn move_end(eng: &TicketEngine, project: &str, key: &str, end: MoveEnd) -> Result<MoveRow> {
    // One end at a time, so the status returned is what this board now holds.
    let ends = super::engine::lock(&eng.inner.move_ends);
    if end == MoveEnd::Refuse {
        // One lock for the look and the write: an arrival still running can't slip between.
        let now = eng.host().now_ms();
        let row = eng.with_db(|db| db.refuse_move(project, key, now))?;
        if row.status == "refused" {
            let _ = std::fs::remove_dir_all(incoming(eng, key));
            drop(ends);
            eng.after(project);
        }
        return Ok(row);
    }
    let (out, inn) = eng.with_db(|db| {
        Ok::<_, anyhow::Error>((
            db.move_row(project, key, "out")?,
            db.move_row(project, key, "in")?,
        ))
    })?;
    let row = match end {
        MoveEnd::Remove => out.or(inn),
        MoveEnd::Keep => match out {
            Some(o) if o.status == "held" => Some(o),
            o => inn.or(o),
        },
        MoveEnd::Settle | MoveEnd::Drop => inn.or(out),
        MoveEnd::Refuse => unreachable!("ended above"),
    };
    let row = row.ok_or_else(|| anyhow!("no such move"))?;
    let held = row.status == "held";
    let status = match (end, row.dir.as_str()) {
        (MoveEnd::Remove, "out") if held => {
            remove_moved(eng, project, &row)?;
            "moved"
        }
        (MoveEnd::Keep, "out") if held => "kept",
        (MoveEnd::Keep | MoveEnd::Settle, "in") if held => "settled",
        (MoveEnd::Drop, "in") if held => {
            delete_if_there(eng, project, row.ticket_id)?;
            "refused"
        }
        _ => {
            if row.status == "refused" {
                let _ = std::fs::remove_dir_all(incoming(eng, key));
            }
            return Ok(row);
        }
    };
    let row = MoveRow {
        status: status.into(),
        ..row
    };
    let now = eng.host().now_ms();
    let row = eng.with_db(|db| db.end_held(project, &row, now))?;
    if row.status == "refused" {
        let _ = std::fs::remove_dir_all(incoming(eng, key));
    }
    drop(ends);
    eng.after(project);
    Ok(row)
}

fn delete_if_there(eng: &TicketEngine, project: &str, id: Option<u32>) -> Result<()> {
    let Some(id) = id else { return Ok(()) };
    if eng.with_db(|db| db.ticket(project, id))?.is_some() {
        eng.delete(project, id)?;
    }
    Ok(())
}

/// Take a ticket that has arrived elsewhere off this board. What waited for it
/// waits as a draft.
fn remove_moved(eng: &TicketEngine, project: &str, row: &MoveRow) -> Result<()> {
    let Some(id) = row.ticket_id else {
        return Ok(());
    };
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        if db.ticket(project, id)?.is_none() {
            return Ok(());
        }
        let ids: Vec<u32> = group(db, project, id)?.iter().map(|t| t.id).collect();
        let waiting: Vec<u32> = db
            .tickets(project)?
            .into_iter()
            .filter(|t| !ids.contains(&t.id) && t.state == TicketState::Backlog)
            .filter(|t| {
                t.starts_after
                    .iter()
                    .any(|w| w.ticket().is_some_and(|a| ids.contains(&a)))
            })
            .map(|t| t.id)
            .collect();
        for w in waiting {
            db.transition(project, w, |t| {
                // Only the moved tickets: what else it waits for stays.
                t.starts_after
                    .retain(|w| !w.ticket().is_some_and(|a| ids.contains(&a)));
                t.proposed = true;
                t.updated_ms = now;
                Ok(vec![(
                    super::commands::PARKED_EVENT.to_string(),
                    serde_json::json!({}),
                )])
            })?;
        }
        Ok::<_, anyhow::Error>(())
    })?;
    delete_if_there(eng, project, Some(id))
}

/// Unlinked: whatever is on its way stays where it is.
pub fn keep_all(eng: &TicketEngine, project: &str) -> Result<()> {
    for m in moves(eng, project)? {
        if m.status == "held" {
            move_end(eng, project, &m.key, MoveEnd::Keep)?;
        }
    }
    Ok(())
}

/// The held tickets, sub-tasks of a held epic included.
pub(super) fn held_ids(db: &Db, project: &str, tickets: &[Ticket]) -> Result<HashSet<u32>> {
    let top: HashSet<u32> = db
        .moves(project)?
        .into_iter()
        .filter(|m| m.status == "held")
        .filter_map(|m| m.ticket_id)
        .collect();
    let subs = tickets
        .iter()
        .filter(|t| t.parent_id.is_some_and(|p| top.contains(&p)))
        .map(|t| t.id);
    Ok(subs.chain(top.iter().copied()).collect())
}

#[cfg(test)]
#[path = "tests/moves_tests.rs"]
mod tests;
