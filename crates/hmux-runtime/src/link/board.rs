//! The board tools, and the messages between agents, of a linked workspace's other machine. A chat on the Mac
//! passes `machine`; this Mac's server runs `hmux-hook link-board` there over
//! ssh, and that hands the call to the hmux on that machine, which applies its
//! own board's rules. Nothing listens on the network and the app need not be
//! open. Ticket text is never logged.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use hmux_core::ids::WorkspaceId;
use hmux_core::ipc::{Request, Response};
use hmux_core::link_board::{Answer, Call, CHAT_TOOL, LINKED_CHAT, OP, READY};
use hmux_core::store::WorkspaceLink;
use serde::Deserialize;
use serde_json::{json, Value};

use super::{folder, link_of, name_ok};
use crate::app_state::{lock, CoreState};
use crate::eventlog;
use crate::host::Host;

/// ssh connecting and the command starting there.
const READY_WAIT: Duration = Duration::from_secs(20);
/// The other hmux answering.
const ANSWER_WAIT: Duration = Duration::from_secs(120);

/// `sh -c` whatever the login shell is; the usual install folder comes first,
/// as a command over ssh gets a bare PATH.
const COMMAND: &str = r#"exec sh -c 'PATH="$HOME/.local/bin:$PATH" exec hmux-hook link-board'"#;

const UNKNOWN_TOOL: &str = "unknown tool";

/// Why a call has no answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// There is no machine to call any more.
    Unlinked(String),
    /// It did not get there; nothing happened.
    NotSent(String),
    /// The other machine said no.
    Refused(String),
    /// It may have gone through.
    Lost(String),
}

impl Fail {
    pub fn text(self) -> String {
        match self {
            Fail::Unlinked(s) | Fail::NotSent(s) | Fail::Refused(s) | Fail::Lost(s) => s,
        }
    }
}

fn too_old(name: &str) -> String {
    format!(
        "The hmux on {name} is too old for this, or is not installed. Update it there. Nothing was sent."
    )
}

/// A saved remote, as far as ssh needs it (`remotes.json`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    id: String,
    name: String,
    ssh_host: String,
    #[serde(default)]
    ssh_user: Option<String>,
}

fn saved(data_dir: &Path, link: &WorkspaceLink) -> Result<Saved, String> {
    let list: Vec<Saved> = std::fs::read(data_dir.join("remotes.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    list.into_iter()
        .find(|r| r.id == link.remote_id)
        .ok_or_else(|| format!("{} is no longer a saved remote.", link.remote_name))
}

fn ssh(r: &Saved) -> Result<Command, String> {
    if !name_ok(&r.ssh_host, 253) {
        return Err(format!("not a valid ssh host: {:?}", r.ssh_host));
    }
    let to = match r.ssh_user.as_deref().filter(|u| !u.is_empty()) {
        Some(u) if !name_ok(u, 64) => return Err(format!("not a valid ssh user: {u:?}")),
        Some(u) => format!("{u}@{}", r.ssh_host),
        None => r.ssh_host.clone(),
    };
    let mut c = Command::new("ssh");
    // As in `git.rs`: ssh never prompts, it fails instead.
    for o in [
        "BatchMode=yes",
        "IgnoreUnknown=UseKeychain",
        "UseKeychain=yes",
        "ConnectTimeout=10",
        "ServerAliveInterval=15",
    ] {
        c.args(["-o", o]);
    }
    c.args(["-T", "--", &to, COMMAND]);
    Ok(c)
}

/// The machine linked to `workspace_id`, by its name.
pub fn linked_name<H: Host>(host: &H, workspace_id: &str) -> Option<String> {
    let link = link_of(host, workspace_id)?;
    Some(machine_name(host.state(), &link))
}

/// The linked machine's name, when new tickets are to run there.
pub fn new_tickets_on<H: Host>(host: &H, workspace_id: &str) -> Option<String> {
    let link = link_of(host, workspace_id)?;
    link.new_on_remote
        .then(|| machine_name(host.state(), &link))
}

pub fn machine_name(core: &CoreState, link: &WorkspaceLink) -> String {
    saved(&core.paths.data_dir, link).map_or_else(|_| link.remote_name.clone(), |r| r.name)
}

/// Run one board tool on the linked `machine`.
pub fn call<H: Host>(
    host: &H,
    workspace_id: &str,
    machine: &str,
    tool: &str,
    args: &Value,
) -> Result<String, Fail> {
    let link = link_of(host, workspace_id).ok_or_else(|| {
        Fail::Unlinked("This workspace is not linked to another machine.".to_string())
    })?;
    let r = saved(&host.state().paths.data_dir, &link).map_err(Fail::Unlinked)?;
    if !machine.eq_ignore_ascii_case(&r.name) {
        return Err(Fail::Refused(format!(
            "This workspace is linked to {}, not to {machine:?}.",
            r.name
        )));
    }
    call_core(host.state(), workspace_id, tool, args)
}

/// Run one tool on the machine linked to `workspace_id`.
pub fn call_core(
    core: &CoreState,
    workspace_id: &str,
    tool: &str,
    args: &Value,
) -> Result<String, Fail> {
    let link = lock(&core.store)
        .workspace(&WorkspaceId(workspace_id.to_string()))
        .and_then(|w| w.link.clone())
        .ok_or_else(|| {
            Fail::Unlinked("This workspace is not linked to another machine.".to_string())
        })?;
    let r = saved(&core.paths.data_dir, &link).map_err(Fail::Unlinked)?;
    let mut args = args.clone();
    if let Some(o) = args.as_object_mut() {
        // This Mac's secret, and a name only this Mac knows.
        o.remove("token");
        o.remove("machine");
    }
    let sent = Call {
        workspace: link.remote_workspace_id.clone(),
        tool: tool.to_string(),
        args,
    };
    let res = run(
        ssh(&r).map_err(Fail::NotSent)?,
        &sent,
        &r.name,
        READY_WAIT,
        ANSWER_WAIT,
    );
    eventlog::log(format!(
        "board tool {tool} on {} {}",
        r.id,
        if res.is_ok() { "ok" } else { "failed" }
    ));
    res
}

/// Ends ssh however the call ends.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Send the call only once the other side said it is ready: before that,
/// nothing can have happened there; after it, a lost answer is not a failure.
pub(super) fn run(
    mut cmd: Command,
    call: &Call,
    name: &str,
    ready: Duration,
    answer: Duration,
) -> Result<String, Fail> {
    let internal = |e: &str| Fail::NotSent(e.to_string());
    let line = serde_json::to_string(call).map_err(|e| internal(&e.to_string()))?;
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Fail::NotSent(format!("could not run ssh: {e}")))?;
    let mut child = Running(child);
    let mut stdin = child.0.stdin.take().ok_or_else(|| internal("no stdin"))?;
    let stdout = child.0.stdout.take().ok_or_else(|| internal("no stdout"))?;
    let stderr = child.0.stderr.take().ok_or_else(|| internal("no stderr"))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let (etx, erx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.take(4096).read_to_string(&mut s);
        let _ = etx.send(s);
    });

    let end = std::time::Instant::now() + ready;
    // A login script may print first.
    loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(left) {
            Ok(l) if l.trim() == READY => break,
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err(Fail::NotSent(format!(
                    "{name} did not answer. Nothing was sent."
                )));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let code = child.0.wait().ok().and_then(|s| s.code());
                let why = erx.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
                let why = why.lines().map(str::trim).rfind(|l| !l.is_empty());
                return Err(Fail::NotSent(match code {
                    // ssh's own failure.
                    Some(255) => format!(
                        "Could not reach {name} over ssh: {}. Nothing was sent.",
                        why.unwrap_or("no reason given")
                    ),
                    _ => too_old(name),
                }));
            }
        }
    }
    let lost = || {
        Fail::Lost(format!(
            "The connection to {name} was lost before it answered. The call may have gone through: check with board_list or board_get before you try again."
        ))
    };
    writeln!(stdin, "{line}")
        .and_then(|_| stdin.flush())
        .map_err(|_| lost())?;
    let got = rx.recv_timeout(answer).map_err(|_| lost())?;
    match serde_json::from_str::<Answer>(&got).map_err(|_| lost())? {
        Answer::Ok(text) => Ok(text),
        // What an hmux from before `agent_tell` says to it.
        Answer::Err(e) if e.starts_with(UNKNOWN_TOOL) => Err(Fail::NotSent(too_old(name))),
        Answer::Err(e) => Err(Fail::Refused(e)),
        Answer::Unsure => Err(lost()),
    }
}

/// Answer a call that `hmux-hook link-board` brought from a linked Mac; `None`
/// for any other op. The token shows that it may use this hmux: the daemon's
/// own, in a file only this user can read.
pub fn handle<H: Host>(host: &H, req: &Request) -> Option<Response> {
    if req.op != OP {
        return None;
    }
    let mut r = match serve(host, &req.args) {
        Ok(text) => Response::ok(0, json!({ "text": text })),
        Err(e) => Response::err(0, "board", e),
    };
    r.id = req.id;
    Some(r)
}

fn serve<H: Host>(host: &H, args: &Value) -> Result<String, String> {
    let token = std::fs::read_to_string(host.state().paths.data_dir.join("daemon-token"));
    let token = token.unwrap_or_default();
    let given = args["token"].as_str().unwrap_or_default();
    if token.trim().is_empty() || given != token.trim() {
        return Err("not allowed to use this hmux".into());
    }
    let call: Call = serde_json::from_value(args["call"].clone()).map_err(|e| e.to_string())?;
    let (_, trusted) = folder(host, &call.workspace)
        .map_err(|_| "The linked workspace is no longer in hmux there.".to_string())?;
    if !trusted {
        return Err("Trust the linked folder there first.".into());
    }
    if call.tool.starts_with("agent_") {
        eventlog::log(format!("tool {} from a linked Mac", call.tool));
        if call.tool == CHAT_TOOL {
            let agent = call.args["agent"].as_str().unwrap_or_default();
            return crate::api::chat_of(host, agent, &call.workspace);
        }
        let rt = host.state().acp.get().ok_or("hmux is still starting.")?;
        return rt
            .linked_tool(&call.workspace, &call.tool, &call.args)
            .unwrap_or_else(|| Err(format!("{UNKNOWN_TOOL} {}", call.tool)));
    }
    let engine = host.ticket_engine().ok_or("The board is not ready yet.")?;
    if !call.tool.starts_with("board_") {
        return Err(format!("{UNKNOWN_TOOL} {}", call.tool));
    }
    eventlog::log(format!("board tool {} from a linked Mac", call.tool));
    engine.board_call(LINKED_CHAT, &call.workspace, &call.tool, &call.args)
}
