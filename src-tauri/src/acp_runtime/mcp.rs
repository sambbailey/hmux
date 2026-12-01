//! The app's side of `hmux-hook mcp`: the lead's `spawn_agent`,
//! `message_agent` and `wait_agent` arrive as requests on hmux's request
//! socket (`acp.<tool>`), each carrying the lead's per-session token. A token
//! only authorises its own lead, so one Claude tab cannot drive another's
//! subagents. Conversation text is never logged.

use hmux_core::ipc::{Request, Response};
use serde_json::{json, Value};

use super::{AcpError, AcpRuntime};

fn text(rt: &AcpRuntime, lead: &str, body: String) -> Response {
    // Whatever the owner told a subagent rides along, so a busy lead learns it now.
    let notes = rt.take_pending_notes(lead);
    let out = if notes.is_empty() { body } else { format!("{body}\n\n{notes}") };
    Response::ok(0, json!({"text": out}))
}

fn fail(e: AcpError) -> Response {
    let code = match e {
        AcpError::UnknownAgent => "unknown_agent",
        AcpError::AmbiguousSubagent => "ambiguous",
        AcpError::SubagentCrashed => "crashed",
        AcpError::Cancelled => "cancelled",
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
                S::Ready | S::NotStarted => "idle",
                S::Crashed { .. } => "stopped (its adapter crashed)",
                S::NotLoggedIn => "not logged in",
                S::ClaudeNotInstalled => "Claude Code is not installed",
            };
            format!("- {} (id {}): {what}", s.name, s.id)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Answer an `acp.*` request; `None` for any other op.
pub fn handle(rt: &AcpRuntime, req: &Request) -> Option<Response> {
    let tool = req.op.strip_prefix("acp.")?;
    if !rt.token_ok(&req.agent_id, arg(&req.args, "token")) {
        return Some(with_id(Response::err(0, "unauthorized", "not this Claude tab's subagent tools"), req.id));
    }
    let lead = req.agent_id.as_str();
    let args = &req.args;
    let r = match tool {
        "spawn_agent" => {
            let prompt = arg(args, "prompt");
            if prompt.trim().is_empty() {
                Response::err(0, "bad_args", "spawn_agent needs a prompt")
            } else {
                let name = Some(arg(args, "name")).filter(|n| !n.is_empty());
                let model = Some(arg(args, "model")).filter(|m| !m.is_empty());
                match rt.spawn_subagent(lead, name, prompt, model) {
                    Err(e) => fail(e),
                    Ok(s) if args.get("background").and_then(Value::as_bool).unwrap_or(false) => {
                        text(rt, lead, format!("Started subagent \"{}\" (id {}). It works in the background; you will be told when it finishes.", s.name, s.id))
                    }
                    Ok(s) => match rt.wait_subagent(lead, &s.id) {
                        Ok(msg) => text(rt, lead, msg),
                        Err(e) => fail(e),
                    },
                }
            }
        }
        "message_agent" => match rt.message_subagent(lead, arg(args, "agent"), arg(args, "text")) {
            Ok(()) => text(rt, lead, "Sent.".to_string()),
            Err(e) => fail(e),
        },
        "wait_agent" => match rt.wait_subagent(lead, arg(args, "agent")) {
            Ok(msg) => text(rt, lead, msg),
            Err(e) => fail(e),
        },
        "list_agents" => text(rt, lead, list_text(&rt.subagents(lead))),
        "close_agent" => {
            let who = arg(args, "agent");
            let shown = rt.subagents(lead).into_iter().find(|s| s.id == who || s.name == who).map(|s| s.name).unwrap_or_else(|| who.to_string());
            match rt.remove_subagent(lead, who) {
                Ok(()) => text(rt, lead, format!("Closed subagent \"{shown}\"; its tab is gone.")),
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
