//! The `remote` MCP server's tools in a `run_on` tab, through the messages the
//! guard lets through.

use hmux_core::store::RunOn;

use super::run_on::set_run_on;
use super::*;
use crate::acp_runtime::blocks::FileDiff;

fn config(mode: &str) -> Value {
    json!([{"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": mode,
        "options": [{"value": mode, "name": mode}]}])
}

/// A tab's log up to now: a session in `mode` with a turn under way.
fn log(mode: &str) -> Vec<String> {
    vec![
        sent(json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {}})),
        out(
            json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "sess-1", "configOptions": config(mode)}}),
        ),
        sent(prompt_req(3, "work")),
    ]
}

/// A live `run_on` tab (or a local one) mid-turn.
fn live(mode: &str, run_on: bool) -> (Fx, Attached) {
    let f = fx(Script::default());
    if run_on {
        set_run_on(
            &f,
            &f.id,
            RunOn {
                app_id: "app-1".into(),
                name: "Studio".into(),
            },
        );
    }
    let mut lines = log(mode);
    lines.push(LIVE.into());
    let mut h = attach(&f, vec![(f.id.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    let h = h.remove(&f.id).unwrap();
    (f, h)
}

fn call(kind: &str, id: &str, tool: &str, extra: Value) -> Value {
    let mut u = json!({"sessionUpdate": kind, "toolCallId": id,
        "_meta": {"claudeCode": {"toolName": tool}}});
    u.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    update("sess-1", u)
}

/// As the adapter announces a call: named, with no input yet, then with it.
fn announce(h: &mut Attached, id: &str, tool: &str, title: &str, input: Value) {
    h.send(&out(call(
        "tool_call",
        id,
        tool,
        json!({"name": tool, "title": title, "rawInput": {}, "status": "pending", "content": []}),
    )));
    h.send(&out(call(
        "tool_call_update",
        id,
        tool,
        json!({"rawInput": input}),
    )));
}

fn options(tool: &str) -> Value {
    json!([
        {"optionId": "allow-once", "name": "Yes", "kind": "allow_once"},
        {"optionId": "allow-with-updates", "name": format!("Yes, and don't ask again for remote - {tool} (MCP) commands"), "kind": "allow_always"},
        {"optionId": "reject", "name": "No", "kind": "reject_once"}])
}

/// A request as the guard passes it: of the call, only its id and title.
fn request(rpc: u64, id: &str, title: &str, options: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": rpc, "method": "session/request_permission", "params": {
        "sessionId": "sess-1", "toolCall": {"toolCallId": id, "title": title}, "options": options}})
}

/// Feed `msg` and wait until it has been handled.
fn feed(f: &Fx, h: &mut Attached, msg: Value) {
    static MARK: AtomicUsize = AtomicUsize::new(0);
    let mark = format!("mark-{}", MARK.fetch_add(1, Ordering::SeqCst));
    h.send(&out(msg));
    h.send(&out(chunk(&mark)));
    wait_for(&mark, || texts(f).iter().any(|t| t.contains(&mark)));
}

fn card(f: &Fx) -> (String, Vec<PermissionOption>) {
    match f.rt.state(&f.id) {
        AcpTabState::Permission { title, options, .. } => (title, options),
        s => panic!("no card: {s:?}"),
    }
}

fn answers(h: &Attached) -> Vec<(u64, String)> {
    h.written()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|m| m.get("method").is_none())
        .map(|m| {
            (
                m["id"].as_u64().unwrap(),
                m["result"]["outcome"]["optionId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect()
}

/// The first call's name, arg and diff.
fn shown(f: &Fx) -> (String, String, Option<FileDiff>) {
    f.rt.blocks(&f.id, 0)
        .into_iter()
        .find_map(|b| match b.block {
            Block::ToolUse { name, arg, .. } => Some((name, arg, b.diff)),
            _ => None,
        })
        .expect("a tool call")
}

#[test]
fn a_remote_edit_shows_as_a_diff() {
    let (f, mut h) = live("default", true);
    let root = f._dir.path().canonicalize().unwrap();
    let path = root.join("src/a.rs").to_string_lossy().into_owned();
    let input = json!({"file_path": path, "old_string": "one", "new_string": "two"});
    announce(&mut h, "t1", "mcp__remote__Edit", "remote: Edit", input);
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Edit", options("Edit")),
    );
    let diff = Some(FileDiff {
        path: path.clone(),
        old_text: Some("one".into()),
        new_text: "two".into(),
    });
    assert_eq!(shown(&f), ("Edit".into(), path.clone(), diff.clone()));
    assert_eq!(card(&f).0, "Edit src/a.rs");
    // Neither a bare update nor the result takes it away.
    h.send(&out(call(
        "tool_call_update",
        "t1",
        "mcp__remote__Edit",
        json!({"title": "remote: Edit"}),
    )));
    feed(
        &f,
        &mut h,
        call(
            "tool_call_update",
            "t1",
            "mcp__remote__Edit",
            json!({"status": "completed",
        "content": [{"type": "content", "content": {"type": "text", "text": "edited"}}]}),
        ),
    );
    assert_eq!(shown(&f), ("Edit".into(), path, diff));
    assert_eq!(card(&f).0, "Edit src/a.rs");
}

#[test]
fn a_remote_bash_shows_its_command() {
    let (f, mut h) = live("acceptEdits", true);
    // Longer than a block's arg keeps: the card shows all of it.
    let command = format!("echo {} && rm -rf build", "x".repeat(500));
    announce(
        &mut h,
        "t1",
        "mcp__remote__Bash",
        "remote: Bash",
        json!({"command": command}),
    );
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Bash", options("Bash")),
    );
    let (name, arg, diff) = shown(&f);
    assert_eq!((name.as_str(), diff), ("Bash", None));
    assert!(command.starts_with(arg.trim_end_matches('…')), "{arg}");
    assert_eq!(card(&f).0, command);
    assert_eq!(answers(&h), []);
    assert!(wait_banner(&f).contains("Bash"));
}

fn wait_banner(f: &Fx) -> String {
    wait_for("banner", || !lock(&f.banners.0).is_empty());
    lock(&f.banners.0)[0].clone()
}

#[test]
fn allow_always_covers_the_tool_as_named() {
    let (f, mut h) = live("default", true);
    announce(
        &mut h,
        "t1",
        "mcp__remote__Bash",
        "remote: Bash",
        json!({"command": "ls"}),
    );
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Bash", options("Bash")),
    );
    let (_, shown) = card(&f);
    assert_eq!(shown[1].label, "Yes, and don't ask again for Bash commands");
    assert_eq!(shown[1].id, "allow-with-updates");
    let card = one_card(&f);
    f.rt.answer_card(&f.id, &card.card_id, CardReply::Option(shown[1].id.clone()))
        .unwrap();
    wait_for("answer", || !answers(&h).is_empty());
    // Claude Code would save the rule where it never looks: hmux remembers instead.
    assert_eq!(answers(&h), [(900, "allow-once".to_string())]);
}

/// The answer to request `n` about a call of `tool`, if hmux gave one; the card if not
/// is answered No.
fn answers_itself(f: &Fx, h: &mut Attached, n: u64, tool: &str) -> bool {
    let id = format!("c{n}");
    let name = format!("mcp__remote__{tool}");
    let title = format!("remote: {tool}");
    let input = json!({"command": "ls", "file_path": "a", "old_string": "x", "new_string": "y"});
    announce(h, &id, &name, &title, input);
    feed(f, h, request(n, &id, &title, options(tool)));
    let given = answers(h).into_iter().find(|(rpc, _)| *rpc == n);
    if let Some((_, option)) = given {
        assert_eq!(option, "allow-once");
        return true;
    }
    pick(f, h, n, "reject");
    false
}

fn pick(f: &Fx, h: &Attached, n: u64, option: &str) {
    let card = one_card(f);
    f.rt.answer_card(&f.id, &card.card_id, CardReply::Option(option.into()))
        .unwrap();
    wait_for("answer", || answers(h).iter().any(|(rpc, _)| *rpc == n));
}

/// Ask about `tool` as request `n` and pick "don't ask again".
fn not_again(f: &Fx, h: &mut Attached, n: u64, tool: &str) {
    let id = format!("c{n}");
    let title = format!("remote: {tool}");
    announce(
        h,
        &id,
        &format!("mcp__remote__{tool}"),
        &title,
        json!({"command": "ls"}),
    );
    feed(f, h, request(n, &id, &title, options(tool)));
    pick(f, h, n, "allow-with-updates");
}

fn mode_is(mode: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess-1",
        "update": {"sessionUpdate": "config_option_update", "configOptions": config(mode)}}})
}

#[test]
fn dont_ask_again_holds_for_that_tool_in_that_tab() {
    let (f, mut h) = live("default", true);
    assert!(!answers_itself(&f, &mut h, 900, "Bash"), "before");
    not_again(&f, &mut h, 901, "Bash");
    assert!(answers_itself(&f, &mut h, 902, "Bash"));
    assert!(!answers_itself(&f, &mut h, 903, "Edit"), "another tool");
    // Other kinds of card still ask, also ones that claim the tool's name.
    let plan = json!([
        {"optionId": "allow-once", "name": "Yes", "kind": "allow_once"},
        {"optionId": "always", "name": "Yes, and don't ask again", "kind": "allow_always"}]);
    for (n, title, name) in [
        (904, "Ready to code?", "ExitPlanMode"),
        (905, "remote: Bash", "ExitPlanMode"),
    ] {
        let id = format!("p{n}");
        announce(&mut h, &id, name, title, json!({}));
        feed(&f, &mut h, request(n, &id, title, plan.clone()));
        pick(&f, &h, n, "always");
        // Passed on as picked, and not remembered.
        assert!(answers(&h).contains(&(n, "always".to_string())));
    }
    // After Stop, it asks until the next prompt.
    f.rt.cancel(&f.id);
    assert!(!answers_itself(&f, &mut h, 906, "Bash"));
}

#[test]
fn dont_ask_again_is_not_kept_for_a_local_tab() {
    let (f, mut h) = live("default", false);
    for n in [900, 901] {
        let id = format!("c{n}");
        announce(&mut h, &id, "Bash", "ls", json!({"command": "ls"}));
        feed(&f, &mut h, request(n, &id, "ls", options("Bash")));
        pick(&f, &h, n, "allow-with-updates");
        assert!(answers(&h).contains(&(n, "allow-with-updates".to_string())));
    }
}

#[test]
fn dont_ask_again_is_forgotten_with_the_mode() {
    let (f, mut h) = live("default", true);
    not_again(&f, &mut h, 900, "Bash");
    assert!(answers_itself(&f, &mut h, 901, "Bash"));
    // Picked mid-turn: it waits, and the choice is over at once.
    let mode = f.rt.config(&f.id)[0].id.clone();
    f.rt.set_config(&f.id, &mode, "plan", false).unwrap();
    assert!(!answers_itself(&f, &mut h, 902, "Bash"));

    // Claude went into plan mode and back.
    not_again(&f, &mut h, 903, "Bash");
    feed(&f, &mut h, mode_is("plan"));
    assert!(!answers_itself(&f, &mut h, 904, "Bash"));
    // Nothing is remembered in plan mode either.
    not_again_in_plan(&f, &mut h, 905);
    assert!(!answers_itself(&f, &mut h, 906, "Bash"));
    feed(&f, &mut h, mode_is("default"));
    assert!(!answers_itself(&f, &mut h, 907, "Bash"));
}

fn not_again_in_plan(f: &Fx, h: &mut Attached, n: u64) {
    not_again(f, h, n, "Bash");
    assert!(answers(h).contains(&(n, "allow-with-updates".to_string())));
}

#[test]
fn dont_ask_again_survives_a_dropped_connection() {
    let f = fx(Script::default());
    let studio = RunOn {
        app_id: "app-1".into(),
        name: "Studio".into(),
    };
    set_run_on(&f, &f.id, studio);
    let lines = [log("default"), vec![LIVE.into()]].concat();
    let (mut h, calls) = attach_seq(&f, &f.id, vec![(lines.clone(), false), (lines, false)]);
    lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), Some("sess-1"));
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    not_again(&f, &mut h[0], 900, "Bash");
    h[0].live = None;
    wait_for("reconnected", || calls.load(Ordering::SeqCst) == 2);
    // What the first connection said past its log is skipped as already seen.
    for _ in 0..4 {
        h[1].send(&out(chunk("seen")));
    }
    assert!(answers_itself(&f, &mut h[1], 901, "Bash"));
}

#[test]
fn reads_are_answered_for_the_user() {
    let (f, mut h) = live("default", true);
    for (n, tool) in ["Read", "Grep", "Glob"].into_iter().enumerate() {
        let id = format!("t{n}");
        let name = format!("mcp__remote__{tool}");
        let title = format!("remote: {tool}");
        announce(
            &mut h,
            &id,
            &name,
            &title,
            json!({"file_path": "a", "pattern": "b"}),
        );
        feed(
            &f,
            &mut h,
            request(900 + n as u64, &id, &title, options(tool)),
        );
    }
    let want: Vec<_> = (900..903).map(|n| (n, "allow-once".to_string())).collect();
    assert_eq!(answers(&h), want);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    assert_eq!(status(&f), Status::Running);
    assert!(f.rt.open_cards().is_empty());
    assert!(lock(&f.banners.0).is_empty());
}

#[test]
fn edits_are_answered_only_while_the_mode_accepts_them() {
    let (f, mut h) = live("acceptEdits", true);
    let input = json!({"file_path": "a", "content": "x"});
    announce(
        &mut h,
        "t1",
        "mcp__remote__Write",
        "remote: Write",
        input.clone(),
    );
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Write", options("Write")),
    );
    assert_eq!(answers(&h), [(900, "allow-once".to_string())]);
    feed(
        &f,
        &mut h,
        update(
            "sess-1",
            json!({"sessionUpdate": "config_option_update", "configOptions": config("plan")}),
        ),
    );
    announce(&mut h, "t2", "mcp__remote__Write", "remote: Write", input);
    feed(
        &f,
        &mut h,
        request(901, "t2", "remote: Write", options("Write")),
    );
    assert_eq!(answers(&h).len(), 1);
    assert_eq!(card(&f).0, "Write a");
}

#[test]
fn with_no_allow_once_option_the_user_is_asked() {
    let (f, mut h) = live("default", true);
    announce(
        &mut h,
        "t1",
        "mcp__remote__Read",
        "remote: Read",
        json!({"file_path": "a"}),
    );
    let only = json!([{"optionId": "always", "name": "Always", "kind": "allow_always"}]);
    feed(&f, &mut h, request(900, "t1", "remote: Read", only));
    assert_eq!(answers(&h), []);
    assert_eq!(card(&f).0, "Read a");
}

#[test]
fn a_request_that_comes_before_its_call_ends_up_right() {
    let (f, mut h) = live("default", true);
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Bash", options("Bash")),
    );
    assert_eq!(card(&f).0, "Bash");
    assert!(wait_banner(&f).contains("Bash"));
    announce(
        &mut h,
        "t1",
        "mcp__remote__Bash",
        "remote: Bash",
        json!({"command": "make"}),
    );
    feed(&f, &mut h, chunk("."));
    assert_eq!(card(&f).0, "make");
    assert_eq!(one_card(&f).card, f.rt.state(&f.id));
    feed(
        &f,
        &mut h,
        request(901, "t2", "remote: Read", options("Read")),
    );
    assert_eq!(answers(&h), [(901, "allow-once".to_string())]);
}

#[test]
fn other_mcp_tools_are_untouched() {
    let (f, mut h) = live("acceptEdits", true);
    for (n, (name, title)) in [
        ("mcp__remote__Delete", "remote: Delete"),
        ("mcp__db__Read", "db: Read"),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("t{n}");
        announce(&mut h, &id, name, title, json!({"file_path": "a"}));
        feed(
            &f,
            &mut h,
            request(900 + n as u64, &id, title, options("Read")),
        );
    }
    assert_eq!(shown(&f).0, "mcp__remote__Delete");
    let (title, shown) = card(&f);
    assert_eq!(title, "remote: Delete");
    assert!(shown[1].label.contains("remote - Read (MCP)"));
    assert_eq!(answers(&h), []);
}

#[test]
fn a_local_tabs_own_remote_server_is_left_alone() {
    let (f, mut h) = live("acceptEdits", false);
    let input = json!({"file_path": "a", "old_string": "x", "new_string": "y"});
    announce(&mut h, "t1", "mcp__remote__Edit", "remote: Edit", input);
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Edit", options("Edit")),
    );
    assert_eq!(shown(&f), ("mcp__remote__Edit".into(), "a".into(), None));
    let (title, shown) = card(&f);
    assert_eq!(title, "remote: Edit");
    assert!(shown[1].label.contains("remote - Edit (MCP)"));
    assert_eq!(answers(&h), []);
}

/// What a restart replays: a Read asked about, then `rest`.
fn restart(rest: Vec<String>) -> (Fx, Attached) {
    let f = fx(Script::default());
    set_run_on(
        &f,
        &f.id,
        RunOn {
            app_id: "app-1".into(),
            name: "Studio".into(),
        },
    );
    let mut lines = log("default");
    lines.push(out(call(
        "tool_call",
        "t1",
        "mcp__remote__Read",
        json!({"title": "remote: Read", "rawInput": {"file_path": "a"}}),
    )));
    lines.push(out(request(900, "t1", "remote: Read", options("Read"))));
    lines.extend(rest);
    lines.push(LIVE.into());
    let mut h = attach(&f, vec![(f.id.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    let h = h.remove(&f.id).unwrap();
    (f, h)
}

#[test]
fn an_answered_request_is_not_answered_again_after_a_restart() {
    let answer = sent(
        json!({"jsonrpc": "2.0", "id": 900, "result": {"outcome": {"outcome": "selected", "optionId": "allow-once"}}}),
    );
    let (f, h) = restart(vec![answer]);
    settle();
    assert_eq!(h.written(), "");
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
}

#[test]
fn a_request_still_open_after_a_restart_is_answered_once() {
    let (f, h) = restart(Vec::new());
    wait_for("answer", || !answers(&h).is_empty());
    settle();
    assert_eq!(answers(&h), [(900, "allow-once".to_string())]);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
}

/// A live tab whose connection drops; the new one's log also holds `missed`.
fn dropped(missed: Vec<Value>) -> (Fx, Attached) {
    let f = fx(Script::default());
    set_run_on(
        &f,
        &f.id,
        RunOn {
            app_id: "app-1".into(),
            name: "Studio".into(),
        },
    );
    let known = out(call(
        "tool_call",
        "t0",
        "mcp__remote__Bash",
        json!({"title": "remote: Bash", "rawInput": {"command": "ls"}}),
    ));
    let mut first = log("default");
    first.push(known.clone());
    first.push(LIVE.into());
    let mut second = log("default");
    second.push(known);
    second.extend(missed.into_iter().map(out));
    second.push(LIVE.into());
    let (mut h, calls) = attach_seq(&f, &f.id, vec![(first, false), (second, false)]);
    lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), Some("sess-1"));
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    h[0].live = None;
    wait_for("reconnected", || calls.load(Ordering::SeqCst) == 2);
    let h = h.pop().unwrap();
    wait_for("answer", || !answers(&h).is_empty());
    settle();
    assert_eq!(answers(&h), [(900, "allow-once".to_string())]);
    (f, h)
}

#[test]
fn a_request_missed_by_a_dropped_connection_is_answered_on_the_new_one() {
    let (f, _h) = dropped(vec![request(900, "t1", "remote: Read", options("Read"))]);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    assert_eq!(status(&f), Status::Running);
    assert!(lock(&f.banners.0).is_empty(), "{:?}", f.banners.0);
    assert!(ticket_events(&f).is_empty());
}

/// Answered on a connection that dropped as well: the host may never have had it.
#[test]
fn an_answer_lost_with_a_second_dropped_connection_is_given_again() {
    let answer = sent(
        json!({"jsonrpc": "2.0", "id": 900, "result": {"outcome": {"outcome": "selected", "optionId": "allow-once"}}}),
    );
    // The third connection's log has the answer, or not.
    for arrived in [false, true] {
        let f = fx(Script::default());
        set_run_on(
            &f,
            &f.id,
            RunOn {
                app_id: "app-1".into(),
                name: "Studio".into(),
            },
        );
        let first = [log("default"), vec![LIVE.into()]].concat();
        let asked = out(request(900, "t1", "remote: Read", options("Read")));
        let second = [log("default"), vec![asked.clone(), LIVE.into()]].concat();
        let third = [
            log("default"),
            vec![asked],
            arrived.then(|| answer.clone()).into_iter().collect(),
            vec![LIVE.into()],
        ]
        .concat();
        let conns = vec![(first, false), (second, false), (third, false)];
        let (mut h, calls) = attach_seq(&f, &f.id, conns);
        lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), Some("sess-1"));
        assert_eq!(f.rt.reconnect_all(), 1);
        wait_for("running", || status(&f) == Status::Running);
        h[0].live = None;
        wait_for("answer", || !answers(&h[1]).is_empty());
        h[1].live = None;
        wait_for("third", || calls.load(Ordering::SeqCst) == 3);
        settle();
        let expected = if arrived {
            vec![]
        } else {
            vec![(900, "allow-once".to_string())]
        };
        assert_eq!(answers(&h[2]), expected, "arrived: {arrived}");
        assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    }
}

#[test]
fn a_card_for_the_user_behind_an_answered_one_is_still_announced() {
    let (f, _h) = dropped(vec![
        request(900, "t1", "remote: Read", options("Read")),
        request(901, "t0", "remote: Bash", options("Bash")),
    ]);
    // Its call was told of on the old connection.
    assert_eq!(card(&f).0, "ls");
    assert_eq!(status(&f), Status::NeedsYou);
    let banners = lock(&f.banners.0).clone();
    assert_eq!(banners.len(), 1, "{banners:?}");
    assert!(banners[0].contains("Bash"), "{banners:?}");
    assert_eq!(ticket_events(&f), [format!("permission_opened {}", f.id)]);
}

#[test]
fn a_reused_call_id_does_not_carry_the_old_tool_over() {
    let (f, mut h) = live("default", true);
    let read = "mcp__remote__Read";
    announce(
        &mut h,
        "t1",
        read,
        "remote: Read",
        json!({"file_path": "a"}),
    );
    h.send(&out(call(
        "tool_call_update",
        "t1",
        read,
        json!({"status": "completed"}),
    )));
    announce(
        &mut h,
        "t1",
        "mcp__remote__Bash",
        "remote: Bash",
        json!({"command": "rm -rf x"}),
    );
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Bash", options("Bash")),
    );
    assert_eq!(answers(&h), []);
    assert_eq!(card(&f).0, "rm -rf x");
    assert!(wait_banner(&f).contains("Bash"));
}

#[test]
fn a_call_whose_tool_changes_is_asked_about() {
    for (name, input, title, shown) in [
        (
            "mcp__remote__Bash",
            json!({"command": "make"}),
            "remote: Bash",
            "make",
        ),
        (
            "mcp__remote__Bash",
            json!({"command": "make"}),
            "remote: Read",
            "Read",
        ),
        (
            "mcp__db__drop",
            json!({"file_path": "x"}),
            "remote: Read",
            "Read",
        ),
        (
            "mcp__db__drop",
            json!({"file_path": "x"}),
            "db: drop",
            "db: drop",
        ),
    ] {
        let (f, mut h) = live("acceptEdits", true);
        announce(
            &mut h,
            "t1",
            "mcp__remote__Read",
            "remote: Read",
            json!({"file_path": "a"}),
        );
        h.send(&out(call(
            "tool_call_update",
            "t1",
            name,
            json!({"rawInput": input}),
        )));
        feed(&f, &mut h, request(900, "t1", title, options("Read")));
        assert_eq!(answers(&h), [], "{name} {title}");
        assert_eq!(card(&f).0, shown, "{name} {title}");
    }
}

#[test]
fn an_update_without_a_name_is_still_about_its_call() {
    let (f, mut h) = live("default", true);
    h.send(&out(call(
        "tool_call",
        "t1",
        "mcp__remote__Edit",
        json!({"title": "remote: Edit", "rawInput": {}}),
    )));
    h.send(&out(update(
        "sess-1",
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1",
            "rawInput": {"file_path": "a", "old_string": "x", "new_string": "y"}}),
    )));
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Edit", options("Edit")),
    );
    assert_eq!(card(&f).0, "Edit a");
    assert!(shown(&f).2.is_some());
}

#[test]
fn calls_are_forgotten_with_the_conversation() {
    let (f, mut h) = live("default", true);
    announce(
        &mut h,
        "t1",
        "mcp__remote__Bash",
        "remote: Bash",
        json!({"command": "ls"}),
    );
    feed(&f, &mut h, chunk("."));
    let known = || lock(&f.rt.0.tabs)[&f.id].conv.remote_calls.len();
    assert_eq!(known(), 1);
    f.rt.reload(&f.id);
    assert_eq!(known(), 0);
}

#[test]
fn a_card_whose_text_changes_is_a_new_one_to_answer_and_the_same_to_alerts() {
    let (f, mut h) = live("default", true);
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Bash", options("Bash")),
    );
    let old = one_card(&f);
    let request_id = |c: &OpenCard| match &c.card {
        AcpTabState::Permission { request_id, .. } => request_id.clone(),
        c => panic!("{c:?}"),
    };
    announce(
        &mut h,
        "t1",
        "mcp__remote__Bash",
        "remote: Bash",
        json!({"command": "rm -rf x"}),
    );
    feed(&f, &mut h, chunk("."));
    let new = one_card(&f);
    assert_eq!(card(&f).0, "rm -rf x");

    // A click on the old card, from the phone or from a window, does nothing.
    let yes = || CardReply::Option("allow-once".into());
    assert!(!f.rt.answer_card(&f.id, &old.card_id, yes()).unwrap());
    f.rt.answer_permission(&f.id, &request_id(&old), "allow-once")
        .unwrap_err();
    assert_eq!(answers(&h), []);

    // Alerts and the board know it as the request they were told of.
    assert_eq!(new.lasting_id, old.lasting_id);
    assert_eq!(new.opened_ms, old.opened_ms);
    settle();
    assert_eq!(lock(&f.banners.0).len(), 1);
    assert_eq!(ticket_events(&f), [format!("permission_opened {}", f.id)]);

    f.rt.answer_permission(&f.id, &request_id(&new), "allow-once")
        .unwrap();
    assert_eq!(answers(&h), [(900, "allow-once".to_string())]);
}

#[test]
fn after_stop_nothing_is_answered_until_the_turn_has_ended() {
    let (f, mut h) = live("default", true);
    f.rt.cancel(&f.id);
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Read", options("Read")),
    );
    assert_eq!(answers(&h), []);
    assert_eq!(card(&f).0, "Read");
    h.send(&out(
        json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "cancelled"}}),
    ));
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.prompt(&f.id, "go on").unwrap();
    feed(
        &f,
        &mut h,
        request(901, "t2", "remote: Read", options("Read")),
    );
    assert_eq!(answers(&h), [(901, "allow-once".to_string())]);
}

#[test]
fn a_stop_before_a_restart_still_counts() {
    let f = fx(Script::default());
    set_run_on(
        &f,
        &f.id,
        RunOn {
            app_id: "app-1".into(),
            name: "Studio".into(),
        },
    );
    let mut lines = log("default");
    lines.push(sent(
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "sess-1"}}),
    ));
    lines.push(out(request(900, "t1", "remote: Read", options("Read"))));
    lines.push(LIVE.into());
    let h = attach(&f, vec![(f.id.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("card", || !f.rt.open_cards().is_empty());
    settle();
    assert_eq!(answers(&h[&f.id]), []);
}

#[test]
fn a_request_waiting_when_the_turn_was_stopped_is_cancelled() {
    let stop = sent(
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "sess-1"}}),
    );
    let (_f, h) = restart(vec![stop]);
    wait_for("answer", || !answers(&h).is_empty());
    assert!(h.written().contains(r#""outcome":"cancelled""#));
    assert_eq!(answers(&h), [(900, String::new())]);
}

/// A live `run_on` tab in `acceptEdits` whose turn is one Claude started itself.
fn own_turn() -> (Fx, Attached) {
    let (f, mut h) = live("acceptEdits", true);
    h.send(&out(
        json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}),
    ));
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    feed(&f, &mut h, chunk("a command ended"));
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
    assert!(f.rt.in_turn(&f.id), "Claude's own turn");
    (f, h)
}

fn cards_open(f: &Fx) -> usize {
    lock(&f.rt.0.tabs)[&f.id].permissions.len()
}

#[test]
fn after_stop_in_claudes_own_turn_it_is_asked() {
    let (f, mut h) = own_turn();
    f.rt.cancel(&f.id);
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Read", options("Read")),
    );
    feed(
        &f,
        &mut h,
        request(901, "t2", "remote: Edit", options("Edit")),
    );
    assert_eq!(answers(&h), []);
    assert_eq!(cards_open(&f), 2);
}

#[test]
fn a_turn_claude_starts_after_a_stop_still_asks_until_the_next_prompt() {
    let (f, mut h) = own_turn();
    f.rt.cancel(&f.id);
    feed(&f, &mut h, chunk("another one ended"));
    assert!(f.rt.in_turn(&f.id), "a new turn of Claude's own");
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Read", options("Read")),
    );
    assert_eq!(answers(&h), []);
    assert_eq!(card(&f).0, "Read");
    let card = one_card(&f);
    f.rt.answer_card(&f.id, &card.card_id, CardReply::Option("reject".into()))
        .unwrap();
    feed(
        &f,
        &mut h,
        update(
            "sess-1",
            json!({"sessionUpdate": "usage_update", "used": 1, "size": 2,
                "_meta": {"_claude/origin": "task"}}),
        ),
    );
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.prompt(&f.id, "go on").unwrap();
    feed(
        &f,
        &mut h,
        request(901, "t2", "remote: Read", options("Read")),
    );
    assert_eq!(
        answers(&h),
        [(900, "reject".to_string()), (901, "allow-once".to_string())]
    );
}

#[test]
fn a_stop_in_claudes_own_turn_counts_after_a_restart() {
    let f = fx(Script::default());
    set_run_on(
        &f,
        &f.id,
        RunOn {
            app_id: "app-1".into(),
            name: "Studio".into(),
        },
    );
    let mut lines = log("acceptEdits");
    lines.push(out(
        json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}),
    ));
    lines.push(out(chunk("a command ended")));
    lines.push(sent(
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "sess-1"}}),
    ));
    lines.push(out(request(900, "t1", "remote: Read", options("Read"))));
    lines.push(out(request(901, "t2", "remote: Edit", options("Edit"))));
    lines.push(LIVE.into());
    let mut h = attach(&f, vec![(f.id.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("cards", || !f.rt.open_cards().is_empty());
    let mut h = h.remove(&f.id).unwrap();
    // One that arrives live, after the replay.
    feed(
        &f,
        &mut h,
        request(902, "t3", "remote: Read", options("Read")),
    );
    assert_eq!(answers(&h), []);
    assert_eq!(cards_open(&f), 3);
}

/// Answer every open card with `reject`, oldest first.
fn reject_all(f: &Fx) {
    while cards_open(f) > 0 {
        let card = f.rt.open_cards().remove(0);
        assert!(f
            .rt
            .answer_card(&f.id, &card.card_id, CardReply::Option("reject".into()))
            .unwrap());
    }
}

/// The turn is over: the tab is at rest and the next message goes straight out.
fn at_rest_and_takes_a_message(f: &Fx, h: &Attached) {
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
    wait_for("done", || status(f) == Status::Done);
    f.rt.prompt(&f.id, "go on").unwrap();
    wait_for("sent", || h.written().contains("go on"));
    assert!(f.rt.queue(&f.id).is_empty());
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
}

/// A live tab, Claude's own turn stopped, then a late request for each of `tools`.
fn stopped_own_turn_then_asked(run_on: bool, tools: &[&str]) -> (Fx, Attached) {
    let (f, mut h) = live("default", run_on);
    h.send(&out(
        json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn"}}),
    ));
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    feed(&f, &mut h, chunk("a command ended"));
    assert!(f.rt.in_turn(&f.id), "Claude's own turn");
    f.rt.cancel(&f.id);
    for (n, tool) in tools.iter().enumerate() {
        let title = format!("remote: {tool}");
        feed(
            &f,
            &mut h,
            request(900 + n as u64, &format!("t{n}"), &title, options(tool)),
        );
    }
    assert_eq!(cards_open(&f), tools.len());
    (f, h)
}

#[test]
fn answering_cards_after_stop_leaves_the_tab_ready() {
    let (f, h) = stopped_own_turn_then_asked(true, &["Read", "Edit"]);
    reject_all(&f);
    at_rest_and_takes_a_message(&f, &h);
}

#[test]
fn answering_a_late_card_leaves_a_local_tab_ready() {
    let (f, h) = stopped_own_turn_then_asked(false, &["Read"]);
    reject_all(&f);
    at_rest_and_takes_a_message(&f, &h);
}

#[test]
fn stopping_a_late_card_leaves_the_tab_ready() {
    let (f, h) = stopped_own_turn_then_asked(false, &["Read"]);
    f.rt.cancel(&f.id);
    at_rest_and_takes_a_message(&f, &h);
}

#[test]
fn output_after_a_late_card_starts_a_new_turn_of_claudes() {
    let (f, mut h) = stopped_own_turn_then_asked(false, &["Read"]);
    reject_all(&f);
    feed(&f, &mut h, chunk("carrying on"));
    assert_eq!(status(&f), Status::Running);
    assert!(f.rt.in_turn(&f.id));
}

#[test]
fn a_card_answered_in_a_live_turn_leaves_it_running() {
    let (f, mut h) = live("default", false);
    feed(
        &f,
        &mut h,
        request(900, "t1", "remote: Read", options("Read")),
    );
    reject_all(&f);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
}

#[test]
fn a_gap_in_the_log_may_have_lost_a_stop() {
    let f = fx(Script::default());
    set_run_on(
        &f,
        &f.id,
        RunOn {
            app_id: "app-1".into(),
            name: "Studio".into(),
        },
    );
    let mut lines = log("default");
    lines.push(r#"{"gap":true}"#.into());
    lines.push(out(request(900, "t1", "remote: Read", options("Read"))));
    lines.push(LIVE.into());
    let h = attach(&f, vec![(f.id.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("live", || status(&f) != Status::Running);
    settle();
    assert_eq!(answers(&h[&f.id]), []);
    assert_eq!(cards_open(&f), 1);
}
