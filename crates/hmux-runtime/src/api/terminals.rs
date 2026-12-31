//! Terminal tab commands. `attach_pane` is not in the dispatch table: it
//! needs a byte stream, so the daemon calls it directly from its pty frame
//! handler. The rest are plain calls.

use std::sync::Arc;

use serde::Deserialize;

use crate::app_state::lock;
use crate::eventlog;
use crate::hooks_runtime::AgentIdEvent;
use crate::host::Host;
use crate::pty_stream::PtyOut;
use crate::term_control;

fn msg(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachPaneArgs {
    pub agent_id: String,
    pub cols: u16,
    pub rows: u16,
    /// The viewer can keep its own history (tmux control mode).
    #[serde(default)]
    pub native: bool,
}

/// A new attach. `gen` is what the pane passes back to `detach_pane`, so a
/// late detach from a replaced pane is ignored; `native` says which kind of
/// stream it got.
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct Attached {
    pub gen: u64,
    pub native: bool,
}

/// The most lines [`terminal_text`] gives.
const MAX_TEXT_LINES: usize = 500;

/// A terminal tab's last lines as plain text. Nothing attaches, so nothing is resized.
pub fn terminal_text<H: Host>(host: &H, agent_id: &str, tail: usize) -> Result<String, String> {
    let state = host.state();
    let session = state.tmux_session_of(agent_id).map_err(msg)?;
    let tail = tail.min(MAX_TEXT_LINES);
    state.tmux.capture_pane(&session, tail).map_err(msg)
}

/// Whether to attach natively; tmux is only asked when it matters.
pub(crate) fn use_native(asked: bool, enabled: bool, supported: impl FnOnce() -> bool) -> bool {
    asked && enabled && supported()
}

/// Attach a tmux client for the agent, streaming output to `out`. When the
/// client exits on its own, emits `pane-exited` and reconciles sessions.
pub fn attach_pane<H: Host>(
    host: &H,
    a: AttachPaneArgs,
    out: Arc<dyn PtyOut>,
) -> Result<Attached, String> {
    let key = a.agent_id.clone();
    attach_pane_as(host, &key, a, out)
}

/// [`attach_pane`] under its own `key` (see [`AppState::attach_pane_keyed`]):
/// the daemon gives each client stream a key so several clients can watch one
/// agent. `write_pane`, `resize_pane` and `detach_pane` then take the key in
/// their `agent_id`.
pub fn attach_pane_as<H: Host>(
    host: &H,
    key: &str,
    a: AttachPaneArgs,
    out: Arc<dyn PtyOut>,
) -> Result<Attached, String> {
    let state = host.state();
    let session = state.tmux_session_of(&a.agent_id).map_err(msg)?;
    let argv = state.tmux.attach_argv(&session);
    if key == a.agent_id {
        // The desktop's one pane: close the old client first so tmux never
        // sizes the window for two.
        state.detach(&a.agent_id);
    }
    let attach = |native: bool| {
        let exit_id = a.agent_id.clone();
        let exit_host = host.clone();
        let (out, queued) = (out.clone(), out.clone());
        let backlog: Box<dyn Fn() -> usize + Send> = Box::new(move || queued.backlog());
        state.attach_pane_keyed(
            key,
            &a.agent_id,
            &argv,
            a.cols,
            a.rows,
            native.then_some(backlog),
            move |bytes| out.send(bytes),
            move || {
                eventlog::log(format!("pane exited {exit_id}"));
                if let Ok(v) = serde_json::to_value(AgentIdEvent {
                    agent_id: exit_id.clone(),
                }) {
                    exit_host.emit("pane-exited", v);
                }
                // The session may have been killed externally: update status now.
                crate::tmux_recovery::tick(&exit_host);
            },
        )
    };
    let enabled = state.settings().native_terminal;
    let mut native = use_native(a.native, enabled, || state.tmux.supports_native());
    let gen = match attach(native) {
        Err(e) if native => {
            eventlog::log(format!("native attach {} failed: {e:#}", a.agent_id));
            native = false;
            attach(false)
        }
        r => r,
    }
    .map_err(msg)?;
    eventlog::log(format!(
        "attach {} gen {gen} {}x{}{}",
        a.agent_id,
        a.cols,
        a.rows,
        if native { " native" } else { "" }
    ));
    Ok(Attached { gen, native })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WritePaneArgs {
    pub agent_id: String,
    pub data: String,
    /// `data` is raw bytes, one per character (old-style mouse reports).
    #[serde(default)]
    pub binary: bool,
}

pub(crate) fn input_bytes(data: &str, binary: bool) -> Vec<u8> {
    if binary {
        data.chars().map(|c| c as u8).collect()
    } else {
        data.as_bytes().to_vec()
    }
}

pub fn write_pane<H: Host>(host: &H, a: WritePaneArgs) -> Result<(), String> {
    let data = input_bytes(&a.data, a.binary);
    // First, so that an agent's input can't come between the owner's keys.
    term_control::owner_input(host, &a.agent_id, &data);
    let ptys = lock(&host.state().ptys);
    let p = ptys
        .get(&a.agent_id)
        .ok_or_else(|| format!("pane {} not attached", a.agent_id))?;
    p.pty.write(&data).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResizePaneArgs {
    pub agent_id: String,
    pub cols: u16,
    pub rows: u16,
}

pub fn resize_pane<H: Host>(host: &H, a: ResizePaneArgs) -> Result<(), String> {
    let ptys = lock(&host.state().ptys);
    let p = ptys
        .get(&a.agent_id)
        .ok_or_else(|| format!("pane {} not attached", a.agent_id))?;
    p.pty.resize(a.cols.max(1), a.rows.max(1)).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneColorsArgs {
    pub agent_id: String,
    /// `#rrggbb`
    pub fg: String,
    pub bg: String,
}

/// The terminal's text and background colours, for programs that ask.
pub fn pane_colors<H: Host>(host: &H, a: PaneColorsArgs) -> Result<(), String> {
    let (fg, bg) = (hex_color(&a.fg)?, hex_color(&a.bg)?);
    host.state().pane_colors(&a.agent_id, fg, bg);
    Ok(())
}

fn hex_color(s: &str) -> Result<[u8; 3], String> {
    s.strip_prefix('#')
        .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .map(|v| [(v >> 16) as u8, (v >> 8) as u8, v as u8])
        .ok_or_else(|| format!("not a #rrggbb colour: {s:?}"))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetachPaneArgs {
    pub agent_id: String,
    pub gen: u64,
}

/// Close the agent's attach if it is still generation `gen` (from
/// `attach_pane`); a stale generation is a no-op.
pub fn detach_pane<H: Host>(host: &H, a: DetachPaneArgs) -> Result<(), String> {
    if host.state().detach_gen(&a.agent_id, a.gen) {
        eventlog::log(format!("detach {} gen {} ", a.agent_id, a.gen));
    } else {
        eventlog::log(format!(
            "detach {} gen {} ignored (stale)",
            a.agent_id, a.gen
        ));
    }
    Ok(())
}
