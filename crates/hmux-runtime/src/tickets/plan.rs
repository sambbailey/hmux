//! Planning a Backlog ticket with Claude: the planner's edits, each recorded
//! as a ticket event that holds enough to undo it.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};

use super::engine::TicketEngine;
use super::{CreatedBy, NewTicket, Ticket, TicketKind, TicketState};

/// The planner's edits stop once the ticket leaves Backlog.
fn require_backlog(t: &Ticket) -> Result<()> {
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

/// Edit a Backlog ticket's text for its planner. Returns the `plan_edit` event id.
pub fn plan_ticket_update(
    eng: &TicketEngine,
    project: &str,
    id: u32,
    title: Option<String>,
    description: Option<String>,
    acceptance: Option<String>,
) -> Result<i64> {
    if title.as_deref().is_some_and(|t| t.trim().is_empty()) {
        bail!("a ticket needs a title");
    }
    let now = eng.host().now_ms();
    eng.with_db(|db| {
        db.transition(project, id, |t| {
            require_backlog(t)?;
            let before = text_of(t);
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
            Ok(vec![(
                "plan_edit".to_string(),
                json!({"before": before, "after": text_of(t)}),
            )])
        })
    })?;
    eng.after(project);
    last_event(eng, project, id, "plan_edit")
}

/// Add a sub-task under a Backlog ticket for its planner, making the ticket an
/// epic first if it is a task. Returns the sub-task's id and the `plan_subtask` event id.
pub fn plan_add_subtask(
    eng: &TicketEngine,
    project: &str,
    parent: u32,
    title: String,
    description: String,
    acceptance: String,
) -> Result<(u32, i64)> {
    if title.trim().is_empty() {
        bail!("a ticket needs a title");
    }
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
    if p.kind == TicketKind::Task {
        eng.with_db(|db| db.set_kind(project, parent, TicketKind::Epic))?;
    }
    let was_task = p.kind == TicketKind::Task;
    let text = json!({"title": title.trim(), "description": description, "acceptance": acceptance});
    let sub = eng.create(
        project,
        NewTicket {
            title: title.trim().to_string(),
            description,
            acceptance,
            created_by: CreatedBy::User,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: None,
            kind: TicketKind::Task,
            parent_id: Some(parent),
        },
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

/// Reverse one planner edit (`plan_edit` or `plan_subtask`) on a ticket.
pub fn ticket_plan_undo(eng: &TicketEngine, project: &str, id: u32, event: i64) -> Result<()> {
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
            eng.with_db(|db| {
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
                    if keys.iter().any(|k| s(&after, k) != field(t, k)) {
                        bail!("{} changed since; undo it by hand", t.label());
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

/// Open (or reuse) a Backlog ticket's planning chat. Returns its agent id.
pub fn ticket_plan_open(eng: &TicketEngine, project: &str, id: u32) -> Result<String> {
    let t = eng
        .with_db(|db| db.ticket(project, id))?
        .ok_or_else(|| anyhow!("no ticket T-{id}"))?;
    if let Some(a) = eng.with_db(|db| db.plan_agent(project, id))? {
        // Keep the chat: a planner that is only disconnected (stopped on Start
        // and reset, crashed, not loaded since a relaunch) is resumed, not replaced.
        if eng.host().tab_alive(&a) || eng.host().resume(&a) {
            return Ok(a);
        }
    }
    require_backlog(&t)?;
    let cwd = eng
        .host()
        .project_dir(project)
        .ok_or_else(|| anyhow!("no folder for this project"))?;
    let agent = eng.host().create_planner_tab(
        project,
        &format!("Plan {}", t.label()),
        &cwd,
        &format!("T-{id}"),
    )?;
    // Recorded before the first prompt: the session's tools follow it.
    eng.with_db(|db| db.set_plan_agent(project, id, &agent))?;
    let cfg = eng.with_db(|db| super::config::load(db, project))?;
    let v = super::effects::vars(&t, None, &cfg, "", "");
    let text = super::prompt::render(super::prompt::DEFAULT_PLAN_PROMPT, &v);
    eng.host().prompt(&agent, &text, &[])?;
    Ok(agent)
}
