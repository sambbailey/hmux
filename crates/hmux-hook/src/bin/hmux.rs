//! `hmux` — the command line agents use inside hmux.
//!
//! `hmux term new|ls|read|send|close …` talks to the running app over its
//! socket (`HMUX_SOCKET`), identified by `HMUX_AGENT_ID`. Exit codes: 0 ok,
//! 1 usage error or other failure, 2 not inside hmux / app down / no reply,
//! 3 not found. Plain text on stdout, `--json` for machines.

#[path = "../full_run.rs"]
mod full_run;

use std::path::PathBuf;
use std::process::exit;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmux_core::ipc::{self, Request, PROTOCOL_VERSION};
use serde_json::{json, Value};

const REQUEST_DEADLINE: Duration = Duration::from_secs(5);

const QA_DEADLINE: Duration = Duration::from_secs(15);

const USAGE: &str = "usage:
  hmux qa <eval JS | click SEL [--index N] | text SEL | key KEY [--ctrl --alt --shift --meta --selector SEL]
          | state | add-project PATH [--name N] | new-agent WS [--kind claude|shell] [--name N]
          | restart-agent ID | select-agent ID | quit> [--socket PATH] [--json] [-- extra]   (hmux QA build only)
  hmux term new <name> [--cwd DIR] [--json] [-- cmd…]
  hmux term ls [--json]
  hmux term read <name|id> [--tail N] [--json]
  hmux term send <name|id> [--enter] [--json] [--] <text…>
  hmux term close <name|id> [--json]
  hmux full-run [--] <cmd…>   (queues full test runs on this machine)
  hmux disk-room [--supported | <path>]   (exit 75 while the disk is too full for full checks)";

/// A parsed command: the op, its args, and whether `--json` was given.
#[derive(Debug, PartialEq)]
struct Cmd {
    op: &'static str,
    args: Value,
    json: bool,
    /// `hmux qa …`: no agent id, own socket resolution.
    qa: bool,
    socket: Option<String>,
}

fn parse(args: &[String]) -> Result<Cmd, String> {
    let [group, sub, rest @ ..] = args else {
        return Err("expected a command".into());
    };
    if group == "qa" {
        return parse_qa(sub, rest);
    }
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
                tail_lines = Some(
                    n.parse()
                        .map_err(|_| format!("--tail: {n} is not a number"))?,
                );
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
            (
                "term.send",
                json!({"target": target, "text": text, "enter": enter}),
            )
        }
        "close" => {
            need(1, "<name|id>")?;
            ("term.close", json!({"target": positional[0]}))
        }
        other => return Err(format!("unknown term command {other}")),
    };
    Ok(Cmd {
        op,
        args,
        json: json_out,
        qa: false,
        socket: None,
    })
}

/// `hmux qa <sub> …` (the QA build's driver).
fn parse_qa(sub: &str, rest: &[String]) -> Result<Cmd, String> {
    // Everything after a bare `--` is positional data (e.g. JS starting with `-`).
    let (flags, tail) = match rest.iter().position(|a| a == "--") {
        Some(i) => (&rest[..i], Some(rest[i + 1..].join(" "))),
        None => (rest, None),
    };
    let mut positional: Vec<String> = vec![];
    let mut json_out = false;
    let mut socket: Option<String> = None;
    let mut name: Option<String> = None;
    let mut kind: Option<String> = None;
    let mut selector: Option<String> = None;
    let mut index: Option<u64> = None;
    let (mut ctrl, mut alt, mut shift, mut meta) = (false, false, false, false);
    let mut it = flags.iter();
    while let Some(a) = it.next() {
        let mut value = |what: &str| it.next().cloned().ok_or(format!("{a} needs {what}"));
        match a.as_str() {
            "--json" => json_out = true,
            "--socket" => socket = Some(value("a path")?),
            "--name" if matches!(sub, "add-project" | "new-agent") => name = Some(value("a name")?),
            "--kind" if sub == "new-agent" => kind = Some(value("claude or shell")?),
            "--selector" if sub == "key" => selector = Some(value("a selector")?),
            "--index" if sub == "click" => {
                let n = value("a number")?;
                index = Some(
                    n.parse()
                        .map_err(|_| format!("--index: {n} is not a number"))?,
                );
            }
            "--ctrl" if sub == "key" => ctrl = true,
            "--alt" if sub == "key" => alt = true,
            "--shift" if sub == "key" => shift = true,
            "--meta" if sub == "key" => meta = true,
            f if f.starts_with('-') && f.len() > 1 => return Err(format!("unknown option {f}")),
            p => positional.push(p.to_string()),
        }
    }
    if let Some(t) = tail.filter(|t| !t.is_empty()) {
        positional.push(t);
    }
    let one = |what: &str| -> Result<String, String> {
        match positional.as_slice() {
            [x] => Ok(x.clone()),
            _ => Err(format!("expected {what}")),
        }
    };
    let none = || -> Result<(), String> {
        if positional.is_empty() {
            Ok(())
        } else {
            Err("expected no arguments".into())
        }
    };
    let (op, args) = match sub {
        "eval" => ("qa.eval", json!({"js": one("the JS to run")?})),
        "click" => (
            "qa.click",
            json!({"selector": one("a CSS selector")?, "index": index.unwrap_or(0)}),
        ),
        "text" => ("qa.text", json!({"selector": one("a CSS selector")?})),
        "key" => {
            let mut a = json!({"key": one("a key, e.g. Enter or t")?});
            for (flag, on) in [
                ("ctrl", ctrl),
                ("alt", alt),
                ("shift", shift),
                ("meta", meta),
            ] {
                if on {
                    a[flag] = json!(true);
                }
            }
            if let Some(sel) = selector {
                a["selector"] = json!(sel);
            }
            ("qa.key", a)
        }
        "state" => {
            none()?;
            ("qa.state", json!({}))
        }
        "add-project" => {
            let mut a = json!({"path": one("a folder path")?});
            if let Some(n) = name {
                a["name"] = json!(n);
            }
            ("qa.add_project", a)
        }
        "new-agent" => {
            let k = kind.unwrap_or_else(|| "claude".into());
            if k != "claude" && k != "shell" {
                return Err(format!("--kind must be claude or shell, not {k}"));
            }
            let mut a = json!({"workspace_id": one("a project id")?, "kind": k});
            if let Some(n) = name {
                a["name"] = json!(n);
            }
            ("qa.new_agent", a)
        }
        "restart-agent" => ("qa.restart_agent", json!({"agent_id": one("an agent id")?})),
        "select-agent" => ("qa.select_agent", json!({"agent_id": one("an agent id")?})),
        "quit" => {
            none()?;
            ("qa.quit", json!({}))
        }
        other => return Err(format!("unknown qa command {other}")),
    };
    Ok(Cmd {
        op,
        args,
        json: json_out,
        qa: true,
        socket,
    })
}

/// The QA app's socket: `--socket`, `HMUX_QA_SOCKET`, `HMUX_SOCKET` (only when
/// it is a QA app's socket, i.e. we run inside a hmux QA tab), else
/// `<platform data dir>/hmux-qa/hmux.sock`. A prod or dev tab's `HMUX_SOCKET`
/// is never followed: `hmux qa` must not talk to those apps.
fn qa_socket(flag: Option<String>) -> Option<PathBuf> {
    flag.map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HMUX_QA_SOCKET")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            hmux_core::env::var("SOCKET")
                .filter(|p| p.contains("hmux-qa"))
                .map(PathBuf::from)
        })
        .or_else(|| dirs::data_dir().map(|d| d.join("hmux-qa").join("hmux.sock")))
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
                    .map(|r| {
                        format!(
                            "{}\t{}\t{}\t{}\n",
                            cell(&r["id"]),
                            cell(&r["name"]),
                            cell(&r["kind"]),
                            cell(&r["status"])
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        "term.read" => format!("{}\n", s(&data["text"])),
        _ => String::new(),
    }
}

/// `hmux disk-room [--supported | <path>]`: 0 with room for a full run on
/// the volume of `path` (default `$HOME`), else the wait line on stdout and
/// [`disk::WAIT_EXIT`]. It keeps no state, so it uses the stop level.
/// `--supported` only says this hmux knows the command.
fn disk_room(args: &[String]) -> i32 {
    use hmux_core::disk;
    let path = match args {
        [] => std::env::var_os("HOME").map_or_else(|| "/".into(), std::path::PathBuf::from),
        [a] if a == "--supported" => return 0,
        [p] => std::path::PathBuf::from(p),
        _ => {
            eprintln!("hmux: usage: hmux disk-room [--supported | <path>]");
            return 2;
        }
    };
    let limits = disk::limits();
    let free = disk::free_bytes(&path);
    if !limits.low(free, false) {
        return 0;
    }
    println!(
        "{}: {} GB free, full checks start at {} GB",
        disk::WAIT_LINE,
        free.map_or(0, disk::gb),
        disk::gb(limits.go)
    );
    disk::WAIT_EXIT
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "full-run") {
        exit(full_run::main(&args[1..]));
    }
    if args.first().is_some_and(|a| a == "disk-room") {
        exit(disk_room(&args[1..]));
    }
    let cmd = match parse(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("hmux: {e}\n{USAGE}");
            exit(1);
        }
    };
    let (agent_id, socket, deadline) = if cmd.qa {
        let Some(socket) = qa_socket(cmd.socket.clone()) else {
            die(2, "no socket: pass --socket or set HMUX_QA_SOCKET");
        };
        ("qa".to_string(), socket, QA_DEADLINE)
    } else {
        let Some(agent_id) = hmux_core::env::var("AGENT_ID") else {
            die(2, "not running inside hmux (HMUX_AGENT_ID unset)");
        };
        let Some(socket) = hmux_core::env::var("SOCKET") else {
            die(2, "not running inside hmux (HMUX_SOCKET unset)");
        };
        (agent_id, PathBuf::from(socket), REQUEST_DEADLINE)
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
    let resp = match ipc::request(&socket, &req, deadline) {
        Ok(r) => r,
        Err(e) if cmd.qa => die(
            2,
            format!("cannot reach the hmux QA app at {} ({e})", socket.display()),
        ),
        Err(e) => die(2, format!("cannot reach the hmux app ({e})")),
    };
    if !resp.ok {
        let e = resp.error.unwrap_or(ipc::ErrorBody {
            code: "error".into(),
            message: "request failed".into(),
        });
        die(if e.code == "not_found" { 3 } else { 1 }, e.message);
    }
    let data = resp.data.unwrap_or(Value::Null);
    if cmd.json {
        println!("{data}");
    } else if cmd.qa {
        // A string prints raw, anything else as compact JSON.
        match &data {
            Value::String(t) => println!("{t}"),
            other => println!("{other}"),
        }
    } else {
        print!("{}", render(cmd.op, &data));
    }
}
