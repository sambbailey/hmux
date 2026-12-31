//! The agents' tools for the terminals linked to them: `term_open` opens one
//! beside their tab, the others show it and type into it. They arrive on the
//! request socket from `hmux-hook mcp`: `acp.term_look` from a Claude chat,
//! `tab.term_look` from a Claude Code tab.
//!
//! Who may do what in a terminal is up to [`crate::term_control`]; here is who
//! may call at all, which terminal is meant, and what the agent reads.

use std::time::{Duration, Instant};

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::ipc::{Request, Response};
use hmux_core::store::{validate_agent_name, AgentKind};
use hmux_core::tmux::TermScreen;
use serde_json::{json, Value};

use crate::app_state::lock;
use crate::eventlog;
use crate::host::Host;
use crate::sim_tools::{lead_workspace, Refusal};
use crate::term_control::{self, Denied, Input, Via};
use crate::term_ops::project_cwd;
use crate::term_screen::{key_name, Rest};
use crate::term_wait::{self, Ended};

const TOOLS: [&str; 5] = [
    "term_open",
    "term_look",
    "term_type",
    "term_press",
    "term_wait",
];
/// Most seconds one `term_wait` lasts, and what it does by itself.
const MAX_WAIT: f64 = 120.0;
/// Most characters one `term_type` takes.
const MAX_TEXT: usize = 4000;
/// Most lines from above the screen.
const MAX_HISTORY: u64 = 500;
/// Between the two looks that tell whether a screen stands still.
const PAUSE: Duration = Duration::from_millis(300);
/// How long a new shell gets to show something.
const STARTS_IN: Duration = Duration::from_secs(5);

/// Answer `acp.<tool>` or `tab.<tool>`; `None` for any other op.
pub fn handle<H: Host>(host: &H, req: &Request) -> Option<Response> {
    let (role, tool) = req.op.split_once('.')?;
    let chat = match role {
        "acp" => true,
        "tab" => false,
        _ => return None,
    };
    if !TOOLS.contains(&tool) {
        return None;
    }
    let mut r = match call(host, req, tool, chat) {
        Ok(text) => Response::ok(0, json!({ "text": text })),
        Err((code, why)) => {
            eventlog::log(format!("{tool} refused for {}: {code}", req.agent_id));
            Response::err(0, code, why)
        }
    };
    r.id = req.id;
    Some(r)
}

fn call<H: Host>(host: &H, req: &Request, tool: &str, chat: bool) -> Result<String, Refusal> {
    let text = |key: &str| req.args.get(key).and_then(Value::as_str);
    let arg = |key: &str| text(key).unwrap_or_default().trim();
    let agent = req.agent_id.as_str();
    let ws = lead_workspace(host, agent, arg("token"), chat)?;
    if !host.state().settings().agent_terminals {
        return Err(denied(Denied::Off));
    }
    if tool == "term_open" {
        return open(host, &ws, agent, arg("name"), arg("cwd"));
    }
    let term = target(host, &ws, agent, arg("terminal"))?;
    match tool {
        "term_type" => {
            let typed = text("text").ok_or_else(|| invalid("text is required"))?;
            let enter = req.args["enter"] != false;
            check_text(typed)?;
            put(host, agent, &term, Input::Text { text: typed, enter })
        }
        "term_press" => {
            let key = key_name(arg("key")).map_err(invalid)?;
            put(host, agent, &term, Input::Key(&key))
        }
        "term_wait" => {
            let until = text("text").map(str::trim).filter(|t| !t.is_empty());
            let until = until.map(String::from);
            if req.args["wake"] == true {
                if !chat {
                    let why = "wake is not available in this tab. Call term_wait without it, again and again if need be.";
                    return Err(invalid(why));
                }
                return wake(host, agent, &term, until);
            }
            let secs = match req.args.get("timeout_seconds") {
                None | Some(Value::Null) => MAX_WAIT,
                Some(n) => n
                    .as_f64()
                    .filter(|n| (1.0..=MAX_WAIT).contains(n))
                    .ok_or_else(|| invalid("timeout_seconds is a number from 1 to 120"))?,
            };
            let at_most = Duration::from_secs_f64(secs);
            let (ended, still) =
                term_wait::wait(host, agent, &term.id, until, at_most).map_err(denied)?;
            Ok(match ended {
                Ended::Timeout => {
                    let why = format!(
                        "Still going after {secs:.0} s. Call term_wait again to go on waiting."
                    );
                    waited(host, agent, &term, &why, still)
                }
                _ => waited(host, agent, &term, ended.text(), still),
            })
        }
        _ => {
            let history = match req.args.get("history") {
                None | Some(Value::Null) => 0,
                Some(n) => n
                    .as_u64()
                    .filter(|n| *n <= MAX_HISTORY)
                    .ok_or_else(|| invalid("history is a number of lines from 0 to 500"))?,
            };
            see(host, agent, &term, history as usize)
        }
    }
}

fn invalid(why: impl Into<String>) -> Refusal {
    ("invalid", why.into())
}

fn denied(d: Denied) -> Refusal {
    let code = match d {
        Denied::NotLinked => "not_linked",
        Denied::Off => "off",
        Denied::AgentTab => "agent_tab",
        Denied::Guide => "guide",
        Denied::TakenOver => "taken_over",
        Denied::OwnerBusy => "owner_busy",
        Denied::LookFirst => "look_first",
        Denied::Secret => "secret",
        Denied::OneLine => "one_line",
    };
    (code, d.text().into())
}

fn failed(e: anyhow::Error) -> Refusal {
    ("terminal", format!("{e:#}"))
}

/// One line of plain text: an escape sequence or a Ctrl key in it would do
/// something that its text does not show.
fn check_text(text: &str) -> Result<(), Refusal> {
    if text.chars().count() > MAX_TEXT {
        return Err(invalid(format!(
            "text is longer than {MAX_TEXT} characters"
        )));
    }
    if text.contains(['\n', '\r']) {
        return Err(denied(Denied::OneLine));
    }
    if text.chars().any(|c| c.is_control() && c != '\t') {
        let why = "text can't hold control characters. Use term_press for keys such as ctrl+c.";
        return Err(invalid(why));
    }
    Ok(())
}

/// A terminal of the caller's workspace.
struct Term {
    id: AgentId,
    name: String,
}

/// The terminal called `name` (or with that id); without one, that which the
/// agent used last, else the only one linked to it.
fn target<H: Host>(host: &H, ws: &WorkspaceId, agent: &str, name: &str) -> Result<Term, Refusal> {
    let used = term_control::last_used(host, agent);
    let store = lock(&host.state().store);
    let mine = |a: &hmux_core::store::Agent| a.link.as_ref().is_some_and(|l| l.agent_id.0 == agent);
    let mut found = match name {
        "" => {
            let all = store.workspace(ws).map(|w| w.agents.iter().collect());
            all.unwrap_or_default()
        }
        _ => {
            let named = store.find_in_workspace(ws, name);
            if named.is_empty() {
                let why = format!("There is no terminal \"{name}\" in this workspace.");
                return Err(("not_found", why));
            }
            named
        }
    };
    found.retain(|a| mine(a));
    if let Some(a) = found.iter().find(|a| Some(&a.id) == used.as_ref()) {
        found = vec![*a];
    }
    match &found[..] {
        [a] => Ok(Term {
            id: a.id.clone(),
            name: a.name.clone(),
        }),
        [] if !name.is_empty() => Err(denied(Denied::NotLinked)),
        [] => Err((
            "not_linked",
            "No terminal is linked to you. Open one with term_open, or ask the user to link one from its ⋯ menu, \"Link to agent…\".".into(),
        )),
        many => {
            let of = |a: &&hmux_core::store::Agent| format!("\"{}\" ({})", a.name, a.id);
            let all: Vec<String> = many.iter().map(of).collect();
            let why = format!(
                "More than one terminal is linked to you. Say which one with terminal, by name or id: {}.",
                all.join(", ")
            );
            Err(("which", why))
        }
    }
}

fn open<H: Host>(
    host: &H,
    ws: &WorkspaceId,
    agent: &str,
    name: &str,
    cwd: &str,
) -> Result<String, Refusal> {
    let state = host.state();
    let name = validate_agent_name(name).map_err(|e| invalid(format!("{e:#}")))?;
    let by = AgentId(agent.into());
    let (root, by_name) = {
        let store = lock(&state.store);
        let root = store.workspace(ws).map(|w| w.path.clone());
        let caller = store.agent(&by).map(|a| a.name.clone());
        root.zip(caller)
            .ok_or_else(|| ("terminal", "this workspace is gone".into()))?
    };
    let cwd = (!cwd.is_empty()).then(|| project_cwd(&root, cwd));
    let cwd = cwd.transpose().map_err(|(_, why)| invalid(why))?;
    let opened_by = Some((by.clone(), by_name));
    let id = state
        .spawn_agent_full(
            ws,
            Some(&name),
            AgentKind::Shell,
            None,
            cwd,
            opened_by,
            vec![],
        )
        .map_err(failed)?;
    eventlog::log(format!("term_open {id} for {agent}"));
    let moved = {
        let mut store = lock(&state.store);
        let moved = store.move_terminal_beside(ws, &id, &by);
        store.save().map(|()| moved)
    };
    // The terminal is there, saved beside the tab or not.
    host.emit("workspaces-changed", json!({}));
    let place = match moved.map_err(failed)? {
        true => "beside your tab",
        false => "in a tab of its own: there is no room beside yours",
    };
    let term = Term { id, name };
    let begun = Instant::now();
    while begun.elapsed() < STARTS_IN {
        let shown = term_control::look(host, agent, &term.id, 0).map_err(denied)?;
        if shown.is_ok_and(|s| s.lines.iter().any(|l| !l.is_empty())) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let screen = see(host, agent, &term, 0)?;
    Ok(format!(
        "Opened terminal \"{}\" {place}. The user can watch it and type in it.\n\n{screen}",
        term.name
    ))
}

/// The screen, after a second look that tells whether it stands still.
fn see<H: Host>(host: &H, agent: &str, term: &Term, history: usize) -> Result<String, Refusal> {
    let look = || {
        let screen = term_control::look(host, agent, &term.id, history);
        screen.map_err(denied)?.map_err(failed)
    };
    let before = look()?;
    std::thread::sleep(PAUSE);
    let screen = look()?;
    let still = match before == screen {
        true => PAUSE,
        false => Duration::ZERO,
    };
    Ok(shown(host, agent, term, &screen, still))
}

fn put<H: Host>(host: &H, agent: &str, term: &Term, input: Input) -> Result<String, Refusal> {
    term_control::act(host, agent, &term.id, Via::Tool, input)
        .map_err(denied)?
        .map_err(failed)?;
    // The input is in, so what comes after is no refusal.
    Ok(match term_control::settled(host, agent, &term.id) {
        Ok((screen, still)) => shown(host, agent, term, &screen, still),
        Err(_) => format!("Sent. Terminal \"{}\" has closed since.", term.name),
    })
}

fn wake<H: Host>(
    host: &H,
    agent: &str,
    term: &Term,
    until: Option<String>,
) -> Result<String, Refusal> {
    let over = term_wait::wake(host, agent, &term.id, until).map_err(denied)?;
    Ok(match over {
        Some((ended, still)) => waited(host, agent, term, ended.text(), still),
        None => "hmux starts a new turn for you when it is over. End your turn now.".into(),
    })
}

/// Why a wait is over, and the screen, if there still is one.
fn waited<H: Host>(host: &H, agent: &str, term: &Term, why: &str, still: Duration) -> String {
    match term_control::look(host, agent, &term.id, 0) {
        Ok(Ok(s)) if !s.ended => {
            format!("{why}\n\n{}", shown(host, agent, term, &s, still))
        }
        _ => why.into(),
    }
}

/// What the agent reads: which terminal, its state, the cursor and the lines.
fn shown<H: Host>(host: &H, agent: &str, term: &Term, s: &TermScreen, still: Duration) -> String {
    let state = if s.ended {
        "closed: its shell has ended"
    } else if term_control::asks_now(host, &term.id) {
        "asks for a password: only the user may type it"
    } else if s.alternate {
        "full-screen program"
    } else {
        match term_control::rest_shown(host, agent, &term.id, s, still) {
            Rest::Finished => "at a prompt",
            Rest::Maybe => "probably finished (a guess)",
            Rest::Running => "still running",
        }
    };
    let guide = lock(&host.state().store)
        .agent(&term.id)
        .and_then(|t| t.link.as_ref())
        .is_some_and(|l| l.guide);
    let (mode, note) = match guide {
        true => ("Guide", "The user types here. Give them one command at a time and say what it does, then use term_wait.\n"),
        false => ("Drive", ""),
    };
    let (x, y) = (s.cursor_x + 1, s.cursor_y + 1);
    let mut out = format!(
        "{} · {}x{} · {mode} · {state}\n{note}cursor: line {y}, column {x}\n",
        term.name, s.cols, s.rows
    );
    if !s.history.is_empty() {
        out.push_str("--- above the screen\n");
        out.push_str(&s.history.join("\n"));
        out.push_str("\n--- the screen\n");
    } else {
        out.push_str("---\n");
    }
    out.push_str(s.lines.join("\n").trim_end());
    out
}
