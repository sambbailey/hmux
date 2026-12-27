//! hmux QA as a client: the runtime runs in the bundled hmux-daemon, and this
//! app holds one connection to it for banners and the needs-you count. The
//! page has its own connection (see `server_connection` in commands.rs).

use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure};
use hmux_runtime::notify::{Banner, REMOTE_BANNER_EVENT};
use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

use crate::server_agent::{self, Method, Spec};
use crate::{eventlog, FLAVOR};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- the mode ----

/// `smapp` or `plist` runs hmux QA as a client, `off` forgets that.
pub const MODE_ENV: &str = "HMUX_QA_SERVER";
/// In the data folder. hmux-hook and a login open the app without our
/// environment, and it must not run agents itself beside the server.
const MODE_FILE: &str = "server-mode";

fn method(word: &str) -> Option<Method> {
    match word {
        "smapp" => Some(Method::SmApp),
        "plist" => Some(Method::Plist),
        _ => None,
    }
}

/// How to run: as a client (and how to install the server), or None for
/// normal. Also a line to log, once there is a log.
pub fn choose_mode(env: Option<&str>, data_dir: &Path) -> (Option<Method>, Option<String>) {
    let file = data_dir.join(MODE_FILE);
    match env.map(str::trim).filter(|w| !w.is_empty()) {
        Some("off") => match std::fs::remove_file(&file) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                (None, Some(format!("remove {}: {e}", file.display())))
            }
            _ => (None, None),
        },
        Some(word) => match method(word) {
            Some(m) => {
                let saved = hmux_core::atomic::write(&file, word);
                (Some(m), saved.err().map(|e| format!("{e:#}")))
            }
            None => (None, Some(format!("unknown {MODE_ENV} {word:?}: ignored"))),
        },
        None => match std::fs::read_to_string(&file) {
            Ok(word) => match method(word.trim()) {
                Some(m) => (Some(m), None),
                None => {
                    let note = format!("unknown {MODE_FILE} {:?}: ignored", word.trim());
                    (None, Some(note))
                }
            },
            Err(e) if e.kind() == ErrorKind::NotFound => (None, None),
            Err(e) => (None, Some(format!("read {}: {e}", file.display()))),
        },
    }
}

// ---- installing ----

/// Test runs (HMUX_DATA_DIR set) get their own server, beside the QA one.
const TEST_PORT: u16 = 47603;

pub fn spec(bin: PathBuf, data_dir: &Path, test_run: bool, tmux_socket: Option<String>) -> Spec {
    let label = FLAVOR.server_label();
    Spec {
        label: if test_run {
            format!("{label}.test")
        } else {
            label
        },
        bin,
        port: if test_run {
            TEST_PORT
        } else {
            FLAVOR.server_port()
        },
        data_dir: data_dir.to_path_buf(),
        tmux_socket: tmux_socket.filter(|s| test_run && !s.trim().is_empty()),
        log: data_dir.join("server.log"),
    }
}

/// Install the server with `m`, removing the other method's first. Calls
/// launchctl, which can take seconds.
pub fn install(m: Method, s: &Spec) -> anyhow::Result<()> {
    ensure!(s.bin.is_file(), "{} is missing", s.bin.display());
    if m == Method::SmApp && s.label != FLAVOR.server_label() {
        bail!("a run with HMUX_DATA_DIR needs {MODE_ENV}=plist: the bundled plist has no data folder of its own");
    }
    switch(
        m,
        server_agent::plist_exists(s),
        |other| server_agent::uninstall(other, s),
        |m| server_agent::install(m, s),
    )
}

fn switch(
    m: Method,
    plist_there: bool,
    remove: impl FnOnce(Method) -> anyhow::Result<()>,
    add: impl FnOnce(Method) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let other = match m {
        Method::Plist => Some(Method::SmApp),
        // Both use one label: without a plist of ours, the loaded job is the
        // one SMAppService runs, and removing it would stop the server.
        Method::SmApp => plist_there.then_some(Method::Plist),
    };
    if let Some(other) = other {
        if let Err(e) = remove(other) {
            eventlog::log(format!("server: removing the {other:?} agent: {e:#}"));
        }
    }
    add(m)
}

// ---- the link ----

/// The daemon's `PROTOCOL_VERSION`.
const PROTOCOL: u32 = 1;
/// Events after which the needs-you count may differ.
const REFETCH_ON: [&str; 4] = [
    "agent-status",
    "agent-removed",
    "workspace-removed",
    "workspaces-changed",
];
const REFETCH_EVERY: Duration = Duration::from_millis(500);
/// How long one read waits, and so how late a ping or a refetch can be.
const TICK: Duration = Duration::from_millis(100);

struct Times {
    ping: Duration,
    /// Nothing heard for this long, not even a pong: the server is gone.
    silent: Duration,
    retry: Duration,
}

const TIMES: Times = Times {
    ping: Duration::from_secs(3),
    silent: Duration::from_secs(10),
    retry: Duration::from_millis(500),
};

#[derive(Debug, Clone, PartialEq)]
pub enum LinkEvent {
    Up { version: String },
    Down,
    Banner(Banner),
    NeedsYou(usize),
}

/// Where the daemon keeps its token.
pub fn token_file_in(data_dir: &Path) -> PathBuf {
    data_dir.join("daemon-token")
}

/// Agents that need the owner, in a `get_state` answer.
pub fn needs_you(state: &Value) -> usize {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    list(&state["workspaces"])
        .iter()
        .flat_map(|w| list(&w["agents"]))
        .filter(|a| a["status"] == "needs_you")
        .count()
}

/// Reads back `notify::banner_payload`.
fn banner(data: &Value) -> Option<Banner> {
    let text = |key: &str| data[key].as_str().map(str::to_string);
    Some(Banner {
        agent_id: text("agentId")?,
        title: text("title")?,
        body: text("body")?,
        sound: data["sound"].as_bool().unwrap_or(false),
        ticket: serde_json::from_value(data["ticket"].clone()).unwrap_or(None),
    })
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    /// The token the server welcomed; None while there is no connection.
    token: Mutex<Option<String>>,
}

/// The connection to the server, kept up from a thread of its own until this
/// is dropped.
pub struct Link(Arc<Shared>);

impl Link {
    /// `on` runs on the link's thread: it must not wait for the main thread.
    pub fn start(port: u16, token_file: PathBuf, on: impl Fn(LinkEvent) + Send + 'static) -> Link {
        Link::start_with(TIMES, port, token_file, on)
    }

    fn start_with(
        times: Times,
        port: u16,
        token_file: PathBuf,
        on: impl Fn(LinkEvent) + Send + 'static,
    ) -> Link {
        let shared = Arc::new(Shared::default());
        let link = Link(shared.clone());
        let spawned = std::thread::Builder::new()
            .name("hmux-server-link".into())
            .spawn(move || run(&times, port, &token_file, &shared, &on));
        if let Err(e) = spawned {
            eventlog::log(format!("server link unavailable: {e}"));
        }
        link
    }

    /// The token of the connection that is up now.
    pub fn token(&self) -> Option<String> {
        lock(&self.0.token).clone()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.0.stop.store(true, SeqCst);
    }
}

fn run(times: &Times, port: u16, token_file: &Path, shared: &Shared, on: &dyn Fn(LinkEvent)) {
    let mut logged = String::new();
    while !shared.stop.load(SeqCst) {
        let ended = session(times, port, token_file, shared, on);
        if lock(&shared.token).take().is_some() {
            logged.clear();
            on(LinkEvent::Down);
        }
        // Once per reason: it tries again twice a second.
        if let Err(why) = ended {
            if why != logged {
                eventlog::log(format!("server link: {why}"));
                logged = why;
            }
        }
        std::thread::sleep(times.retry);
    }
}

fn send(ws: &mut WebSocket<TcpStream>, frame: Value) -> Result<(), String> {
    ws.send(Message::Text(frame.to_string().into()))
        .map_err(|e| format!("send: {e}"))
}

/// One connection, from connecting to the reason it ended.
fn session(
    times: &Times,
    port: u16,
    token_file: &Path,
    shared: &Shared,
    on: &dyn Fn(LinkEvent),
) -> Result<(), String> {
    // Every time: the server replaces a token that may have leaked.
    let token = std::fs::read_to_string(token_file)
        .map_err(|e| format!("read {}: {e}", token_file.display()))?
        .trim()
        .to_string();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let stream = TcpStream::connect_timeout(&addr, times.silent)
        .map_err(|e| format!("connect to {addr}: {e}"))?;
    stream
        .set_nodelay(true)
        .and_then(|()| stream.set_read_timeout(Some(times.silent)))
        .and_then(|()| stream.set_write_timeout(Some(times.silent)))
        .map_err(|e| format!("socket: {e}"))?;
    let (mut ws, _) = tungstenite::client(format!("ws://{addr}"), stream)
        .map_err(|e| format!("no hmux server on {addr}: {e}"))?;
    ws.get_mut()
        .set_read_timeout(Some(TICK))
        .map_err(|e| format!("socket: {e}"))?;
    send(
        &mut ws,
        json!({ "type": "hello", "protocol": PROTOCOL, "token": token, "client": "hmux-app" }),
    )?;

    let mut up = false;
    let (mut heard, mut pinged) = (Instant::now(), Instant::now());
    let mut want_state = false;
    let mut asked: Option<Instant> = None;
    // Answers can overtake each other: an older one never replaces a newer.
    let (mut last_id, mut shown_id) = (0u64, 0u64);
    while !shared.stop.load(SeqCst) {
        if heard.elapsed() > times.silent {
            return Err("the server went silent".into());
        }
        if up && pinged.elapsed() >= times.ping {
            ws.send(Message::Ping(Default::default()))
                .map_err(|e| format!("ping: {e}"))?;
            pinged = Instant::now();
        }
        if want_state && asked.is_none_or(|t| t.elapsed() >= REFETCH_EVERY) {
            last_id += 1;
            send(
                &mut ws,
                json!({ "type": "call", "id": last_id, "method": "get_state", "args": {} }),
            )?;
            want_state = false;
            asked = Some(Instant::now());
        }
        let message = match ws.read() {
            Ok(m) => m,
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                continue
            }
            Err(e) => return Err(format!("read: {e}")),
        };
        // Until it welcomes us, talking does not make it our server.
        if up {
            heard = Instant::now();
        }
        let text = match message {
            Message::Text(t) => t,
            Message::Close(_) => return Err("the server closed the connection".into()),
            _ => continue,
        };
        let Ok(frame) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        match (frame["type"].as_str(), up) {
            (Some("welcome"), false) => {
                up = true;
                heard = Instant::now();
                *lock(&shared.token) = Some(token.clone());
                on(LinkEvent::Up {
                    version: frame["daemon_version"].as_str().unwrap_or("").into(),
                });
                send(&mut ws, json!({ "type": "subscribe" }))?;
                want_state = true;
            }
            (Some("error"), _) => {
                let why = format!("the server says {}: {}", frame["code"], frame["message"]);
                if !up {
                    return Err(why);
                }
                eventlog::log(format!("server link: {why}"));
            }
            (Some("event"), true) => {
                let event = frame["event"].as_str().unwrap_or("");
                if event == REMOTE_BANNER_EVENT {
                    if let Some(b) = banner(&frame["data"]) {
                        on(LinkEvent::Banner(b));
                    }
                } else if REFETCH_ON.contains(&event) {
                    want_state = true;
                }
            }
            (Some("result"), true) => {
                let id = frame["id"].as_u64().unwrap_or(0);
                if id > shown_id {
                    shown_id = id;
                    on(LinkEvent::NeedsYou(needs_you(&frame["ok"])));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

// ---- what the app holds ----

/// Managed by the app in client mode.
pub struct Client {
    link: Link,
    port: u16,
    /// Where to look when the server does not answer.
    log: PathBuf,
    install_error: Mutex<Option<String>>,
}

impl Client {
    pub fn new(link: Link, port: u16, log: PathBuf) -> Client {
        Client {
            link,
            port,
            log,
            install_error: Mutex::new(None),
        }
    }

    pub fn install_failed(&self, why: String) {
        *lock(&self.install_error) = Some(why);
    }

    /// The port and token of the server once it has welcomed the link; blocks
    /// for up to `wait`. An error is for the owner to read.
    pub fn connection(&self, wait: Duration) -> Result<(u16, String), String> {
        let end = Instant::now() + wait;
        loop {
            if let Some(token) = self.link.token() {
                *lock(&self.install_error) = None;
                return Ok((self.port, token));
            }
            if let Some(why) = lock(&self.install_error).clone() {
                return Err(why);
            }
            if Instant::now() >= end {
                return Err(format!(
                    "The {} server does not answer on port {}. Its log: {}",
                    FLAVOR.product_name(),
                    self.port,
                    self.log.display()
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

// ---- commands ----

/// The commands that work without a runtime in this process. All others are
/// refused then: most reach it with `Manager::state`, which panics.
const WITHOUT_RUNTIME: &[&str] = &[
    "app_flavor",
    "app_version",
    "clipboard_read_text",
    "clipboard_write_text",
    "install_update",
    "open_url",
    "preview_alert_sound",
    "qa_result",
    "remote_add",
    "remote_connect",
    "remote_disconnect",
    "remote_remove",
    "remote_status",
    "remote_update",
    "remotes_list",
    "server_connection",
    "show_banner",
    "update_available",
    "updated_to_version",
    "voice_cancel",
    "voice_start",
    "voice_status",
    "voice_stop",
];

pub fn needs_runtime(command: &str) -> bool {
    !WITHOUT_RUNTIME.contains(&command)
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver};
    use std::thread::JoinHandle;

    use hmux_daemon::protocol::{ClientFrame, Outcome, ServerFrame, Session};
    use hmux_runtime::notify::{banner_payload, TicketRef};

    use super::*;

    const FAST: Times = Times {
        ping: Duration::from_millis(50),
        silent: Duration::from_millis(400),
        retry: Duration::from_millis(50),
    };

    /// A stand-in for the daemon, with the daemon's own handshake.
    struct Server {
        port: u16,
        stop: Arc<AtomicBool>,
        /// Stops reading and answering, without closing.
        mute: Arc<AtomicBool>,
        /// Frames to send to the client.
        push: Arc<Mutex<Vec<Value>>>,
        subscribed: Arc<AtomicBool>,
        calls: Arc<Mutex<Vec<Instant>>>,
        thread: Option<JoinHandle<()>>,
    }

    fn state() -> Value {
        json!({ "workspaces": [
            { "agents": [{ "status": "needs_you" }, { "status": "running" }] },
            { "agents": [{ "status": "needs_you" }] },
        ]})
    }

    impl Server {
        fn start(port: u16, token: &str) -> Server {
            let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
            listener.set_nonblocking(true).unwrap();
            let mut s = Server {
                port: listener.local_addr().unwrap().port(),
                stop: Arc::default(),
                mute: Arc::default(),
                push: Arc::default(),
                subscribed: Arc::default(),
                calls: Arc::default(),
                thread: None,
            };
            let (stop, mute, push) = (s.stop.clone(), s.mute.clone(), s.push.clone());
            let (subscribed, calls) = (s.subscribed.clone(), s.calls.clone());
            let token = token.to_string();
            s.thread = Some(std::thread::spawn(move || {
                while !stop.load(SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            serve(stream, &token, &stop, &mute, &push, &subscribed, &calls)
                        }
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            }));
            s
        }

        fn send(&self, frame: Value) {
            self.push.lock().unwrap().push(frame);
        }

        fn event(&self, event: &str, data: Value) {
            self.send(json!({ "type": "event", "event": event, "data": data }));
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.stop.store(true, SeqCst);
            let _ = self.thread.take().unwrap().join();
        }
    }

    fn reply(ws: &mut WebSocket<TcpStream>, f: &ServerFrame) {
        let _ = ws.send(Message::Text(serde_json::to_string(f).unwrap().into()));
    }

    fn serve(
        stream: TcpStream,
        token: &str,
        stop: &AtomicBool,
        mute: &AtomicBool,
        push: &Mutex<Vec<Value>>,
        subscribed: &AtomicBool,
        calls: &Mutex<Vec<Instant>>,
    ) {
        stream.set_nonblocking(false).unwrap();
        let Ok(mut ws) = tungstenite::accept(stream) else {
            return;
        };
        ws.get_mut()
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let mut session = Session::new(token.into());
        while !stop.load(SeqCst) {
            if mute.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            if subscribed.load(SeqCst) {
                for f in push.lock().unwrap().drain(..) {
                    let _ = ws.send(Message::Text(f.to_string().into()));
                }
            }
            let text = match ws.read() {
                Ok(Message::Text(t)) => t,
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e))
                    if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    continue
                }
                Err(_) => break,
            };
            match session.on_frame(serde_json::from_str(&text).unwrap()) {
                Outcome::Reply(f) => reply(&mut ws, &f),
                Outcome::Close(f) => {
                    reply(&mut ws, &f);
                    break;
                }
                Outcome::Proceed(ClientFrame::Subscribe) => subscribed.store(true, SeqCst),
                Outcome::Proceed(ClientFrame::Call { id, method, .. }) => {
                    assert_eq!(method, "get_state");
                    calls.lock().unwrap().push(Instant::now());
                    reply(&mut ws, &ServerFrame::Result { id, ok: state() });
                }
                Outcome::Proceed(f) => panic!("unexpected {f:?}"),
            }
        }
        subscribed.store(false, SeqCst);
    }

    fn token_file(token: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("daemon-token");
        std::fs::write(&file, token).unwrap();
        (dir, file)
    }

    fn link(times: Times, port: u16, file: &Path) -> (Link, Receiver<LinkEvent>) {
        let (tx, rx) = channel();
        let link = Link::start_with(times, port, file.into(), move |e| {
            let _ = tx.send(e);
        });
        (link, rx)
    }

    /// The next event that is not a count.
    fn next(rx: &Receiver<LinkEvent>) -> LinkEvent {
        loop {
            match rx.recv_timeout(Duration::from_secs(3)).expect("no event") {
                LinkEvent::NeedsYou(_) => {}
                e => return e,
            }
        }
    }

    fn up() -> LinkEvent {
        LinkEvent::Up {
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    #[test]
    fn speaks_the_daemons_protocol() {
        assert_eq!(PROTOCOL, hmux_daemon::protocol::PROTOCOL_VERSION);
        let dir = Path::new("/x");
        assert_eq!(token_file_in(dir), hmux_daemon::token::token_path(dir));
        let status = serde_json::to_value(hmux_core::status::Status::NeedsYou).unwrap();
        assert_eq!(status, "needs_you");
    }

    #[test]
    fn counts_agents_that_need_you() {
        assert_eq!(needs_you(&state()), 2);
        assert_eq!(needs_you(&json!({ "workspaces": [] })), 0);
        assert_eq!(needs_you(&json!(null)), 0);
    }

    #[test]
    fn asks_for_the_state_when_it_comes_up() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok\n");
        let (link, rx) = link(TIMES, s.port, &file);
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(next(), up());
        assert_eq!(link.token().as_deref(), Some("tok"));
        assert_eq!(next(), LinkEvent::NeedsYou(2));
    }

    #[test]
    fn a_banner_event_becomes_a_banner() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(TIMES, s.port, &file);
        assert_eq!(next(&rx), up());
        // Frames this app does not know are skipped.
        s.send(json!({ "type": "from_the_future", "x": 1 }));
        s.send(json!([1]));
        s.event("something-new", json!(null));
        for (sound, ticket) in [
            (true, None),
            (
                false,
                Some(TicketRef {
                    workspace_id: "w2".into(),
                    ticket_id: 4,
                }),
            ),
        ] {
            let b = Banner {
                agent_id: "a1".into(),
                title: "T-4 needs you".into(),
                body: "Fix".into(),
                sound,
                ticket,
            };
            s.event(REMOTE_BANNER_EVENT, banner_payload(&b));
            assert_eq!(next(&rx), LinkEvent::Banner(b));
        }
    }

    #[test]
    fn a_burst_of_changes_asks_at_most_every_500_ms() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(TIMES, s.port, &file);
        assert_eq!(next(&rx), up());
        for _ in 0..12 {
            for e in REFETCH_ON {
                s.event(e, json!({}));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        std::thread::sleep(Duration::from_millis(700));
        let calls = s.calls.lock().unwrap().clone();
        assert!((3..=5).contains(&calls.len()), "{} calls", calls.len());
        for pair in calls.windows(2) {
            // A little slack: these are arrival times.
            assert!(pair[1] - pair[0] >= Duration::from_millis(400));
        }
    }

    #[test]
    fn reconnects_after_the_server_restarts() {
        let s = Server::start(0, "tok");
        let port = s.port;
        let (_dir, file) = token_file("tok");
        let (link, rx) = link(TIMES, port, &file);
        assert_eq!(next(&rx), up());
        drop(s);
        assert_eq!(next(&rx), LinkEvent::Down);
        assert_eq!(link.token(), None);
        let _s = Server::start(port, "tok");
        assert_eq!(next(&rx), up());
    }

    #[test]
    fn a_changed_token_is_read_again_on_reconnect() {
        let s = Server::start(0, "old");
        let port = s.port;
        let (_dir, file) = token_file("old");
        let (link, rx) = link(FAST, port, &file);
        assert_eq!(next(&rx), up());
        drop(s);
        assert_eq!(next(&rx), LinkEvent::Down);
        let _s = Server::start(port, "new");
        // Refused with the old token: neither up nor down.
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        assert_eq!(link.token(), None);
        std::fs::write(&file, "new").unwrap();
        assert_eq!(next(&rx), up());
        assert_eq!(link.token().as_deref(), Some("new"));
    }

    #[test]
    fn a_server_that_goes_silent_is_given_up() {
        assert!(TIMES.silent <= Duration::from_secs(10));
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(FAST, s.port, &file);
        assert_eq!(next(&rx), up());
        // Idle, but answering pings: it stays up.
        std::thread::sleep(FAST.silent * 2);
        assert!(!rx.try_iter().any(|e| e == LinkEvent::Down));
        s.mute.store(true, SeqCst);
        assert_eq!(next(&rx), LinkEvent::Down);
    }

    #[test]
    fn another_program_on_the_port_is_not_the_server() {
        // Accepts connections (the backlog does) and never says a word.
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = other.local_addr().unwrap().port();
        let (_dir, file) = token_file("tok");
        let (link, rx) = link(FAST, port, &file);
        let client = Client::new(link, port, "/x/server.log".into());
        let err = client.connection(Duration::from_millis(600)).err().unwrap();
        assert!(err.contains("/x/server.log"), "{err}");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_connection_is_the_welcomed_one_or_the_reason_there_is_none() {
        let (_dir, file) = token_file("tok");
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let (link, rx) = link(FAST, port, &file);
        let client = Client::new(link, port, "/x/server.log".into());
        client.install_failed("switched off".into());
        let wait = Duration::from_secs(3);
        assert_eq!(client.connection(wait), Err("switched off".into()));
        // It came up after all (switched on in System Settings).
        let _s = Server::start(port, "tok");
        assert_eq!(next(&rx), up());
        assert_eq!(client.connection(wait), Ok((port, "tok".into())));
    }

    // ---- the mode ----

    #[test]
    fn the_mode_is_remembered_until_it_is_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        // Not created yet, as on a first start.
        let dir = dir.path().join("data");
        let file = dir.join("server-mode");
        assert_eq!(choose_mode(None, &dir), (None, None));
        for (word, method) in [("smapp", Method::SmApp), ("plist", Method::Plist)] {
            assert_eq!(choose_mode(Some(word), &dir), (Some(method), None));
            assert_eq!(std::fs::read_to_string(&file).unwrap(), word);
            assert_eq!(choose_mode(None, &dir), (Some(method), None));
            assert_eq!(choose_mode(Some(""), &dir), (Some(method), None));
        }
        assert_eq!(choose_mode(Some("off"), &dir), (None, None));
        assert!(!file.exists());
        assert_eq!(choose_mode(Some("off"), &dir), (None, None));
        assert_eq!(choose_mode(None, &dir), (None, None));
    }

    #[test]
    fn an_unknown_mode_is_normal_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("server-mode");
        let (mode, note) = choose_mode(Some("launchd"), dir.path());
        assert_eq!(mode, None);
        assert!(note.unwrap().contains("launchd"));
        assert!(!file.exists());
        std::fs::write(&file, "bogus\n").unwrap();
        let (mode, note) = choose_mode(None, dir.path());
        assert_eq!(mode, None);
        assert!(note.unwrap().contains("bogus"));
        std::fs::write(&file, "plist\n").unwrap();
        assert_eq!(choose_mode(None, dir.path()), (Some(Method::Plist), None));
    }

    // ---- installing ----

    #[test]
    fn a_test_run_gets_its_own_agent() {
        let dir = Path::new("/data");
        let s = spec("/app/hmux-daemon".into(), dir, false, Some("sock".into()));
        assert_eq!(s.label, "com.hmux.app.qa.server");
        assert_eq!(s.port, 47602);
        assert_eq!(s.tmux_socket, None);
        assert_eq!(s.data_dir, dir);
        assert_eq!(s.log, dir.join("server.log"));
        let s = spec("/app/hmux-daemon".into(), dir, true, Some("sock".into()));
        assert_eq!(s.label, "com.hmux.app.qa.server.test");
        assert_eq!(s.port, 47603);
        assert_eq!(s.tmux_socket.as_deref(), Some("sock"));
        assert_eq!(s.data_dir, dir);
        let s = spec("/app/hmux-daemon".into(), dir, true, Some(" ".into()));
        assert_eq!(s.tmux_socket, None);
    }

    /// Both are refused before launchd or ServiceManagement is asked.
    #[test]
    fn refuses_what_could_not_work() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("hmux-daemon");
        let s = spec(bin.clone(), dir.path(), true, None);
        let err = install(Method::Plist, &s).unwrap_err().to_string();
        assert!(err.contains("hmux-daemon"), "{err}");
        std::fs::write(&bin, "").unwrap();
        let err = install(Method::SmApp, &s).unwrap_err().to_string();
        assert!(err.contains("plist"), "{err}");
    }

    #[test]
    fn the_other_method_goes_first_and_its_failure_is_not_fatal() {
        use std::cell::RefCell;
        let run = |method, plist_there| {
            let calls = RefCell::new(Vec::new());
            let done = switch(
                method,
                plist_there,
                |m| {
                    calls.borrow_mut().push(("remove", m));
                    anyhow::bail!("needs macOS 13")
                },
                |m| {
                    calls.borrow_mut().push(("add", m));
                    Ok(())
                },
            );
            done.unwrap();
            calls.into_inner()
        };
        assert_eq!(
            run(Method::Plist, false),
            [("remove", Method::SmApp), ("add", Method::Plist)]
        );
        assert_eq!(
            run(Method::SmApp, true),
            [("remove", Method::Plist), ("add", Method::SmApp)]
        );
        // One label for both: removing a plist that is not there would stop
        // the server SMAppService runs.
        assert_eq!(run(Method::SmApp, false), [("add", Method::SmApp)]);
        let failed = switch(Method::SmApp, false, |_| Ok(()), |_| anyhow::bail!("no"));
        assert_eq!(failed.unwrap_err().to_string(), "no");
    }

    // ---- commands ----

    /// A listed command that reached for the runtime would panic.
    #[test]
    fn commands_let_through_do_not_use_the_runtime() {
        let sources = [
            include_str!("commands.rs"),
            include_str!("clipboard.rs"),
            include_str!("updater.rs"),
            include_str!("remote_cmds.rs"),
            include_str!("voice/mod.rs"),
        ]
        .concat();
        for name in WITHOUT_RUNTIME {
            let at = [format!("pub fn {name}("), format!("pub async fn {name}(")]
                .iter()
                .find_map(|f| sources.find(f.as_str()))
                .unwrap_or_else(|| panic!("{name} is not a command"));
            let body = &sources[at..];
            let body = &body[..body.find("\n}\n").unwrap()];
            for bad in ["TauriHost", "State<'_, AppState>", ".state::<AppState>"] {
                assert!(!body.contains(bad), "{name} uses {bad}");
            }
            assert!(!needs_runtime(name));
            assert!(!hmux_runtime::api::METHODS.contains(name), "{name}");
        }
        for name in ["get_state", "attach_pane", "reveal_workspace", "new_one"] {
            assert!(needs_runtime(name), "{name}");
        }
    }
}
