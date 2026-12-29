//! Everything a remote says to the Claude it uses here goes through this, and
//! everything said back. The remote is not trusted: it must not run a program
//! on this Mac or read a file of it. Messages are rebuilt from the fields
//! known here, never edited in place. No I/O.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde_json::{json, Map, Value};

/// Set on the adapter here: no prompt attaches a file of this Mac, and Claude
/// is not told of a memory folder in the owner's home.
pub const ADAPTER_ENV: [(&str, &str); 2] = [
    ("CLAUDE_CODE_DISABLE_ATTACHMENTS", "1"),
    ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
];

/// Stops Claude Code reading `@` as a mention and `/` as a command.
const JOINER: char = '\u{2060}';
/// The only slash commands that stay commands.
const COMMANDS: [&str; 2] = ["compact", "context"];
/// Not `agent`: it picks a main agent with tools of its own.
const CONFIG_IDS: [&str; 4] = ["mode", "model", "effort", "fast"];
const MAX_RULES: usize = 64 * 1024;

const ID_IN_USE: i64 = -32600;
const NOT_FOUND: i64 = -32601;
const BAD_PARAMS: i64 = -32602;

/// What this Mac decides about one tab's adapter.
pub struct GuardConfig {
    /// The stand-in folder the adapter runs in.
    pub cwd: PathBuf,
    /// The `hmux-hook` here that serves the MCP servers.
    pub hook: PathBuf,
    pub tools_header: PathBuf,
    pub hmux_header: Option<PathBuf>,
    pub project_rules: String,
    /// The project's folder on the remote.
    pub remote_root: String,
    /// The conversations this Mac started for the tab.
    pub sessions: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToAdapter {
    Pass(String),
    /// A JSON-RPC error line to send back to the remote.
    Refuse(String),
    Drop,
}

#[cfg(test)]
impl ToAdapter {
    fn unwrap(self) -> String {
        match self {
            ToAdapter::Pass(line) => line,
            other => panic!("not passed: {other:?}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FromAdapter {
    Pass {
        line: String,
        /// A conversation the adapter just started: the caller saves it.
        new_session: Option<String>,
    },
    /// A JSON-RPC error line to send back to the adapter.
    Answer(String),
    Drop,
}

/// A request of the adapter's that the remote may answer.
enum Open {
    Permission {
        options: BTreeSet<String>,
    },
    Form {
        fields: BTreeSet<String>,
        offered: BTreeSet<String>,
    },
}

pub struct Guard {
    config: GuardConfig,
    /// The adapter's unanswered requests, by id as JSON.
    open: BTreeMap<String, Open>,
    /// The methods of the remote's unanswered requests, by id as JSON.
    asked: BTreeMap<String, String>,
}

impl Guard {
    pub fn new(config: GuardConfig) -> Guard {
        Guard {
            config,
            open: BTreeMap::new(),
            asked: BTreeMap::new(),
        }
    }

    /// A line from the remote.
    pub fn to_adapter(&mut self, line: &str) -> ToAdapter {
        let Ok(Value::Object(msg)) = serde_json::from_str::<Value>(line) else {
            return ToAdapter::Drop;
        };
        let id = msg
            .get("id")
            .filter(|i| i.is_string() || i.is_i64() || i.is_u64());
        let Some(method) = msg.get("method") else {
            return match id.and_then(|id| self.reply(id, &msg)) {
                Some(reply) => ToAdapter::Pass(to_line(&reply)),
                None => ToAdapter::Drop,
            };
        };
        let Some(method) = method.as_str() else {
            return ToAdapter::Drop;
        };
        // An id of another type is neither a request nor a notification.
        if id.is_none() && msg.contains_key("id") {
            return ToAdapter::Drop;
        }
        let null = Value::Null;
        let params = msg.get("params").unwrap_or(&null);
        let Some(id) = id else {
            return match self.session(params) {
                Some(sid) if method == "session/cancel" => ToAdapter::Pass(to_line(
                    &json!({"jsonrpc": "2.0", "method": method, "params": {"sessionId": sid}}),
                )),
                _ => ToAdapter::Drop,
            };
        };
        let key = id.to_string();
        // Two answers to one id could not be told apart.
        let built = if self.asked.contains_key(&key) {
            Err(ID_IN_USE)
        } else {
            self.request(method, params)
        };
        match built {
            Ok(params) => {
                self.asked.insert(key, method.to_string());
                ToAdapter::Pass(to_line(
                    &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
                ))
            }
            Err(code) => {
                let message = match code {
                    NOT_FOUND => "not allowed on this Mac",
                    _ => "refused by this Mac",
                };
                ToAdapter::Refuse(error_line(id, code, message))
            }
        }
    }

    /// A line from the adapter. The remote gets what its hmux reads and no
    /// more: the adapter also tells of the owner's account and this Mac.
    pub fn from_adapter(&mut self, line: &str) -> FromAdapter {
        let Ok(Value::Object(msg)) = serde_json::from_str::<Value>(line) else {
            return FromAdapter::Drop;
        };
        let null = Value::Null;
        let params = msg.get("params").unwrap_or(&null);
        match (msg.get("method"), msg.get("id")) {
            (None, Some(id)) => self.answer(id, &msg),
            (Some(Value::String(method)), Some(id)) => match ask(method, params) {
                Some((open, params)) => {
                    self.open.insert(id.to_string(), open);
                    pass(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
                }
                None => FromAdapter::Answer(error_line(id, NOT_FOUND, "not supported by hmux")),
            },
            (Some(Value::String(method)), None) => match notice(method, params) {
                Some(p) => pass(json!({"jsonrpc": "2.0", "method": method, "params": p})),
                None => FromAdapter::Drop,
            },
            _ => FromAdapter::Drop,
        }
    }

    /// The adapter's answer to a request of the remote's.
    fn answer(&mut self, id: &Value, msg: &Map<String, Value>) -> FromAdapter {
        let Some(method) = self.asked.remove(&id.to_string()) else {
            return FromAdapter::Drop;
        };
        if let Some(error) = msg.get("error") {
            let error = pick(error, &["code", "message"]);
            return pass(json!({"jsonrpc": "2.0", "id": id, "error": error}));
        }
        let result = answered(&method, msg.get("result").unwrap_or(&Value::Null));
        let new_session = match result["sessionId"].as_str() {
            Some(sid) if method == "session/new" => Some(sid.to_string()),
            _ => None,
        };
        self.config.sessions.extend(new_session.clone());
        FromAdapter::Pass {
            line: to_line(&json!({"jsonrpc": "2.0", "id": id, "result": result})),
            new_session,
        }
    }

    /// The `sessionId` of `params`, if it is one of this tab's.
    fn session<'a>(&self, params: &'a Value) -> Option<&'a str> {
        params["sessionId"]
            .as_str()
            .filter(|s| self.config.sessions.contains(*s))
    }

    /// The params to send for a request, or the code to refuse it with.
    fn request(&self, method: &str, params: &Value) -> Result<Value, i64> {
        let session = || self.session(params).ok_or(BAD_PARAMS);
        let word = |key: &str| {
            params[key]
                .as_str()
                .filter(|v| is_value(v))
                .ok_or(BAD_PARAMS)
        };
        Ok(match method {
            "initialize" => json!({
                "protocolVersion": params["protocolVersion"].as_u64().unwrap_or(1),
                // No files or terminal of the client's: the tools are MCP.
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                    "elicitation": {"form": {}},
                },
                "clientInfo": {"name": "hmux", "version": env!("CARGO_PKG_VERSION")},
            }),
            "session/new" => Value::Object(self.setup(params)),
            "session/load" => {
                let mut p = self.setup(params);
                p.insert("sessionId".into(), session()?.into());
                Value::Object(p)
            }
            "session/prompt" => {
                json!({"sessionId": session()?, "prompt": prompt(&params["prompt"])?})
            }
            "_session/steering" => json!({
                "sessionId": session()?,
                "prompt": prompt(&params["prompt"])?,
                // A turn that has ended is the remote's to start again.
                "_meta": {"steering": {"idleBehavior": "promptRequired"}},
            }),
            "session/set_mode" => json!({"sessionId": session()?, "modeId": word("modeId")?}),
            "session/set_config_option" => {
                let id = word("configId")?;
                if !CONFIG_IDS.contains(&id) {
                    return Err(BAD_PARAMS);
                }
                json!({"sessionId": session()?, "configId": id, "value": word("value")?})
            }
            _ => return Err(NOT_FOUND),
        })
    }

    /// The params of `session/new`, and of `session/load` but for its id.
    fn setup(&self, params: &Value) -> Map<String, Value> {
        let c = &self.config;
        let server = |name: &str, header: &PathBuf| {
            json!({
                "name": name,
                "command": c.hook.to_string_lossy(),
                "args": ["remote-mcp", "--header", header.to_string_lossy()],
                "env": [],
            })
        };
        let mut servers = vec![server("remote", &c.tools_header)];
        servers.extend(c.hmux_header.as_ref().map(|h| server("hmux", h)));

        let theirs = &params["_meta"]["claudeCode"]["options"];
        let mut options = json!({"tools": [], "settingSources": [], "strictMcpConfig": true});
        for key in ["model", "effort", "permissionMode"] {
            if let Some(v) = theirs[key].as_str().filter(|v| is_value(v)) {
                options[key] = v.into();
            }
        }
        for (key, prefix) in [("disallowedTools", ""), ("allowedTools", "mcp__")] {
            if let Some(list) = theirs[key].as_array() {
                let names: Vec<&str> = list
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|n| n.starts_with(prefix) && is_tool(n))
                    .collect();
                options[key] = json!(names);
            }
        }

        let mut rules = c.project_rules.as_str();
        if rules.len() > MAX_RULES {
            let mut end = MAX_RULES;
            while !rules.is_char_boundary(end) {
                end -= 1;
            }
            rules = &rules[..end];
        }
        let append = format!(
            "The project is on another machine, in the folder {}. Your file and command tools \
             act on that machine.\n\n{rules}",
            c.remote_root
        );

        let mut p = Map::new();
        p.insert("cwd".into(), c.cwd.to_string_lossy().into());
        p.insert("mcpServers".into(), servers.into());
        p.insert(
            "_meta".into(),
            json!({"claudeCode": {"options": options}, "systemPrompt": {"append": append}}),
        );
        p
    }

    /// The remote's answer to an open request of the adapter's.
    fn reply(&mut self, id: &Value, msg: &Map<String, Value>) -> Option<Value> {
        let key = id.to_string();
        let open = self.open.get(&key)?;
        let out = match (msg.get("result"), msg.get("error")) {
            (Some(result), None) => {
                json!({"jsonrpc": "2.0", "id": id, "result": result_for(open, result)?})
            }
            (None, Some(error)) => json!({"jsonrpc": "2.0", "id": id, "error": {
                "code": error["code"].as_i64().unwrap_or(-32603),
                "message": "refused by hmux",
            }}),
            _ => return None,
        };
        self.open.remove(&key);
        Some(out)
    }
}

fn pass(msg: Value) -> FromAdapter {
    FromAdapter::Pass {
        line: to_line(&msg),
        new_session: None,
    }
}

fn error_line(id: &Value, code: i64, message: &str) -> String {
    to_line(&json!({
        "jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message},
    }))
}

/// The strings, numbers and booleans of `v` under `keys`.
fn pick(v: &Value, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .filter_map(|k| Some((k.to_string(), v.get(k)?.clone())))
        .filter(|(_, v)| v.is_string() || v.is_number() || v.is_boolean())
        .collect()
}

/// `out[key]`, unless there is nothing to say.
fn put(out: &mut Map<String, Value>, key: &str, v: Map<String, Value>) {
    if !v.is_empty() {
        out.insert(key.into(), v.into());
    }
}

/// The result of the remote's `method`, with the fields hmux reads.
fn answered(method: &str, result: &Value) -> Value {
    let mut out = match method {
        "initialize" => {
            let caps = &result["agentCapabilities"];
            let mut out = pick(result, &["protocolVersion"]);
            let mut kept = pick(caps, &["loadSession"]);
            let queueing = pick(&caps["_meta"]["claudeCode"], &["promptQueueing"]);
            kept.insert("_meta".into(), json!({"claudeCode": queueing}));
            out.insert("agentCapabilities".into(), kept.into());
            let steering = pick(&result["_meta"]["steering"], &["supported"]);
            out.insert("_meta".into(), json!({"steering": steering}));
            out
        }
        "session/new" | "session/load" => pick(result, &["sessionId"]),
        "session/prompt" => pick(result, &["stopReason"]),
        "_session/steering" => pick(result, &["outcome"]),
        _ => Map::new(),
    };
    if matches!(
        method,
        "session/new" | "session/load" | "session/set_config_option"
    ) {
        out.extend(config_options(result));
    }
    out.into()
}

/// `configOptions` of `v`, for the options the remote may set.
fn config_options(v: &Value) -> Option<(String, Value)> {
    let options: Vec<Value> = v["configOptions"]
        .as_array()?
        .iter()
        .filter(|o| o["id"].as_str().is_some_and(|id| CONFIG_IDS.contains(&id)))
        .map(|o| {
            let mut kept = pick(o, &["id", "name", "category", "type", "currentValue"]);
            let choices = o["options"].as_array().into_iter().flatten();
            let choices: Vec<Value> = choices
                .map(|c| pick(c, &["value", "name"]).into())
                .collect();
            kept.insert("options".into(), choices.into());
            kept.into()
        })
        .collect();
    Some(("configOptions".into(), options.into()))
}

/// The params of a notification hmux handles, with the fields it reads.
fn notice(method: &str, params: &Value) -> Option<Value> {
    match method {
        "session/update" => {
            let mut p = pick(params, &["sessionId"]);
            p.insert("update".into(), update(&params["update"])?);
            Some(p.into())
        }
        // Comes with the account's address and organization.
        "auth/status_update" | "_auth/status_update" => match params["state"].as_str()? {
            s @ ("authenticated" | "unauthenticated" | "not_required" | "unknown") => {
                Some(json!({"state": s}))
            }
            _ => None,
        },
        _ => None,
    }
}

fn update(u: &Value) -> Option<Value> {
    let mut meta = Map::new();
    put(
        &mut meta,
        "claudeCode",
        pick(&u["_meta"]["claudeCode"], &["toolName", "parentToolUseId"]),
    );
    let mut out = match u["sessionUpdate"].as_str()? {
        "agent_message_chunk" | "agent_thought_chunk" | "user_message_chunk" => {
            let mut out = pick(u, &["messageId"]);
            out.extend(content(&u["content"]).map(|c| ("content".into(), c)));
            out
        }
        "tool_call" | "tool_call_update" => {
            let mut out = pick(u, &["toolCallId", "name", "title", "status", "rawOutput"]);
            out.extend(content(&u["content"]).map(|c| ("content".into(), c)));
            // What Claude gave the tool, whole: hmux shows a part per tool.
            out.extend(u.get("rawInput").map(|i| ("rawInput".into(), i.clone())));
            out
        }
        "usage_update" => {
            meta.extend(pick(&u["_meta"], &["_claude/model"]));
            // hmux only asks whether it is there.
            if u["_meta"].get("_claude/origin").is_some() {
                meta.insert("_claude/origin".into(), json!({}));
            }
            if let Some(limit) = u["_meta"].get("_claude/rateLimit") {
                let limit = pick(
                    limit,
                    &["status", "resetsAt", "rateLimitType", "isUsingOverage"],
                );
                meta.insert("_claude/rateLimit".into(), limit.into());
            }
            pick(u, &["used", "size"])
        }
        "session_info_update" => pick(u, &["title"]),
        "config_option_update" => config_options(u).into_iter().collect(),
        "available_commands_update" => {
            let list = u["availableCommands"].as_array().into_iter().flatten();
            let list: Vec<Value> = list
                .filter(|c| c["name"].as_str().is_some_and(|n| COMMANDS.contains(&n)))
                .map(|c| {
                    let mut kept = pick(c, &["name", "description"]);
                    put(&mut kept, "input", pick(&c["input"], &["hint"]));
                    kept.into()
                })
                .collect();
            Map::from_iter([("availableCommands".into(), list.into())])
        }
        _ => return None,
    };
    out.insert("sessionUpdate".into(), u["sessionUpdate"].clone());
    put(&mut out, "_meta", meta);
    Some(out.into())
}

/// A message's content block, or a tool call's list: text and file diffs.
fn content(v: &Value) -> Option<Value> {
    if let Some(items) = v.as_array() {
        return Some(items.iter().filter_map(content).collect());
    }
    let mut out = match v["type"].as_str()? {
        "text" => pick(v, &["text"]),
        "diff" => pick(v, &["path", "oldText", "newText"]),
        "content" => Map::from_iter([("content".into(), content(&v["content"])?)]),
        _ => return None,
    };
    out.insert("type".into(), v["type"].clone());
    Some(out.into())
}

/// A request of the adapter's that hmux answers: what may come back, and its
/// params with the fields hmux reads.
fn ask(method: &str, params: &Value) -> Option<(Open, Value)> {
    match method {
        "session/request_permission" => {
            let offered = || params["options"].as_array().into_iter().flatten();
            let open = Open::Permission {
                options: offered()
                    .filter_map(|o| o["optionId"].as_str().map(str::to_string))
                    .collect(),
            };
            let options: Vec<Value> = offered()
                .map(|o| pick(o, &["optionId", "name", "kind"]).into())
                .collect();
            let mut p = pick(params, &["sessionId"]);
            let call = pick(&params["toolCall"], &["toolCallId", "title"]);
            p.insert("toolCall".into(), call.into());
            p.insert("options".into(), options.into());
            Some((open, p.into()))
        }
        "elicitation/create" => {
            let schema = &params["requestedSchema"];
            let mut offered = BTreeSet::new();
            offered_values(schema, &mut offered);
            let fields = || schema["properties"].as_object().into_iter().flatten();
            let open = Open::Form {
                fields: fields().map(|(k, _)| k.clone()).collect(),
                offered,
            };
            let mut p = pick(params, &["sessionId", "mode", "message"]);
            let mut form = pick(schema, &["type"]);
            let properties: Map<String, Value> =
                fields().map(|(k, f)| (k.clone(), field(f))).collect();
            form.insert("properties".into(), properties.into());
            p.insert("requestedSchema".into(), form.into());
            Some((open, p.into()))
        }
        _ => None,
    }
}

/// A form's field, the `items` of one, or a choice.
fn field(f: &Value) -> Value {
    const OPTION: &str = "_claude/askUserQuestionOption";
    let mut out = pick(f, &["type", "title", "description", "const"]);
    out.extend(f.get("enum").map(|e| ("enum".into(), e.clone())));
    out.extend(f.get("items").map(|i| ("items".into(), field(i))));
    for key in ["oneOf", "anyOf"] {
        if let Some(choices) = f[key].as_array() {
            out.insert(key.into(), choices.iter().map(field).collect());
        }
    }
    let preview = pick(&f["_meta"][OPTION], &["preview"]);
    if !preview.is_empty() {
        out.insert("_meta".into(), json!({OPTION: preview}));
    }
    out.into()
}

/// Every choice a form's schema offers (`const` and `enum` strings).
fn offered_values(schema: &Value, out: &mut BTreeSet<String>) {
    match schema {
        Value::Object(map) => {
            for (key, v) in map {
                match (key.as_str(), v) {
                    ("const", Value::String(s)) => {
                        out.insert(s.clone());
                    }
                    ("enum", Value::Array(a)) => {
                        out.extend(a.iter().filter_map(Value::as_str).map(str::to_string));
                    }
                    _ => offered_values(v, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|v| offered_values(v, out)),
        _ => {}
    }
}

fn result_for(open: &Open, result: &Value) -> Option<Value> {
    match open {
        Open::Permission { options } => match result["outcome"]["outcome"].as_str()? {
            "cancelled" => Some(json!({"outcome": {"outcome": "cancelled"}})),
            "selected" => {
                let id = result["outcome"]["optionId"].as_str()?;
                options
                    .contains(id)
                    .then(|| json!({"outcome": {"outcome": "selected", "optionId": id}}))
            }
            _ => None,
        },
        Open::Form { fields, offered } => match result["action"].as_str()? {
            action @ ("decline" | "cancel") => Some(json!({"action": action})),
            "accept" => {
                // A choice goes back as offered; typed text is defused.
                let string = |s: &str| {
                    if offered.contains(s) {
                        s.to_string()
                    } else {
                        defuse_mentions(s)
                    }
                };
                let content: Map<String, Value> = result["content"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| fields.contains(*k))
                    .filter_map(|(k, v)| {
                        let v = match v {
                            Value::String(s) => string(s).into(),
                            Value::Number(_) | Value::Bool(_) => v.clone(),
                            Value::Array(a) => a
                                .iter()
                                .filter_map(Value::as_str)
                                .map(string)
                                .collect::<Vec<_>>()
                                .into(),
                            _ => return None,
                        };
                        Some((k.clone(), v))
                    })
                    .collect();
                Some(json!({"action": "accept", "content": content}))
            }
            _ => None,
        },
    }
}

/// A prompt's blocks, rebuilt: text, and inline images. A file link or an
/// embedded file becomes text; nothing else passes.
fn prompt(blocks: &Value) -> Result<Vec<Value>, i64> {
    let mut out = Vec::new();
    // Still before the first text that says anything: it may be a command.
    let mut first = true;
    for block in blocks.as_array().ok_or(BAD_PARAMS)? {
        let (text, typed) = match block["type"].as_str() {
            Some("text") => (block["text"].as_str().map(str::to_string), true),
            Some("resource_link") => (link_text(block), false),
            Some("resource") => (
                block["resource"]["text"].as_str().map(str::to_string),
                false,
            ),
            Some("image") => {
                out.extend(image(block));
                continue;
            }
            _ => continue,
        };
        let Some(text) = text else {
            continue;
        };
        let says = text.chars().any(|c| !unseen(c));
        out.push(json!({"type": "text", "text": defuse(&text, first && typed)}));
        first &= !says;
    }
    if out.is_empty() {
        return Err(BAD_PARAMS);
    }
    Ok(out)
}

fn link_text(block: &Value) -> Option<String> {
    let uri = block["uri"].as_str()?;
    let path = percent_decode(uri.strip_prefix("file://").unwrap_or(uri));
    let name = block["name"].as_str().unwrap_or_default();
    Some(format!("File: {name} ({path})"))
}

/// Only an image sent whole: a `uri` could be fetched or read.
fn image(block: &Value) -> Option<Value> {
    let data = block["data"].as_str().filter(|d| !d.is_empty())?;
    let mime = block["mimeType"]
        .as_str()
        .filter(|m| matches!(*m, "image/png" | "image/jpeg" | "image/gif" | "image/webp"))?;
    Some(json!({"type": "image", "data": data, "mimeType": mime}))
}

/// Space and characters that don't show: a `/` after only these still leads.
fn unseen(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// `text` with no mention and, unless `command` allows one of [`COMMANDS`],
/// no slash command.
fn defuse(text: &str, command: bool) -> String {
    let mut out = defuse_mentions(text);
    let lead = out.len() - out.trim_start_matches(unseen).len();
    if let Some(rest) = out[lead..].strip_prefix('/') {
        let name = rest.split(char::is_whitespace).next().unwrap_or_default();
        if !(command && COMMANDS.contains(&name)) {
            out.insert(lead, JOINER);
        }
    }
    out
}

/// A joiner after each `@`, but for one inside a word (`a@b.com`). Only ASCII
/// counts as a word: other scripts may run straight into a mention.
fn defuse_mentions(text: &str) -> String {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let mut out = String::with_capacity(text.len());
    let mut before = None;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '@' && !(word(before) && word(chars.peek().copied())) {
            out.push(JOINER);
        }
        before = Some(c);
    }
    out
}

/// Undo a `file://` URI's `%XX` escapes.
fn percent_decode(s: &str) -> String {
    let mut bytes = s.bytes();
    let mut out = Vec::with_capacity(s.len());
    while let Some(b) = bytes.next() {
        let escaped = (b == b'%')
            .then(|| {
                let mut rest = bytes.clone();
                let hex = |b: u8| (b as char).to_digit(16);
                let v = hex(rest.next()?)? * 16 + hex(rest.next()?)?;
                bytes = rest;
                Some(v as u8)
            })
            .flatten();
        out.push(escaped.unwrap_or(b));
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A model, mode or effort: it may become an argument of Claude Code's.
fn is_value(s: &str) -> bool {
    s.len() <= 128
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-:/[]".contains(c))
}

/// One tool's name or `*` pattern; a comma or space would name a second one.
fn is_tool(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-*.".contains(c))
}

/// One line for any reader: some also split at U+2028 and U+2029.
fn to_line(v: &Value) -> String {
    v.to_string()
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

#[cfg(test)]
mod tests;
