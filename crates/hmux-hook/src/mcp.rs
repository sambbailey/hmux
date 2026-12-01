//! `hmux-hook mcp`: a stdio MCP server the lead's adapter runs, giving a
//! Claude tab's lead `spawn_agent`, `message_agent` and `wait_agent`. Each
//! tool call is forwarded to hmux over its request socket; hmux does the work
//! and answers with the text to return. Conversation text is never logged.

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

use hmux_core::ipc::{self, Request, PROTOCOL_VERSION};
use serde_json::{json, Value};

pub const ARG: &str = "mcp";

/// A foreground subagent can run for a long time.
const CALL_TIMEOUT: Duration = Duration::from_secs(4 * 3600);

fn tools() -> Value {
    json!([
        {
            "name": "spawn_agent",
            "description": "Start a subagent that works on `prompt` in this project. By default it waits for the subagent to finish and returns its final message. With background=true it returns at once and you are told when the subagent finishes. The user can open the subagent's tab and talk to it directly; you will be told what they said.",
            "inputSchema": {"type": "object", "properties": {
                "prompt": {"type": "string", "description": "The job for the subagent."},
                "name": {"type": "string", "description": "A short name for its tab (optional)."},
                "model": {"type": "string", "description": "A model alias such as haiku, sonnet or opus (optional; default is your own model)."},
                "background": {"type": "boolean", "description": "Return immediately instead of waiting (optional)."}
            }, "required": ["prompt"]}
        },
        {
            "name": "message_agent",
            "description": "Send a message to one of your subagents (by name or id). It starts a new turn or is queued if the subagent is busy. Returns at once; use wait_agent to get its answer.",
            "inputSchema": {"type": "object", "properties": {
                "agent": {"type": "string", "description": "The subagent's name or id."},
                "text": {"type": "string", "description": "The message."}
            }, "required": ["agent", "text"]}
        },
        {
            "name": "wait_agent",
            "description": "Wait for a subagent's current turn to end and return its final message (at once if it is idle).",
            "inputSchema": {"type": "object", "properties": {
                "agent": {"type": "string", "description": "The subagent's name or id."}
            }, "required": ["agent"]}
        }
    ])
}

/// Serve MCP over newline-delimited JSON-RPC until `input` ends. `call`
/// runs a tool (`Ok(text)`, or `Err(message)` for a tool error).
pub fn serve(input: impl BufRead, out: &mut impl Write, call: &dyn Fn(&str, &Value) -> Result<String, String>) {
    for line in input.lines() {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue };
        let reply = match msg["method"].as_str().unwrap_or_default() {
            "initialize" => json!({"jsonrpc": "2.0", "id": id, "result": {
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2024-11-05"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "hmux", "version": env!("CARGO_PKG_VERSION")},
            }}),
            "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            "tools/list" => json!({"jsonrpc": "2.0", "id": id, "result": {"tools": tools()}}),
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or_default();
                let args = msg["params"].get("arguments").cloned().unwrap_or_else(|| json!({}));
                let (text, is_error) = match call(name, &args) {
                    Ok(t) => (t, false),
                    Err(e) => (e, true),
                };
                json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": is_error}})
            }
            _ => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}}),
        };
        if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
}

/// Forward one tool call to hmux and return its text.
fn forward(socket: &Path, agent_id: &str, token: &str, name: &str, args: &Value) -> Result<String, String> {
    let mut args = args.clone();
    if let Some(o) = args.as_object_mut() {
        o.insert("token".into(), json!(token));
    }
    let req = Request {
        v: PROTOCOL_VERSION,
        id: 1,
        agent_id: agent_id.to_string(),
        op: format!("acp.{name}"),
        args,
        pane: None,
        session_id: None,
    };
    let resp = ipc::request(socket, &req, CALL_TIMEOUT).map_err(|e| format!("hmux is not reachable: {e}"))?;
    if resp.ok {
        Ok(resp.data.as_ref().and_then(|d| d["text"].as_str()).unwrap_or_default().to_string())
    } else {
        Err(resp.error.map(|e| e.message).unwrap_or_else(|| "failed".into()))
    }
}

pub fn run() {
    let socket = hmux_core::env::var("SOCKET").unwrap_or_default();
    let agent_id = hmux_core::env::var("AGENT_ID").unwrap_or_default();
    let token = hmux_core::env::var("MCP_TOKEN").unwrap_or_default();
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    serve(stdin.lock(), &mut stdout, &|name, args| forward(Path::new(&socket), &agent_id, &token, name, args));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn run_lines(lines: &[Value], call: &dyn Fn(&str, &Value) -> Result<String, String>) -> Vec<Value> {
        let input = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out, call);
        String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn initialize_echoes_the_clients_protocol_version_and_offers_tools() {
        let r = run_lines(&[json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}})], &|_, _| Ok(String::new()));
        assert_eq!(r[0]["id"], 1);
        assert_eq!(r[0]["result"]["protocolVersion"], "2025-03-26");
        assert!(r[0]["result"]["capabilities"]["tools"].is_object());
        assert_eq!(r[0]["result"]["serverInfo"]["name"], "hmux");
    }

    #[test]
    fn mcp_lists_three_tools() {
        let r = run_lines(&[json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})], &|_, _| Ok(String::new()));
        let names: Vec<&str> = r[0]["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["spawn_agent", "message_agent", "wait_agent"]);
        for t in r[0]["result"]["tools"].as_array().unwrap() {
            assert_eq!(t["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn mcp_call_forwards_the_name_and_arguments_and_returns_the_reply() {
        let seen = std::sync::Mutex::new(Vec::new());
        let r = run_lines(
            &[json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"wait_agent","arguments":{"agent":"tests"}}})],
            &|name, args| {
                seen.lock().unwrap().push((name.to_string(), args.clone()));
                Ok("all green".to_string())
            },
        );
        assert_eq!(seen.lock().unwrap()[0], ("wait_agent".to_string(), json!({"agent":"tests"})));
        assert_eq!(r[0]["id"], 3);
        assert_eq!(r[0]["result"]["content"][0], json!({"type":"text","text":"all green"}));
        assert_eq!(r[0]["result"]["isError"], false);
    }

    #[test]
    fn a_failed_call_is_a_tool_error_not_a_protocol_error() {
        let r = run_lines(&[json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"wait_agent","arguments":{}}})], &|_, _| Err("no such subagent".into()));
        assert!(r[0].get("error").is_none());
        assert_eq!(r[0]["result"]["isError"], true);
        assert_eq!(r[0]["result"]["content"][0]["text"], "no such subagent");
    }

    #[test]
    fn notifications_get_no_reply_and_unknown_methods_error() {
        let r = run_lines(
            &[json!({"jsonrpc":"2.0","method":"notifications/initialized"}), json!({"jsonrpc":"2.0","id":5,"method":"nope"}), json!({"jsonrpc":"2.0","id":6,"method":"ping"})],
            &|_, _| Ok(String::new()),
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["error"]["code"], -32601);
        assert_eq!(r[1]["result"], json!({}));
    }
}
