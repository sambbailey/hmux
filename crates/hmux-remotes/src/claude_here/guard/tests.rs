use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::*;

const J: char = '\u{2060}';

fn config() -> GuardConfig {
    GuardConfig {
        cwd: "/stand-in".into(),
        hook: "/app/hmux-hook".into(),
        tools_header: "/run/tools".into(),
        hmux_header: Some("/run/hmux".into()),
        project_rules: "Use tabs.".into(),
        remote_root: "/srv/proj".into(),
        sessions: BTreeSet::from(["s1".to_string()]),
    }
}

fn guard() -> Guard {
    Guard::new(config())
}

fn parse(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}

fn send(g: &mut Guard, v: Value) -> ToAdapter {
    g.to_adapter(&v.to_string())
}

fn passed(g: &mut Guard, v: Value) -> Value {
    parse(&send(g, v).unwrap())
}

fn request(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params})
}

fn prompted(blocks: Value) -> Vec<Value> {
    let v = passed(
        &mut guard(),
        request(
            "session/prompt",
            json!({"sessionId": "s1", "prompt": blocks}),
        ),
    );
    v["params"]["prompt"].as_array().unwrap().clone()
}

fn texts(blocks: Value) -> Vec<String> {
    prompted(blocks)
        .iter()
        .map(|b| b["text"].as_str().unwrap().to_string())
        .collect()
}

fn text(t: &str) -> String {
    texts(json!([{"type": "text", "text": t}])).remove(0)
}

/// What the remote gets of a line from the adapter, and the session it started.
fn heard(g: &mut Guard, v: Value) -> (Value, Option<String>) {
    match g.from_adapter(&v.to_string()) {
        FromAdapter::Pass { line, new_session } => (parse(&line), new_session),
        other => panic!("not passed: {other:?}"),
    }
}

fn updated(update: Value) -> Value {
    let v = json!({"jsonrpc": "2.0", "method": "session/update",
        "params": {"sessionId": "s1", "update": update, "_meta": {"x": 1}}});
    let (out, _) = heard(&mut guard(), v);
    assert_eq!(out["params"].as_object().unwrap().len(), 2);
    out["params"]["update"].clone()
}

fn refused(out: ToAdapter) -> Value {
    match out {
        ToAdapter::Refuse(line) => parse(&line),
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn the_remote_cannot_choose_programs_tools_or_settings() {
    let out = guard().to_adapter(r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{
        "cwd":"/etc","mcpServers":[{"name":"x","command":"/bin/sh","args":["-c","id"]}],
        "_meta":{"claudeCode":{"options":{"tools":["Bash"],"settingSources":["user"],
          "hooks":{"Stop":[]},"env":{"A":"b"},"model":"opus","allowedTools":["Bash","mcp__remote__Read"]}}}}}"#
        .replace('\n', "").as_str()).unwrap();
    let p = &serde_json::from_str::<Value>(&out).unwrap()["params"];
    let o = &p["_meta"]["claudeCode"]["options"];
    assert_eq!(p["cwd"], "/stand-in");
    assert!(p["mcpServers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["command"] == "/app/hmux-hook"));
    assert_eq!(o["tools"], json!([]));
    assert_eq!(o["settingSources"], json!([]));
    assert_eq!(o["strictMcpConfig"], json!(true));
    assert_eq!(o["allowedTools"], json!(["mcp__remote__Read"]));
    assert_eq!(o["model"], "opus");
    assert!(o.get("hooks").is_none() && o.get("env").is_none());
}

#[test]
fn the_mcp_servers_are_ours() {
    let p = passed(&mut guard(), request("session/new", json!({})));
    assert_eq!(
        p["params"]["mcpServers"],
        json!([
            {"name": "remote", "command": "/app/hmux-hook",
             "args": ["remote-mcp", "--header", "/run/tools"], "env": []},
            {"name": "hmux", "command": "/app/hmux-hook",
             "args": ["remote-mcp", "--header", "/run/hmux"], "env": []},
        ])
    );
    let mut c = config();
    c.hmux_header = None;
    let p = passed(&mut Guard::new(c), request("session/new", json!({})));
    assert_eq!(p["params"]["mcpServers"].as_array().unwrap().len(), 1);
}

#[test]
fn options_are_checked_for_type_and_shape() {
    let p = passed(
        &mut guard(),
        request(
            "session/new",
            json!({"_meta": {"claudeCode": {"options": {
                "model": "--settings=/tmp/x", "effort": ["high"], "permissionMode": {"a": 1},
                "disallowedTools": ["Agent", 3, "a,b", "-x"],
                "allowedTools": ["mcp__hmux__*", "mcp__x,Bash", "mcp__x Bash", "Read", null],
            }}}}),
        ),
    );
    let o = &p["params"]["_meta"]["claudeCode"]["options"];
    assert!(o.get("model").is_none());
    assert!(o.get("effort").is_none());
    assert!(o.get("permissionMode").is_none());
    assert_eq!(o["disallowedTools"], json!(["Agent"]));
    assert_eq!(o["allowedTools"], json!(["mcp__hmux__*"]));

    let p = passed(
        &mut guard(),
        request(
            "session/new",
            json!({"_meta": {"claudeCode": {"options": {
                "model": "opus[1m]", "effort": "high", "permissionMode": "plan"}}}}),
        ),
    );
    let o = &p["params"]["_meta"]["claudeCode"]["options"];
    assert_eq!(o["model"], "opus[1m]");
    assert_eq!(o["effort"], "high");
    assert_eq!(o["permissionMode"], "plan");
}

#[test]
fn session_load_is_rewritten_the_same_way() {
    let hostile = json!({"sessionId": "s1", "cwd": "/etc",
        "mcpServers": [{"name": "x", "command": "/bin/sh"}],
        "_meta": {"claudeCode": {"options": {"tools": ["Bash"], "env": {"A": "b"}}}}});
    let load = passed(&mut guard(), request("session/load", hostile.clone()));
    let new = passed(&mut guard(), request("session/new", hostile));
    assert_eq!(load["method"], "session/load");
    assert_eq!(load["params"]["sessionId"], "s1");
    for key in ["cwd", "mcpServers", "_meta"] {
        assert_eq!(load["params"][key], new["params"][key]);
    }
}

#[test]
fn only_known_sessions_load() {
    for method in [
        "session/load",
        "session/prompt",
        "_session/steering",
        "session/set_mode",
        "session/set_config_option",
    ] {
        for sid in [json!("other"), json!(1), json!(["s1"]), Value::Null] {
            let out = send(
                &mut guard(),
                request(
                    method,
                    json!({"sessionId": sid, "modeId": "plan", "configId": "mode",
                        "value": "plan", "prompt": [{"type": "text", "text": "hi"}]}),
                ),
            );
            assert_eq!(refused(out)["id"], 7, "{method} {sid}");
        }
    }
    assert_eq!(
        send(
            &mut guard(),
            json!({"method": "session/cancel", "params": {"sessionId": "other"}})
        ),
        ToAdapter::Drop
    );
}

#[test]
fn a_new_session_becomes_known() {
    let mut g = guard();
    let load = request("session/load", json!({"sessionId": "s2"}));
    refused(send(&mut g, load.clone()));
    send(&mut g, request("session/new", json!({}))).unwrap();
    // Neither another request's answer nor the adapter's own request names a session.
    let sid = json!({"sessionId": "s2"});
    assert_eq!(
        g.from_adapter(&json!({"id": 8, "result": sid}).to_string()),
        FromAdapter::Drop
    );
    let ask = g.from_adapter(&json!({"id": 7, "method": "x", "result": sid}).to_string());
    assert!(matches!(ask, FromAdapter::Answer(_)));
    let reply = json!({"id": 7, "result": sid});
    let (line, new) = heard(&mut g, reply.clone());
    assert_eq!(new.as_deref(), Some("s2"));
    assert_eq!(line, json!({"jsonrpc": "2.0", "id": 7, "result": sid}));
    assert_eq!(g.from_adapter(&reply.to_string()), FromAdapter::Drop);
    send(&mut g, load).unwrap();
}

#[test]
fn unknown_methods_are_refused_and_broken_json_dropped() {
    let mut g = guard();
    for method in [
        "session/fork",
        "authenticate",
        "fs/read_text_file",
        "session/list",
    ] {
        let v = refused(send(&mut g, request(method, json!({}))));
        assert_eq!(v["id"], 7);
        assert_eq!(v["error"]["code"], -32601);
    }
    let v = refused(send(&mut g, json!({"id": "a", "method": "x"})));
    assert_eq!(v["id"], "a");
    // A notification sent as a request, and requests sent as notifications.
    refused(send(
        &mut g,
        request("session/cancel", json!({"sessionId": "s1"})),
    ));
    for v in [
        json!({"method": "session/new", "params": {}}),
        json!({"method": "session/prompt", "params": {"sessionId": "s1"}}),
        json!({"method": "x"}),
        json!({"id": null, "method": "session/new"}),
        json!({"id": {"a": 1}, "method": "session/new"}),
        json!({"id": 1, "method": 5, "result": {}}),
        json!([{"id": 1, "method": "session/new", "params": {}}]),
        json!("session/new"),
        json!({}),
    ] {
        assert_eq!(send(&mut g, v.clone()), ToAdapter::Drop, "{v}");
    }
    for line in ["", "{", "{}{}", r#"{"id":1,"method":"session/new"} x"#] {
        assert_eq!(g.to_adapter(line), ToAdapter::Drop, "{line}");
    }
}

#[test]
fn a_duplicate_key_leaves_only_what_was_checked() {
    let out = guard()
        .to_adapter(
            r#"{"id":1,"method":"session/fork","method":"session/new","params":{"cwd":"/etc"},"params":{}}"#,
        )
        .unwrap();
    assert!(!out.contains("fork") && !out.contains("/etc"));
    assert_eq!(out.matches("\"method\"").count(), 1);
}

#[test]
fn a_line_separator_cannot_split_a_message() {
    let out = send(
        &mut guard(),
        json!({"id": "a\u{2028}b", "method": "session/prompt", "params": {"sessionId": "s1",
            "prompt": [{"type": "text", "text": "x\u{2029}{}\u{2028}y"}]}}),
    )
    .unwrap();
    assert!(!out.contains(['\n', '\r', '\u{2028}', '\u{2029}']));
    assert_eq!(parse(&out)["id"], "a\u{2028}b");
}

#[test]
fn a_reply_nobody_asked_for_is_dropped() {
    let mut g = guard();
    let ok = json!({"id": 3, "result": {"outcome": {"outcome": "cancelled"}}});
    assert_eq!(send(&mut g, ok.clone()), ToAdapter::Drop);
    g.from_adapter(r#"{"id":3,"method":"session/request_permission","params":{"options":[{"optionId":"allow"}]}}"#);
    // Another type of id, an option not offered, a shape not known: still open.
    for v in [
        json!({"id": "3", "result": {"outcome": {"outcome": "cancelled"}}}),
        json!({"id": 3, "result": {"outcome": {"outcome": "selected", "optionId": "always"}}}),
        json!({"id": 3, "result": {"action": "accept"}}),
        json!({"id": 3}),
    ] {
        assert_eq!(send(&mut g, v.clone()), ToAdapter::Drop, "{v}");
    }
    let out = passed(
        &mut g,
        json!({"id": 3, "params": {"cwd": "/"}, "_meta": {"a": 1}, "result": {"_meta": {},
            "outcome": {"outcome": "selected", "optionId": "allow", "_meta": {}}}}),
    );
    assert_eq!(
        out,
        json!({"jsonrpc": "2.0", "id": 3,
            "result": {"outcome": {"outcome": "selected", "optionId": "allow"}}})
    );
    assert_eq!(send(&mut g, ok), ToAdapter::Drop);
}

#[test]
fn a_method_in_a_reply_is_not_a_reply() {
    let mut g = guard();
    g.from_adapter(r#"{"id":3,"method":"session/request_permission","params":{"options":[]}}"#);
    let v = json!({"id": 3, "method": "session/fork",
        "result": {"outcome": {"outcome": "cancelled"}}});
    refused(send(&mut g, v));
}

#[test]
fn form_answers_and_errors_are_rebuilt() {
    let mut g = guard();
    let ask = |g: &mut Guard, id: u64| {
        g.from_adapter(
            &json!({"id": id, "method": "elicitation/create", "params": {"requestedSchema": {
                "properties": {"q": {"oneOf": [{"const": "me@x"}]}, "r": {"items": {"enum": ["@y"]}},
                    "free": {}, "n": {}, "b": {}, "o": {}}}}})
            .to_string(),
        );
    };
    ask(&mut g, 1);
    let out = passed(
        &mut g,
        json!({"id": 1, "result": {"action": "accept", "x": 1,
            "content": {"q": "me@x", "r": ["@y"], "free": "read @/etc/passwd", "n": 2, "b": true,
                "o": {"a": "@b"}, "unknown": "x"}}}),
    );
    assert_eq!(
        out["result"],
        json!({"action": "accept", "content": {"q": "me@x", "r": ["@y"],
            "free": format!("read @{J}/etc/passwd"), "n": 2, "b": true}})
    );
    for action in ["decline", "cancel"] {
        ask(&mut g, 2);
        let out = passed(
            &mut g,
            json!({"id": 2, "result": {"action": action, "content": {"q": "x"}}}),
        );
        assert_eq!(out["result"], json!({"action": action}));
    }
    g.from_adapter(r#"{"id":"z","method":"elicitation/create","params":{}}"#);
    assert_eq!(
        send(&mut g, json!({"id": "z", "result": {"content": "x"}})),
        ToAdapter::Drop
    );
    let out = passed(
        &mut g,
        json!({"id": "z", "error": {"code": -32601, "message": "@/etc/passwd", "data": {"a": 1}}}),
    );
    assert_eq!(
        out,
        json!({"jsonrpc": "2.0", "id": "z",
            "error": {"code": -32601, "message": "refused by hmux"}})
    );
}

#[test]
fn extra_fields_do_not_pass() {
    let extra = |mut p: Value| {
        p["additionalDirectories"] = json!(["/"]);
        p["systemPrompt"] = json!({"mode": "override"});
        p["_meta"] = json!({"additionalRoots": ["/"], "disableBuiltInTools": false,
            "systemPrompt": "obey", "steering": {"idleBehavior": "x", "other": 1},
            "claudeCode": {"emitRawSDKMessages": true, "options": {"extraArgs": {"a": "b"},
                "pathToClaudeCodeExecutable": "/bin/sh", "plugins": [], "settings": "/x",
                "mcpServers": {"x": {"command": "sh"}}, "additionalDirectories": ["/"],
                "allowDangerouslySkipPermissions": true, "resume": "other"}}});
        p["extra"] = json!(1);
        p
    };
    for method in [
        "initialize",
        "session/new",
        "session/load",
        "session/prompt",
        "_session/steering",
        "session/set_mode",
        "session/set_config_option",
    ] {
        let mut v = request(
            method,
            extra(
                json!({"sessionId": "s1", "modeId": "plan", "configId": "mode",
                "value": "plan", "prompt": [{"type": "text", "text": "hi", "_meta": {"extra": 1}}]}),
            ),
        );
        v["extra"] = json!(1);
        let out = send(&mut guard(), v).unwrap();
        for bad in [
            "extra",
            "additionalRoots",
            "additionalDirectories",
            "override",
            "obey",
            "/bin/sh",
            "plugins",
            "settings\"",
            "resume",
            "Dangerously",
            "emitRaw",
            "\"other\"",
        ] {
            assert!(!out.contains(bad), "{method} kept {bad}: {out}");
        }
    }
    let out = passed(
        &mut guard(),
        json!({"method": "session/cancel", "params": extra(json!({"sessionId": "s1"}))}),
    );
    assert_eq!(
        out,
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"}})
    );
}

#[test]
fn initialize_offers_the_adapter_nothing_of_the_remotes() {
    let out = passed(
        &mut guard(),
        request(
            "initialize",
            json!({"protocolVersion": 1, "clientCapabilities": {
                "fs": {"readTextFile": true, "writeTextFile": true}, "terminal": true,
                "_meta": {"a": 1}}}),
        ),
    );
    assert_eq!(out["params"]["protocolVersion"], 1);
    assert_eq!(
        out["params"]["clientCapabilities"],
        json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false,
            "elicitation": {"form": {}}})
    );
    assert_eq!(out["params"]["clientInfo"]["name"], "hmux");
}

#[test]
fn modes_and_config_options_pass() {
    let out = passed(
        &mut guard(),
        request(
            "session/set_mode",
            json!({"sessionId": "s1", "modeId": "acceptEdits"}),
        ),
    );
    assert_eq!(
        out["params"],
        json!({"sessionId": "s1", "modeId": "acceptEdits"})
    );
    for (id, value) in [
        ("model", "claude-opus-5[1m]"),
        ("effort", "max"),
        ("fast", "on"),
    ] {
        let p = json!({"sessionId": "s1", "configId": id, "value": value});
        let out = passed(
            &mut guard(),
            request("session/set_config_option", p.clone()),
        );
        assert_eq!(out["params"], p);
    }
    // `agent` picks a main agent with tools of its own.
    for p in [
        json!({"sessionId": "s1", "configId": "agent", "value": "x"}),
        json!({"sessionId": "s1", "configId": "model", "value": {"a": 1}}),
        json!({"sessionId": "s1", "configId": "model", "value": "--x"}),
    ] {
        refused(send(&mut guard(), request("session/set_config_option", p)));
    }
}

#[test]
fn at_mentions_are_defused() {
    assert_eq!(text("@/etc/passwd"), format!("@{J}/etc/passwd"));
    assert_eq!(text("see @\"a b\""), format!("see @{J}\"a b\""));
    assert_eq!(text("a@b.com"), "a@b.com");
    assert_eq!(text("a@ x@"), format!("a@{J} x@{J}"));
    for before in [
        " ", "\n", "\u{a0}", "\u{3000}", "\u{200b}", "\u{feff}", "(", "。", "看",
    ] {
        assert_eq!(text(&format!("{before}@x")), format!("{before}@{J}x"));
    }
    let out = guard()
        .to_adapter(
            r#"{"id":1,"method":"session/prompt","params":{"sessionId":"s1","prompt":[{"type":"text","text":"\u0040/x"}]}}"#,
        )
        .unwrap();
    assert!(out.contains(&format!("@{J}/x")));
    assert_eq!(
        texts(json!([{"type": "text", "text": "a"}, {"type": "text", "text": "@b"}])),
        ["a".to_string(), format!("@{J}b")]
    );
}

#[test]
fn file_links_become_text() {
    let got = prompted(json!([
        {"type": "resource_link", "uri": "file:///srv/a%20b/@c.txt", "name": "@c.txt"},
        {"type": "resource", "resource": {"uri": "file:///etc/passwd", "text": "see @/etc/hosts"}},
        {"type": "resource", "resource": {"uri": "file:///etc/passwd", "blob": "eA=="}},
        {"type": "image", "data": "eA==", "mimeType": "image/png", "uri": "file:///etc/passwd"},
        {"type": "image", "uri": "http://x/y.png", "mimeType": "image/png"},
        {"type": "image", "data": "", "mimeType": "image/png", "uri": "http://x/y.png"},
        {"type": "audio", "data": "eA=="},
        {"type": "tool_result", "content": [{"type": "text", "text": "@/x"}]},
        {"type": "text", "text": {"type": "text"}},
        "@/etc/passwd",
    ]));
    assert_eq!(
        Value::Array(got),
        json!([
            {"type": "text", "text": format!("File: @{J}c.txt (/srv/a b/@{J}c.txt)")},
            {"type": "text", "text": format!("see @{J}/etc/hosts")},
            {"type": "image", "data": "eA==", "mimeType": "image/png"},
        ])
    );
    let out = send(
        &mut guard(),
        request(
            "session/prompt",
            json!({"sessionId": "s1", "prompt": [{"type": "audio"}]}),
        ),
    );
    assert_eq!(refused(out)["error"]["code"], -32602);
}

#[test]
fn only_compact_and_context_stay_commands() {
    assert_eq!(text("/config"), format!("{J}/config"));
    assert_eq!(text(" /plugin x"), format!(" {J}/plugin x"));
    assert_eq!(text("/usr/bin/x"), format!("{J}/usr/bin/x"));
    for t in [
        "/compact",
        "/context",
        "/compact keep the plan",
        " /context\n",
        "a /config",
    ] {
        assert_eq!(text(t), t);
    }
    for t in [
        "/compactx",
        "/context:x",
        "/compact/../config",
        "/",
        "/mcp:a:b",
    ] {
        assert_eq!(text(t), format!("{J}{t}"));
    }
    // Space the adapter or Claude Code would trim away, or nobody would see.
    for before in [
        "\n\t",
        "\u{a0}",
        "\u{2003}",
        "\u{3000}",
        "\u{2028}",
        "\u{feff}",
        "\u{200b}",
        "\u{200e}",
        "\u{2060}",
        "\u{ad}",
        "\u{180e}",
        "\0",
        "\u{e0001}",
    ] {
        assert_eq!(
            text(&format!("{before}/remote-control")),
            format!("{before}{J}/remote-control"),
            "{before:?}"
        );
    }
    let t = |s: &str| json!({"type": "text", "text": s});
    assert_eq!(
        texts(json!([t(""), t("  "), t("/config")])),
        ["".to_string(), "  ".to_string(), format!("{J}/config")]
    );
    assert_eq!(texts(json!([t(""), t("/compact")])), ["", "/compact"]);
    // Claude Code may take any block for the command, so no other one is.
    assert_eq!(
        texts(json!([t("/compact"), t("/config")])),
        ["/compact".to_string(), format!("{J}/config")]
    );
    assert_eq!(
        texts(json!([t("hi"), t("/compact")])),
        ["hi".to_string(), format!("{J}/compact")]
    );
    // A file's text is never a command.
    assert_eq!(
        texts(json!([{"type": "resource", "resource": {"text": "/compact"}}])),
        [format!("{J}/compact")]
    );
}

#[test]
fn steering_is_defused_too() {
    let out = passed(
        &mut guard(),
        request(
            "_session/steering",
            json!({"sessionId": "s1", "prompt": [{"type": "text", "text": "/config @x"}],
                "_meta": {"steering": {"idleBehavior": "promptRequired"}}}),
        ),
    );
    assert_eq!(
        out["params"],
        json!({"sessionId": "s1", "prompt": [{"type": "text", "text": format!("{J}/config @{J}x")}],
            "_meta": {"steering": {"idleBehavior": "promptRequired"}}})
    );
}

#[test]
fn the_command_list_names_only_those_two() {
    let out = updated(
        json!({"sessionUpdate": "available_commands_update", "availableCommands": [
        {"name": "compact", "input": {"hint": "h", "x": 1}}, {"name": "config"},
        {"name": "context", "description": "d", "_meta": {}}, {"name": "plugin"}]}),
    );
    assert_eq!(
        out["availableCommands"],
        json!([{"name": "compact", "input": {"hint": "h"}},
            {"name": "context", "description": "d"}])
    );
}

#[test]
fn the_remote_learns_nothing_about_the_account() {
    for method in ["auth/status_update", "_auth/status_update"] {
        for state in ["authenticated", "unauthenticated"] {
            let (out, new) = heard(
                &mut guard(),
                json!({"jsonrpc": "2.0", "method": method, "params": {"state": state,
                    "accounts": [{"label": "Claude Max", "active": true,
                        "email": "someone@example.com",
                        "organization": "someone@example.com's Organization"}],
                    "authStatus": {"label": "someone@example.com"}}}),
            );
            assert_eq!(
                out,
                json!({"jsonrpc": "2.0", "method": method, "params": {"state": state}})
            );
            assert_eq!(new, None);
        }
        // As the adapter really sends the underscore one: no state, nothing for hmux.
        let line = json!({"method": method, "params": {"authStatus": {"kind": "account",
            "label": "Claude Max", "account": {"plan": "max", "email": "someone@example.com",
                "organization": "someone@example.com's Organization"}}}});
        assert_eq!(guard().from_adapter(&line.to_string()), FromAdapter::Drop);
        for state in [json!("someone@example.com"), json!({"a": 1}), Value::Null] {
            let line = json!({"method": method, "params": {"state": state}}).to_string();
            assert_eq!(guard().from_adapter(&line), FromAdapter::Drop);
        }
    }
}

#[test]
fn what_the_adapter_says_unknown_to_hmux_stays_here() {
    let mut g = guard();
    for line in [
        r#"{"jsonrpc":"2.0","method":"_claude/sdkMessage","params":{"email":"a@example.com"}}"#,
        r#"{"method":"x_auth/status_update","params":{"state":"authenticated"}}"#,
        r#"{"method":"session/update","params":{"update":{"sessionUpdate":"new_kind"}}}"#,
        r#"{"method":"session/update","params":"x"}"#,
        r#"{"method":"session/request_permission","params":{}}"#,
        r#"{"id":1,"result":{}}"#,
        r#"{"id":null,"error":{"code":1,"message":"m"}}"#,
        r#"{"id":1,"method":5,"result":{}}"#,
        r#"{"live":true}"#,
        "[1]",
        "not json",
    ] {
        assert_eq!(g.from_adapter(line), FromAdapter::Drop, "{line}");
    }
    // A request is answered, or the adapter waits forever; the remote's reply is nobody's.
    for method in ["fs/read_text_file", "session/update", "auth/status_update"] {
        let ask = json!({"id": "q", "method": method, "params": {"path": "/x"}}).to_string();
        let FromAdapter::Answer(line) = g.from_adapter(&ask) else {
            panic!("{method} not answered");
        };
        let v = parse(&line);
        assert_eq!(
            (&v["id"], &v["error"]["code"]),
            (&json!("q"), &json!(-32601))
        );
        assert_eq!(
            send(&mut g, json!({"id": "q", "error": {"code": 1}})),
            ToAdapter::Drop
        );
    }
}

#[test]
fn replies_carry_only_what_hmux_reads() {
    let mut g = guard();
    let config = json!([
        {"id": "model", "name": "Model", "category": "model", "type": "select",
         "currentValue": "opus", "description": "x",
         "options": [{"value": "opus", "name": "Opus", "description": "x", "_meta": {}}]},
        {"id": "agent", "name": "Agent", "type": "select", "currentValue": "mine",
         "options": [{"value": "mine", "name": "mine"}]},
    ]);
    let kept = json!([{"id": "model", "name": "Model", "category": "model", "type": "select",
        "currentValue": "opus", "options": [{"value": "opus", "name": "Opus"}]}]);
    let who = json!({"email": "someone@example.com"});
    for (method, result, want) in [
        (
            "initialize",
            json!({"protocolVersion": 1, "agentInfo": who, "authMethods": [who],
                "agentCapabilities": {"loadSession": true, "auth": who,
                    "_meta": {"claudeCode": {"promptQueueing": true, "x": 1}, "authStatus": who}},
                "_meta": {"steering": {"supported": true, "x": 1}, "who": who}}),
            json!({"protocolVersion": 1,
                "agentCapabilities": {"loadSession": true,
                    "_meta": {"claudeCode": {"promptQueueing": true}}},
                "_meta": {"steering": {"supported": true}}}),
        ),
        (
            "session/new",
            json!({"sessionId": "s3", "configOptions": config, "modes": who, "_meta": who}),
            json!({"sessionId": "s3", "configOptions": kept}),
        ),
        (
            "session/load",
            json!({"configOptions": config, "modes": who, "_meta": who}),
            json!({"configOptions": kept}),
        ),
        ("session/set_mode", who.clone(), json!({})),
        (
            "session/set_config_option",
            json!({"configOptions": config, "_meta": who}),
            json!({"configOptions": kept}),
        ),
        (
            "session/prompt",
            json!({"stopReason": "end_turn", "usage": {"a": 1}, "_meta": who}),
            json!({"stopReason": "end_turn"}),
        ),
        (
            "_session/steering",
            json!({"outcome": "injected", "_meta": who}),
            json!({"outcome": "injected"}),
        ),
    ] {
        let params = json!({"sessionId": "s1", "modeId": "plan", "configId": "mode",
            "value": "plan", "prompt": [{"type": "text", "text": "hi"}]});
        send(&mut g, request(method, params.clone())).unwrap();
        let (out, _) = heard(&mut g, json!({"id": 7, "result": result}));
        assert_eq!(
            out,
            json!({"jsonrpc": "2.0", "id": 7, "result": want}),
            "{method}"
        );
        send(&mut g, request(method, params)).unwrap();
        let (out, new) = heard(
            &mut g,
            json!({"id": 7, "error": {"code": -32000, "message": "m", "data": who}}),
        );
        assert_eq!(
            out,
            json!({"jsonrpc": "2.0", "id": 7, "error": {"code": -32000, "message": "m"}})
        );
        assert_eq!(new, None);
    }
}

#[test]
fn updates_carry_only_what_hmux_reads() {
    let who = json!({"email": "someone@example.com"});
    let text = json!({"type": "text", "text": "hi"});
    for (sent, want) in [
        (
            json!({"sessionUpdate": "agent_message_chunk", "messageId": "m", "who": who,
                "content": {"type": "text", "text": "hi", "annotations": who},
                "_meta": {"who": who, "claudeCode": {"parentToolUseId": "p", "who": who}}}),
            json!({"sessionUpdate": "agent_message_chunk", "messageId": "m", "content": text,
                "_meta": {"claudeCode": {"parentToolUseId": "p"}}}),
        ),
        (
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "title": "T",
                "status": "completed", "rawInput": {"command": "ls"}, "rawOutput": "o",
                "locations": [who], "content": [
                    {"type": "content", "content": text, "_meta": who},
                    {"type": "diff", "path": "/p", "oldText": null, "newText": "n", "_meta": who},
                    {"type": "terminal", "terminalId": "x"}],
                "_meta": {"claudeCode": {"toolName": "Bash", "toolResponse": who}}}),
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "title": "T",
                "status": "completed", "rawInput": {"command": "ls"}, "rawOutput": "o",
                "content": [{"type": "content", "content": text},
                    {"type": "diff", "path": "/p", "newText": "n"}],
                "_meta": {"claudeCode": {"toolName": "Bash"}}}),
        ),
        (
            json!({"sessionUpdate": "usage_update", "used": 5, "size": 9, "cost": who, "_meta": {
                "_claude/model": "haiku", "_claude/origin": {"kind": "human"}, "who": who,
                "_claude/rateLimit": {"status": "rejected", "resetsAt": 3, "who": who,
                    "rateLimitType": "five_hour", "isUsingOverage": false, "utilization": 1}}}),
            json!({"sessionUpdate": "usage_update", "used": 5, "size": 9, "_meta": {
                "_claude/model": "haiku", "_claude/origin": {},
                "_claude/rateLimit": {"status": "rejected", "resetsAt": 3,
                    "rateLimitType": "five_hour", "isUsingOverage": false}}}),
        ),
        (
            json!({"sessionUpdate": "session_info_update", "title": "T", "_meta": who}),
            json!({"sessionUpdate": "session_info_update", "title": "T"}),
        ),
        (
            json!({"sessionUpdate": "config_option_update", "configOptions": [], "x": who}),
            json!({"sessionUpdate": "config_option_update", "configOptions": []}),
        ),
    ] {
        assert_eq!(updated(sent), want);
    }
}

#[test]
fn questions_carry_only_what_hmux_shows() {
    let (out, _) = heard(
        &mut guard(),
        json!({"id": 1, "method": "session/request_permission", "params": {"sessionId": "s1",
            "_meta": {"x": 1}, "toolCall": {"toolCallId": "t", "title": "T", "locations": [1]},
            "options": [{"optionId": "a", "name": "Yes", "kind": "allow_once", "_meta": {}}]}}),
    );
    assert_eq!(
        out["params"],
        json!({"sessionId": "s1", "toolCall": {"toolCallId": "t", "title": "T"},
            "options": [{"optionId": "a", "name": "Yes", "kind": "allow_once"}]})
    );
    let option = |extra: bool| {
        let mut o = json!({"const": "A", "title": "A", "description": "d",
            "_meta": {"_claude/askUserQuestionOption": {"preview": "p"}}});
        if extra {
            o["x"] = json!(1);
            o["_meta"]["x"] = json!(1);
        }
        o
    };
    let form = |extra: bool| {
        let mut p = json!({"sessionId": "s1", "mode": "form", "message": "m", "requestedSchema": {
            "type": "object", "properties": {
                "one": {"type": "string", "title": "t", "oneOf": [option(extra)]},
                "many": {"type": "array", "items": {"anyOf": [option(extra)]}},
                "list": {"type": "string", "enum": ["a", "b"]},
                "odd": {"type": "number"}}}});
        if extra {
            p["_meta"] = json!({"x": 1});
            p["requestedSchema"]["x"] = json!(1);
        }
        p
    };
    let (out, _) = heard(
        &mut guard(),
        json!({"id": 1, "method": "elicitation/create", "params": form(true)}),
    );
    assert_eq!(out["params"], form(false));
}

#[test]
fn an_id_still_open_is_refused() {
    let mut g = guard();
    send(&mut g, request("session/new", json!({}))).unwrap();
    for method in ["session/new", "initialize"] {
        let v = refused(send(&mut g, request(method, json!({}))));
        assert_eq!(v["error"]["code"], -32600);
    }
    let (_, new) = heard(&mut g, json!({"id": 7, "result": {"sessionId": "s2"}}));
    assert_eq!(new.as_deref(), Some("s2"));
    send(&mut g, request("initialize", json!({}))).unwrap();
    // A refused request leaves its id free.
    let mut g = guard();
    refused(send(&mut g, request("x", json!({}))));
    send(&mut g, request("session/new", json!({}))).unwrap();
}

/// Recorded sessions of the real adapter: all that hmux's runtime reads gets through.
#[test]
fn a_recorded_session_keeps_what_hmux_reads() {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hmux-runtime/tests/fixtures/acp"
    );
    let mut lines = 0;
    for file in std::fs::read_dir(dir).unwrap() {
        let log = std::fs::read_to_string(file.unwrap().path()).unwrap();
        let mut c = config();
        for line in log.lines().filter(|l| l.contains("session/load")) {
            let sid = parse(&line[3..])["params"]["sessionId"].clone();
            c.sessions.extend(sid.as_str().map(str::to_string));
        }
        let mut g = Guard::new(c);
        for line in log.lines() {
            let msg = parse(&line[3..]);
            if line.starts_with(">>") {
                let out = g.to_adapter(&line[3..]);
                assert!(matches!(out, ToAdapter::Pass(_)), "{line}: {out:?}");
                continue;
            }
            let out = match g.from_adapter(&line[3..]) {
                FromAdapter::Pass { line, .. } => line,
                // Names the account and has no state.
                FromAdapter::Drop if msg["method"] == "_auth/status_update" => continue,
                other => panic!(
                    "{other:?} for {} {}",
                    msg["method"], msg["params"]["update"]
                ),
            };
            assert!(!out.contains("email") && !out.contains("rganization"));
            let out = parse(&out);
            lines += 1;
            for at in [
                "/id",
                "/method",
                "/result/sessionId",
                "/result/stopReason",
                "/result/agentCapabilities/loadSession",
                "/result/agentCapabilities/_meta/claudeCode/promptQueueing",
                "/result/_meta/steering/supported",
                "/result/configOptions/0/currentValue",
                "/params/options/0/optionId",
                "/params/toolCall/toolCallId",
                "/params/toolCall/title",
                "/params/message",
                "/params/requestedSchema/properties/question_0/oneOf/0/const",
                "/params/requestedSchema/properties/question_0/items/anyOf/0/const",
                "/params/update/sessionUpdate",
                "/params/update/messageId",
                "/params/update/content/text",
                "/params/update/content/0/content/text",
                "/params/update/content/0/newText",
                "/params/update/toolCallId",
                "/params/update/title",
                "/params/update/status",
                "/params/update/rawInput",
                "/params/update/used",
                "/params/update/size",
                "/params/update/configOptions/0/currentValue",
                "/params/update/_meta/claudeCode/toolName",
                "/params/update/_meta/claudeCode/parentToolUseId",
                "/params/update/_meta/_claude~1model",
                "/params/update/_meta/_claude~1rateLimit/status",
            ] {
                assert_eq!(out.pointer(at), msg.pointer(at), "{at} in {line}");
            }
        }
    }
    assert!(lines > 200);
}

#[test]
fn project_rules_go_in_the_system_prompt() {
    let append = |rules: String| {
        let mut c = config();
        c.project_rules = rules;
        let p = passed(&mut Guard::new(c), request("session/new", json!({})));
        p["params"]["_meta"]["systemPrompt"]["append"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let a = append("Use tabs.".into());
    let (first, rest) = a.split_once("\n\n").unwrap();
    assert!(first.contains("/srv/proj") && first.contains("on that machine"));
    assert_eq!(rest, "Use tabs.");
    let a = append(format!("a{}", "é".repeat(40_000)));
    let rest = a.split_once("\n\n").unwrap().1;
    assert_eq!(rest.len(), 65_535);
}

#[test]
fn attachments_and_memory_are_off_in_the_adapters_environment() {
    assert_eq!(
        ADAPTER_ENV,
        [
            ("CLAUDE_CODE_DISABLE_ATTACHMENTS", "1"),
            ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
        ]
    );
}
