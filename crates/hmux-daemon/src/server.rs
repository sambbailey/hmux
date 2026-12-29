//! The WebSocket server: one thread per connection, loopback only.
// tungstenite's own error is large; these functions just pass it up the connection thread.
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_runtime::api;
use hmux_runtime::eventlog;
use hmux_runtime::hooks_runtime::{AppSink, EventSink};
use hmux_runtime::host::Host;
use hmux_runtime::pty_stream::PtyOut;
use serde::Deserialize;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use crate::attention::{Attention, APP_LINK};
use crate::host::DaemonHost;
use crate::hub::{ClientOut, Out};
use crate::protocol::{
    pty_frame, Ask, ClientFrame, Outcome, ServerFrame, Session, PROTOCOL_VERSION,
};
use crate::sim::{self, SimView};
use crate::wake::{self, WakeStream};
use hmux_runtime::sim_control;

/// Frames queued per client before it counts as too slow.
static NEXT_CONN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

const QUEUE: usize = 4096;
/// How long a connection waits for its client or for output before it looks
/// around (a slow client, a shutdown). Either ends the wait at once.
const READ_WAIT: Duration = Duration::from_millis(30);
/// Pings in a row without a word from the other side.
const MAX_UNANSWERED: u32 = 2;
/// How long a connection may take to send an accepted `hello`.
const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// The largest message accepted from an authenticated client (a pasted image is base64 in a call).
const MAX_MESSAGE: usize = 48 * 1024 * 1024;
/// Before `hello` is accepted nobody has shown they know the token: keep their buffers small.
const MAX_PRE_HELLO: usize = 64 * 1024;
/// A client that stops reading must not hold its thread forever.
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Connections that have not yet said a valid `hello`; further ones are dropped.
pub const MAX_PREAUTH: usize = 16;

/// One of the [`MAX_PREAUTH`] slots, given back when the connection says a
/// good `hello` or ends.
struct PreauthSlot(Arc<std::sync::atomic::AtomicUsize>);

impl PreauthSlot {
    /// `held` counts the slots in use on one server.
    fn take(held: &Arc<std::sync::atomic::AtomicUsize>) -> Option<PreauthSlot> {
        if held.fetch_add(1, Ordering::SeqCst) >= MAX_PREAUTH {
            held.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(PreauthSlot(held.clone()))
    }
}

impl Drop for PreauthSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Run a command; a panic in it becomes an error answer, so the caller's
/// promise settles instead of hanging until the connection drops.
fn guarded(
    id: u64,
    f: impl FnOnce() -> Result<serde_json::Value, hmux_runtime::api::ApiError>,
) -> ServerFrame {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(ok)) => ServerFrame::Result { id, ok },
        Ok(Err(e)) => ServerFrame::Error {
            id: Some(id),
            code: e.code,
            message: e.message,
            stream: None,
        },
        Err(p) => {
            let what = p
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| p.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            ServerFrame::Error {
                id: Some(id),
                code: "panicked".into(),
                message: format!("the command panicked: {what}"),
                stream: None,
            }
        }
    }
}

pub struct ServerHandle {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    exit: Receiver<()>,
}

/// What a connection needs to answer `control`.
#[derive(Clone)]
struct Control {
    /// The build id of the running server.
    build: Arc<str>,
    exit: Sender<()>,
}

impl ServerHandle {
    /// Whether a client has asked the server to exit, waiting up to `within`.
    pub fn exit_asked(&self, within: Duration) -> bool {
        self.exit.recv_timeout(within).is_ok()
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stop accepting. Open connections end when their clients disconnect.
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
    }
}

/// Serve `host` on `bind`, which must be a loopback address (reach it from
/// another machine through an SSH tunnel).
pub fn serve(
    host: DaemonHost,
    bind: SocketAddr,
    token: String,
    build: String,
) -> io::Result<ServerHandle> {
    if !bind.ip().is_loopback() {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("refusing to listen on {bind}: only loopback addresses are allowed"),
        ));
    }
    let listener = TcpListener::bind(bind)?;
    let addr = listener.local_addr()?;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let preauth = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (exit_tx, exit) = channel();
    let control = Control {
        build: build.into(),
        exit: exit_tx,
    };
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            if flag.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = conn else { continue };
            // Over the limit of connections that have not authenticated: drop it.
            let Some(slot) = PreauthSlot::take(&preauth) else {
                continue;
            };
            let (host, token) = (host.clone(), token.clone());
            let control = control.clone();
            std::thread::spawn(move || {
                let _ = connection(stream, host, token, slot, control);
            });
        }
    });
    Ok(ServerHandle { addr, stop, exit })
}

/// Terminal bytes of one attached stream, queued for the client.
struct StreamOut {
    stream: u32,
    out: ClientOut,
}

impl PtyOut for StreamOut {
    fn send(&self, bytes: &[u8]) {
        self.out.push(Out::Binary(pty_frame(self.stream, bytes)));
    }

    fn backlog(&self) -> usize {
        self.out.backlog()
    }
}

fn send_frame(ws: &mut WebSocket<WakeStream>, f: &ServerFrame) -> Result<(), tungstenite::Error> {
    let text = serde_json::to_string(f).expect("frames serialise");
    ws.send(Message::Text(text.into()))
}

/// Takes back what a connection reported when it ends, also by a panic.
struct Ending {
    host: DaemonHost,
    conn: u64,
    /// For its calls that are still running.
    gone: Arc<AtomicBool>,
}

impl Drop for Ending {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::SeqCst);
        self.host.connection_ended(self.conn);
    }
}

fn connection(
    stream: TcpStream,
    host: DaemonHost,
    token: String,
    slot: PreauthSlot,
    control: Control,
) -> Result<(), tungstenite::Error> {
    stream.set_nodelay(true).ok();
    // The upgrade must arrive in time, and a stalled reader must not pin us.
    stream.set_read_timeout(Some(HELLO_WITHIN)).ok();
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).ok();
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_PRE_HELLO))
        .max_frame_size(Some(MAX_PRE_HELLO));
    let (waker, wakes) = wake::pair()?;
    let stream = WakeStream::new(stream, wakes, HELLO_WITHIN);
    let mut ws = tungstenite::accept_with_config(stream, Some(config))
        .map_err(|e| tungstenite::Error::Io(io::Error::other(e.to_string())))?;
    ws.get_mut().set_wait(READ_WAIT);
    let (out, rx) = ClientOut::channel(QUEUE);
    let out = out.with_waker(waker);
    let mut session = Session::new(token);
    let mut ptys: HashMap<u32, (String, u64)> = HashMap::new();
    let conn = NEXT_CONN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let gone = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let _ending = Ending {
        host: host.clone(),
        conn,
        gone: gone.clone(),
    };
    let result = run(
        &mut ws,
        &host,
        &mut session,
        &out,
        &rx,
        &mut ptys,
        started,
        conn,
        &gone,
        slot,
        &control,
    );
    for (_, (agent_id, gen)) in ptys.drain() {
        let _ = api::detach_pane(&host, api::DetachPaneArgs { agent_id, gen });
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn run(
    ws: &mut WebSocket<WakeStream>,
    host: &DaemonHost,
    session: &mut Session,
    out: &ClientOut,
    rx: &Receiver<Out>,
    ptys: &mut HashMap<u32, (String, u64)>,
    started: Instant,
    conn: u64,
    gone: &Arc<AtomicBool>,
    slot: PreauthSlot,
    control: &Control,
) -> Result<(), tungstenite::Error> {
    let mut slot = Some(slot);
    let mut app_link = false;
    let mut sims: HashMap<u32, SimView> = HashMap::new();
    let mut pinged = Instant::now();
    let mut unanswered = 0;
    loop {
        // Everything queued for this client goes out first.
        loop {
            match rx.try_recv() {
                Ok(Out::Frame(f)) => send_frame(ws, &f)?,
                Ok(Out::Binary(b)) => {
                    let n = b.len();
                    ws.send(Message::Binary(b.into()))?;
                    out.sent(n);
                }
                Ok(Out::Close) => {
                    let _ = ws.close(None);
                    return Ok(());
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
        if out.lagged() {
            let _ = send_frame(
                ws,
                &ServerFrame::Error {
                    id: None,
                    code: "too_slow".into(),
                    message: "client is not reading fast enough".into(),
                    stream: None,
                },
            );
            let _ = ws.close(None);
            return Ok(());
        }
        if !session.ready() && started.elapsed() > HELLO_WITHIN {
            let _ = ws.close(None);
            return Ok(());
        }
        if pinged.elapsed() >= host.ping_every() {
            pinged = Instant::now();
            if host.is_another_macs(conn) {
                // Asleep or cut off, behind a tunnel that is still open.
                if unanswered >= MAX_UNANSWERED {
                    eventlog::log("another Mac's app went silent: its link is closed");
                    return Ok(());
                }
                unanswered += 1;
                ws.send(Message::Ping(Vec::new().into()))?;
            }
        }
        let read = ws.read();
        if read.is_ok() {
            unanswered = 0;
            host.heard(conn);
        }
        match read {
            Ok(Message::Text(t)) => {
                let frame = match serde_json::from_str::<ClientFrame>(&t) {
                    Ok(f) => f,
                    Err(e) => {
                        send_frame(
                            ws,
                            &ServerFrame::Error {
                                id: None,
                                code: "invalid_frame".into(),
                                message: e.to_string(),
                                stream: None,
                            },
                        )?;
                        continue;
                    }
                };
                let link =
                    matches!(&frame, ClientFrame::Hello { client, .. } if client == APP_LINK);
                let outcome = session.on_frame(frame);
                if session.ready() && slot.take().is_some() {
                    app_link = link;
                    // Authenticated: give the slot back and allow large calls.
                    ws.set_config(|c| {
                        c.max_message_size = Some(MAX_MESSAGE);
                        c.max_frame_size = Some(MAX_MESSAGE);
                    });
                }
                match outcome {
                    Outcome::Reply(f) => send_frame(ws, &f)?,
                    Outcome::Close(f) => {
                        let _ = send_frame(ws, &f);
                        let _ = ws.close(None);
                        // Drain the close handshake so the client sees the frame.
                        let end = Instant::now() + Duration::from_millis(500);
                        while Instant::now() < end && ws.read().is_ok() {}
                        return Ok(());
                    }
                    // Answered here: it needs no `hello`.
                    Outcome::Proceed(ClientFrame::Control { ask, .. }) => {
                        let sent = send_frame(
                            ws,
                            &ServerFrame::Control {
                                version: env!("CARGO_PKG_VERSION").into(),
                                protocol: PROTOCOL_VERSION,
                                build: control.build.to_string(),
                            },
                        );
                        // Also when the asker has not waited for the answer.
                        if ask == Ask::Exit {
                            let _ = control.exit.send(());
                        }
                        sent?;
                    }
                    Outcome::Proceed(f) => {
                        let subscribed = matches!(f, ClientFrame::Subscribe);
                        act(f, host, out, ptys, &mut sims, conn, app_link, gone);
                        // Not before: it would miss what is sent to a new link.
                        if subscribed && app_link {
                            host.app_link_up(conn);
                        }
                    }
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                return Ok(())
            }
            Err(e) => return Err(e),
        }
    }
}

/// A terminal's error; the link and the other terminals are fine.
fn pty_failed(out: &ClientOut, stream: u32, message: String) {
    out.push(Out::Frame(ServerFrame::Error {
        id: None,
        code: "pty_failed".into(),
        message,
        stream: Some(stream),
    }));
}

/// Whether a call says what is on screen. One with bad arguments says nothing:
/// it is answered like any other call and takes over no report.
fn is_view_report(method: &str, args: &serde_json::Value) -> bool {
    match method {
        "set_focused_agent" => api::FocusedAgentArgs::deserialize(args).is_ok(),
        "set_overlay_open" => api::OverlayArgs::deserialize(args).is_ok(),
        "select_workspace" => api::SelectWorkspaceArgs::deserialize(args).is_ok(),
        "set_usage_card_open" => api::CardOpenArgs::deserialize(args).is_ok(),
        _ => false,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlertShownArgs {
    alert_id: String,
}

/// The app has shown an alert: it is not sent again.
fn alert_shown(attention: &Attention, args: serde_json::Value) -> api::ApiResult {
    let a = AlertShownArgs::deserialize(args).map_err(|e| api::ApiError {
        code: "invalid_args".into(),
        message: e.to_string(),
    })?;
    attention.shown(&a.alert_id);
    Ok(serde_json::Value::Null)
}

/// `api::create_workspace`, selecting the new workspace as a report of `conn`.
fn create_workspace(
    host: &DaemonHost,
    args: serde_json::Value,
    conn: u64,
    gone: &AtomicBool,
) -> api::ApiResult {
    let Ok(a) = api::CreateWorkspaceArgs::deserialize(&args) else {
        // Bad arguments: the usual answer for them.
        return api::dispatch(host, "create_workspace", args);
    };
    let workspace = api::add_workspace(host, a)?;
    let select = api::SelectWorkspaceArgs {
        workspace_id: workspace.id.clone(),
    };
    match host.report_view_unless(conn, gone, || api::select_workspace(host, select)) {
        Some(selected) => selected?,
        // Nobody to show it to; the others still have to hear of it.
        None => AppSink(host.clone()).workspaces_changed(),
    }
    serde_json::to_value(workspace).map_err(|e| api::ApiError::from(e.to_string()))
}

/// See [`ServerFrame::PtyOpened`].
fn session_key(host: &DaemonHost, agent_id: &str) -> Option<String> {
    let state = host.state();
    let key = state
        .tmux_session_of(agent_id)
        .and_then(|s| state.tmux.session_key(&s));
    key.map_err(|e| eventlog::log(format!("session of {agent_id} not known: {e:#}")))
        .ok()
}

/// Calls that show the owner is using the tab they name.
const USES: [&str; 6] = [
    "acp_prompt",
    "acp_permission",
    "acp_answer_question",
    "acp_send_now",
    "acp_resume",
    "restart_agent",
];

/// What a call says of who is calling, and from where a tab is used.
fn note_use(host: &DaemonHost, conn: u64, method: &str, args: &serde_json::Value) {
    // Every app that has this machine as a remote asks this first.
    if let ("claude_wanted", Some(app)) = (method, args["appId"].as_str()) {
        host.is_app(conn, app);
    }
    if let (true, Some(agent)) = (USES.contains(&method), args["agentId"].as_str()) {
        host.tab_used(conn, agent);
    }
}

/// Carry out one authenticated frame.
/// The stream id → (pane key, attach generation) of one connection. The key
/// is unique per connection and stream, so another client opening the same
/// agent never replaces this client's attach.
fn pane_key(agent_id: &str, conn: u64, stream: u32) -> String {
    format!("{agent_id}#{conn}.{stream}")
}

#[allow(clippy::too_many_arguments)]
fn act(
    f: ClientFrame,
    host: &DaemonHost,
    out: &ClientOut,
    ptys: &mut HashMap<u32, (String, u64)>,
    sims: &mut HashMap<u32, SimView>,
    conn: u64,
    app_link: bool,
    gone: &Arc<AtomicBool>,
) {
    match f {
        ClientFrame::Hello { .. } | ClientFrame::Control { .. } => {}
        // What is on screen is taken in the order it was said, on this thread.
        ClientFrame::Call { id, method, args } if is_view_report(&method, &args) => {
            let opened = (method == "set_focused_agent")
                .then(|| args["agentId"].as_str().map(String::from))
                .flatten();
            let frame =
                host.report_view(conn, || guarded(id, || api::dispatch(host, &method, args)));
            if let Some(agent) = opened {
                host.tab_opened(conn, &agent);
            }
            out.push(Out::Frame(frame));
        }
        ClientFrame::AppActive { active } => host.report_active(conn, active),
        // Slow (the disk), so on its own thread; only the selecting is a report.
        ClientFrame::Call { id, method, args } if method == "create_workspace" => {
            let (host, out, gone) = (host.clone(), out.clone(), gone.clone());
            std::thread::spawn(move || {
                let frame = guarded(id, || create_workspace(&host, args, conn, &gone));
                out.push(Out::Frame(frame));
            });
        }
        ClientFrame::Call { id, method, args } => {
            if let Some(a) = host.attention().filter(|_| method == "alert_shown") {
                out.push(Out::Frame(guarded(id, || alert_shown(a, args))));
                return;
            }
            note_use(host, conn, &method, &args);
            let (host, out) = (host.clone(), out.clone());
            // A call may take long (git, a login): never hold up the socket.
            std::thread::spawn(move || {
                let frame = guarded(id, || {
                    let mut answer = api::dispatch(&host, &method, args)?;
                    match method.as_str() {
                        "create_agent" => {
                            host.tab_used(conn, answer["id"].as_str().unwrap_or(""));
                        }
                        "get_state" if app_link => host.mark_elsewhere(&mut answer),
                        _ => {}
                    }
                    Ok(answer)
                });
                out.push(Out::Frame(frame));
            });
        }
        ClientFrame::Subscribe => host.hub().subscribe(conn, out.clone()),
        ClientFrame::PtyOpen {
            id,
            agent_id,
            cols,
            rows,
            native,
        } => {
            let sink = Arc::new(StreamOut {
                stream: id,
                out: out.clone(),
            });
            let key = pane_key(&agent_id, conn, id);
            match api::attach_pane_as(
                host,
                &key,
                api::AttachPaneArgs {
                    agent_id: agent_id.clone(),
                    cols,
                    rows,
                    native,
                },
                sink,
            ) {
                Ok(at) => {
                    let generation = at.gen;
                    // Asked after attaching: if it was started anew in between,
                    // this names the new one, not the one the client knew.
                    let session = session_key(host, &agent_id);
                    ptys.insert(id, (key, generation));
                    out.push(Out::Frame(ServerFrame::PtyOpened {
                        id,
                        generation,
                        native: at.native,
                        session,
                    }));
                }
                Err(m) => pty_failed(out, id, m),
            }
        }
        ClientFrame::PtyInput { id, data, binary } => match ptys.get(&id) {
            Some((agent_id, _)) => {
                host.tab_typed(conn, agent_id.split('#').next().unwrap_or(""));
                if let Err(m) = api::write_pane(
                    host,
                    api::WritePaneArgs {
                        agent_id: agent_id.clone(),
                        data,
                        binary,
                    },
                ) {
                    pty_failed(out, id, m);
                }
            }
            None => pty_failed(out, id, format!("stream {id} is not open")),
        },
        ClientFrame::PtyResize { id, cols, rows } => {
            if let Some((agent_id, _)) = ptys.get(&id) {
                let _ = api::resize_pane(
                    host,
                    api::ResizePaneArgs {
                        agent_id: agent_id.clone(),
                        cols,
                        rows,
                    },
                );
            }
        }
        ClientFrame::PtyClose { id } => {
            if let Some((agent_id, gen)) = ptys.remove(&id) {
                let _ = api::detach_pane(host, api::DetachPaneArgs { agent_id, gen });
            }
            out.push(Out::Frame(ServerFrame::PtyClosed { id }));
        }
        ClientFrame::SimOpen {
            id,
            udid,
            max_height,
        } => {
            sims.remove(&id);
            let opened = match host.sims() {
                Some(hub) => hub
                    .open(&udid, max_height, id, out.clone())
                    .map_err(|e| ("ended", e.to_string())),
                None => Err(("unsupported", "there are no simulators here".into())),
            };
            match opened {
                Ok(v) => {
                    sims.insert(id, v);
                }
                Err((code, m)) => {
                    out.push(Out::Binary(sim::error_frame(id, code, &m)));
                }
            }
        }
        ClientFrame::SimSize { id, max_height } => {
            if let Some(v) = sims.get(&id) {
                v.size(max_height);
            }
        }
        ClientFrame::SimInput { id, event } => {
            if let Some(v) = sims.get(&id) {
                // First, so that a take-over is ahead of what it lets through.
                if sim_control::owner_input(host, v.udid(), &event) {
                    v.input(&event);
                }
            }
        }
        ClientFrame::SimClose { id } => {
            sims.remove(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panicking_command_answers_with_an_error_instead_of_hanging_the_caller() {
        let f = guarded(7, || panic!("boom"));
        let ServerFrame::Error {
            id, code, message, ..
        } = f
        else {
            panic!("expected an error frame")
        };
        assert_eq!((id, code.as_str()), (Some(7), "panicked"));
        assert!(message.contains("boom"), "{message}");
        let ok = guarded(8, || Ok(serde_json::json!(1)));
        assert_eq!(
            ok,
            ServerFrame::Result {
                id: 8,
                ok: serde_json::json!(1)
            }
        );
    }
}
