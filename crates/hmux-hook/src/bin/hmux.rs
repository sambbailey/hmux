//! `hmux` — the command line agents use inside hmux.
//!
//! `hmux term new|ls|read|send|close …` talks to the running app over its
//! socket (`HMUX_SOCKET`), identified by `HMUX_AGENT_ID`. Exit codes: 0 ok,
//! 1 usage error or other failure, 2 not inside hmux / app down / no reply,
//! 3 not found. Plain text on stdout, `--json` for machines.

use std::path::PathBuf;
use std::process::exit;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmux_core::ipc::{self, Request, PROTOCOL_VERSION};
use serde_json::{json, Value};

const REQUEST_DEADLINE: Duration = Duration::from_secs(5);

const USAGE: &str = "usage:
  hmux term new <name> [--cwd DIR] [--json] [-- cmd…]
  hmux term ls [--json]
  hmux term read <name|id> [--tail N] [--json]
  hmux term send <name|id> [--enter] [--json] [--] <text…>
  hmux term close <name|id> [--json]";

/// A parsed command: the op, its args, and whether `--json` was given.
#[derive(Debug, PartialEq)]
struct Cmd {
    op: &'static str,
    args: Value,
    json: bool,
}

fn parse(args: &[String]) -> Result<Cmd, String> {
    let [group, sub, rest @ ..] = args else {
        return Err("expected a command".into());
    };
    if group != "term" {
        return Err(format!("unknown command {group}"));
    }
    // Everything after a bare `--` is data (a command line, or text to type).
    let (flags, tail) = match rest.iter().position(|a| a == "--") {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    let mut positional: Vec<&str> = vec![];
    let mut json_out = false;
    let mut enter = false;
    let mut cwd: Option<String> = None;
    let mut tail_lines: Option<u64> = None;
    let mut it = flags.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json_out = true,
            "--enter" if sub == "send" => enter = true,
            "--cwd" if sub == "new" => {
                cwd = Some(it.next().ok_or("--cwd needs a directory")?.clone());
            }
            "--tail" if sub == "read" => {
                let n = it.next().ok_or("--tail needs a number")?;
                tail_lines = Some(n.parse().map_err(|_| format!("--tail: {n} is not a number"))?);
            }
            f if f.starts_with('-') && f.len() > 1 => return Err(format!("unknown option {f}")),
            p => positional.push(p),
        }
    }
    let need = |n: usize, what: &str| -> Result<(), String> {
        if positional.len() == n {
            Ok(())
        } else {
            Err(format!("expected {what}"))
        }
    };
    let (op, args) = match sub.as_str() {
        "new" => {
            need(1, "<name>")?;
            let mut a = json!({"name": positional[0]});
            if let Some(c) = cwd {
                a["cwd"] = json!(c);
            }
            if let Some(cmd) = tail.filter(|t| !t.is_empty()) {
                a["cmd"] = json!(cmd);
            }
            ("term.new", a)
        }
        "ls" => {
            need(0, "no arguments")?;
            ("term.ls", json!({}))
        }
        "read" => {
            need(1, "<name|id>")?;
            let mut a = json!({"target": positional[0]});
            if let Some(n) = tail_lines {
                a["tail"] = json!(n);
            }
            ("term.read", a)
        }
        "send" => {
            // Text is the arguments after the target, or after `--`.
            let (target, text) = match (positional.as_slice(), tail) {
                ([t], Some(words)) => (*t, words.join(" ")),
                ([t, text], None) => (*t, (*text).to_string()),
                _ => return Err("expected <name|id> and the text to type".into()),
            };
            ("term.send", json!({"target": target, "text": text, "enter": enter}))
        }
        "close" => {
            need(1, "<name|id>")?;
            ("term.close", json!({"target": positional[0]}))
        }
        other => return Err(format!("unknown term command {other}")),
    };
    Ok(Cmd { op, args, json: json_out })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn die(code: i32, msg: impl std::fmt::Display) -> ! {
    eprintln!("hmux: {msg}");
    exit(code)
}

/// What a successful reply prints in plain mode.
fn render(op: &str, data: &Value) -> String {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    // Names from older stores may hold control characters: never let one
    // forge a row (`\n`, `\t`) or send an escape sequence to the terminal.
    let cell = |v: &Value| {
        v.as_str()
            .unwrap_or("")
            .chars()
            .map(|c| if c.is_control() { '?' } else { c })
            .collect::<String>()
    };
    match op {
        "term.new" => format!("{}\n", s(&data["id"])),
        "term.ls" => data
            .as_array()
            .map(|rows| {
                rows.iter()
                    .map(|r| format!("{}\t{}\t{}\t{}\n", cell(&r["id"]), cell(&r["name"]), cell(&r["kind"]), cell(&r["status"])))
                    .collect()
            })
            .unwrap_or_default(),
        "term.read" => format!("{}\n", s(&data["text"])),
        _ => String::new(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match parse(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("hmux: {e}\n{USAGE}");
            exit(1);
        }
    };
    let Some(agent_id) = hmux_core::env::var("AGENT_ID") else {
        die(2, "not running inside hmux (HMUX_AGENT_ID unset)");
    };
    let Some(socket) = hmux_core::env::var("SOCKET") else {
        die(2, "not running inside hmux (HMUX_SOCKET unset)");
    };
    let req = Request {
        v: PROTOCOL_VERSION,
        id: now_ms(),
        agent_id,
        op: cmd.op.into(),
        args: cmd.args,
        pane: std::env::var("TMUX_PANE").ok().filter(|p| !p.is_empty()),
        session_id: None,
    };
    let resp = match ipc::request(&PathBuf::from(socket), &req, REQUEST_DEADLINE) {
        Ok(r) => r,
        Err(e) => die(2, format!("cannot reach the hmux app ({e})")),
    };
    if !resp.ok {
        let e = resp.error.unwrap_or(ipc::ErrorBody { code: "error".into(), message: "request failed".into() });
        die(if e.code == "not_found" { 3 } else { 1 }, e.message);
    }
    let data = resp.data.unwrap_or(Value::Null);
    if cmd.json {
        println!("{data}");
    } else {
        print!("{}", render(cmd.op, &data));
    }
}
