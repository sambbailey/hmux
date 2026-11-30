//! `hmux term …` as a process, against a fake app on a private socket.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use hmux_core::ipc::{HookServer, Request, Response};
use serde_json::{json, Value};

/// Fake app: records each request, answers with `reply(&request)`.
fn serve(dir: &Path, reply: impl Fn(&Request) -> Response + Send + Sync + 'static) -> (std::path::PathBuf, mpsc::Receiver<Request>) {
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
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({"id": "abc1234", "name": "dev"})));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "new", "dev", "--cwd", "web", "--", "npm", "run", "dev", "--port", "3000"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "abc1234");
    let r = rx.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!((r.op.as_str(), r.agent_id.as_str(), r.pane.as_deref()), ("term.new", "a1", Some("%7")));
    assert_eq!(r.args, json!({"name": "dev", "cwd": "web", "cmd": ["npm", "run", "dev", "--port", "3000"]}));
}

#[test]
fn new_without_cmd_omits_it() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({"id": "x", "name": "sh"})));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "new", "sh"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap().args, json!({"name": "sh"}));
}

#[test]
fn ls_plain_is_tab_separated_and_json_is_the_data_array() {
    let dir = tempfile::tempdir().unwrap();
    let rows = json!([{"id": "a1", "name": "boss", "kind": "claude", "status": "idle"}, {"id": "b2", "name": "dev", "kind": "shell", "status": "running"}]);
    let r2 = rows.clone();
    let (sock, _rx) = serve(dir.path(), move |r| Response::ok(r.id, r2.clone()));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "ls"]);
    assert_eq!(stdout(&out), "a1\tboss\tclaude\tidle\nb2\tdev\tshell\trunning\n");
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "ls", "--json"]);
    assert_eq!(serde_json::from_str::<Value>(&stdout(&out)).unwrap(), rows);
}

#[test]
fn read_prints_text_and_sends_tail() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({"text": "line1\nline2"})));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "read", "dev", "--tail", "5"]);
    assert_eq!(stdout(&out), "line1\nline2\n");
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap().args, json!({"target": "dev", "tail": 5}));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "read", "dev", "--tail", "lots"]);
    assert_eq!(out.status.code(), Some(1), "bad --tail is a usage error");
}

#[test]
fn send_text_starting_with_dash_goes_after_double_dash() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({})));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "send", "dev", "--enter", "--", "-n", "x"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap().args, json!({"target": "dev", "text": "-n x", "enter": true}));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "send", "dev", "echo hi"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap().args, json!({"target": "dev", "text": "echo hi", "enter": false}));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "send", "dev", "-n"]);
    assert_eq!(out.status.code(), Some(1), "unknown flag without --");
}

#[test]
fn close_sends_target() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, rx) = serve(dir.path(), |r| Response::ok(r.id, json!({})));
    let (out, _) = hmux(Some(&sock), Some("a1"), &["term", "close", "dev"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap().args, json!({"target": "dev"}));
}

#[test]
fn no_env_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let (sock, _rx) = serve(dir.path(), |r| Response::ok(r.id, json!([])));
    let (out, _) = hmux(Some(&sock), None, &["term", "ls"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr(&out).contains("not running inside hmux"), "{}", stderr(&out));
    let (out, _) = hmux(None, Some("a1"), &["term", "ls"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn dead_socket_exits_2() {
    let dir = tempfile::tempdir().unwrap();
    let (out, _) = hmux(Some(&dir.path().join("none.sock")), Some("a1"), &["term", "ls"]);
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
    for args in [&["term"][..], &["term", "bogus"], &["term", "new"], &["nope"], &[]] {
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
    assert_eq!(text.lines().count(), 1, "one row, no forged lines: {text:?}");
    assert_eq!(text.matches('\t').count(), 3, "only the three column separators: {text:?}");
    assert!(!text.contains('\u{1b}'), "no raw escape: {text:?}");
}
