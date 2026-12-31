//! Planning a Backlog ticket with Claude: the planner's edits, each recorded
//! as a ticket event that holds enough to undo it.

use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use serde::Deserialize;
use serde_json::{json, Value};

use super::board_tools::{refuse_loop, wait_names, Order};
use super::engine::{StartOutcome, TicketEngine};
use super::{
    CreatedBy, ModelPick, ModelTier, NewTicket, PickedBy, PlanStep, StepStatus, Ticket, TicketKind,
    TicketState, Wait,
};
use crate::acp_runtime::subagents::StartPicks;

/// The planner's edits stop once the ticket leaves Backlog.
fn require_backlog(t: &Ticket) -> Result<()> {
    require_backlog_state(t)?;
    // A queued ticket is still Backlog, but its plan is no longer the planner's.
    if t.plan_approved_ms.is_some() {
        bail!(
            "{} has an approved plan; planning edits have stopped",
            t.label()
        );
    }
    Ok(())
}

fn require_backlog_state(t: &Ticket) -> Result<()> {
    if t.state != TicketState::Backlog {
        bail!(
            "{} is {}; planning edits stop once a ticket leaves Backlog",
            t.label(),
            t.state.as_str()
        );
    }
    Ok(())
}

fn text_of(t: &Ticket) -> Value {
    json!({"title": t.title, "description": t.description, "acceptance": t.acceptance})
}

/// The id of the newest `kind` event on a ticket.
fn last_event(eng: &TicketEngine, project: &str, id: u32, kind: &str) -> Result<i64> {
    eng.with_db(|db| db.events(project, id))?
        .into_iter()
        .rev()
        .find(|e| e.kind == kind)
        .map(|e| e.id)
        .ok_or_else(|| anyhow!("no {kind} event on T-{id}"))
}

/// A ticket's words, as a planner last read them.
#[derive(Debug, Clone, PartialEq)]
pub struct TicketText {
    pub title: String,
    pub description: String,
    pub acceptance: String,
}

impl TicketText {
    pub fn of(t: &Ticket) -> TicketText {
        TicketText {
            title: t.title.clone(),
            description: t.description.clone(),
            acceptance: t.acceptance.clone(),
        }
    }
}

/// A planner's edit would replace words it has not read: the owner's win.
#[derive(Debug)]
pub struct Unread {
    /// The fields changed since the planner's last read; empty when it never read.
    changed: Vec<&'static str>,
    pub now: TicketText,
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.changed.is_empty() {
            write!(f, "You have not read this ticket yet.")?;
        } else {
            write!(
                f,
                "The owner changed the {} since you read the ticket.",
                self.changed.join(" and ")
            )?;
        }
        write!(
            f,
            " Nothing was saved. It says now:\n\nTitle: {}\n\nDescription:\n{}\n\nAcceptance criteria:\n{}\n\nKeep the owner's words and send the edit again if it is still needed.",
            self.now.title, self.now.description, self.now.acceptance
        )
    }
}

impl std::error::Error for Unread {}

/// `plan_ticket_update` for a live planner: refused (as `Unread`) when a field
/// it sets is not what it last read. `seen` is that last read.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_ticket_edit(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    seen: Option<&TicketText>,
    title: Option<String>,
    description: Option<String>,
    acceptance: Option<String>,
    order: Option<&Order>,
) -> Result<i64> {
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    let sets = (title.is_some(), description.is_some(), acceptance.is_some());
    edit_text(
        eng,
        project,
        id,
        title,
        description,
        acceptance,
        order,
        |t| {
            let now = TicketText::of(t);
            let Some(seen) = seen else {
                return Err(Unread {
                    changed: vec![],
                    now,
                }
                .into());
            };
            let changed: Vec<&'static str> = [
                ("title", sets.0 && seen.title != now.title),
                ("description", sets.1 && seen.description != now.description),
                (
                    "acceptance criteria",
                    sets.2 && seen.acceptance != now.acceptance,
                ),
            ]
            .into_iter()
            .filter_map(|(name, differs)| differs.then_some(name))
            .collect();
            if changed.is_empty() {
                Ok(())
            } else {
                Err(Unread { changed, now }.into())
            }
        },
    )
}

/// Edit a Backlog ticket's text for its planner. Returns the `plan_edit` event id.
pub fn plan_ticket_update(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    title: Option<String>,
    description: Option<String>,
    acceptance: Option<String>,
) -> Result<i64> {
    edit_text(
        eng,
        project,
        id,
        title,
        description,
        acceptance,
        None,
        |_| Ok(()),
    )
}

#[allow(clippy::too_many_arguments)]
fn edit_text(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    title: Option<String>,
    description: Option<String>,
    acceptance: Option<String>,
    order: Option<&Order>,
    check: impl FnOnce(&Ticket) -> Result<()>,
) -> Result<i64> {
    if title.as_deref().is_some_and(|t| t.trim().is_empty()) {
        bail!("a ticket needs a title");
    }
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        let order = order.map(|o| o.resolve_edit(db, project, id)).transpose()?;
        db.transition(project, id, |t| {
            require_backlog(t)?;
            check(t)?;
            let mut before = text_of(t);
            before["starts_after"] = json!(t.starts_after);
            if let Some(v) = order {
                t.starts_after = v;
            }
            if let Some(v) = title {
                t.title = v.trim().to_string();
            }
            if let Some(v) = description {
                t.description = v;
            }
            if let Some(v) = acceptance {
                t.acceptance = v;
            }
            t.updated_ms = now;
            let mut after = text_of(t);
            after["starts_after"] = json!(t.starts_after);
            Ok(vec![(
                "plan_edit".to_string(),
                json!({"before": before, "after": after}),
            )])
        })
    })?;
    eng.after(project);
    last_event(eng, project, id, "plan_edit")
}

/// Add a sub-task under a Backlog ticket for its planner, making the ticket an
/// epic first if it is a task. Returns the sub-task's id and the `plan_subtask` event id.
pub(crate) fn plan_add_subtask(
    eng: &TicketEngine,
    project: &str,
    parent: u32,
    title: String,
    description: String,
    acceptance: String,
    order: &Order,
) -> Result<(u32, i64)> {
    if title.trim().is_empty() {
        bail!("a ticket needs a title");
    }
    eng.with_db(|db| super::moves::not_moving(db, project, parent))?;
    let p = eng
        .with_db(|db| db.ticket(project, parent))?
        .ok_or_else(|| anyhow!("no ticket T-{parent}"))?;
    require_backlog(&p)?;
    if p.parent_id.is_some() {
        bail!(
            "{} is a sub-task; sub-tasks cannot have sub-tasks",
            p.label()
        );
    }
    // Refuse a bad `after` before anything changes.
    eng.with_db(|db| order.resolve(db, project, Some(parent)))?;
    if p.kind == TicketKind::Task {
        eng.with_db(|db| db.set_kind(project, parent, TicketKind::Epic))?;
    }
    let was_task = p.kind == TicketKind::Task;
    let text = json!({"title": title.trim(), "description": description, "acceptance": acceptance});
    let sub = eng.create_ordered(
        project,
        NewTicket {
            title: title.trim().to_string(),
            description,
            acceptance,
            created_by: CreatedBy::User,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: Vec::new(),
            kind: TicketKind::Task,
            parent_id: Some(parent),
        },
        Some(order),
        None,
        false,
    )?;
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        db.add_event(
            project,
            parent,
            "plan_subtask",
            &json!({"id": sub.id, "was_task": was_task, "text": text}),
            now,
        )
    })?;
    eng.after(project);
    Ok((sub.id, last_event(eng, project, parent, "plan_subtask")?))
}

/// One step as the planner sends it; numbering and status are set on save.
#[derive(Debug, Clone, Deserialize)]
pub struct StepInput {
    pub title: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub new_files: Vec<String>,
    pub change: String,
    pub check: String,
    #[serde(default)]
    pub sub: Option<u32>,
}

/// `p` joined onto `root` with `.` and `..` resolved by name alone.
fn lexical_join(root: &Path, p: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in root.join(p).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// Check that every path in every step stays under `root` and is real: files
/// must exist, `new_files` need only an existing parent folder. Errors name
/// the step (1-based, in order) and the path as the planner wrote it.
pub fn ground_steps(root: &Path, steps: &[StepInput]) -> Result<()> {
    for (i, s) in steps.iter().enumerate() {
        ground_step(root, i + 1, s)?;
    }
    Ok(())
}

/// `ground_steps` for the one step `s`, numbered `n` in error messages.
fn ground_step(root: &Path, n: usize, s: &StepInput) -> Result<()> {
    let root = root.canonicalize()?;
    let outside = |p: &str| anyhow!("step {n}: {p} is outside the project");
    let missing = |p: &str| {
        anyhow!(
            "step {n}: {p} does not exist in the project; read the code and use a real path, or mark it new"
        )
    };
    for p in s.files.iter().chain(&s.new_files) {
        let joined = lexical_join(&root, p);
        if !joined.starts_with(&root) {
            return Err(outside(p));
        }
        // The project folder itself ("" or ".") is not a file.
        if joined == root {
            return Err(missing(p));
        }
        let is_new = s.new_files.contains(p);
        match joined.canonicalize() {
            // Resolves symlinks: one pointing out of the project is outside.
            Ok(real) if real.starts_with(&root) => {}
            Ok(_) => return Err(outside(p)),
            // A dangling symlink: judge it by where it points.
            Err(_) if joined.symlink_metadata().is_ok_and(|m| m.is_symlink()) => {
                let to = std::fs::read_link(&joined)?;
                let base = joined.parent().unwrap_or(&root);
                let target = lexical_join(base, &to.to_string_lossy());
                return Err(if target.starts_with(&root) {
                    missing(p)
                } else {
                    outside(p)
                });
            }
            Err(_) if is_new => {
                let parent = joined.parent().ok_or_else(|| missing(p))?;
                match parent.canonicalize() {
                    Ok(real) if real.starts_with(&root) => {}
                    Ok(_) => return Err(outside(p)),
                    Err(_) => return Err(missing(p)),
                }
            }
            Err(_) => return Err(missing(p)),
        }
    }
    Ok(())
}

/// A step's `sub` must be a sub-task of ticket `id`.
fn check_sub(eng: &TicketEngine, project: &str, id: u32, n: usize, sub: Option<u32>) -> Result<()> {
    if let Some(sub) = sub {
        let child = eng.with_db(|db| db.ticket(project, sub))?;
        if child.and_then(|c| c.parent_id) != Some(id) {
            bail!("step {n}: T-{sub} is not a sub-task of T-{id}");
        }
    }
    Ok(())
}

/// Save the planner's design for a Backlog ticket. Returns the `plan_design` event id.
pub fn plan_save_design(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    markdown: String,
) -> Result<i64> {
    let now = eng.host().now_ms();
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    eng.with_db(|db| {
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        require_backlog(&t)?;
        db.set_design(project, id, &markdown)?;
        db.add_event(
            project,
            id,
            "plan_design",
            &json!({"before": t.design, "after": markdown}),
            now,
        )
    })?;
    eng.after(project);
    last_event(eng, project, id, "plan_design")
}

fn log_pick(
    db: &mut super::db::Db,
    project: &str,
    id: u32,
    pick: &ModelPick,
    now: u64,
) -> Result<()> {
    db.set_model_pick(project, id, Some(pick))?;
    db.add_event(
        project,
        id,
        "model_picked",
        &json!({"tier": pick.tier, "by": pick.by, "reason": pick.reason}),
        now,
    )
}

/// The planner's choice of model for this ticket, or for its sub-task `sub`.
/// `false`: the owner has picked, so theirs stays.
pub fn plan_pick_model(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    tier: ModelTier,
    reason: &str,
    sub: Option<u32>,
) -> Result<bool> {
    let reason = reason
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if reason.is_empty() {
        bail!("plan_pick_model needs a one-line reason");
    }
    let target = sub.unwrap_or(id);
    let now = eng.host().now_ms();
    eng.with_db(|db| super::moves::not_moving(db, project, target))?;
    let saved = eng.with_db(|db| {
        let t = db
            .ticket(project, target)?
            .ok_or_else(|| anyhow!("no ticket T-{target}"))?;
        if sub.is_some() && t.parent_id != Some(id) {
            bail!("T-{target} is not a sub-task of T-{id}");
        }
        if t.kind == TicketKind::Epic {
            bail!("{} is split: pick for each sub-task, with sub", t.label());
        }
        require_backlog(&t)?;
        if t.model_pick.is_some_and(|p| p.by == PickedBy::Owner) {
            return Ok(false);
        }
        let pick = ModelPick {
            tier,
            reason,
            by: PickedBy::Planner,
        };
        log_pick(db, project, target, &pick, now)?;
        Ok(true)
    })?;
    eng.after(project);
    Ok(saved)
}

/// The owner's choice of model, until the ticket starts. No later plan
/// overwrites it.
pub fn ticket_pick_model(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    tier: ModelTier,
) -> Result<()> {
    let now = eng.host().now_ms();
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    eng.with_db(|db| {
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        require_backlog_state(&t)?;
        if super::machine::busy(&t) {
            bail!("{} is busy; try again in a moment", t.label());
        }
        if t.kind == TicketKind::Epic {
            bail!("{} is split: pick on each sub-task", t.label());
        }
        let pick = ModelPick {
            tier,
            reason: String::new(),
            by: PickedBy::Owner,
        };
        log_pick(db, project, id, &pick, now)
    })?;
    eng.after(project);
    Ok(())
}

/// Where a ticket's mock lives: `root/<safe project>/T-<id>.html`.
pub fn mock_path(root: &Path, project: &str, id: u32) -> PathBuf {
    root.join(super::screenshots::safe_component(project))
        .join(format!("T-{id}.html"))
}

/// Save the planner's UI mock for a Backlog ticket, replacing any earlier one.
/// The file lives under the data dir, so planning never dirties a checkout.
pub fn plan_save_mock(eng: &TicketEngine, project: &str, id: u32, html: String) -> Result<PathBuf> {
    if html.trim().is_empty() {
        bail!("plan_save_mock needs html");
    }
    let now = eng.host().now_ms();
    let path = mock_path(&eng.host().mocks_root(), project, id);
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    eng.with_db(|db| {
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        require_backlog(&t)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&path, &html)?;
        db.add_event(
            project,
            id,
            "plan_mock",
            &json!({"path": path.to_string_lossy()}),
            now,
        )
    })?;
    eng.after(project);
    Ok(path)
}

/// Replace a Backlog ticket's whole step plan after checking each step against
/// the project's files. Returns the `plan_steps` event id.
pub fn plan_save_steps(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    steps: Vec<StepInput>,
) -> Result<i64> {
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    let t = eng
        .with_db(|db| db.ticket(project, id))?
        .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
    require_backlog(&t)?;
    let root = eng
        .host()
        .project_dir(project)
        .ok_or_else(|| anyhow!("no folder for this workspace"))?;
    ground_steps(&root, &steps)?;
    for (i, s) in steps.iter().enumerate() {
        check_sub(eng, project, id, i + 1, s.sub)?;
    }
    let after: Vec<PlanStep> = steps
        .into_iter()
        .enumerate()
        .map(|(i, s)| PlanStep {
            n: i as u32 + 1,
            title: s.title,
            files: s.files,
            new_files: s.new_files,
            change: s.change,
            check: s.check,
            sub: s.sub,
            status: StepStatus::Todo,
            note: String::new(),
        })
        .collect();
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        // Re-read under the lock: the ticket may have left Backlog meanwhile.
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        require_backlog(&t)?;
        db.set_plan(project, id, &after)?;
        db.add_event(
            project,
            id,
            "plan_steps",
            &json!({"before": t.plan, "after": after}),
            now,
        )
    })?;
    eng.after(project);
    last_event(eng, project, id, "plan_steps")
}

/// The fields of one step to change; unset fields keep their value.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StepPatch {
    pub title: Option<String>,
    pub files: Option<Vec<String>>,
    pub new_files: Option<Vec<String>>,
    pub change: Option<String>,
    pub check: Option<String>,
    pub sub: Option<u32>,
}

fn no_step(n: u32, plan: &[PlanStep]) -> anyhow::Error {
    anyhow!("no step {n}; the plan has {} steps", plan.len())
}

fn as_input(s: &PlanStep) -> StepInput {
    StepInput {
        title: s.title.clone(),
        files: s.files.clone(),
        new_files: s.new_files.clone(),
        change: s.change.clone(),
        check: s.check.clone(),
        sub: s.sub,
    }
}

/// Renumber 1..N and reset every step to Todo.
fn renumber(steps: Vec<PlanStep>) -> Vec<PlanStep> {
    steps
        .into_iter()
        .enumerate()
        .map(|(i, s)| PlanStep {
            n: i as u32 + 1,
            status: StepStatus::Todo,
            note: String::new(),
            ..s
        })
        .collect()
}

/// Apply one single-step edit. `edit` turns the current plan into the new one
/// and names the touched step (1-based), which alone is checked against the
/// project's files and sub-tasks. Returns the `plan_steps` event id.
fn edit_steps(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    edit: impl Fn(&[PlanStep]) -> Result<(Vec<PlanStep>, Option<usize>)>,
) -> Result<i64> {
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    let t = eng
        .with_db(|db| db.ticket(project, id))?
        .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
    require_backlog(&t)?;
    let (next, touched) = edit(&t.plan)?;
    if let Some(i) = touched {
        let root = eng
            .host()
            .project_dir(project)
            .ok_or_else(|| anyhow!("no folder for this workspace"))?;
        let s = as_input(&next[i]);
        ground_step(&root, i + 1, &s)?;
        check_sub(eng, project, id, i + 1, s.sub)?;
    }
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        // Re-read under the lock: the ticket may have changed meanwhile.
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        require_backlog(&t)?;
        let after = renumber(edit(&t.plan)?.0);
        db.set_plan(project, id, &after)?;
        db.add_event(
            project,
            id,
            "plan_steps",
            &json!({"before": t.plan, "after": after}),
            now,
        )
    })?;
    eng.after(project);
    last_event(eng, project, id, "plan_steps")
}

/// Insert `step` after step `after` (0 = first). Returns the `plan_steps` event id.
pub fn plan_add_step(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    after: u32,
    step: StepInput,
) -> Result<i64> {
    edit_steps(eng, project, id, |plan| {
        if after as usize > plan.len() {
            return Err(no_step(after, plan));
        }
        let at = after as usize;
        let mut next = plan.to_vec();
        next.insert(
            at,
            PlanStep {
                n: 0,
                title: step.title.clone(),
                files: step.files.clone(),
                new_files: step.new_files.clone(),
                change: step.change.clone(),
                check: step.check.clone(),
                sub: step.sub,
                status: StepStatus::Todo,
                note: String::new(),
            },
        );
        Ok((next, Some(at)))
    })
}

/// Change only the given fields of step `n`. Returns the `plan_steps` event id.
pub fn plan_update_step(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    n: u32,
    patch: StepPatch,
) -> Result<i64> {
    edit_steps(eng, project, id, |plan| {
        let i = (n as usize)
            .checked_sub(1)
            .filter(|&i| i < plan.len())
            .ok_or_else(|| no_step(n, plan))?;
        let mut next = plan.to_vec();
        let s = &mut next[i];
        let p = patch.clone();
        s.title = p.title.unwrap_or_else(|| s.title.clone());
        s.files = p.files.unwrap_or_else(|| s.files.clone());
        s.new_files = p.new_files.unwrap_or_else(|| s.new_files.clone());
        s.change = p.change.unwrap_or_else(|| s.change.clone());
        s.check = p.check.unwrap_or_else(|| s.check.clone());
        s.sub = p.sub.or(s.sub);
        Ok((next, Some(i)))
    })
}

/// Remove step `n`, refusing to empty the plan. Returns the `plan_steps` event id.
pub fn plan_remove_step(eng: &TicketEngine, project: &str, id: u32, n: u32) -> Result<i64> {
    edit_steps(eng, project, id, |plan| {
        let i = (n as usize)
            .checked_sub(1)
            .filter(|&i| i < plan.len())
            .ok_or_else(|| no_step(n, plan))?;
        if plan.len() == 1 {
            bail!("step {n} is the only step; use plan_save_steps to replace the plan");
        }
        let mut next = plan.to_vec();
        next.remove(i);
        Ok((next, None))
    })
}

/// The order a `plan_edit` event saved: a list, or from before it was one, a
/// single ticket number or nothing.
fn saved_waits(v: &Value) -> Vec<Wait> {
    match &v["starts_after"] {
        Value::Number(n) => n
            .as_u64()
            .map(|n| Wait::Ticket(n as u32))
            .into_iter()
            .collect(),
        list => serde_json::from_value(list.clone()).unwrap_or_default(),
    }
}

/// The same tickets and branches. What has since been seen of a branch is not
/// an edit of the list.
fn same_waits(a: &[Wait], b: &[Wait]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| x.same(y)))
}

/// Reverse one planner edit (`plan_edit` or `plan_subtask`) on a ticket.
pub fn ticket_plan_undo(eng: &TicketEngine, project: &str, id: u32, event: i64) -> Result<()> {
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    let events = eng.with_db(|db| db.events(project, id))?;
    let ev = events
        .iter()
        .find(|e| e.id == event)
        .ok_or_else(|| anyhow!("no planning change {event} on T-{id}"))?;
    if events
        .iter()
        .any(|e| e.kind == "plan_undone" && e.payload["event"] == json!(event))
    {
        bail!("already undone");
    }
    let now = eng.host().now_ms();
    match ev.kind.as_str() {
        "plan_edit" => {
            let (before, after) = (ev.payload["before"].clone(), ev.payload["after"].clone());
            // Absent (an edit from before order was recorded) reads as unchanged.
            let (old, new) = (saved_waits(&before), saved_waits(&after));
            let reordered = !same_waits(&old, &new);
            eng.with_db(|db| {
                if reordered {
                    let t = db
                        .ticket(project, id)?
                        .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
                    for after in old.iter().filter_map(Wait::ticket) {
                        refuse_loop(db, project, &t, after)?;
                    }
                }
                db.transition(project, id, |t| {
                    require_backlog(t)?;
                    let field = |t: &Ticket, k: &str| -> String {
                        match k {
                            "title" => t.title.clone(),
                            "description" => t.description.clone(),
                            _ => t.acceptance.clone(),
                        }
                    };
                    // Only the fields this edit changed; the owner may have edited the others.
                    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
                    let keys: Vec<&str> = ["title", "description", "acceptance"]
                        .into_iter()
                        .filter(|k| s(&before, k) != s(&after, k))
                        .collect();
                    if keys.iter().any(|k| s(&after, k) != field(t, k))
                        || (reordered && !same_waits(&t.starts_after, &new))
                    {
                        bail!("{} changed since; undo it by hand", t.label());
                    }
                    if reordered {
                        t.starts_after = old.clone();
                    }
                    for k in keys {
                        let v = s(&before, k);
                        match k {
                            "title" => t.title = v,
                            "description" => t.description = v,
                            _ => t.acceptance = v,
                        }
                    }
                    t.updated_ms = now;
                    Ok(vec![("plan_undone".to_string(), json!({"event": event}))])
                })
            })?;
        }
        "plan_subtask" => {
            let sub = ev.payload["id"]
                .as_u64()
                .ok_or_else(|| anyhow!("bad planning change {event}"))?
                as u32;
            if let Some(s) = eng.with_db(|db| db.ticket(project, sub))? {
                if s.state != TicketState::Backlog {
                    bail!("{} has started; undo it by hand", s.label());
                }
                // Never delete what the owner has edited since the chat added it.
                let made = &ev.payload["text"];
                if made.is_object() && text_of(&s) != *made {
                    bail!("{} changed since; undo it by hand", s.label());
                }
                eng.delete(project, sub)?;
            }
            // The chat made a task an epic for this sub-task: with none left, it is a task again.
            if ev.payload["was_task"] == json!(true)
                && eng.with_db(|db| db.children(project, id))?.is_empty()
            {
                eng.with_db(|db| db.set_kind(project, id, TicketKind::Task))?;
            }
            eng.with_db(|db| {
                db.add_event(project, id, "plan_undone", &json!({"event": event}), now)
            })?;
        }
        "plan_design" => {
            let s = |k: &str| ev.payload[k].as_str().unwrap_or_default().to_string();
            let (before, after) = (s("before"), s("after"));
            eng.with_db(|db| {
                let t = db
                    .ticket(project, id)?
                    .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
                require_backlog(&t)?;
                if t.design != after {
                    bail!("{} changed since; undo it by hand", t.label());
                }
                db.set_design(project, id, &before)?;
                db.add_event(project, id, "plan_undone", &json!({"event": event}), now)
            })?;
        }
        "plan_steps" => {
            let steps = |k: &str| -> Result<Vec<PlanStep>> {
                Ok(serde_json::from_value(ev.payload[k].clone())?)
            };
            let (before, after) = (steps("before")?, steps("after")?);
            eng.with_db(|db| {
                let t = db
                    .ticket(project, id)?
                    .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
                require_backlog(&t)?;
                if t.plan != after {
                    bail!("{} changed since; undo it by hand", t.label());
                }
                db.set_plan(project, id, &before)?;
                db.add_event(project, id, "plan_undone", &json!({"event": event}), now)
            })?;
        }
        k => bail!("{k} is not a planning change"),
    }
    eng.after(project);
    Ok(())
}

/// The planning chat as notes for the ticket's agent: `Owner: …` / `Claude: …`
/// lines, oldest first, cut from the front to at most `cap` characters.
pub fn planning_notes(lines: &[(bool, String)], cap: usize) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut used = 0;
    for (owner, text) in lines.iter().rev() {
        let line = format!(
            "{}: {}",
            if *owner { "Owner" } else { "Claude" },
            text.trim()
        );
        let n = line.chars().count() + usize::from(!kept.is_empty());
        if used + n > cap {
            break;
        }
        used += n;
        kept.push(line);
    }
    kept.reverse();
    kept.join("\n")
}

/// What a planner is opened with.
#[derive(Debug, Clone, Default)]
pub struct PlanOpen {
    /// For a new planner, instead of the board's.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Files its first turn gets beside the ticket's screenshots.
    pub files: Vec<String>,
}

/// Open (or reuse) a Backlog ticket's planning chat. Returns its agent id.
/// The planning is the owner's from here.
pub fn ticket_plan_open(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    with: PlanOpen,
) -> Result<String> {
    eng.set_plan_manual(project, id)?;
    let picks = StartPicks {
        model: with.model,
        effort: with.effort,
        mode: None,
    };
    let brief = super::prompt::DEFAULT_PLAN_PROMPT;
    let (agent, new) = open_planner(eng, project, id, picks, brief, &with.files)?;
    if !new && !with.files.is_empty() {
        eng.host().prompt(&agent, "", &with.files)?;
    }
    Ok(agent)
}

/// The ticket's planning chat: the one it has, or a new one given `brief`
/// (with the ticket's screenshots and `files`). True when it is new. `picks`
/// fall back to the board's.
pub(super) fn open_planner(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    picks: StartPicks,
    brief: &str,
    files: &[String],
) -> Result<(String, bool)> {
    // One at a time: a second caller finds the first one's planner and reuses it.
    let _open = super::engine::lock(&eng.inner.plan_open);
    let t = eng
        .with_db(|db| db.ticket(project, id))?
        .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
    if let Some(a) = eng.with_db(|db| db.plan_agent(project, id))? {
        // Keep the chat: a planner that is only disconnected (stopped on Start
        // and reset, crashed, not loaded since a relaunch) is resumed, not replaced.
        if eng.host().tab_alive(&a) || eng.host().resume(&a) {
            return Ok((a, false));
        }
    }
    require_backlog(&t)?;
    let cwd = eng
        .host()
        .project_dir(project)
        .ok_or_else(|| anyhow!("no folder for this workspace"))?;
    let cfg = eng.with_db(|db| super::config::load(db, project))?;
    let agent = eng.host().create_planner_tab(
        project,
        &format!("Plan {}", t.label()),
        &cwd,
        &format!("T-{id}"),
        StartPicks {
            model: picks.model.or_else(|| cfg.planner_model.clone()),
            effort: picks.effort.or_else(|| cfg.planner_effort.clone()),
            mode: None,
        },
    )?;
    // Recorded before the first prompt: the session's tools follow it.
    eng.with_db(|db| db.set_plan_agent(project, id, &agent))?;
    let mut v = super::effects::vars(&t, None, &cfg, "", "");
    if cfg.advisor_enabled && cfg.advisor_planner_picks {
        v.extra
            .push(("model_pick".into(), super::prompt::MODEL_PICK_RULES.into()));
    }
    let text = super::prompt::render(brief, &v);
    let files = [t.screenshots, files.to_vec()].concat();
    eng.host().prompt(&agent, &text, &files)?;
    Ok((agent, true))
}

/// Back to an unapproved plan: every step `todo` with no notes, no open plan
/// change, no approval. The plan text stays so the owner can revise or approve it.
pub(super) fn reset_plan(db: &mut super::db::Db, project: &str, id: u32) -> Result<()> {
    let t = db
        .ticket(project, id)?
        .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
    if !t.plan.is_empty() {
        let plan: Vec<PlanStep> = t
            .plan
            .into_iter()
            .map(|s| PlanStep {
                status: StepStatus::Todo,
                note: String::new(),
                ..s
            })
            .collect();
        db.set_plan(project, id, &plan)?;
    }
    db.set_plan_change(project, id, None)?;
    // The next run does not begin with this one's progress line.
    db.transition(project, id, |t| {
        t.plan_approved_ms = None;
        t.progress = None;
        t.progress_ms = None;
        t.progress_tip = None;
        t.progress_commit = None;
        Ok(vec![])
    })?;
    Ok(())
}

/// Approve a Backlog ticket's plan and start it. An epic's steps are copied
/// onto their sub-tasks (keeping the plan-wide step numbers) so each sub-task
/// builds from its own steps. Returns what `ticket_start` returned.
///
/// Safe to repeat: when the start fails or the ticket is queued, the approval
/// stays and a second call re-checks the sub-tasks and retries the start.
pub fn ticket_plan_approve(eng: &TicketEngine, project: &str, id: u32) -> Result<StartOutcome> {
    eng.needs_agent()?;
    let now = eng.host().now_ms();
    eng.with_db(|db| super::moves::not_moving(db, project, id))?;
    let (planner, waits_for) = eng.with_db(|db| {
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        require_backlog_state(&t)?;
        approve_plan(db, project, &t, now)?;
        // The first approval keeps the ticket's order. Approving again is the
        // owner starting it now, as Start does.
        let waits = t.plan_approved_ms.is_none() && super::is_waiting(&t, &db.tickets(project)?);
        if waits {
            db.transition(project, id, |t| {
                t.proposed = false;
                t.updated_ms = now;
                Ok(vec![])
            })?;
        }
        Ok::<_, anyhow::Error>((db.plan_agent(project, id)?, waits.then_some(t)))
    })?;
    // Done before the planner is stopped: its cancelled turn is not the owner's.
    eng.end_auto_plan(project, id)?;
    if let Some(p) = planner {
        eng.host().stop_agent(&p);
    }
    if let Some(t) = waits_for {
        eng.after(project);
        let open = eng.open_waits(project, &t);
        let names: Vec<String> = open.iter().map(|(n, _)| n.clone()).collect();
        let after = wait_names(&names);
        // One ticket is "done"; a branch or several things are just named.
        let done = match open.as_slice() {
            [(_, Wait::Ticket(_))] => " is done",
            _ => "",
        };
        let auto = eng
            .with_db(|db| super::config::load(db, project))?
            .auto_start;
        return Ok(StartOutcome::Queued(if auto {
            format!("Approved. Starts after {after}{done}")
        } else {
            format!("Approved. Waits for {after}; auto-start is off, so start it yourself")
        }));
    }
    // No scheduling pass between the approval and the start: the scheduler
    // would start it first and the start below would then be refused.
    let started = super::commands::ticket_start(eng, project, id);
    if started.is_err() {
        eng.host().board_changed(project);
    }
    started
}

/// Why `t`'s plan cannot be approved, if it cannot. `kids`: its sub-tasks.
pub(super) fn check_plan(t: &Ticket, kids: &[Ticket]) -> Result<()> {
    if t.design.trim().is_empty() {
        bail!("{} has no design yet", t.label());
    }
    if t.plan.is_empty() {
        bail!("{} has no plan steps yet", t.label());
    }
    for s in &t.plan {
        if let Some(sub) = s.sub {
            if !kids.iter().any(|k| k.id == sub) {
                bail!("step {}: sub-task T-{sub} no longer exists", s.n);
            }
        }
    }
    // Refused before the approval is recorded, which would lock the plan with
    // nothing for the owner to build from.
    if t.kind == TicketKind::Epic && kids.is_empty() {
        bail!("Add sub-tasks first");
    }
    // Before any write: a sub-task with no steps would build with no plan.
    for k in kids {
        if k.state != TicketState::Done && !t.plan.iter().any(|s| s.sub == Some(k.id)) {
            bail!("step plan has nothing for T-{}", k.id);
        }
    }
    Ok(())
}

/// Record the approval of a plan hmux made, and let the scheduler start it:
/// slots, order and `auto_start` apply.
pub(super) fn auto_approve(eng: &TicketEngine, project: &str, id: u32) -> Result<()> {
    let now = eng.host().now_ms();
    let planner = eng.with_db(|db| {
        let t = db
            .ticket(project, id)?
            .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
        require_backlog_state(&t)?;
        approve_plan(db, project, &t, now)?;
        db.transition(project, id, |t| {
            t.proposed = false;
            t.updated_ms = now;
            Ok(vec![])
        })?;
        // Done before the planner is stopped: its cancelled turn is not the owner's.
        if let Some(mut a) = db.auto_plan(project, id)? {
            a.phase = super::autoplan::Phase::Done;
            a.checker = None;
            db.set_auto_plan(project, id, &a)?;
        }
        db.plan_agent(project, id)
    })?;
    if let Some(p) = planner {
        eng.host().stop_agent(&p);
    }
    eng.after(project);
    Ok(())
}

/// Validate the plan and record the approval. On a retry the sub-tasks are
/// checked again and any still without their steps get them; nothing already
/// approved is written twice.
fn approve_plan(db: &mut super::db::Db, project: &str, t: &Ticket, now: u64) -> Result<()> {
    let id = t.id;
    let kids = db.children(project, id)?;
    check_plan(t, &kids)?;
    for k in &kids {
        let own: Vec<PlanStep> = t
            .plan
            .iter()
            .filter(|s| s.sub == Some(k.id))
            .cloned()
            .collect();
        if own.is_empty() || k.plan_approved_ms.is_some() {
            continue;
        }
        db.set_plan(project, k.id, &own)?;
        db.transition(project, k.id, |k| {
            k.plan_approved_ms = Some(now);
            k.updated_ms = now;
            Ok(vec![(
                "plan_approved".to_string(),
                json!({"steps": own.len()}),
            )])
        })?;
    }
    if t.plan_approved_ms.is_some() {
        return Ok(());
    }
    let steps = t.plan.len();
    db.transition(project, id, |t| {
        t.plan_approved_ms = Some(now);
        t.updated_ms = now;
        Ok(vec![("plan_approved".to_string(), json!({"steps": steps}))])
    })?;
    Ok(())
}
