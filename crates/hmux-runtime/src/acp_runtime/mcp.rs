//! The app's side of `hmux-hook mcp`: the lead's `spawn_agent`,
//! `message_agent` and `wait_agent` arrive as requests on hmux's request
//! socket (`acp.<tool>`), each carrying the lead's per-session token. A token
//! only authorises its own lead, so one Claude tab cannot drive another's
//! subagents. Conversation text is never logged.

use hmux_core::ipc::{Request, Response};
use serde_json::{json, Value};

use std::time::Duration;

use super::subagents::{CallerRole, SpawnOpts};
use super::{AcpError, AcpRuntime};
use hmux_core::team_tasks::{TaskStatus, TeamTask};

/// How long `wait_agent` waits by default (seconds); a lead is never held longer than
/// the requested time, capped at [`MAX_WAIT_SECS`].
pub const DEFAULT_WAIT_SECS: u64 = 30;
const MAX_WAIT_SECS: f64 = 120.0;

/// How long a `wait_agent` call may wait: its `timeout_seconds` (positive, at most
/// [`MAX_WAIT_SECS`]) or [`DEFAULT_WAIT_SECS`].
pub fn wait_timeout(args: &Value) -> Duration {
    let secs = args
        .get("timeout_seconds")
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s > 0.0)
        .map_or(DEFAULT_WAIT_SECS as f64, |s| s.min(MAX_WAIT_SECS));
    Duration::from_secs_f64(secs)
}

/// The tool result of a wait on `who`, made while the lead's adapter was in `launch`.
fn waited(
    rt: &AcpRuntime,
    lead: &str,
    who: &str,
    launch: Option<u64>,
    result: Result<String, AcpError>,
) -> Response {
    let body = match result {
        Ok(msg) => msg,
        Err(e) => match wait_over(rt, lead, who, e) {
            Ok(body) => body,
            Err(e) => return fail(e),
        },
    };
    if rt.running_launch(lead) != launch {
        // The Claude that made the call is gone: its notes wait for the next one.
        return Response::ok(0, json!({"text": body}));
    }
    text(rt, lead, body)
}

/// What a wait that ends without the subagent's answer says, or its error.
fn wait_over(rt: &AcpRuntime, lead: &str, who: &str, e: AcpError) -> Result<String, AcpError> {
    let name = rt
        .subagents(lead)
        .into_iter()
        .find(|s| s.id == who || s.name == who)
        .map(|s| s.name)
        .unwrap_or_else(|| who.to_string());
    match e {
        AcpError::WaitTimedOut => Ok(format!("Subagent \"{name}\" is still working. You'll be told when it finishes, so don't wait again; carry on with the user.")),
        AcpError::Released => Ok(format!("The user sent you a message. Subagent \"{name}\" keeps working in the background and you'll be told when it finishes. Answer the user now; don't wait again.")),
        other => Err(other),
    }
}

fn text(rt: &AcpRuntime, lead: &str, body: String) -> Response {
    if rt.stopped(lead) {
        // The turn that made the call was stopped: the notes wait for the next prompt.
        return Response::ok(0, json!({"text": body}));
    }
    // Whatever the owner told a subagent rides along, so a busy lead learns it now.
    let notes = rt.take_pending_notes(lead);
    let out = if notes.is_empty() {
        body
    } else {
        format!("{body}\n\n{notes}")
    };
    Response::ok(0, json!({"text": out}))
}

fn fail(e: AcpError) -> Response {
    let code = match e {
        AcpError::UnknownAgent => "unknown_agent",
        AcpError::AmbiguousSubagent => "ambiguous",
        AcpError::SubagentCrashed | AcpError::MacLost(_) => "crashed",
        AcpError::Cancelled => "cancelled",
        AcpError::TeamsOff => "teams_off",
        AcpError::NotSupported => "not_supported",
        AcpError::MemberStopped(_) => "stopped",
        AcpError::Task(_) => "task",
        _ => "failed",
    };
    Response::err(0, code, e.to_string())
}

/// What `list_agents` returns: one line per subagent.
fn list_text(subs: &[super::subagents::SubagentInfo]) -> String {
    use super::AcpTabState as S;
    if subs.is_empty() {
        return "You have no subagents.".to_string();
    }
    subs.iter()
        .map(|s| {
            let what = match &s.state {
                S::Starting | S::Running => "working",
                S::Permission { .. } => "waiting for permission",
                S::Question { .. } => "waiting for the user's answer",
                S::Ready | S::NotStarted if s.ended => "stopped",
                S::Ready | S::NotStarted => "idle",
                S::Crashed { .. } => "stopped (its adapter crashed)",
                S::NotLoggedIn => "not logged in",
                S::ClaudeNotInstalled => "Claude Code is not installed",
                S::CodexNotInstalled => "Codex is not installed",
                S::GrokNotInstalled => "Grok Build is not installed",
                S::WaitingForApp { .. } => "waiting for the Mac that runs it",
                S::OpenCodeNotInstalled => "OpenCode is not installed",
            };
            let mark = if s.teammate { " [teammate]" } else { "" };
            format!("- {} (id {}){mark}: {what}", s.name, s.id)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn task_line(t: &TeamTask) -> String {
    let status = match (&t.status, &t.owner) {
        (TaskStatus::Open, _) => "open".to_string(),
        (TaskStatus::Claimed, o) => format!("claimed by {}", o.as_deref().unwrap_or("?")),
        (TaskStatus::Done, _) => "done".to_string(),
    };
    let mut line = format!("#{} [{status}] {}", t.id, t.title);
    if let Some(d) = t.detail.as_deref().filter(|d| !d.is_empty()) {
        line.push_str(&format!(" - {d}"));
    }
    if let Some(n) = t.note.as_deref().filter(|n| !n.is_empty()) {
        line.push_str(&format!(" (note: {n})"));
    }
    line
}

fn tasks_text(tasks: &[TeamTask]) -> String {
    if tasks.is_empty() {
        return "No tasks yet.".to_string();
    }
    tasks.iter().map(task_line).collect::<Vec<_>>().join("\n")
}

fn opt<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    Some(arg(args, key)).filter(|s| !s.is_empty())
}

/// The six team tools, for a lead or a teammate (`me` is the caller's id).
fn team_op(
    rt: &AcpRuntime,
    me: &str,
    tool: &str,
    args: &Value,
) -> Option<Result<String, AcpError>> {
    let id = || {
        args.get("id")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let need_id = || id().ok_or_else(|| AcpError::Task("this needs a task id".into()));
    Some(match tool {
        "team_message" => rt
            .team_message(me, arg(args, "to"), arg(args, "text"))
            .map(|()| "Sent.".to_string()),
        "team_roster" => rt.team_roster(me).map(|r| {
            r.iter()
                .map(|e| format!("- {} ({}): {}", e.name, e.role, e.state))
                .collect::<Vec<_>>()
                .join("\n")
        }),
        "team_tasks" => rt.team_tasks(me).map(|t| tasks_text(&t)),
        "task_add" => rt
            .task_add(me, arg(args, "title"), opt(args, "detail"))
            .map(|t| format!("Added {}", task_line(&t))),
        "task_claim" => need_id()
            .and_then(|id| rt.task_claim(me, id))
            .map(|t| format!("Claimed {}", task_line(&t))),
        "task_done" => need_id()
            .and_then(|id| rt.task_done(me, id, opt(args, "note")))
            .map(|t| format!("Done: {}", task_line(&t))),
        _ => return None,
    })
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Answer an `acp.*` request; `None` for any other op.
pub fn handle(rt: &AcpRuntime, req: &Request) -> Option<Response> {
    let tool = req.op.strip_prefix("acp.")?;
    if !rt.token_ok(&req.agent_id, arg(&req.args, "token")) {
        let msg = if rt.was_reconnected(&req.agent_id) {
            "hmux restarted; restart this tab to use subagents again"
        } else {
            "not this Claude tab's subagent tools"
        };
        return Some(with_id(Response::err(0, "unauthorized", msg), req.id));
    }
    let lead = req.agent_id.as_str();
    let args = &req.args;
    // Authorised by what the store says the caller is, never by the bridge's env.
    let Some(role) = rt.caller_role(lead) else {
        return Some(with_id(
            Response::err(0, "unauthorized", "not this Claude tab's subagent tools"),
            req.id,
        ));
    };
    // A ticket's planning chat may use its own plan tools and nothing else,
    // whatever its bridge is asked to forward.
    if !tool.starts_with("plan_") && rt.ticket_tools().is_some_and(|t| t.is_planner_agent(lead)) {
        return Some(with_id(
            Response::err(
                0,
                "unsupported",
                "only the plan tools are available to a planning chat",
            ),
            req.id,
        ));
    }
    // A plan checker gives its verdict and nothing else, and only it does.
    let checker = rt.ticket_tools().filter(|t| t.is_plan_checker(lead));
    if checker.is_some() || tool.starts_with("plan_check_") {
        let r = match (role, checker) {
            (CallerRole::Lead, Some(tools)) if tool.starts_with("plan_check_") => {
                match tools.plan_check_call(lead, tool, args) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "plan", e),
                }
            }
            _ => Response::err(0, "unsupported", "that tool is not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool == "suggest_rule" {
        // A chat tab's own lead, never a reviewer (planners were refused above).
        let reviewer = rt.ticket_tools().is_some_and(|t| t.is_reviewer_agent(lead));
        let r = match (role, rt.0.core.about_you.get()) {
            (CallerRole::Lead, Some(about)) if !reviewer => {
                match about.suggest(lead, arg(args, "text")) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "rules", e),
                }
            }
            _ => Response::err(0, "unsupported", "rule suggestions are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool.starts_with("board_") {
        // A top-level chat tab that never worked a ticket, on its own project only.
        let r = match (role, rt.ticket_tools(), rt.workspace_of(lead)) {
            (CallerRole::Lead, Some(tools), Some(project)) if !tools.has_ticket_history(lead) => {
                match tools.board_call(lead, &project, tool, args) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "board", e),
                }
            }
            _ => Response::err(0, "unsupported", "board tools are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool == "epic_overview" {
        // An epic's lead, a sub-task's agent, or the reviewer of either: the
        // store decides which, and refuses everyone else.
        let r = match (role, rt.ticket_tools()) {
            (CallerRole::Lead, Some(tools)) => match tools.overview_call(lead) {
                Ok(body) => text(rt, lead, body),
                Err(e) => Response::err(0, "epic", e),
            },
            _ => Response::err(0, "unsupported", "epic tools are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool.starts_with("plan_") {
        // Only a planner's own tab, as the engine knows it.
        let r = match (role, rt.ticket_tools()) {
            (CallerRole::Lead, Some(tools)) if tools.is_planner_agent(lead) => {
                match tools.plan_call(lead, tool, args) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "plan", e),
                }
            }
            _ => Response::err(0, "unsupported", "plan tools are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool.starts_with("merge_") {
        // Only a merger's own tab, as the engine knows it.
        let r = match (role, rt.ticket_tools()) {
            (CallerRole::Lead, Some(tools)) if tools.is_merger_agent(lead) => {
                match tools.merge_call(lead, tool, args) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "merge", e),
                }
            }
            _ => Response::err(0, "unsupported", "merge tools are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool.starts_with("proof_") {
        // Only a Proof agent's own tab, as the engine knows it.
        let r = match (role, rt.ticket_tools()) {
            (CallerRole::Lead, Some(tools)) if tools.is_proof_agent(lead) => {
                match tools.proof_call(lead, tool, args) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "proof", e),
                }
            }
            _ => Response::err(0, "unsupported", "proof tools are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool.starts_with("review_") {
        // Only a reviewer's own tab, as the engine knows it.
        let r = match (role, rt.ticket_tools()) {
            (CallerRole::Lead, Some(tools)) if tools.is_reviewer_agent(lead) => {
                match tools.review_call(lead, tool, args) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "review", e),
                }
            }
            _ => Response::err(0, "unsupported", "review tools are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool.starts_with("epic_") {
        // Only the lead of an epic, as the engine knows it.
        let r = match (role, rt.ticket_tools()) {
            (CallerRole::Lead, Some(tools)) if tools.is_epic_lead(lead) => {
                match tools.epic_call(lead, tool, args) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "epic", e),
                }
            }
            _ => Response::err(0, "unsupported", "epic tools are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if tool.starts_with("ticket_") {
        let r = match (role, rt.ticket_tools()) {
            (CallerRole::Lead, Some(tools)) => match tools.call(lead, tool, args) {
                Ok(body) => text(rt, lead, body),
                Err(e) => Response::err(0, "ticket", e),
            },
            _ => Response::err(0, "unsupported", "ticket tools are not available here"),
        };
        return Some(with_id(r, req.id));
    }
    if let Some(res) = team_op(rt, lead, tool, args) {
        let r = match res {
            Ok(body) => text(rt, lead, body),
            Err(e) => fail(e),
        };
        return Some(with_id(r, req.id));
    }
    if role == CallerRole::Teammate {
        return Some(with_id(
            Response::err(0, "unsupported", "not available to teammates"),
            req.id,
        ));
    }
    let launch = rt.running_launch(lead);
    let r = match tool {
        "spawn_agent" => {
            let prompt = arg(args, "prompt");
            if prompt.trim().is_empty() {
                Response::err(0, "bad_args", "spawn_agent needs a prompt")
            } else {
                let name = Some(arg(args, "name")).filter(|n| !n.is_empty());
                let model = Some(arg(args, "model")).filter(|m| !m.is_empty());
                let teammate = args
                    .get("teammate")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let worktree = args.get("worktree").and_then(Value::as_bool);
                let job = hmux_core::job::Job::parse_spawn(arg(args, "job")).filter(|_| teammate);
                let opts = SpawnOpts {
                    name,
                    model,
                    teammate,
                    job,
                    worktree,
                };
                match rt.spawn_member(lead, prompt, opts) {
                    Err(e) => fail(e),
                    Ok(s) if teammate => {
                        let mut t = format!("Started teammate \"{}\" (id {}). It stays available; message it with message_agent or team_message, and shut it down with stop_agent when the team's work is done.", s.name, s.id);
                        if let Some(b) = &s.worktree_branch {
                            t.push_str(&format!(" It works on branch {b}."));
                        }
                        text(rt, lead, t)
                    }
                    Ok(s) if args.get("background").and_then(Value::as_bool).unwrap_or(true) => {
                        text(rt, lead, format!("Started subagent \"{}\" (id {}). It works in the background; you will be told when it finishes.", s.name, s.id))
                    }
                    Ok(s) => {
                        let result = rt.wait_subagent(lead, &s.id);
                        waited(rt, lead, &s.id, launch, result)
                    }
                }
            }
        }
        "ask_agent" => {
            let msg = arg(args, "text");
            if msg.trim().is_empty() {
                Response::err(0, "bad_args", "ask_agent needs a text")
            } else {
                let machine = Some(arg(args, "machine")).filter(|m| !m.is_empty());
                let who = arg(args, "agent");
                let res = match machine {
                    Some(m) => rt.ask_linked(lead, who, Some(m), msg),
                    None => rt.ask_agent(lead, who, msg),
                };
                match res {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "ask", e),
                }
            }
        }
        "reply_agent" => {
            let msg = arg(args, "text");
            let n = args.get("question").and_then(Value::as_u64);
            match n {
                Some(n) if !msg.trim().is_empty() => match rt.reply_agent(lead, n, msg) {
                    Ok(body) => text(rt, lead, body),
                    Err(e) => Response::err(0, "ask", e),
                },
                _ => Response::err(0, "bad_args", "reply_agent needs a question and a text"),
            }
        }
        "message_agent" => match rt.message_subagent(lead, arg(args, "agent"), arg(args, "text")) {
            Ok(()) => text(rt, lead, "Sent.".to_string()),
            Err(e) => fail(e),
        },
        "wait_agent" => {
            let who = arg(args, "agent");
            let result = rt.wait_subagent_for(lead, who, Some(wait_timeout(args)));
            waited(rt, lead, who, launch, result)
        }
        "list_agents" => text(rt, lead, list_text(&rt.subagents(lead))),
        "stop_agent" => {
            let who = arg(args, "agent");
            let shown = rt
                .subagents(lead)
                .into_iter()
                .find(|s| s.id == who || s.name == who)
                .map(|s| s.name)
                .unwrap_or_else(|| who.to_string());
            match rt.stop_member(lead, who) {
                Ok(()) => text(rt, lead, format!("Stopped \"{shown}\". Its tab stays as a chip; message_agent starts it again.")),
                Err(e) => fail(e),
            }
        }
        "close_agent" => {
            let who = arg(args, "agent");
            let shown = rt
                .subagents(lead)
                .into_iter()
                .find(|s| s.id == who || s.name == who)
                .map(|s| s.name)
                .unwrap_or_else(|| who.to_string());
            match rt.remove_subagent(lead, who) {
                Ok(()) => text(
                    rt,
                    lead,
                    format!("Closed subagent \"{shown}\"; its tab is gone."),
                ),
                Err(e) => fail(e),
            }
        }
        _ => Response::err(0, "unsupported", format!("unknown tool {tool}")),
    };
    Some(with_id(r, req.id))
}

fn with_id(mut r: Response, id: u64) -> Response {
    r.id = id;
    r
}
