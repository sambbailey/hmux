//! Board tools for terminal Claude Code tabs.
//!
//! A terminal tab is launched with `claude --mcp-config <file>`, the file
//! naming `hmux-hook mcp` in role `tab` with feature `board`. Its tool calls
//! arrive on the request socket as `tab.<tool>` with the token from that
//! file. The file (`<data>/mcp/<agent id>.json`, mode 0600) is rewritten with
//! a fresh token at every launch and restart, and it is also what a request's
//! token is checked against: terminal tabs live in tmux and outlive hmux, so
//! their token has to survive an hmux restart.
//!
//! Authorisation never trusts the caller's env: only a Claude-kind (terminal)
//! tab that never worked a ticket gets the board tools, on its own project
//! only. `suggest_rule` is for any Claude-kind tab; the `sim_*` tools are
//! answered by `sim_tools`, the `term_*` tools by `term_tools`.
//! Ticket text is never logged.

use std::io::Write;
use std::path::{Path, PathBuf};

use hmux_core::ipc::{Request, Response};
use hmux_core::store::AgentKind;
use serde_json::{json, Value};

use crate::about_you::AboutYou;
use crate::acp_runtime::TicketTools;
use crate::eventlog;

/// Lets these tools run without a permission prompt; None when there are none.
/// One flag for all, in the `=` form: the space form would swallow the words
/// after it.
pub fn allow_flag(rules: bool, sims: bool, terms: bool) -> Option<String> {
    let mut tools = vec![];
    if rules {
        tools.push("mcp__hmux__suggest_rule");
    }
    if sims {
        tools.extend([
            "mcp__hmux__sim_open",
            "mcp__hmux__sim_close",
            "mcp__hmux__sim_look",
            "mcp__hmux__sim_tap",
            "mcp__hmux__sim_swipe",
            "mcp__hmux__sim_type",
            "mcp__hmux__sim_press",
            "mcp__hmux__sim_steps",
        ]);
    }
    if terms {
        tools.extend([
            "mcp__hmux__term_open",
            "mcp__hmux__term_look",
            "mcp__hmux__term_type",
            "mcp__hmux__term_press",
            "mcp__hmux__term_wait",
        ]);
    }
    (!tools.is_empty()).then(|| format!("--allowedTools={}", tools.join(",")))
}

/// Where the tabs' MCP config files live.
pub fn config_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("mcp")
}

/// True for an agent id safe to use as a file name.
fn safe_id(agent_id: &str) -> bool {
    !agent_id.is_empty()
        && agent_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn config_path(dir: &Path, agent_id: &str) -> Option<PathBuf> {
    safe_id(agent_id).then(|| dir.join(format!("{agent_id}.json")))
}

/// The `--mcp-config` file for `agent_id`: hmux's MCP server in role `tab`
/// offering `features`, and `token`; told to queue full test runs when `queue`.
pub fn config_json(
    hook: &Path,
    socket: &Path,
    agent_id: &str,
    token: &str,
    features: &str,
    queue: bool,
) -> Value {
    let mut v = json!({"mcpServers": {"hmux": {
        "type": "stdio",
        "command": hook.to_string_lossy(),
        "args": ["mcp"],
        "env": {
            "HMUX_SOCKET": socket.to_string_lossy(),
            "HMUX_AGENT_ID": agent_id,
            "HMUX_MCP_TOKEN": token,
            "HMUX_MCP_ROLE": "tab",
            "HMUX_MCP_FEATURES": features,
        },
    }}});
    if queue {
        v["mcpServers"]["hmux"]["env"]["HMUX_MCP_QUEUE"] = json!("1");
    }
    v
}

/// Write `agent_id`'s config with a fresh token (the previous one stops
/// working) and return its path. The directory is 0700 and the file 0600.
pub fn write_config(
    dir: &Path,
    hook: &Path,
    socket: &Path,
    agent_id: &str,
    features: &str,
    queue: bool,
) -> std::io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    let path = config_path(dir, agent_id).ok_or_else(|| std::io::Error::other("bad agent id"))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let token = crate::acp_runtime::random_token();
    let body = serde_json::to_vec_pretty(&config_json(
        hook, socket, agent_id, &token, features, queue,
    ))
    .map_err(std::io::Error::other)?;
    // Written beside and renamed over, so a reader never sees half a file.
    let tmp = dir.join(format!(".{agent_id}.json.tmp"));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(&body)?;
    f.sync_all()?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

/// The token in `agent_id`'s config file, if any.
fn stored_token(dir: &Path, agent_id: &str) -> Option<String> {
    let path = config_path(dir, agent_id)?;
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    v["mcpServers"]["hmux"]["env"]["HMUX_MCP_TOKEN"]
        .as_str()
        .map(str::to_string)
}

pub fn token_ok(dir: &Path, agent_id: &str, token: &str) -> bool {
    !token.is_empty() && stored_token(dir, agent_id).is_some_and(|t| t == token)
}

/// Forget `agent_id`'s config (its tab was closed). A missing file is fine.
pub fn remove_config(dir: &Path, agent_id: &str) {
    if let Some(p) = config_path(dir, agent_id) {
        match std::fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => eventlog::log(format!("mcp config remove {agent_id} failed: {e}")),
        }
    }
}

/// `--mcp-config '<path>'`: the `claude` flag, as one shell word for the path.
pub fn launch_flag(path: &Path) -> String {
    format!(
        "--mcp-config '{}'",
        path.to_string_lossy().replace('\'', "'\\''")
    )
}

/// `flag` before the user's own `claude` flags (so a trailing argument of
/// theirs can never swallow it).
pub fn with_flag(flag: &str, args: &str) -> String {
    [flag.trim(), args.trim()]
        .iter()
        .filter(|s| !s.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ")
}

fn with_id(mut r: Response, id: u64) -> Response {
    r.id = id;
    r
}

/// Answer a `tab.*` request; `None` for any other op. `caller` gives the
/// store's kind and workspace of an agent; `tools` is the ticket engine once
/// it has started, and `about` is set where rules can be learnt.
pub fn handle(
    dir: &Path,
    caller: &dyn Fn(&str) -> Option<(AgentKind, String)>,
    tools: Option<&dyn TicketTools>,
    about: Option<&AboutYou>,
    req: &Request,
) -> Option<Response> {
    let tool = req.op.strip_prefix("tab.")?;
    let agent = req.agent_id.as_str();
    let token = req
        .args
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !token_ok(dir, agent, token) {
        return Some(with_id(
            Response::err(
                0,
                "unauthorized",
                "not this tab's board tools; restart the tab to use them",
            ),
            req.id,
        ));
    }
    if tool == "suggest_rule" {
        let r = match (caller(agent), about) {
            (Some((AgentKind::Claude, _)), Some(about)) => {
                let text = req.args.get("text").and_then(Value::as_str);
                match about.suggest(agent, text.unwrap_or_default()) {
                    Ok(body) => Response::ok(0, json!({"text": body})),
                    Err(e) => Response::err(0, "rules", e),
                }
            }
            _ => {
                eventlog::log(format!("tab tool {tool} refused for {agent}"));
                Response::err(0, "unsupported", "rule suggestions are not available here")
            }
        };
        return Some(with_id(r, req.id));
    }
    let r = match (tool.starts_with("board_"), caller(agent), tools) {
        // A terminal Claude tab that never worked a ticket, on its own project only.
        (true, Some((AgentKind::Claude, project)), Some(tools))
            if !tools.has_ticket_history(agent) =>
        {
            match tools.board_call(agent, &project, tool, &req.args) {
                Ok(body) => Response::ok(0, json!({"text": body})),
                Err(e) => Response::err(0, "board", e),
            }
        }
        _ => {
            eventlog::log(format!("tab tool {tool} refused for {agent}"));
            Response::err(0, "unsupported", "board tools are not available here")
        }
    };
    Some(with_id(r, req.id))
}

#[cfg(test)]
#[path = "tab_mcp_tests.rs"]
mod tests;
