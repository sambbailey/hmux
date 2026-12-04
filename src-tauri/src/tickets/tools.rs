//! The `ticket_*` MCP tools: what an agent working a ticket can ask of the
//! board. Called from `acp_runtime::mcp` (lead callers only). Tool arguments
//! are ticket text and are never logged; only ids are.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use super::config::AgentTicketMode;
use super::engine::{lock, snapshot, AskSlot, TicketEngine};
use super::git;
use super::machine::{block_kind, Input, BLOCK_ASK, NO_SUMMARY_NUDGE, SUB_RUNNING_CHECKS};
use super::{CreatedBy, NewTicket, Run, TicketState};
use crate::acp_runtime::TicketTools;
use crate::eventlog;

const SUBMIT_WAIT_SLACK: Duration = Duration::from_secs(60);
const SUBMIT_PENDING_TEXT: &str = "Still running checks; you'll be told the result.";
const ASK_TIMEOUT_TEXT: &str = "No answer yet. End your turn; the answer will arrive as a message.";

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn busy_checking(t: &super::Ticket) -> bool {
    t.state == TicketState::InProgress && t.sub_status.as_deref() == Some(SUB_RUNNING_CHECKS)
}

impl TicketEngine {
    /// Deliver the user's answer to a blocked ticket. The agent's open
    /// `ticket_ask` receives it directly; when that call already timed out the
    /// answer is sent to the agent as a prompt instead.
    pub fn answer(&self, project: &str, id: u32, text: &str) -> Result<()> {
        let run = self.with_db(|db| db.active_run(project, id))?;
        let (m, cv) = &self.inner.signal;
        // Mark the run's open question as being answered so its waiter keeps
        // waiting through the transition; the text is handed over only once the
        // transition has succeeded.
        let claimed = run.as_ref().is_some_and(|r| {
            let mut g = lock(m);
            match g.asks.get_mut(&r.id) {
                Some(slot @ AskSlot::Open) => {
                    *slot = AskSlot::Answering;
                    true
                }
                _ => false,
            }
        });
        let res = self.input(
            project,
            id,
            Input::Answered {
                answer: text.to_string(),
            },
        );
        if let (true, Some(r)) = (claimed, &run) {
            let mut g = lock(m);
            match (&res, g.asks.get_mut(&r.id)) {
                (Ok(_), Some(slot @ AskSlot::Answering)) => {
                    *slot = AskSlot::Answered(text.to_string());
                    cv.notify_all();
                    return Ok(());
                }
                (Err(_), Some(slot @ AskSlot::Answering)) => {
                    *slot = AskSlot::Open;
                    cv.notify_all();
                }
                _ => {}
            }
        }
        res?;
        let run = run.ok_or_else(|| anyhow!("no active run"))?;
        self.host().prompt(
            &run.agent_id,
            &format!("Answer to your question: {text}"),
            &[],
        )
    }

    fn tool(&self, run: &Run, tool: &str, args: &Value) -> Result<String, String> {
        match tool {
            "ticket_get" => self.tool_get(run),
            "ticket_progress" => self.tool_progress(run, arg(args, "text")),
            "ticket_ask" => self.tool_ask(run, arg(args, "question")),
            "ticket_submit_for_review" => self.tool_submit(run, arg(args, "summary")),
            "ticket_create" => self.tool_create(run, args),
            other => Err(format!("unknown tool {other}")),
        }
    }

    fn tool_get(&self, run: &Run) -> Result<String, String> {
        let d = self
            .detail(&run.project_id, run.ticket_id)
            .map_err(|e| e.to_string())?;
        let cfg = snapshot(run).unwrap_or_default();
        let t = &d.ticket;
        let mut out = format!("T-{}: {}\n", t.id, t.title);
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
        Ok(out)
    }

    fn tool_progress(&self, run: &Run, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("ticket_progress needs some text".into());
        }
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let now = self.host().now_ms();
        self.with_db(|db| {
            db.transition(project, id, |t| {
                t.progress = Some(text.to_string());
                t.updated_ms = now;
                Ok(vec![("progress".to_string(), json!({"text": text}))])
            })
        })
        .map_err(|e| e.to_string())?;
        self.host().board_changed(project);
        Ok("Noted.".into())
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
                    starts_after: after_this.then_some(id),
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
        let mut msg = if proposed {
            format!(
                "Created T-{}. It is held in the backlog until the user approves it.",
                t.id
            )
        } else {
            format!("Created T-{}.", t.id)
        };
        if after_this {
            msg.push_str(&format!(" It will start after T-{id} is done."));
        }
        Ok(msg)
    }

    fn tool_ask(&self, run: &Run, question: &str) -> Result<String, String> {
        let question = question.trim();
        if question.is_empty() {
            return Err("ticket_ask needs a question".into());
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
                        && t.state == TicketState::Blocked
                        && t.blocked_reason.as_deref().map(block_kind) == Some(BLOCK_ASK)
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

    fn tool_submit(&self, run: &Run, summary: &str) -> Result<String, String> {
        let (project, id) = (run.project_id.as_str(), run.ticket_id);
        let dirty = git::is_dirty(&run.worktree_path);
        let has_commits = git::commits_past(&run.worktree_path, &run.base_sha)
            .map_err(|e| format!("cannot read the branch: {e:#}"))?
            > 0;
        let before = self
            .with_db(|db| db.events(project, id))
            .map_err(|e| e.to_string())?
            .last()
            .map_or(0, |e| e.id);
        self.input(
            project,
            id,
            Input::Submit {
                summary: summary.to_string(),
                has_commits,
                dirty,
            },
        )
        .map_err(|e| e.to_string())?;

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
        TicketEngine::board_call(self, agent_id, project, tool, args)
    }
}

#[cfg(test)]
#[path = "tests/tools_tests.rs"]
mod tests;
