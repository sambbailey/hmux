//! A `run_on` tab's file and command tools come from the `remote` MCP server
//! (`hmux-hook remote-tools`). hmux shows and asks for them as Claude's own.
//!
//! What reaches here has been through the app's guard: of a permission request's
//! call only the id and title are left, so the title worded from the call's
//! input is kept until the call ends.

use std::borrow::Cow;
use std::path::Path;

use serde_json::{json, Value};

use super::*;

/// The `remote` server's tools; any other MCP tool is left as it is.
const TOOLS: [&str; 6] = ["Read", "Write", "Edit", "Grep", "Glob", "Bash"];
const PREFIX: &str = "mcp__remote__";
/// The longest title of anything but a command, which is always shown whole.
const MAX_TITLE: usize = 4000;

fn remote_tool(name: &str) -> Option<&'static str> {
    TOOLS.into_iter().find(|t| *t == name)
}

/// Make a message about a `mcp__remote__X` call read as one about Claude's `X`:
/// its name, its title and, for a change to a file, its diff. `root` is the
/// tab's folder. The tool, if the message is about one of these.
pub(super) fn normalise(msg: &mut Value, root: &Path) -> Option<&'static str> {
    match msg.get("method")?.as_str()? {
        "session/update" => {
            let call = msg.pointer_mut("/params/update")?;
            let kind = call.get("sessionUpdate")?.as_str()?;
            if !matches!(kind, "tool_call" | "tool_call_update") {
                return None;
            }
            plain_call(call, root)
        }
        "session/request_permission" => {
            let params = msg.get_mut("params")?;
            let tool = plain_call(params.get_mut("toolCall")?, root)?;
            // "Don't ask again" names the tool; the option's id stays as offered.
            for option in params.get_mut("options")?.as_array_mut()? {
                let Some(label) = option["name"].as_str() else {
                    continue;
                };
                let label = [
                    format!("{PREFIX}{tool}"),
                    format!("remote - {tool} (MCP)"),
                    format!("remote: {tool}"),
                ]
                .iter()
                .fold(label.to_string(), |l, written| l.replace(written, tool));
                option["name"] = label.into();
            }
            Some(tool)
        }
        _ => None,
    }
}

/// The tool a title stands for when it is only the tool's name.
fn bare_title(title: &str) -> Option<&'static str> {
    let name = title
        .strip_prefix(PREFIX)
        .or_else(|| title.strip_prefix("remote: "))?;
    remote_tool(name)
}

/// The tool's name, where a part of a call has it.
fn call_name(call: &Value) -> Option<&str> {
    call.pointer("/_meta/claudeCode/toolName")
        .or_else(|| call.get("name"))
        .and_then(Value::as_str)
}

/// Name the tool of a call, or a part of one.
fn set_name(call: &mut serde_json::Map<String, Value>, name: String) {
    let meta = object(call.entry("_meta").or_insert(Value::Null));
    let claude = object(meta.entry("claudeCode").or_insert(Value::Null));
    claude.insert("toolName".into(), name.into());
}

/// [`normalise`] for one tool call, or a part of one.
fn plain_call(call: &mut Value, root: &Path) -> Option<&'static str> {
    let title = call["title"].as_str();
    let tool = match call_name(call) {
        Some(name) => remote_tool(name.strip_prefix(PREFIX)?)?,
        None => bare_title(title?)?,
    };
    let bare = title.and_then(bare_title).is_some();
    let null = Value::Null;
    let input = call.get("rawInput").unwrap_or(&null);
    let worded = worded(tool, input, root);
    let diff = diff(tool, input);
    let call = call.as_object_mut()?;
    set_name(call, tool.to_string());
    match worded {
        Some(title) => {
            call.insert("title".into(), title.into());
        }
        // It would replace what an earlier part of the call said.
        None if bare => {
            call.remove("title");
        }
        None => {}
    }
    if let Some(diff) = diff {
        let mut content = call
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        content.retain(|c| c["type"] != "diff");
        content.push(diff);
        call.insert("content".into(), content.into());
    }
    Some(tool)
}

/// `v` as an object, made one if it is not.
fn object(v: &mut Value) -> &mut serde_json::Map<String, Value> {
    if !v.is_object() {
        *v = json!({});
    }
    v.as_object_mut().expect("just made one")
}

/// The call's title as Claude Code words it; none while the input lacks it.
fn worded(tool: &str, input: &Value, root: &Path) -> Option<String> {
    let text = |key: &str| input.get(key)?.as_str().filter(|s| !s.is_empty());
    let shown = |path: &str| {
        let inside = Path::new(path).strip_prefix(root).ok();
        let inside = inside.and_then(Path::to_str).filter(|p| !p.is_empty());
        inside.unwrap_or(path).to_string()
    };
    let title = match tool {
        "Bash" => return text("command").map(str::to_string),
        "Read" => {
            let number = |key: &str| input[key].as_u64().filter(|n| *n > 0);
            let lines = match (number("offset"), number("limit")) {
                (from, Some(n)) => {
                    let from = from.unwrap_or(1);
                    format!(" ({from} - {})", from.saturating_add(n - 1))
                }
                (Some(from), None) => format!(" (from line {from})"),
                (None, None) => String::new(),
            };
            format!("Read {}{lines}", shown(text("file_path")?))
        }
        "Write" | "Edit" => format!("{tool} {}", shown(text("file_path")?)),
        "Grep" => {
            let path = text("path").map(|p| format!(" {p}")).unwrap_or_default();
            format!("grep \"{}\"{path}", text("pattern")?)
        }
        "Glob" => {
            let path = text("path").map(|p| format!(" `{p}`")).unwrap_or_default();
            format!("Find{path} `{}`", text("pattern")?)
        }
        _ => return None,
    };
    let words: Vec<&str> = title.split_whitespace().collect();
    Some(words.join(" ").chars().take(MAX_TITLE).collect())
}

/// What an Edit or Write will do, from its input. The old text of a written
/// file is not known here, so it shows as a new one.
fn diff(tool: &str, input: &Value) -> Option<Value> {
    let text = |key: &str| input.get(key)?.as_str();
    let (old, new) = match tool {
        "Edit" => (Some(text("old_string")?), text("new_string")?),
        "Write" => (None, text("content")?),
        _ => return None,
    };
    let path = text("file_path").filter(|p| !p.is_empty())?;
    Some(json!({"type": "diff", "path": path, "oldText": old, "newText": new}))
}

/// Whether hmux allows `tool` for the user in the permission mode `mode`, as
/// Claude Code would not have asked about its own.
pub(super) fn auto_answer(mode: &str, tool: &str) -> bool {
    match tool {
        "Read" | "Grep" | "Glob" => true,
        "Edit" | "Write" => mode == "acceptEdits",
        _ => false,
    }
}

/// The tab's permission mode; empty when the adapter has not said.
pub(super) fn mode(tab: &Tab) -> &str {
    tab.config
        .iter()
        .find(|o| o.category.as_deref() == Some("mode"))
        .map_or("", |o| o.current.as_str())
}

/// The tools the owner said not to ask about again in this tab. Claude Code can't
/// remember that itself: it saves the rule where a `run_on` session never looks.
/// Only their answer to a card adds one; it holds in the mode they gave it in and
/// goes when the mode changes, with the tab, or when hmux restarts.
#[derive(Debug, Default)]
pub(super) struct Allowed {
    mode: String,
    tools: Vec<&'static str>,
}

impl Allowed {
    pub(super) fn holds(&self, mode: &str, tool: &str) -> bool {
        self.mode == mode && can_allow(mode) && self.tools.contains(&tool)
    }

    pub(super) fn add(&mut self, mode: String, tool: &'static str) {
        if self.mode != mode {
            self.tools.clear();
            self.mode = mode;
        }
        if !self.tools.contains(&tool) {
            self.tools.push(tool);
        }
    }

    pub(super) fn forget(&mut self) {
        self.tools.clear();
    }
}

/// Nothing is allowed ahead in plan mode, nor while the mode is not known.
fn can_allow(mode: &str) -> bool {
    !matches!(mode, "" | "plan")
}

/// A "don't ask again" that hmux keeps for Claude.
pub(super) struct NotAgain {
    pub(super) mode: String,
    pub(super) tool: &'static str,
    /// What Claude is told instead: only this call is allowed.
    pub(super) once: String,
}

/// What picking `option` on the shown card asks hmux to remember, if anything.
pub(super) fn not_again(tab: &Tab, option: &str) -> Option<NotAgain> {
    let open = tab.permissions.front()?;
    let (_, tool) = open.about.as_ref().filter(|_| open.sure)?;
    let AcpTabState::Permission { options, .. } = &open.card else {
        return None;
    };
    options
        .iter()
        .find(|o| o.id == option && o.kind == "allow_always")?;
    let once = options.iter().find(|o| o.kind == "allow_once")?;
    let mode = mode(tab);
    can_allow(mode).then(|| NotAgain {
        mode: mode.to_string(),
        tool,
        once: once.id.clone(),
    })
}

/// A call of the `remote` server's that has not ended.
#[derive(Debug, Default)]
pub(super) struct RemoteCall {
    /// As its last update named it; none when that was no tool of the remote's.
    tool: Option<&'static str>,
    /// Worded from its input, once that is known.
    title: Option<String>,
    /// Its updates did not all name the same tool.
    changed: bool,
}

/// What hmux makes of a permission request.
pub(super) struct Asked {
    /// The remote's tool it is for.
    pub(super) tool: Option<&'static str>,
    /// Nothing contradicts that it is for that tool.
    pub(super) sure: bool,
    /// The tool's name for banners and the event log. Never the title: for Bash
    /// that is the command.
    pub(super) name: String,
    /// The title worded from the call's input.
    pub(super) title: Option<String>,
    /// The option hmux picks itself.
    pub(super) auto: Option<String>,
}

/// `call` is the request's tool call, `named` the name it has in the
/// conversation, and `requested` what [`normalise`] read in the request. hmux
/// answers only when the request and the call's updates name the same tool, or
/// the request came before anything else about its call.
pub(super) fn asked(
    tab: &Tab,
    call: Option<&str>,
    named: Option<&str>,
    requested: Option<&'static str>,
    options: &[PermissionOption],
) -> Asked {
    let known = call.and_then(|id| tab.conv.remote_calls.get(id));
    let agrees = known.is_some_and(|k| requested.is_some() && k.tool == requested);
    let clear = match known {
        Some(k) => agrees && !k.changed,
        None => named.is_none(),
    };
    let mode = mode(tab);
    let allowed = |tool: &str| auto_answer(mode, tool) || tab.allowed.holds(mode, tool);
    let auto = requested
        .filter(|tool| clear && !tab.after.stopped && allowed(tool))
        .and_then(|_| options.iter().find(|o| o.kind == "allow_once"))
        .map(|o| o.id.clone());
    Asked {
        tool: requested,
        sure: clear,
        name: requested
            .or(named.filter(|_| known.is_none()))
            .unwrap_or("a tool")
            .to_string(),
        title: known.filter(|_| agrees).and_then(|k| k.title.clone()),
        auto,
    }
}

impl AcpRuntime {
    /// `msg` with the remote's tools under Claude's names, in a `run_on` tab,
    /// and which one it is about.
    pub(super) fn plain_names<'a>(
        &self,
        agent_id: &str,
        tab: &Tab,
        msg: &'a Value,
    ) -> (Cow<'a, Value>, Option<&'static str>) {
        let update = msg.pointer("/params/update").filter(
            |u| matches!(u["sessionUpdate"].as_str(), Some(k) if k.starts_with("tool_call")),
        );
        if update.is_none() && msg["method"] != "session/request_permission"
            || self.run_on(agent_id).is_none()
        {
            return (Cow::Borrowed(msg), None);
        }
        // An update need not say again which tool its call is of.
        let unnamed = update
            .filter(|u| call_name(u).is_none())
            .filter(|u| u["title"].as_str().and_then(bare_title).is_none())
            .and_then(|u| tab.conv.remote_calls.get(u["toolCallId"].as_str()?)?.tool);
        let mut msg = msg.clone();
        if let Some(tool) = unnamed {
            if let Some(u) = msg
                .pointer_mut("/params/update")
                .and_then(Value::as_object_mut)
            {
                set_name(u, format!("{PREFIX}{tool}"));
            }
        }
        let root = self.agent_cwd(agent_id).unwrap_or_default();
        let tool = normalise(&mut msg, &root);
        (Cow::Owned(msg), tool)
    }

    /// Keep what the update `u` tells of a remote call, whose tool is `tool` now,
    /// and put its title on the card that asked about it before it was known.
    pub(super) fn note_remote_call(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        u: &Value,
        tool: Option<&'static str>,
    ) {
        let Some(id) = u["toolCallId"].as_str() else {
            return;
        };
        let calls = &mut tab.conv.remote_calls;
        if tool.is_none() && (call_name(u).is_none() || !calls.contains_key(id)) {
            return;
        }
        if matches!(u["status"].as_str(), Some("completed" | "failed")) {
            calls.remove(id);
            return;
        }
        let known = calls.entry(id.to_string()).or_insert(RemoteCall {
            tool,
            ..RemoteCall::default()
        });
        if known.tool != tool {
            *known = RemoteCall {
                tool,
                title: None,
                changed: true,
            };
        }
        let (Some(tool), Some(title)) = (tool, u["title"].as_str()) else {
            return;
        };
        known.title = Some(title.to_string());
        let mut front_changed = false;
        for (at, open) in tab.permissions.iter_mut().enumerate() {
            let same = matches!(&open.about, Some((call, t)) if call == id && *t == tool);
            if same && open.retitle(title) {
                front_changed |= at == 0;
            }
        }
        if let Some(front) = tab.permissions.front().filter(|_| front_changed) {
            let card = front.card.clone();
            self.set_state(agent_id, tab, card);
        }
    }

    /// Answer a request with `option`, or as cancelled once the owner pressed Stop,
    /// and keep the answer until the host is seen to have it.
    pub(super) fn give(conn: &mut Conn, rpc: Value, option: String, stopped: bool) {
        let result = if stopped {
            json!({"outcome": {"outcome": "cancelled"}})
        } else {
            cards::option_result(&option)
        };
        Self::write(
            conn,
            &json!({"jsonrpc": "2.0", "id": rpc, "result": result}),
        );
        conn.given.push((rpc, option));
    }

    /// Answer the requests that waited for the connection, and again those whose
    /// answer went down with the last one. The log's own answers have taken theirs
    /// out by now (see [`Self::answer_seen`]).
    pub(super) fn answer_held(tab: &mut Tab) {
        let stopped = tab.after.stopped;
        let Some(conn) = tab.conn.as_mut() else {
            return;
        };
        let mut owed = std::mem::take(&mut conn.given);
        owed.append(&mut conn.held);
        for (rpc, option) in owed {
            Self::give(conn, rpc, option, stopped);
        }
    }

    /// The host's log has this line of ours: an answer in it is not owed again.
    pub(super) fn answer_seen(&self, agent_id: &str, gen: u64, msg: &Value) -> bool {
        let mut tabs = self.tabs();
        let Some(conn) = tabs
            .get_mut(agent_id)
            .and_then(|t| t.conn.as_mut())
            .filter(|c| c.gen == gen)
        else {
            return false;
        };
        if let (None, Some(rpc)) = (msg.get("method"), msg.get("id")) {
            conn.given.retain(|(asked, _)| asked != rpc);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(tool: &str, extra: Value) -> Value {
        let mut u = json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1",
            "_meta": {"claudeCode": {"toolName": format!("mcp__remote__{tool}")}}});
        u.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        json!({"jsonrpc": "2.0", "method": "session/update",
            "params": {"sessionId": "s", "update": u}})
    }

    fn update(mut msg: Value) -> Value {
        normalise(&mut msg, Path::new("/p"));
        msg["params"]["update"].take()
    }

    #[test]
    fn auto_answer_follows_the_mode() {
        for mode in [
            "default",
            "acceptEdits",
            "plan",
            "auto",
            "dontAsk",
            "bypassPermissions",
            "",
        ] {
            for tool in ["Read", "Grep", "Glob"] {
                assert!(auto_answer(mode, tool), "{mode} {tool}");
            }
            for tool in ["Edit", "Write"] {
                assert_eq!(
                    auto_answer(mode, tool),
                    mode == "acceptEdits",
                    "{mode} {tool}"
                );
            }
            for tool in ["Bash", "Delete", "mcp__remote__Read"] {
                assert!(!auto_answer(mode, tool), "{mode} {tool}");
            }
        }
    }

    #[test]
    fn titles_are_worded_as_claude_code_words_them() {
        let title = |tool: &str, input: Value| {
            update(call(
                tool,
                json!({"title": format!("remote: {tool}"), "rawInput": input}),
            ))["title"]
                .as_str()
                .map(str::to_string)
        };
        let is = |tool: &str, input: Value, want: &str| {
            assert_eq!(title(tool, input).as_deref(), Some(want), "{tool}");
        };
        is("Read", json!({"file_path": "/p/src/a.rs"}), "Read src/a.rs");
        is(
            "Read",
            json!({"file_path": "/q/a.rs", "offset": 5}),
            "Read /q/a.rs (from line 5)",
        );
        is(
            "Read",
            json!({"file_path": "a.rs", "limit": 10}),
            "Read a.rs (1 - 10)",
        );
        is(
            "Write",
            json!({"file_path": "/p/a", "content": "x"}),
            "Write a",
        );
        is("Edit", json!({"file_path": "/p/a"}), "Edit a");
        is(
            "Bash",
            json!({"command": "echo  'a  b'\nls"}),
            "echo  'a  b'\nls",
        );
        is(
            "Grep",
            json!({"pattern": "fn x", "path": "src"}),
            "grep \"fn x\" src",
        );
        is(
            "Glob",
            json!({"pattern": "**/*.rs", "path": "src"}),
            "Find `src` `**/*.rs`",
        );
    }

    #[test]
    fn missing_or_bad_input_means_no_title_and_no_diff() {
        for input in [
            json!({}),
            json!(null),
            json!("text"),
            json!([1]),
            json!({"file_path": 3, "old_string": "a", "new_string": "b"}),
            json!({"file_path": "", "content": "x"}),
            json!({"old_string": "a", "new_string": "b", "content": "x"}),
        ] {
            for tool in ["Edit", "Write", "Bash", "Read", "Grep", "Glob"] {
                let u = update(call(
                    tool,
                    json!({"title": format!("mcp__remote__{tool}"), "rawInput": input}),
                ));
                assert_eq!(u["_meta"]["claudeCode"]["toolName"], tool);
                assert_eq!(u["content"], Value::Null, "{tool} {input}");
                assert_ne!(u["title"], format!("mcp__remote__{tool}"), "{tool} {input}");
            }
        }
        for tool in ["Edit", "Write"] {
            let u = update(call(
                tool,
                json!({"rawInput": {"file_path": "/p/a", "old_string": "a"}}),
            ));
            assert_eq!(u["content"], Value::Null, "{tool}: half an input");
        }
    }

    #[test]
    fn a_write_is_a_diff_of_a_new_file() {
        let u = update(call(
            "Write",
            json!({"rawInput": {"file_path": "/p/a", "content": "one"}}),
        ));
        assert_eq!(
            u["content"],
            json!([{"type": "diff", "path": "/p/a", "oldText": null, "newText": "one"}])
        );
    }

    #[test]
    fn a_result_keeps_its_content() {
        let done = json!([{"type": "content", "content": {"type": "text", "text": "edited"}}]);
        let u = update(call(
            "Edit",
            json!({"status": "completed", "content": done}),
        ));
        assert_eq!(u["content"], done);
        assert_eq!(u["title"], Value::Null);
    }
}
