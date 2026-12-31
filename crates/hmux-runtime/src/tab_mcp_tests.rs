use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

use hmux_core::ipc::{Request, PROTOCOL_VERSION};
use hmux_core::store::AgentKind;
use serde_json::{json, Value};

use super::*;
use crate::about_you::AboutYou;

/// Records board calls; `history` lists agents that worked a ticket.
#[derive(Default)]
struct FakeTools {
    history: Vec<String>,
    calls: Mutex<Vec<(String, String, String)>>,
}

impl TicketTools for FakeTools {
    fn is_ticket_agent(&self, _: &str) -> bool {
        false
    }
    fn call(&self, _: &str, _: &str, _: &Value) -> Result<String, String> {
        Err("no".into())
    }
    fn has_ticket_history(&self, agent_id: &str) -> bool {
        self.history.iter().any(|a| a == agent_id)
    }
    fn board_call(
        &self,
        agent_id: &str,
        project: &str,
        tool: &str,
        _: &Value,
    ) -> Result<String, String> {
        self.calls
            .lock()
            .unwrap()
            .push((agent_id.into(), project.into(), tool.into()));
        Ok(format!("{tool} on {project}"))
    }
}

fn req(agent: &str, op: &str, token: &str) -> Request {
    Request {
        v: PROTOCOL_VERSION,
        id: 9,
        agent_id: agent.into(),
        op: op.into(),
        args: json!({"token": token}),
        pane: None,
        session_id: None,
    }
}

fn token_in(path: &Path) -> String {
    let v: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    v["mcpServers"]["hmux"]["env"]["HMUX_MCP_TOKEN"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A config written for `agent` in a temp dir, and its token.
fn setup(agent: &str) -> (tempfile::TempDir, PathBuf, String) {
    let d = tempfile::tempdir().unwrap();
    let dir = config_dir(d.path());
    let p = write_config(
        &dir,
        Path::new("/x/hmux-hook"),
        Path::new("/x/hmux.sock"),
        agent,
        "board",
        true,
    )
    .unwrap();
    let t = token_in(&p);
    (d, dir, t)
}

fn terminal(project: &'static str) -> impl Fn(&str) -> Option<(AgentKind, String)> {
    move |_| Some((AgentKind::Claude, project.to_string()))
}

#[test]
fn config_runs_the_hook_as_a_board_only_tab_server() {
    let (_d, dir, token) = setup("a000001");
    let path = dir.join("a000001.json");
    let v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let s = &v["mcpServers"]["hmux"];
    assert_eq!(s["command"], "/x/hmux-hook");
    assert_eq!(s["args"], json!(["mcp"]));
    assert_eq!(s["env"]["HMUX_MCP_ROLE"], "tab");
    assert_eq!(s["env"]["HMUX_MCP_FEATURES"], "board");
    assert_eq!(s["env"]["HMUX_AGENT_ID"], "a000001");
    assert_eq!(s["env"]["HMUX_SOCKET"], "/x/hmux.sock");
    assert_eq!(s["env"]["HMUX_MCP_QUEUE"], "1");
    assert_eq!(token.len(), 32);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[test]
fn each_launch_gets_a_fresh_token_and_the_old_one_stops_working() {
    let (_d, dir, old) = setup("a1");
    assert!(token_ok(&dir, "a1", &old));
    let p = write_config(&dir, Path::new("/h"), Path::new("/s"), "a1", "board", false).unwrap();
    assert!(
        serde_json::from_slice::<Value>(&std::fs::read(&p).unwrap()).unwrap()["mcpServers"]["hmux"]
            ["env"]
            .get("HMUX_MCP_QUEUE")
            .is_none()
    );
    let new = token_in(&p);
    assert_ne!(old, new);
    assert!(!token_ok(&dir, "a1", &old));
    assert!(token_ok(&dir, "a1", &new));
    assert!(!token_ok(&dir, "a1", ""));
    // One tab's token never works for another.
    assert!(!token_ok(&dir, "a2", &new));
    remove_config(&dir, "a1");
    assert!(!token_ok(&dir, "a1", &new));
    remove_config(&dir, "a1"); // already gone: fine
}

#[test]
fn unsafe_agent_ids_get_no_file() {
    let d = tempfile::tempdir().unwrap();
    assert!(write_config(
        d.path(),
        Path::new("/h"),
        Path::new("/s"),
        "../evil",
        "board",
        true
    )
    .is_err());
    assert!(!token_ok(d.path(), "../evil", "x"));
}

#[test]
fn launch_flag_quotes_a_path_with_spaces_and_goes_first() {
    let f = launch_flag(Path::new(
        "/Users/me/Library/Application Support/hmux/mcp/a1.json",
    ));
    assert_eq!(
        f,
        "--mcp-config '/Users/me/Library/Application Support/hmux/mcp/a1.json'"
    );
    assert_eq!(launch_flag(Path::new("/it's")), r"--mcp-config '/it'\''s'");
    assert_eq!(with_flag(&f, "--model opus"), format!("{f} --model opus"));
    assert_eq!(with_flag(&f, ""), f);
    assert_eq!(with_flag("", "--model opus"), "--model opus");
}

#[test]
fn terminal_tab_runs_board_tools_on_its_own_project() {
    let (_d, dir, token) = setup("a1");
    let tools = FakeTools::default();
    let r = handle(
        &dir,
        &terminal("ws1"),
        Some(&tools),
        None,
        &req("a1", "tab.board_create", &token),
    )
    .unwrap();
    assert!(r.ok, "{r:?}");
    assert_eq!(r.id, 9);
    assert_eq!(r.data.unwrap()["text"], "board_create on ws1");
    assert_eq!(
        *tools.calls.lock().unwrap(),
        vec![(
            "a1".to_string(),
            "ws1".to_string(),
            "board_create".to_string()
        )]
    );
}

#[test]
fn other_ops_are_not_handled_here() {
    let (_d, dir, token) = setup("a1");
    assert!(handle(
        &dir,
        &terminal("ws1"),
        None,
        None,
        &req("a1", "acp.board_list", &token)
    )
    .is_none());
    assert!(handle(
        &dir,
        &terminal("ws1"),
        None,
        None,
        &req("a1", "term.new", &token)
    )
    .is_none());
}

#[test]
fn refused_without_the_tabs_token() {
    let (_d, dir, _token) = setup("a1");
    let (_d2, _dir2, other) = setup("a2");
    let tools = FakeTools::default();
    for (agent, token) in [
        ("a1", ""),
        ("a1", "nope"),
        ("a1", other.as_str()),
        ("a2", "x"),
    ] {
        let r = handle(
            &dir,
            &terminal("ws1"),
            Some(&tools),
            None,
            &req(agent, "tab.board_list", token),
        )
        .unwrap();
        assert!(!r.ok);
        assert_eq!(r.error.unwrap().code, "unauthorized");
    }
    assert!(tools.calls.lock().unwrap().is_empty());
}

#[test]
fn ticket_agents_chat_tabs_and_non_board_tools_are_refused() {
    let (_d, dir, token) = setup("a1");
    let refused = |caller: &dyn Fn(&str) -> Option<(AgentKind, String)>,
                   tools: Option<&dyn TicketTools>,
                   op: &str| {
        let r = handle(&dir, caller, tools, None, &req("a1", op, &token)).unwrap();
        assert!(!r.ok, "{op}");
        assert_eq!(r.error.unwrap().code, "unsupported", "{op}");
    };
    let plain = FakeTools::default();
    let worked_a_ticket = FakeTools {
        history: vec!["a1".into()],
        ..Default::default()
    };
    // A tab that ever worked a ticket never gets them.
    refused(&terminal("ws1"), Some(&worked_a_ticket), "tab.board_list");
    // Only terminal Claude tabs: not a shell tab, not a chat (ACP) tab, not an unknown agent.
    refused(
        &|_| Some((AgentKind::Shell, "ws1".into())),
        Some(&plain),
        "tab.board_list",
    );
    refused(
        &|_| Some((AgentKind::Acp, "ws1".into())),
        Some(&plain),
        "tab.board_list",
    );
    refused(&|_| None, Some(&plain), "tab.board_list");
    // Board not started.
    refused(&terminal("ws1"), None, "tab.board_list");
    // Only board_* tools: no ticket or subagent tools through this door.
    refused(
        &terminal("ws1"),
        Some(&plain),
        "tab.ticket_submit_for_review",
    );
    refused(&terminal("ws1"), Some(&plain), "tab.spawn_agent");
    assert!(plain.calls.lock().unwrap().is_empty());
    assert!(worked_a_ticket.calls.lock().unwrap().is_empty());
}

fn about(data: &Path) -> AboutYou {
    AboutYou::new(data, Some(data.join("claude")), Box::new(|_| {}))
}

fn suggest(token: &str) -> Request {
    let mut r = req("a1", "tab.suggest_rule", token);
    r.args["text"] = json!("Be brief");
    r
}

#[test]
fn terminal_tab_suggests_a_rule() {
    let (d, dir, token) = setup("a1");
    let about = about(d.path());
    let tools = FakeTools::default();
    let r = handle(&dir, &terminal("ws1"), None, Some(&about), &suggest(&token)).unwrap();
    assert!(r.ok, "{r:?}");
    assert!(r.data.unwrap()["text"]
        .as_str()
        .unwrap()
        .starts_with("Suggested."));
    let waiting = about.dto().suggestions;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].agent_id, "a1");
    assert!(tools.calls.lock().unwrap().is_empty());
    let mut empty = suggest(&token);
    empty.args["text"] = json!(" ");
    let r = handle(&dir, &terminal("ws1"), None, Some(&about), &empty).unwrap();
    assert_eq!(r.error.unwrap().code, "rules");
}

#[test]
fn suggest_rule_needs_the_tabs_token() {
    let (d, dir, _token) = setup("a1");
    let about = about(d.path());
    let r = handle(&dir, &terminal("ws1"), None, Some(&about), &suggest("nope")).unwrap();
    assert_eq!(r.error.unwrap().code, "unauthorized");
    assert!(about.dto().suggestions.is_empty());
}

#[test]
fn shell_and_chat_tabs_cannot_use_tab_suggest_rule() {
    let (d, dir, token) = setup("a1");
    let about = about(d.path());
    let refused = |kind: AgentKind, about: Option<&AboutYou>| {
        let r = handle(
            &dir,
            &move |_| Some((kind, "ws1".to_string())),
            None,
            about,
            &suggest(&token),
        )
        .unwrap();
        assert_eq!(r.error.unwrap().code, "unsupported");
    };
    refused(AgentKind::Shell, Some(&about));
    refused(AgentKind::Acp, Some(&about));
    refused(AgentKind::Claude, None);
    assert!(about.dto().suggestions.is_empty());
}
