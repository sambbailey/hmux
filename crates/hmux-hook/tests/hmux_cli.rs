//! `hmux term …` as a process, against a fake app on a private socket.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hmux_core::ipc::{HookServer, Request, Response};
use serde_json::{json, Value};

/// Fake app: records each request, answers with `reply(&request)`.
fn serve(
    dir: &Path,
    reply: impl Fn(&Request) -> Response + Send + Sync + 'static,
) -> (std::path::PathBuf, mpsc::Receiver<Request>) {
    std::fs::create_dir_all(dir).unwrap();
    let sock = dir.join("hmux.sock");
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let _h = HookServer::bind(&sock).unwrap().spawn_full(
        |_| {},
        |_| {},
        move |r| {
            let resp = reply(&r);
            let _ = tx.lock().unwrap().send(r);
            resp
        },
    );
    (sock, rx)
}

fn hmux(sock: Option<&Path>, agent: Option<&str>, args: &[&str]) -> (Output, Duration) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hmux-cli"));
    cmd.args(args);
    for p in ["HMUX_", "MAVVY_", "AGMEN_"] {
        for s in ["AGENT_ID", "SOCKET", "SPOOL"] {
            cmd.env_remove(format!("{p}{s}"));
        }
    }
    if let Some(s) = sock {
        cmd.env("HMUX_SOCKET", s);
    }
    if let Some(a) = agent {
        cmd.env("HMUX_AGENT_ID", a);
    }
    cmd.env("TMUX_PANE", "%7");
    let start = Instant::now();
    let out = cmd.stdin(Stdio::null()).output().unwrap();
    (out, start.elapsed())
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn new_prints_id_and_sends_cmd_after_double_dash() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| {
        Response::ok(r.id, json!({"id": "abc1234", "name": "dev"}))
    });
    let (out, _) = hmux(
        Some(&sock),
        Some("a1"),
        &[
            "term", "new", "dev", "--cwd", "web", "--", "npm", "run", "dev", "--port", "3000",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "abc1234");
    let r = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(
        (r.op.as_str(), r.agent_id.as_str(), r.pane.as_deref()),
        ("term.new", "a1", Some("%7"))
    );
    assert_eq!(
        r.args,
        json!({"name": "dev", "cwd": "web", "cmd": ["npm", "run", "dev", "--port", "3000"]})
    );
}

#[test]
fn new_without_cmd_omits_it() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| {
        Response::ok(r.id, json!({"id": "x", "name": "sh"}))
    });
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "new", "sh"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"name": "sh"})
    );
}

#[test]
fn ls_plain_is_tab_separated_and_json_is_the_data_array() {
    let dir = tempfile::tempdir().unwrap();
    let rows = json!([{"id": "a1", "name": "boss", "kind": "claude", "status": "idle"}, {"id": "b2", "name": "dev", "kind": "shell", "status": "running"}]);
    let r2 = rows.clone();
    let (sock, _rx) = serve(dir.path(), move |r| Response::ok(r.id, r2.clone()));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "ls"]);
    assert_eq!(
        stdout(&out),
        "a1\tboss\tclaude\tidle\nb2\tdev\tshell\trunning\n"
    );
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "ls", "--json"]);
    assert_eq!(serde_json::from_str::<Value>(&stdout(&out)).unwrap(), rows);
}

#[test]
fn read_prints_text_and_sends_tail() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| {
        Response::ok(r.id, json!({"text": "line1\nline2"}))
    });
    let (out, _) = hmux(
        Some(&sock),
        Some("a1"),
        &["term", "read", "dev", "--tail", "5"],
    );
    assert_eq!(stdout(&out), "line1\nline2\n");
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"target": "dev", "tail": 5})
    );
    let (out, _) = hmux(
        Some(&sock),
        Some("a1"),
        &["term", "read", "dev", "--tail", "lots"],
    );
    assert_eq!(out.status.code(), Some(1), "bad --tail is a usage error");
}

#[test]
fn send_text_starting_with_dash_goes_after_double_dash() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({})));
    let (out, _) = hmux(
        Some(&sock),
        Some("a1"),
        &["term", "send", "dev", "--enter", "--", "-n", "x"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"target": "dev", "text": "-n x", "enter": true})
    );
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "send", "dev", "echo hi"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"target": "dev", "text": "echo hi", "enter": false})
    );
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "send", "dev", "-n"]);
    assert_eq!(out.status.code(), Some(1), "unknown flag without --");
}

#[test]
fn close_sends_target() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({})));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "close", "dev"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"target": "dev"})
    );
}

#[test]
fn no_env_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, _rx) = serve(dir.path(), |r| Response::ok(r.id, json!([])));
    let (out, _) = hmux(Some(&sock), None, &["term", "ls"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        stderr(&out).contains("not running inside hmux"),
        "{}",
        stderr(&out)
    );
    let (out, _) = hmux(None, Some("a1"), &["term", "ls"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn dead_socket_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let (out, _) = hmux(
        Some(&dir.path().join("none.sock")),
        Some("a1"),
        &["term", "ls"],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("hmux"), "{}", stderr(&out));
}

#[test]
fn not_found_exits_3_and_other_errors_1() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, _rx) = serve(dir.path(), |r| match r.args["target"].as_str() {
        Some("ghost") => Response::err(r.id, "not_found", "no terminal named or numbered ghost"),
        _ => Response::err(r.id, "ambiguous", "dup matches several tabs: a, b"),
    });
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "read", "ghost"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(stderr(&out).contains("ghost"));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "read", "dup"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("several tabs"));
}

#[test]
fn hung_server_exits_2_within_6s() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, _rx) = serve(dir.path(), |r| {
        std::thread::sleep(Duration::from_secs(8));
        Response::ok(r.id, json!([]))
    });
    let (out, took) = hmux(Some(&sock), Some("a1"), &["term", "ls"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(took < Duration::from_secs(6), "{took:?}");
}

#[test]
fn usage_errors_exit_1() {
    for args in [
        &["term"][..],
        &["term", "bogus"],
        &["term", "new"],
        &["nope"],
        &[],
    ] {
        let (out, _) = hmux(None, None, args);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        assert!(stderr(&out).contains("usage"), "{args:?}");
    }
}

#[test]
fn ls_plain_neutralises_control_characters_in_names_from_older_stores() {
    let dir = tempfile::tempdir().unwrap();
    let rows = json!([{"id": "a1", "name": "x\nFAKE\tshell\tidle\u{1b}[31m", "kind": "shell", "status": "idle"}]);
    let (sock, _rx) = serve(dir.path(), move |r| Response::ok(r.id, rows.clone()));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "ls"]);
    let text = stdout(&out);
    assert_eq!(
        text.lines().count(),
        1,
        "one row, no forged lines: {text:?}"
    );
    assert_eq!(
        text.matches('\t').count(),
        3,
        "only the three column separators: {text:?}"
    );
    assert!(!text.contains('\u{1b}'), "no raw escape: {text:?}");
}

// ---- hmux qa ----

/// Run `hmux …` with a clean env plus `env`.
fn hmux_env(args: &[&str], env: &[(&str, &Path)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hmux-cli"));
    cmd.args(args);
    for p in ["HMUX_", "MAVVY_", "AGMEN_"] {
        for s in ["AGENT_ID", "SOCKET", "SPOOL", "QA_SOCKET"] {
            cmd.env_remove(format!("{p}{s}"));
        }
    }
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::null()).output().unwrap()
}

#[test]
fn qa_eval_sends_js_and_prints_a_string_raw() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!("hello world")));
    let out = hmux_env(
        &[
            "qa",
            "eval",
            "document.title",
            "--socket",
            sock.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), "hello world\n");
    let r = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!((r.op.as_str(), r.agent_id.as_str()), ("qa.eval", "qa"));
    assert_eq!(r.args, json!({"js": "document.title"}));
}

#[test]
fn qa_eval_json_prints_json_and_plain_prints_non_strings_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, _rx) = serve(dir.path(), |r| Response::ok(r.id, json!({"n": [1, "x"]})));
    let s = sock.to_str().unwrap();
    assert_eq!(
        stdout(&hmux_env(&["qa", "eval", "1", "--socket", s], &[])),
        "{\"n\":[1,\"x\"]}\n"
    );
    let (sock2, _rx2) = serve(&dir.path().join("b"), |r| Response::ok(r.id, json!("txt")));
    let o = hmux_env(
        &[
            "qa",
            "eval",
            "1",
            "--json",
            "--socket",
            sock2.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(stdout(&o), "\"txt\"\n", "--json always JSON");
}

#[test]
fn qa_eval_js_may_start_with_a_dash_after_double_dash() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!(-1)));
    let out = hmux_env(
        &["qa", "eval", "--socket", sock.to_str().unwrap(), "--", "-1"],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"js": "-1"})
    );
}

#[test]
fn qa_click_sends_selector_and_index() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({"clicked": true})));
    let s = sock.to_str().unwrap();
    hmux_env(&["qa", "click", ".b", "--socket", s], &[]);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"selector": ".b", "index": 0})
    );
    let out = hmux_env(&["qa", "click", ".b", "--index", "3", "--socket", s], &[]);
    assert_eq!(stdout(&out), "{\"clicked\":true}\n");
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"selector": ".b", "index": 3})
    );
}

#[test]
fn qa_key_sends_modifiers() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| {
        Response::ok(r.id, json!({"dispatched": true}))
    });
    let s = sock.to_str().unwrap();
    hmux_env(
        &[
            "qa",
            "key",
            "t",
            "--meta",
            "--shift",
            "--selector",
            "body",
            "--socket",
            s,
        ],
        &[],
    );
    let r = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(r.op, "qa.key");
    assert_eq!(
        r.args,
        json!({"key": "t", "meta": true, "shift": true, "selector": "body"})
    );
    hmux_env(&["qa", "key", "Escape", "--socket", s], &[]);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"key": "Escape"})
    );
}

#[test]
fn qa_text_prints_json_rows() {
    let dir = tempfile::tempdir().unwrap();
    let rows = json!([{"text": "High", "ariaLabel": "Effort: High"}]);
    let r2 = rows.clone();
    let (sock, rx) = serve(dir.path(), move |r| Response::ok(r.id, r2.clone()));
    let out = hmux_env(
        &[
            "qa",
            "text",
            ".effort-btn",
            "--socket",
            sock.to_str().unwrap(),
        ],
        &[],
    );
    assert_eq!(serde_json::from_str::<Value>(&stdout(&out)).unwrap(), rows);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap().args,
        json!({"selector": ".effort-btn"})
    );
}

#[test]
fn qa_app_ops_send_their_args() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({})));
    let s = sock.to_str().unwrap();
    let seen = |args: &[&str]| {
        let mut full: Vec<&str> = vec!["qa"];
        full.extend_from_slice(args);
        full.extend_from_slice(&["--socket", s]);
        assert_eq!(hmux_env(&full, &[]).status.code(), Some(0), "{args:?}");
        let r = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        (r.op, r.args)
    };
    assert_eq!(seen(&["state"]), ("qa.state".into(), json!({})));
    assert_eq!(
        seen(&["add-project", "/tmp/x", "--name", "X"]),
        (
            "qa.add_project".into(),
            json!({"path": "/tmp/x", "name": "X"})
        )
    );
    assert_eq!(
        seen(&["add-project", "/tmp/x"]),
        ("qa.add_project".into(), json!({"path": "/tmp/x"}))
    );
    assert_eq!(
        seen(&["new-agent", "w1"]),
        (
            "qa.new_agent".into(),
            json!({"workspace_id": "w1", "kind": "claude"})
        )
    );
    assert_eq!(
        seen(&["new-agent", "w1", "--kind", "shell", "--name", "t"]),
        (
            "qa.new_agent".into(),
            json!({"workspace_id": "w1", "kind": "shell", "name": "t"})
        )
    );
    assert_eq!(
        seen(&["restart-agent", "a1"]),
        ("qa.restart_agent".into(), json!({"agent_id": "a1"}))
    );
    assert_eq!(
        seen(&["select-agent", "a1"]),
        ("qa.select_agent".into(), json!({"agent_id": "a1"}))
    );
    assert_eq!(seen(&["quit"]), ("qa.quit".into(), json!({})));
}

#[test]
fn qa_works_without_agent_env_and_resolves_the_socket_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let (flag, rx_flag) = serve(&dir.path().join("flag"), |r| {
        Response::ok(r.id, json!("flag"))
    });
    let (qa_env, rx_qa) = serve(&dir.path().join("qaenv"), |r| {
        Response::ok(r.id, json!("qaenv"))
    });
    // HMUX_SOCKET is only honoured when it is a QA app's socket (inside a hmux QA tab).
    let (own, rx_own) = serve(&dir.path().join("hmux-qa-tab"), |r| {
        Response::ok(r.id, json!("own"))
    });
    let envs: [(&str, &Path); 2] = [
        ("HMUX_QA_SOCKET", qa_env.as_path()),
        ("HMUX_SOCKET", own.as_path()),
    ];
    // flag beats both
    assert_eq!(
        stdout(&hmux_env(
            &["qa", "eval", "1", "--socket", flag.to_str().unwrap()],
            &envs
        )),
        "flag\n"
    );
    // HMUX_QA_SOCKET beats HMUX_SOCKET
    assert_eq!(stdout(&hmux_env(&["qa", "eval", "1"], &envs)), "qaenv\n");
    // HMUX_SOCKET alone, from inside a QA tab; no HMUX_AGENT_ID needed
    assert_eq!(stdout(&hmux_env(&["qa", "eval", "1"], &envs[1..])), "own\n");
    for rx in [&rx_flag, &rx_qa, &rx_own] {
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(1)).unwrap().agent_id,
            "qa"
        );
    }
}

#[test]
fn qa_never_follows_a_prod_or_dev_socket_from_the_environment() {
    // Run from inside a prod or dev hmux tab: HMUX_SOCKET is that app's socket.
    let dir = tempfile::tempdir().unwrap();
    for name in ["hmux", "hmux-dev"] {
        let (sock, rx) = serve(&dir.path().join(name), |r| {
            Response::ok(r.id, json!("WRONG APP"))
        });
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        // Point the default location at an empty home so the QA default does not exist.
        let out = hmux_env(
            &["qa", "state"],
            &[("HMUX_SOCKET", sock.as_path()), ("HOME", home.as_path())],
        );
        assert_eq!(
            out.status.code(),
            Some(2),
            "{name}: {}{}",
            stdout(&out),
            stderr(&out)
        );
        assert!(
            rx.try_recv().is_err(),
            "{name}: no request may reach a non-QA app"
        );
        assert!(
            stderr(&out).contains("hmux-qa/hmux.sock"),
            "the error names the QA socket it tried: {}",
            stderr(&out)
        );
    }
}

#[test]
fn qa_not_found_exits_3_and_other_errors_1() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, _rx) = serve(dir.path(), |r| match r.op.as_str() {
        "qa.click" => Response::err(r.id, "not_found", "nothing matched"),
        _ => Response::err(r.id, "js_error", "boom"),
    });
    let s = sock.to_str().unwrap();
    let out = hmux_env(&["qa", "click", ".x", "--socket", s], &[]);
    assert_eq!(out.status.code(), Some(3));
    assert!(stderr(&out).contains("nothing matched"));
    let out = hmux_env(&["qa", "eval", "x", "--socket", s], &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("boom"));
}

#[test]
fn qa_dead_socket_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let none = dir.path().join("none.sock");
    let out = hmux_env(&["qa", "state", "--socket", none.to_str().unwrap()], &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("hmux"), "{}", stderr(&out));
}

#[test]
fn qa_usage_errors_exit_1() {
    for args in [
        &["qa"][..],
        &["qa", "bogus"],
        &["qa", "eval"],
        &["qa", "click"],
        &["qa", "click", ".a", "--index", "x"],
        &["qa", "key"],
        &["qa", "add-project"],
        &["qa", "new-agent"],
        &["qa", "new-agent", "w", "--kind", "weird"],
        &["qa", "restart-agent"],
        &["qa", "state", "extra"],
    ] {
        let out = hmux_env(args, &[]);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {}", stderr(&out));
        assert!(stderr(&out).contains("usage"), "{args:?}");
    }
}
