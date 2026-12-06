//! The WebSocket server: one thread per connection, loopback only.
// tungstenite's own error is large; these functions just pass it up the connection thread.
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_runtime::api;
use hmux_runtime::pty_stream::PtyOut;
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message, WebSocket};

use crate::host::DaemonHost;
use crate::hub::{ClientOut, Out};
use crate::protocol::{pty_frame, ClientFrame, Outcome, ServerFrame, Session};

/// Frames queued per client before it counts as too slow.
static NEXT_CONN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

const QUEUE: usize = 4096;
/// How long a connection may take to send an accepted `hello`.
const HELLO_WITHIN: Duration = Duration::from_secs(10);
/// The largest message accepted (a pasted image is base64 in a call).
const MAX_MESSAGE: usize = 48 * 1024 * 1024;

pub struct ServerHandle {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl ServerHandle {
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
pub fn serve(host: DaemonHost, bind: SocketAddr, token: String) -> io::Result<ServerHandle> {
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
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            if flag.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = conn else { continue };
            let (host, token) = (host.clone(), token.clone());
            std::thread::spawn(move || {
                let _ = connection(stream, host, token);
            });
        }
    });
    Ok(ServerHandle { addr, stop })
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
}

fn send_frame(ws: &mut WebSocket<TcpStream>, f: &ServerFrame) -> Result<(), tungstenite::Error> {
    let text = serde_json::to_string(f).expect("frames serialise");
    ws.send(Message::Text(text.into()))
}

fn connection(
    stream: TcpStream,
    host: DaemonHost,
    token: String,
) -> Result<(), tungstenite::Error> {
    stream.set_nodelay(true).ok();
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE))
        .max_frame_size(Some(MAX_MESSAGE));
    let mut ws = tungstenite::accept_with_config(stream, Some(config))
        .map_err(|e| tungstenite::Error::Io(io::Error::other(e.to_string())))?;
    ws.get_mut()
        .set_read_timeout(Some(Duration::from_millis(30)))
        .ok();
    let (out, rx) = ClientOut::channel(QUEUE);
    let mut session = Session::new(token);
    let mut ptys: HashMap<u32, (String, u64)> = HashMap::new();
    let conn = NEXT_CONN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let started = Instant::now();
    let result = run(
        &mut ws,
        &host,
        &mut session,
        &out,
        &rx,
        &mut ptys,
        started,
        conn,
    );
    for (_, (agent_id, gen)) in ptys.drain() {
        let _ = api::detach_pane(&host, api::DetachPaneArgs { agent_id, gen });
    }
    result
}

fn run(
    ws: &mut WebSocket<TcpStream>,
    host: &DaemonHost,
    session: &mut Session,
    out: &ClientOut,
    rx: &Receiver<Out>,
    ptys: &mut HashMap<u32, (String, u64)>,
    started: Instant,
    conn: u64,
) -> Result<(), tungstenite::Error> {
    loop {
        // Everything queued for this client goes out first.
        loop {
            match rx.try_recv() {
                Ok(Out::Frame(f)) => send_frame(ws, &f)?,
                Ok(Out::Binary(b)) => ws.send(Message::Binary(b.into()))?,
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
                },
            );
            let _ = ws.close(None);
            return Ok(());
        }
        if !session.ready() && started.elapsed() > HELLO_WITHIN {
            let _ = ws.close(None);
            return Ok(());
        }
        match ws.read() {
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
                            },
                        )?;
                        continue;
                    }
                };
                match session.on_frame(frame) {
                    Outcome::Reply(f) => send_frame(ws, &f)?,
                    Outcome::Close(f) => {
                        let _ = send_frame(ws, &f);
                        let _ = ws.close(None);
                        // Drain the close handshake so the client sees the frame.
                        let end = Instant::now() + Duration::from_millis(500);
                        while Instant::now() < end && ws.read().is_ok() {}
                        return Ok(());
                    }
                    Outcome::Proceed(f) => act(f, host, out, ptys, conn),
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

fn fail(out: &ClientOut, id: Option<u64>, code: &str, message: String) {
    out.push(Out::Frame(ServerFrame::Error {
        id,
        code: code.into(),
        message,
    }));
}

/// Carry out one authenticated frame.
/// The stream id → (pane key, attach generation) of one connection. The key
/// is unique per connection and stream, so another client opening the same
/// agent never replaces this client's attach.
fn pane_key(agent_id: &str, conn: u64, stream: u32) -> String {
    format!("{agent_id}#{conn}.{stream}")
}

fn act(
    f: ClientFrame,
    host: &DaemonHost,
    out: &ClientOut,
    ptys: &mut HashMap<u32, (String, u64)>,
    conn: u64,
) {
    match f {
        ClientFrame::Hello { .. } => {}
        ClientFrame::Call { id, method, args } => {
            let (host, out) = (host.clone(), out.clone());
            // A call may take long (git, a login): never hold up the socket.
            std::thread::spawn(move || {
                let frame = match api::dispatch(&host, &method, args) {
                    Ok(ok) => ServerFrame::Result { id, ok },
                    Err(e) => ServerFrame::Error {
                        id: Some(id),
                        code: e.code,
                        message: e.message,
                    },
                };
                out.push(Out::Frame(frame));
            });
        }
        ClientFrame::Subscribe => host.hub().subscribe(out.clone()),
        ClientFrame::PtyOpen {
            id,
            agent_id,
            cols,
            rows,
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
                },
                sink,
            ) {
                Ok(generation) => {
                    ptys.insert(id, (key, generation));
                    out.push(Out::Frame(ServerFrame::PtyOpened { id, generation }));
                }
                Err(m) => fail(out, None, "pty_failed", m),
            }
        }
        ClientFrame::PtyInput { id, data } => match ptys.get(&id) {
            Some((agent_id, _)) => {
                if let Err(m) = api::write_pane(
                    host,
                    api::WritePaneArgs {
                        agent_id: agent_id.clone(),
                        data,
                    },
                ) {
                    fail(out, None, "pty_failed", m);
                }
            }
            None => fail(out, None, "pty_failed", format!("stream {id} is not open")),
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
    }
}
