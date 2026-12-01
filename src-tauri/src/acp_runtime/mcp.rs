//! The app's side of `hmux-hook mcp`: the lead's `spawn_agent`,
//! `message_agent` and `wait_agent` arrive as requests on hmux's request
//! socket (`acp.<tool>`), each carrying the lead's per-session token. A token
//! only authorises its own lead, so one Claude tab cannot drive another's
//! subagents. Conversation text is never logged.

use hmux_core::ipc::{Request, Response};
use serde_json::{json, Value};

use std::time::Duration;

use super::{AcpError, AcpRuntime};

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

/// The tool result when a wait ends without the subagent's answer.
fn wait_over(rt: &AcpRuntime, lead: &str, who: &str, e: AcpError) -> Response {
    let name = rt.subagents(lead).into_iter().find(|s| s.id == who || s.name == who).map(|s| s.name).unwrap_or_else(|| who.to_string());
    match e {
        AcpError::WaitTimedOut => text(rt, lead, format!("Subagent \"{name}\" is still working. You'll be told when it finishes, so don't wait again; carry on with the user.")),
        AcpError::Released => text(rt, lead, format!("The user sent you a message. Subagent \"{name}\" keeps working in the background and you'll be told when it finishes. Answer the user now; don't wait again.")),
        other => fail(other),
    }
}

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
                    Ok(s) if args.get("background").and_then(Value::as_bool).unwrap_or(true) => {
                        text(rt, lead, format!("Started subagent \"{}\" (id {}). It works in the background; you will be told when it finishes.", s.name, s.id))
                    }
                    Ok(s) => match rt.wait_subagent(lead, &s.id) {
                        Ok(msg) => text(rt, lead, msg),
                        Err(e) => wait_over(rt, lead, &s.id, e),
                    },
                }
            }
        }
        "message_agent" => match rt.message_subagent(lead, arg(args, "agent"), arg(args, "text")) {
            Ok(()) => text(rt, lead, "Sent.".to_string()),
            Err(e) => fail(e),
        },
        "wait_agent" => {
            let who = arg(args, "agent");
            match rt.wait_subagent_for(lead, who, Some(wait_timeout(args))) {
                Ok(msg) => text(rt, lead, msg),
                Err(e) => wait_over(rt, lead, who, e),
            }
        }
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
