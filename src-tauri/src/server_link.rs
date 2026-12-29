//! hmux as a client: the runtime runs in the bundled hmux-daemon, and this
//! app holds one connection to it for banners and the needs-you count. The
//! page has its own connection (see `server_connection` in commands.rs).

use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use hmux_core::flavor::Flavor;
use hmux_core::paths::{Paths, SERVER_OWNED};
use hmux_core::settings::Settings;
use hmux_runtime::notify::{Banner, Tone, REMOTE_BANNER_EVENT};
use serde::Deserialize;
use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

use crate::server_agent::{self, Method, Spec};
use crate::updater::parse_version;
use crate::{eventlog, FLAVOR};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- the mode ----

/// For hmux QA and test runs: `smapp` runs it as a client (`plist` in a test
/// run), `off` runs the agents in the app. Both are remembered.
pub const MODE_ENV: &str = "HMUX_SERVER";
/// In the data folder. hmux-hook and a login open the app without our
/// environment, and it must not run agents itself beside the server.
const MODE_FILE: &str = "server-mode";
const OFF: &str = "off";

fn method(word: &str) -> Option<Method> {
    match word {
        "smapp" => Some(Method::SmApp),
        "plist" => Some(Method::Plist),
        _ => None,
    }
}

/// How to run.
pub struct Mode {
    /// As a client, and how to install the server; None runs the agents in the
    /// app.
    pub method: Option<Method>,
    /// A line to log, once there is a log.
    pub note: Option<String>,
}

/// What [`choose_mode`] needs to know of this process.
#[derive(Debug, Clone, Copy)]
pub struct Run {
    pub flavor: Flavor,
    /// HMUX_DATA_DIR is set.
    pub test: bool,
    /// Started from an app bundle, which has the server in it.
    pub bundled: bool,
}

impl Run {
    pub fn this() -> Run {
        let exe = std::env::current_exe().unwrap_or_default();
        Run {
            flavor: FLAVOR,
            test: std::env::var_os("HMUX_DATA_DIR").is_some_and(|d| !d.is_empty()),
            bundled: crate::updater::bundle_of(&exe).is_some(),
        }
    }
}

#[derive(Debug, PartialEq)]
enum Remembered {
    Nothing,
    Off,
    Server(Method),
}

/// A file that makes no sense is an error: guessing could run agents beside
/// the server.
fn remembered(file: &Path) -> anyhow::Result<Remembered> {
    let way_out = || {
        format!(
            "{} should hold smapp, off or plist; start once with {MODE_ENV}=smapp or off (or plist, in a test run) to replace it",
            file.display()
        )
    };
    match std::fs::read_to_string(file) {
        Ok(word) if word.trim() == OFF => Ok(Remembered::Off),
        Ok(word) => match method(word.trim()) {
            Some(m) => Ok(Remembered::Server(m)),
            None => bail!("{}, not {:?}", way_out(), word.trim()),
        },
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Remembered::Nothing),
        Err(e) => Err(e).with_context(way_out),
    }
}

/// An app from a bundle is a client of its server. Only hmux QA and test runs
/// have a choice, and a test run has to ask for a server. The plist method is
/// for test runs: elsewhere asking for it is an error, and a remembered one
/// becomes smapp.
pub fn choose_mode(env: Option<&str>, data_dir: &Path, run: Run) -> anyhow::Result<Mode> {
    let word = env.map(str::trim).filter(|w| !w.is_empty());
    if !run.bundled {
        return Ok(Mode {
            method: None,
            note: None,
        });
    }
    if !run.test && run.flavor != Flavor::Qa {
        return Ok(Mode {
            method: Some(Method::SmApp),
            note: word
                .filter(|w| *w != "smapp")
                .map(|w| format!("{MODE_ENV}={w} ignored: the agents run in the server")),
        });
    }
    let file = data_dir.join(MODE_FILE);
    let save = |word: &str| {
        let saved = hmux_core::atomic::write(&file, word);
        saved.err().map(|e| format!("{e:#}"))
    };
    if word == Some(OFF) {
        return Ok(Mode {
            method: None,
            note: save(OFF),
        });
    }
    if let Some((word, m)) = word.and_then(|w| Some((w, method(w)?))) {
        ensure!(
            run.test || m != Method::Plist,
            "{MODE_ENV}=plist is for test runs (HMUX_DATA_DIR) only: use {MODE_ENV}=smapp"
        );
        return Ok(Mode {
            method: Some(m),
            note: save(word),
        });
    }
    let mut note = word.map(|w| format!("unknown {MODE_ENV} {w:?}: ignored"));
    let method = match remembered(&file)? {
        Remembered::Off => None,
        Remembered::Nothing => (!run.test).then_some(Method::SmApp),
        Remembered::Server(Method::Plist) if !run.test => {
            note = save("smapp")
                .or_else(|| Some("the plist method is for test runs: using smapp".into()));
            Some(Method::SmApp)
        }
        Remembered::Server(m) => Some(m),
    };
    Ok(Mode { method, note })
}

// ---- removing ----

/// No server has this data folder (any more): hmux-hook opens the app again itself.
pub fn disown(data_dir: &Path) {
    match std::fs::remove_file(data_dir.join(SERVER_OWNED)) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            eventlog::log(format!("server: remove {SERVER_OWNED}: {e}"));
        }
        _ => {}
    }
}

/// `HMUX_SERVER=remove`: uninstall the server and exit. Only the app itself
/// can unregister its SMAppService agent.
pub const REMOVE: &str = "remove";

/// Both methods, the plist first (SMAppService can take its job, under the same
/// label, for its own), and SMAppService only where it was used. A refused
/// unregister is fine if `gone` then finds nothing left. Whether all of it
/// worked.
fn remove_server(
    data_dir: &Path,
    smapp_registered: bool,
    mut uninstall: impl FnMut(Method) -> anyhow::Result<()>,
    gone: impl Fn() -> bool,
) -> bool {
    let file = data_dir.join(MODE_FILE);
    let smapp =
        smapp_registered || matches!(remembered(&file), Ok(Remembered::Server(Method::SmApp)));
    let mut ok = true;
    for m in [Method::Plist, Method::SmApp] {
        if m == Method::SmApp && !smapp {
            continue;
        }
        match uninstall(m) {
            Ok(()) => eventlog::log(format!("server: {m:?} agent uninstalled")),
            Err(e) => {
                eventlog::log(format!("server: removing the {m:?} agent: {e:#}"));
                if m == Method::SmApp && gone() {
                    eventlog::log("server: nothing of the SmApp agent is left");
                } else {
                    ok = false;
                }
            }
        }
    }
    // One that is still there still opens the app.
    if ok {
        disown(data_dir);
    }
    match std::fs::remove_file(&file) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            eventlog::log(format!("server: remove {}: {e}", file.display()));
            ok = false;
        }
        _ => eventlog::log(format!("server: {MODE_FILE} removed")),
    }
    ok
}

/// The whole run of `HMUX_SERVER=remove`: no window, no runtime. The exit
/// status.
pub fn run_remove() -> i32 {
    let data_dir = Paths::from_env_for(FLAVOR).and_then(|p| {
        let dir = std::path::absolute(p.data_dir)?;
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    });
    let data_dir = match data_dir {
        Ok(dir) => dir,
        Err(e) => {
            eventlog::log(format!("server: removal failed: {e:#}"));
            return 1;
        }
    };
    eventlog::init(data_dir.join("app.log"));
    // Uninstalling needs only the label.
    let s = spec(PathBuf::new(), &data_dir, Run::this().test, None);
    let registered = server_agent::smapp_registered(&s.label);
    let ok = remove_server(
        &data_dir,
        registered,
        |m| server_agent::uninstall(m, &s),
        || server_agent::gone(&s.label),
    );
    i32::from(!ok)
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

/// Install the server with `m`. Calls launchctl, which can take seconds.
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

/// A plist of ours left in place would keep the label from SMAppService.
fn switch(
    m: Method,
    plist_there: bool,
    remove: impl FnOnce(Method) -> anyhow::Result<()>,
    add: impl FnOnce(Method) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    if m == Method::SmApp && plist_there {
        remove(Method::Plist).context("could not remove the plist agent")?;
    }
    add(m)
}

// ---- the link ----

/// The daemon's `PROTOCOL_VERSION`.
const PROTOCOL: u32 = 1;
/// The daemon's `APP_LINK`: this connection is the app, and shows alerts.
const APP_LINK: &str = "hmux-app-link";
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
/// Ids from here up are [`Link::call`]s; the link's own count from 1.
const CALL_IDS: u64 = 1 << 32;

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
// One at a time, passed straight to the callback.
#[allow(clippy::large_enum_variant)]
pub enum LinkEvent {
    Up {
        version: String,
    },
    Down,
    /// Return once it is shown: then the server is told so.
    Banner(Banner),
    /// What `get_state` says, for the badge and the menu.
    Counts {
        needs_you: usize,
        working: usize,
    },
    /// A toast that wants its sound: the server has no speakers.
    Sound(Tone),
    /// The settings were saved: the window's theme and the sound follow.
    Settings(Settings),
}

/// Where the daemon keeps its token.
pub fn token_file_in(data_dir: &Path) -> PathBuf {
    data_dir.join("daemon-token")
}

fn agents(state: &Value) -> impl Iterator<Item = &Value> {
    fn list(v: &Value) -> impl Iterator<Item = &Value> {
        v.as_array().into_iter().flatten()
    }
    list(&state["workspaces"]).flat_map(|w| list(&w["agents"]))
}

/// Agents that need the owner here, in a `get_state` answer: a tab whose Claude
/// runs on another Mac is that Mac's to show.
pub fn needs_you(state: &Value) -> usize {
    agents(state)
        .filter(|a| a["status"] == "needs_you" && a["runOn"].is_null())
        // The server says so of a tab that is used from another Mac.
        .filter(|a| a["alertsElsewhere"] != true)
        .count()
}

/// The tabs in a `get_state` answer whose Claude runs on another Mac, which
/// alerts for them.
fn elsewhere(state: &Value) -> HashSet<String> {
    agents(state)
        .filter(|a| !a["runOn"].is_null())
        .filter_map(|a| a["id"].as_str().map(String::from))
        .collect()
}

/// Agents at work in a `get_state` answer: running, and neither a plain
/// terminal nor a subagent.
pub fn working(state: &Value) -> usize {
    agents(state)
        .filter(|a| a["status"] == "running" && a["parentId"].is_null())
        .filter(|a| a["kind"] != "shell" || a["claudeActive"] == true)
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
        tone: Tone::read(&data["tone"]),
        ticket: serde_json::from_value(data["ticket"].clone()).unwrap_or(None),
        needs_owner: serde_json::from_value(data["needsOwner"].clone()).unwrap_or(None),
    })
}

/// The calls of one connection.
#[derive(Default)]
struct Calls {
    /// Frames for the link's thread to send.
    queue: Vec<(u64, Value)>,
    waiting: HashMap<u64, Sender<Result<Value, String>>>,
}

impl Shared {
    fn round(&self) -> u64 {
        self.rounds.load(SeqCst)
    }

    /// What a session that began in `round` found.
    fn refuse(&self, round: u64, why: Option<Failure>) {
        let mut refused = lock(&self.refused);
        *refused = why.filter(|_| round == self.round());
    }

    /// Start over: an older server is asked to restart once more.
    fn forget(&self) {
        let mut refused = lock(&self.refused);
        *refused = None;
        self.rounds.fetch_add(1, SeqCst);
        self.asked.store(false, SeqCst);
        *lock(&self.since) = Some(Instant::now());
    }

    /// Nobody waiting is a late answer, and is dropped.
    fn answer(&self, id: u64, answer: Result<Value, String>) {
        let waiting = lock(&self.calls)
            .as_mut()
            .and_then(|c| c.waiting.remove(&id));
        if let Some(to) = waiting {
            let _ = to.send(answer);
        }
    }
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    /// The token the server welcomed; None while there is no connection.
    token: Mutex<Option<String>>,
    /// Why the server that answers is not used.
    refused: Mutex<Option<Failure>>,
    /// Goes up when the owner tries again: a refusal from before is dropped.
    /// Changed with `refused` held.
    rounds: AtomicU64,
    /// Since when the server is waited for: the start of the link, its last
    /// loss, or the owner trying again.
    since: Mutex<Option<Instant>>,
    /// It has been asked to restart: once in a run of the app, and once more
    /// each time the owner tries again.
    asked: AtomicBool,
    /// Whether the window is visible and focused.
    active: AtomicBool,
    /// None while there is no connection; dropping it ends the waiting calls.
    calls: Mutex<Option<Calls>>,
    /// How many calls were ever made. Not per connection: a caller that times
    /// out late must not remove a newer connection's call.
    calls_made: AtomicU64,
    /// The alerts this run of the app has shown.
    alerts: Mutex<HashSet<String>>,
}

/// Why there is no connection to give the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    /// For the owner to read.
    pub message: String,
    /// The verdict on a server that is not used, and its version.
    pub refused: Option<(Verdict, String)>,
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure {
            message,
            refused: None,
        }
    }
}

/// The connection to the server, kept up from a thread of its own until this
/// is dropped.
pub struct Link(Arc<Shared>);

impl Link {
    /// `on` runs on the link's thread: it must not wait for the main thread.
    /// `build` is the build id of the hmux-daemon beside the app.
    pub fn start(
        port: u16,
        token_file: PathBuf,
        build: String,
        on: impl Fn(LinkEvent) + Send + 'static,
    ) -> Link {
        Link::start_with(TIMES, port, token_file, build, on)
    }

    fn start_with(
        times: Times,
        port: u16,
        token_file: PathBuf,
        build: String,
        on: impl Fn(LinkEvent) + Send + 'static,
    ) -> Link {
        let shared = Arc::new(Shared {
            since: Mutex::new(Some(Instant::now())),
            ..Shared::default()
        });
        let link = Link(shared.clone());
        let spawned = std::thread::Builder::new()
            .name("hmux-server-link".into())
            .spawn(move || run(&times, port, &token_file, &build, &shared, &on));
        if let Err(e) = spawned {
            eventlog::log(format!("server link unavailable: {e}"));
        }
        link
    }

    /// The token of the connection that is up now.
    pub fn token(&self) -> Option<String> {
        lock(&self.0.token).clone()
    }

    /// Run `method` on the server, waiting up to `wait` for its answer. Errs
    /// at once when the link is down. Not from the link's own thread (`on`),
    /// which is the one that reads the answer.
    pub fn call(&self, method: &str, args: Value, wait: Duration) -> Result<Value, String> {
        let (tx, rx) = channel();
        let id = {
            let mut calls = lock(&self.0.calls);
            let calls = calls.as_mut().ok_or("the hmux server is not connected")?;
            let id = CALL_IDS + self.0.calls_made.fetch_add(1, SeqCst);
            let frame = json!({ "type": "call", "id": id, "method": method, "args": args });
            calls.queue.push((id, frame));
            calls.waiting.insert(id, tx);
            id
        };
        match rx.recv_timeout(wait) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Disconnected) => {
                Err("lost the connection to the hmux server".into())
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(calls) = lock(&self.0.calls).as_mut() {
                    calls.waiting.remove(&id);
                    calls.queue.retain(|(queued, _)| *queued != id);
                }
                Err(format!(
                    "the hmux server did not answer in {} s",
                    wait.as_secs_f32()
                ))
            }
        }
    }

    /// Passed to the server, now and on every new connection.
    pub fn set_active(&self, active: bool) {
        self.0.active.store(active, SeqCst);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.0.stop.store(true, SeqCst);
    }
}

fn run(
    times: &Times,
    port: u16,
    token_file: &Path,
    build: &str,
    shared: &Shared,
    on: &dyn Fn(LinkEvent),
) {
    let mut logged = String::new();
    while !shared.stop.load(SeqCst) {
        let (mut refused, round) = (None, shared.round());
        let ended = session(times, port, token_file, build, shared, on, &mut refused);
        shared.refuse(round, refused);
        *lock(&shared.calls) = None;
        let was_up = lock(&shared.token).is_some();
        if was_up {
            // First the time: without a token it is what counts.
            *lock(&shared.since) = Some(Instant::now());
            *lock(&shared.token) = None;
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

/// What an `error` frame says, safe to log: whatever is on the port has been
/// sent the token, and may repeat it.
fn peer_error(frame: &Value, token: &str) -> String {
    let text = |key: &str| without_token(frame[key].as_str().unwrap_or("?"), token);
    format!("the server says {}: {}", text("code"), text("message"))
}

fn without_token(text: &str, token: &str) -> String {
    text.replace(token, "…")
}

fn send(ws: &mut WebSocket<TcpStream>, frame: Value) -> Result<(), String> {
    ws.send(Message::Text(frame.to_string().into()))
        .map_err(|e| format!("send: {e}"))
}

/// One connection, from connecting to the reason it ended. `refused` is set
/// when that reason is for the owner.
fn session(
    times: &Times,
    port: u16,
    token_file: &Path,
    build: &str,
    shared: &Shared,
    on: &dyn Fn(LinkEvent),
    refused: &mut Option<Failure>,
) -> Result<(), String> {
    // Every time: the server replaces a token that may have leaked.
    let token = std::fs::read_to_string(token_file)
        .map_err(|e| format!("read {}: {e}", token_file.display()))?
        .trim()
        .to_string();
    if token.is_empty() {
        return Err(format!("{} is empty", token_file.display()));
    }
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
    // First which server it is: `hello` is only for one this app can use.
    send(
        &mut ws,
        json!({ "type": "control", "token": token, "ask": "version" }),
    )?;

    // Asked to exit: nothing left to do but wait for it to close.
    let mut exiting = false;
    let mut up = false;
    // What this connection was last told.
    let mut told: Option<bool> = None;
    let (mut heard, mut pinged) = (Instant::now(), Instant::now());
    let mut want_state = false;
    let mut asked: Option<Instant> = None;
    // Answers can overtake each other: an older one never replaces a newer.
    let (mut last_id, mut shown_id) = (0u64, 0u64);
    // Tabs whose alerts are not for here.
    let mut away = HashSet::new();
    let mut last_error = String::new();
    while !shared.stop.load(SeqCst) {
        if heard.elapsed() > times.silent {
            return Err("the server went silent".into());
        }
        if up && pinged.elapsed() >= times.ping {
            ws.send(Message::Ping(Default::default()))
                .map_err(|e| format!("ping: {e}"))?;
            pinged = Instant::now();
        }
        let active = shared.active.load(SeqCst);
        if up && told != Some(active) {
            send(&mut ws, json!({ "type": "app_active", "active": active }))?;
            told = Some(active);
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
        let queued = lock(&shared.calls)
            .as_mut()
            .map(|c| std::mem::take(&mut c.queue));
        for (_, frame) in queued.unwrap_or_default() {
            send(&mut ws, frame)?;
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
            (Some("control"), false) if !exiting => {
                let text = |key: &str| without_token(frame[key].as_str().unwrap_or("?"), &token);
                let version = text("version");
                let theirs = without_token(frame["build"].as_str().unwrap_or(""), &token);
                let mine = env!("CARGO_PKG_VERSION");
                let asked = shared.asked.load(SeqCst);
                let found = verdict((mine, build), (&version, &theirs), asked);
                let why = match found {
                    Verdict::Use => {
                        // Not the old reason while it welcomes us.
                        *lock(&shared.refused) = None;
                        send(
                            &mut ws,
                            json!({ "type": "hello", "protocol": PROTOCOL, "token": token, "client": APP_LINK }),
                        )?;
                        continue;
                    }
                    Verdict::Restart => {
                        eventlog::log(format!(
                            "server link: asking the server ({version}, build {theirs}) to restart"
                        ));
                        send(
                            &mut ws,
                            json!({ "type": "control", "token": token, "ask": "exit" }),
                        )?;
                        // Not before: a send that failed is tried again.
                        shared.asked.store(true, SeqCst);
                        // Trying again before it is gone would find it unchanged.
                        exiting = true;
                        continue;
                    }
                    Verdict::Newer => format!(
                        "The hmux server ({version}) is newer than this app ({mine}). Open the newer hmux."
                    ),
                    Verdict::StillOlder => {
                        format!("The hmux server is still version {version}; this app is {mine}.")
                    }
                };
                *refused = Some(Failure {
                    message: why.clone(),
                    refused: Some((found, version)),
                });
                return Err(why);
            }
            (Some("welcome"), false) => {
                up = true;
                heard = Instant::now();
                *lock(&shared.calls) = Some(Calls::default());
                *lock(&shared.token) = Some(token.clone());
                on(LinkEvent::Up {
                    version: without_token(frame["daemon_version"].as_str().unwrap_or(""), &token),
                });
                send(&mut ws, json!({ "type": "subscribe" }))?;
                want_state = true;
            }
            (Some("error"), true) if frame["id"].as_u64() >= Some(CALL_IDS) => {
                let message = frame["message"].as_str().unwrap_or("?");
                let id = frame["id"].as_u64().unwrap_or(0);
                shared.answer(id, Err(without_token(message, &token)));
            }
            (Some("error"), _) => {
                let why = peer_error(&frame, &token);
                if !up {
                    // It does not know `control`.
                    if frame["code"] == "invalid_frame" {
                        return Err(format!(
                            "{why}; this server is too old to be asked its version: \
                             run scripts/qa-server.sh restart once"
                        ));
                    }
                    return Err(why);
                }
                // An answer to our get_state.
                if frame["id"].is_u64() {
                    want_state = true;
                }
                if why != last_error {
                    eventlog::log(format!("server link: {why}"));
                    last_error = why;
                }
            }
            (Some("event"), true) => {
                let event = frame["event"].as_str().unwrap_or("");
                if event == REMOTE_BANNER_EVENT {
                    let Some(b) = banner(&frame["data"]) else {
                        continue;
                    };
                    let theirs = away.contains(&b.agent_id);
                    let Some(alert) = frame["data"]["alertId"].as_str() else {
                        if !theirs {
                            on(LinkEvent::Banner(b));
                        }
                        continue;
                    };
                    // Sent again when the server did not hear that it was shown.
                    if !theirs && !lock(&shared.alerts).contains(alert) {
                        on(LinkEvent::Banner(b));
                        lock(&shared.alerts).insert(alert.to_string());
                    }
                    // Nobody waits for the answer.
                    let id = CALL_IDS + shared.calls_made.fetch_add(1, SeqCst);
                    let args = json!({ "alertId": alert });
                    send(
                        &mut ws,
                        json!({ "type": "call", "id": id, "method": "alert_shown", "args": args }),
                    )?;
                } else if event == "agent-toast" {
                    let theirs = frame["data"]["agentId"]
                        .as_str()
                        .is_some_and(|id| away.contains(id));
                    if frame["data"]["sound"] == true && !theirs {
                        on(LinkEvent::Sound(Tone::read(&frame["data"]["tone"])));
                    }
                } else if event == "settings-changed" {
                    if let Ok(settings) = Settings::deserialize(&frame["data"]) {
                        on(LinkEvent::Settings(settings));
                    }
                } else if REFETCH_ON.contains(&event) {
                    want_state = true;
                }
            }
            (Some("result"), true) => {
                let id = frame["id"].as_u64().unwrap_or(0);
                if id >= CALL_IDS {
                    shared.answer(id, Ok(frame["ok"].clone()));
                } else if id > shown_id {
                    shown_id = id;
                    let state = &frame["ok"];
                    away = elsewhere(state);
                    on(LinkEvent::Counts {
                        needs_you: needs_you(state),
                        working: working(state),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

// ---- versions ----

/// What to do with a server, from its answer to `version`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Use,
    Restart,
    Newer,
    StillOlder,
}

/// `mine` and `theirs` are (version, build). `asked`: it has already been
/// asked to restart, which is done once in a run of the app.
pub fn verdict(mine: (&str, &str), theirs: (&str, &str), asked: bool) -> Verdict {
    let (my, their) = (parse_version(mine.0), parse_version(theirs.0));
    if their > my {
        Verdict::Newer
    } else if their < my {
        if asked {
            Verdict::StillOlder
        } else {
            Verdict::Restart
        }
    } else if !mine.1.is_empty() && !theirs.1.is_empty() && mine.1 != theirs.1 && !asked {
        Verdict::Restart
    } else {
        Verdict::Use
    }
}

// ---- stopping everything ----

/// How long the server gets before it is asked who has its port, and how long
/// between two looks: one left by a server that just ended is soon free.
const TAKEN_AFTER: Duration = Duration::from_secs(2);

/// How long the server may take to end every agent.
pub const STOP_WAIT: Duration = Duration::from_secs(60);

/// What is needed to take the server away again.
pub struct Installed {
    pub method: Method,
    pub spec: Spec,
}

/// "Stop hmux and all agents", one step at a time.
pub trait Steps {
    /// Has the server end every agent.
    fn server(&self) -> Result<(), String>;
    fn uninstall(&self) -> Result<(), String>;
    /// Waits until nothing of the server is left.
    fn gone(&self) -> Result<(), String>;
    fn quit(&self);
}

/// Ends at the first step that fails, so hmux stays open.
pub fn run_stop(steps: &dyn Steps) -> Result<(), String> {
    steps.server()?;
    steps.uninstall()?;
    steps.gone()?;
    steps.quit();
    Ok(())
}

/// What the server's `StopReport` means.
pub fn stop_report(report: &Value) -> Result<(), String> {
    let failed = report["failed"]
        .as_array()
        .ok_or("the server did not say what it stopped")?;
    if failed.is_empty() {
        return Ok(());
    }
    let failed: Vec<&str> = failed.iter().filter_map(Value::as_str).collect();
    Err(failed.join("\n"))
}

/// How a stop ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    /// Everything is stopped, and hmux is quitting.
    Quitting,
    Cancelled,
    Failed(String),
    /// Another one is under way.
    Busy,
}

#[derive(Default)]
struct Opening {
    /// The server knows that hmux was opened, and was not stopped since.
    told: bool,
    /// From the click until it has failed or was cancelled.
    stopping: bool,
    /// When the owner said yes to the stop under way.
    confirmed: Option<Instant>,
}

/// How long a stop the owner said yes to may hold a quit. One that takes
/// longer is stuck, and hmux must still quit.
const STOP_HOLDS: Duration = Duration::from_secs(90);

/// Ends the stop under way when dropped, also by a panic. Unless hmux then
/// quits, the server is told again that hmux is open.
struct Stopping<'a>(&'a Arc<Client>);

impl Drop for Stopping<'_> {
    fn drop(&mut self) {
        {
            let mut opening = lock(&self.0.opening);
            // Cancelled: the server was asked nothing.
            opening.told &= opening.confirmed.is_none();
            opening.stopping = false;
            opening.confirmed = None;
        }
        self.0.reopen_detached();
    }
}

/// How long the server may take to hear that hmux was opened: it may be ending
/// agents still.
const REOPENED_WAIT: Duration = Duration::from_secs(60);
const REOPENED_RETRY: Duration = Duration::from_secs(1);

// ---- started by the server ----

/// How long after its launch the app may still be asked to open again.
const OPENED_FOR: Duration = Duration::from_secs(15);
/// How long after the link is up a request from just before that may come.
const OPENED_LATE: Duration = Duration::from_secs(2);

/// The server opens the app hidden, and asks again every 2 s until the link
/// is up. macOS passes that on as a click on the Dock icon, which would show
/// the window.
pub struct Launch {
    background: bool,
    at: Instant,
    /// When the first link came up.
    linked: Mutex<Option<Instant>>,
}

impl Launch {
    /// `background`: started with `--background`.
    pub fn new(background: bool, at: Instant) -> Launch {
        Launch {
            background,
            at,
            linked: Mutex::new(None),
        }
    }

    /// The link is up at `now`: the server asks no more.
    pub fn linked(&self, now: Instant) {
        lock(&self.linked).get_or_insert(now);
    }

    /// Whether to show the window when asked to open again at `now`.
    pub fn shows(&self, now: Instant) -> bool {
        !self.background
            || lock(&self.linked).is_some_and(|up| now.saturating_duration_since(up) >= OPENED_LATE)
            || now.saturating_duration_since(self.at) >= OPENED_FOR
    }
}

// ---- what the app holds ----

/// Managed by the app in client mode.
pub struct Client {
    link: Link,
    port: u16,
    /// Where to look when the server does not answer.
    log: PathBuf,
    install_error: Mutex<Option<String>>,
    /// How many focus events have come.
    focus_events: Mutex<u64>,
    opening: Mutex<Opening>,
    /// Held while `reopened` is on its way.
    telling: Mutex<()>,
    /// Held while the server is installed or taken away.
    installing: Mutex<()>,
}

impl Client {
    pub fn new(link: Link, port: u16, log: PathBuf) -> Client {
        Client {
            link,
            port,
            log,
            install_error: Mutex::new(None),
            focus_events: Mutex::new(0),
            opening: Mutex::default(),
            telling: Mutex::default(),
            installing: Mutex::default(),
        }
    }

    /// See [`Link::call`].
    pub fn call(&self, method: &str, args: Value, wait: Duration) -> Result<Value, String> {
        self.link.call(method, args, wait)
    }

    /// Tell the server that hmux was opened, until it has heard: without that
    /// it starts nothing after a stop. Never during a stop. Call this at every
    /// Up; with the link down it leaves it to the next one. Not from the
    /// link's own thread.
    pub fn reopen(&self) {
        let _one = lock(&self.telling);
        let mut logged = String::new();
        while self.link.token().is_some() {
            {
                let opening = lock(&self.opening);
                if opening.told || opening.stopping {
                    return;
                }
            }
            match self.call("reopened", json!({}), REOPENED_WAIT) {
                Ok(_) => {
                    lock(&self.opening).told = true;
                    return;
                }
                Err(e) if e != logged => {
                    eventlog::log(format!("server: reopened: {e}"));
                    logged = e;
                }
                Err(_) => {}
            }
            std::thread::sleep(REOPENED_RETRY);
        }
    }

    fn reopen_detached(self: &Arc<Self>) {
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("hmux-server-reopened".into())
            .spawn(move || me.reopen());
        if let Err(e) = spawned {
            eventlog::log(format!("server: reopened not sent: {e}"));
        }
    }

    /// A stop is under way, from the click on.
    pub fn stopping(&self) -> bool {
        lock(&self.opening).stopping
    }

    /// Whether a quit at `now` must wait for the stop under way.
    pub fn holds_quits(&self, now: Instant) -> bool {
        let opening = lock(&self.opening);
        opening.stopping
            && !opening
                .confirmed
                .is_some_and(|yes| now.saturating_duration_since(yes) >= STOP_HOLDS)
    }

    /// Stop everything if `confirm` says so. See [`Stopping`].
    pub fn stop(self: &Arc<Self>, confirm: impl FnOnce() -> bool, steps: &dyn Steps) -> Stop {
        if std::mem::replace(&mut lock(&self.opening).stopping, true) {
            return Stop::Busy;
        }
        let under_way = Stopping(self);
        if !confirm() {
            return Stop::Cancelled;
        }
        lock(&self.opening).confirmed = Some(Instant::now());
        // One on its way would undo the stop.
        drop(lock(&self.telling));
        let installing = lock(&self.installing);
        match run_stop(steps) {
            Ok(()) => {
                // Nothing installs it again while hmux quits.
                std::mem::forget(installing);
                std::mem::forget(under_way);
                Stop::Quitting
            }
            Err(why) => Stop::Failed(why),
        }
    }

    /// The install at the start of the app. Can take seconds.
    pub fn install(&self, install: impl FnOnce() -> anyhow::Result<()>) {
        let _one = lock(&self.installing);
        self.install_locked(install);
    }

    /// "Try again": forget what the install and the server said, and install
    /// anew. Does nothing during a stop or another install.
    pub fn retry(&self, install: impl FnOnce() -> anyhow::Result<()>) {
        let one = match self.installing.try_lock() {
            Ok(one) => Some(one),
            Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        };
        // In this order: a stop that begins now waits for the lock.
        if one.is_none() || self.stopping() {
            eventlog::log("server: not tried again during a stop or an install");
            return;
        }
        *lock(&self.install_error) = None;
        self.link.0.forget();
        self.install_locked(install);
    }

    fn install_locked(&self, install: impl FnOnce() -> anyhow::Result<()>) {
        match install() {
            Ok(()) => eventlog::log("server installed"),
            Err(e) => {
                eventlog::log(format!("server install failed: {e:#}"));
                self.install_failed(format!("{e:#}"));
            }
        }
    }

    /// A focus event.
    pub fn set_active(&self, active: bool) {
        let mut events = lock(&self.focus_events);
        *events += 1;
        self.link.set_active(active);
    }

    /// Take this before reading the window for [`Client::polled_active`].
    pub fn focus_events(&self) -> u64 {
        *lock(&self.focus_events)
    }

    /// What a read of the window said, unless a focus event has come since
    /// it started: that is newer.
    pub fn polled_active(&self, since: u64, active: bool) {
        let events = lock(&self.focus_events);
        if *events == since {
            self.link.set_active(active);
        }
    }

    fn install_failed(&self, why: String) {
        *lock(&self.install_error) = Some(why);
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Where to look when the server does not answer.
    pub fn log(&self) -> &Path {
        &self.log
    }

    /// The port and token of the server once it has welcomed the link. Blocks
    /// until the server has been waited for as long as `wait`: from the start,
    /// the loss of the link or the last try, not from this call.
    ///
    /// `taken` says whether another program has the port: then it is no use
    /// waiting longer. Asked from [`TAKEN_AFTER`] on, off the main thread.
    pub fn connection_unless(
        &self,
        wait: Duration,
        taken: impl Fn(u16) -> bool,
    ) -> Result<(u16, String), Failure> {
        let mut ask_at = TAKEN_AFTER;
        loop {
            if let Some(token) = self.link.token() {
                *lock(&self.install_error) = None;
                return Ok((self.port, token));
            }
            if let Some(why) = lock(&self.link.0.refused).clone() {
                return Err(why);
            }
            if let Some(why) = lock(&self.install_error).clone() {
                return Err(why.into());
            }
            let since = *lock(&self.link.0.since);
            let waited = since.map_or(wait, |t| t.elapsed());
            let given_up = waited >= wait || {
                let ask = waited >= ask_at;
                if ask {
                    ask_at = waited + TAKEN_AFTER;
                }
                ask && taken(self.port)
            };
            // It may have come up during a slow look at the port.
            if given_up && self.link.token().is_none() {
                return Err(format!(
                    "The {} server does not answer on port {}. Its log: {}",
                    FLAVOR.product_name(),
                    self.port,
                    self.log.display()
                )
                .into());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[cfg(test)]
    fn connection(&self, wait: Duration) -> Result<(u16, String), Failure> {
        self.connection_unless(wait, |_| false)
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::{channel, Receiver};
    use std::thread::JoinHandle;

    use hmux_daemon::protocol::{Ask, ClientFrame, Outcome, ServerFrame, Session};
    use hmux_runtime::notify::{banner_payload, About, TicketRef};

    use super::*;

    const FAST: Times = Times {
        ping: Duration::from_millis(50),
        silent: Duration::from_millis(400),
        retry: Duration::from_millis(50),
    };

    /// A stand-in for the daemon, with the daemon's own handshake.
    struct Server {
        port: u16,
        ctl: Arc<Ctl>,
        thread: Option<JoinHandle<()>>,
    }

    /// The build the link under test has beside it.
    const BUILD: &str = "6-7";

    #[derive(Default)]
    struct Ctl {
        /// What the last `hello` said it is.
        client: Mutex<String>,
        /// The version answered to `control`; None for this app's.
        version: Mutex<Option<String>>,
        /// What an exit turns the version into, as a restart would.
        after_exit: Mutex<Option<String>>,
        /// `control` asks, in order.
        asks: Mutex<Vec<Ask>>,
        hellos: AtomicUsize,
        /// The build answered to `control`; None for the link's. An exit clears it.
        build: Mutex<Option<String>>,
        /// Says nothing to `hello` while set.
        hold_welcome: AtomicBool,
        stop: AtomicBool,
        /// Stops reading and answering, without closing.
        mute: AtomicBool,
        /// Calls to answer with an error first.
        fail: AtomicUsize,
        /// Frames to send to the client.
        push: Mutex<Vec<Value>>,
        subscribed: AtomicBool,
        calls: Mutex<Vec<Instant>>,
        /// Leave calls other than `get_state` for the test to answer.
        asked_of_us: Mutex<Vec<(u64, String, Value)>>,
        /// Every frame after the handshake.
        received: Mutex<Vec<ClientFrame>>,
    }

    impl std::ops::Deref for Server {
        type Target = Ctl;
        fn deref(&self) -> &Ctl {
            &self.ctl
        }
    }

    /// What the link reads from [`state`].
    fn counts() -> LinkEvent {
        LinkEvent::Counts {
            needs_you: 2,
            working: 1,
        }
    }

    fn state() -> Value {
        json!({ "workspaces": [
            { "agents": [{ "status": "needs_you" }, { "status": "running" }] },
            { "agents": [
                { "status": "needs_you" },
                { "status": "needs_you", "alertsElsewhere": true },
                { "id": "far", "status": "needs_you", "runOn": { "appId": "app-1", "name": "Studio" } },
            ] },
        ]})
    }

    impl Server {
        fn start(port: u16, token: &str) -> Server {
            Server::start_failing(port, token, 0)
        }

        /// One that says it is `version` until asked to exit, `after` then.
        fn versioned(token: &str, version: &str, after: Option<&str>) -> Server {
            let s = Server::start(0, token);
            *s.version.lock().unwrap() = Some(version.into());
            *s.after_exit.lock().unwrap() = after.map(str::to_string);
            s
        }

        fn asks(&self) -> Vec<Ask> {
            self.asks.lock().unwrap().clone()
        }

        fn start_failing(port: u16, token: &str, fail: usize) -> Server {
            let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
            listener.set_nonblocking(true).unwrap();
            let port = listener.local_addr().unwrap().port();
            let ctl = Arc::new(Ctl {
                fail: AtomicUsize::new(fail),
                ..Ctl::default()
            });
            let (c, token) = (ctl.clone(), token.to_string());
            let thread = std::thread::spawn(move || {
                while !c.stop.load(SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => serve(stream, &token, &c),
                        Err(_) => std::thread::sleep(Duration::from_millis(5)),
                    }
                }
            });
            Server {
                port,
                ctl,
                thread: Some(thread),
            }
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

    fn serve(stream: TcpStream, token: &str, c: &Ctl) {
        stream.set_nonblocking(false).unwrap();
        let Ok(mut ws) = tungstenite::accept(stream) else {
            return;
        };
        ws.get_mut()
            .set_read_timeout(Some(Duration::from_millis(5)))
            .unwrap();
        let mut session = Session::new(token.into());
        while !c.stop.load(SeqCst) {
            if c.mute.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            if c.subscribed.load(SeqCst) {
                for f in c.push.lock().unwrap().drain(..) {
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
            let frame = serde_json::from_str(&text).unwrap();
            if let ClientFrame::Hello { client, .. } = &frame {
                *c.client.lock().unwrap() = client.clone();
            }
            let outcome = session.on_frame(frame);
            if let Outcome::Proceed(f) = &outcome {
                c.received.lock().unwrap().push(f.clone());
            }
            match outcome {
                Outcome::Proceed(ClientFrame::Control { ask, .. }) => {
                    c.asks.lock().unwrap().push(ask);
                    let version = c.version.lock().unwrap().clone();
                    let answer = ServerFrame::Control {
                        version: version.unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()),
                        protocol: PROTOCOL,
                        build: c.build.lock().unwrap().clone().unwrap_or(BUILD.into()),
                    };
                    reply(&mut ws, &answer);
                    if ask == Ask::Exit {
                        *c.build.lock().unwrap() = None;
                        if let Some(next) = c.after_exit.lock().unwrap().clone() {
                            *c.version.lock().unwrap() = Some(next);
                        }
                        break;
                    }
                }
                Outcome::Reply(f) => {
                    if matches!(f, ServerFrame::Welcome { .. }) {
                        c.hellos.fetch_add(1, SeqCst);
                        while c.hold_welcome.load(SeqCst) && !c.stop.load(SeqCst) {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                    }
                    reply(&mut ws, &f)
                }
                Outcome::Close(f) => {
                    reply(&mut ws, &f);
                    break;
                }
                Outcome::Proceed(ClientFrame::Subscribe) => c.subscribed.store(true, SeqCst),
                Outcome::Proceed(ClientFrame::Call { id, method, args })
                    if method != "get_state" =>
                {
                    c.asked_of_us.lock().unwrap().push((id, method, args));
                }
                Outcome::Proceed(ClientFrame::Call { id, .. }) => {
                    c.calls.lock().unwrap().push(Instant::now());
                    let left = c.fail.load(SeqCst);
                    let answer = if left > 0 {
                        c.fail.store(left - 1, SeqCst);
                        ServerFrame::Error {
                            id: Some(id),
                            code: "panicked".into(),
                            message: "boom".into(),
                            stream: None,
                        }
                    } else {
                        ServerFrame::Result { id, ok: state() }
                    };
                    reply(&mut ws, &answer);
                }
                Outcome::Proceed(ClientFrame::AppActive { .. }) => {}
                Outcome::Proceed(f) => panic!("unexpected {f:?}"),
            }
        }
        c.subscribed.store(false, SeqCst);
    }

    fn token_file(token: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("daemon-token");
        std::fs::write(&file, token).unwrap();
        (dir, file)
    }

    fn link(times: Times, port: u16, file: &Path) -> (Link, Receiver<LinkEvent>) {
        let (tx, rx) = channel();
        let link = Link::start_with(times, port, file.into(), BUILD.into(), move |e| {
            let _ = tx.send(e);
        });
        (link, rx)
    }

    /// The next event that is not a count.
    fn next(rx: &Receiver<LinkEvent>) -> LinkEvent {
        loop {
            match rx.recv_timeout(Duration::from_secs(3)).expect("no event") {
                LinkEvent::Counts { .. } => {}
                e => return e,
            }
        }
    }

    fn up() -> LinkEvent {
        LinkEvent::Up {
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    /// Runs a removal over fakes: whether it worked and what it uninstalled.
    fn removal(mode: Option<&str>, registered: bool, fail: bool) -> (bool, Vec<Method>) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(MODE_FILE);
        if let Some(word) = mode {
            std::fs::write(&file, word).unwrap();
        }
        let mut removed = Vec::new();
        let ok = remove_server(
            dir.path(),
            registered,
            |m| {
                removed.push(m);
                ensure!(!fail, "not permitted");
                Ok(())
            },
            || false,
        );
        assert!(!file.exists(), "server-mode is left");
        (ok, removed)
    }

    #[test]
    fn removing_uninstalls_what_is_there_and_forgets_the_mode() {
        let both = vec![Method::Plist, Method::SmApp];
        assert_eq!(removal(None, false, false), (true, vec![Method::Plist]));
        assert_eq!(
            removal(Some("plist"), false, false),
            (true, vec![Method::Plist])
        );
        assert_eq!(removal(Some("smapp"), false, false), (true, both.clone()));
        assert_eq!(removal(None, true, false), (true, both.clone()));
        assert_eq!(removal(Some("plist"), true, false), (true, both.clone()));
        // A garbled file is no reason to keep anything.
        assert_eq!(
            removal(Some("?"), false, false),
            (true, vec![Method::Plist])
        );
        // One failure does not stop the rest.
        assert_eq!(removal(Some("smapp"), false, true), (false, both));
    }

    #[test]
    fn a_mode_file_that_cannot_be_deleted_is_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(MODE_FILE)).unwrap();
        assert!(!remove_server(dir.path(), false, |_| Ok(()), || true));
    }

    /// A removal where unregistering fails; `left` is whether the job or the
    /// registration is still there afterwards.
    fn refused(failing: Method, left: bool) -> bool {
        let dir = tempfile::tempdir().unwrap();
        remove_server(
            dir.path(),
            true,
            |m| {
                ensure!(m != failing, "not permitted");
                Ok(())
            },
            || !left,
        )
    }

    #[test]
    fn a_refused_unregister_counts_only_when_nothing_is_left() {
        assert!(refused(Method::SmApp, false));
        assert!(!refused(Method::SmApp, true));
        // The plist's own failure is never excused.
        assert!(!refused(Method::Plist, false));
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
    fn an_older_server_is_restarted_once_and_a_newer_one_never() {
        let v = |mine, theirs, asked| verdict(mine, theirs, asked);
        assert_eq!(v(("0.5.0", "b"), ("0.5.0", "b"), false), Verdict::Use);
        assert_eq!(v(("0.5.0", "b"), ("0.4.9", "a"), false), Verdict::Restart);
        assert_eq!(v(("0.5.0", "b"), ("0.4.9", "a"), true), Verdict::StillOlder);
        assert_eq!(v(("0.5.0", "b"), ("0.5.1", "c"), false), Verdict::Newer);
        // A rebuild with the same version (dev, QA).
        assert_eq!(v(("0.5.0", "b"), ("0.5.0", "a"), false), Verdict::Restart);
        assert_eq!(v(("0.5.0", "b"), ("0.5.0", "a"), true), Verdict::Use);
        // An unknown build says nothing; the version still counts.
        assert_eq!(v(("0.5.0", ""), ("0.5.0", "a"), false), Verdict::Use);
        assert_eq!(v(("0.5.0", "b"), ("0.5.0", ""), false), Verdict::Use);
        assert_eq!(v(("0.5.0", ""), ("0.4.9", "a"), false), Verdict::Restart);
        assert_eq!(v(("0.5.0", "b"), ("0.5.1", ""), false), Verdict::Newer);
    }

    #[test]
    fn a_rebuilt_server_is_asked_to_exit_once_then_used() {
        let s = Server::start(0, "tok");
        *s.build.lock().unwrap() = Some("5-6".into());
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(FAST, s.port, &file);
        assert_eq!(next(&rx), up());
        assert_eq!(s.asks(), [Ask::Version, Ask::Exit, Ask::Version]);
        assert_eq!(s.hellos.load(SeqCst), 1);
    }

    #[test]
    fn a_server_that_is_used_again_is_not_refused_while_it_welcomes() {
        let s = Server::versioned("tok", "999.0.0", None);
        let (_dir, file) = token_file("tok");
        let (link, _rx) = link(TIMES, s.port, &file);
        let client = Client::new(link, s.port, "/x/server.log".into());
        let why = client.connection(Duration::from_secs(5)).err().unwrap();
        assert!(why.message.contains("newer"), "{why:?}");
        s.hold_welcome.store(true, SeqCst);
        *s.version.lock().unwrap() = None;
        let end = Instant::now() + Duration::from_secs(5);
        while s.hellos.load(SeqCst) == 0 {
            assert!(Instant::now() < end, "no hello");
            std::thread::sleep(Duration::from_millis(5));
        }
        let why = client.connection(Duration::from_millis(100)).err().unwrap();
        assert!(why.message.contains("does not answer"), "{why:?}");
        s.hold_welcome.store(false, SeqCst);
        assert!(client.connection(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn an_older_server_is_asked_to_exit_once_then_used() {
        let s = Server::versioned("tok", "0.0.1", Some(env!("CARGO_PKG_VERSION")));
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(FAST, s.port, &file);
        assert_eq!(next(&rx), up());
        assert_eq!(s.asks(), [Ask::Version, Ask::Exit, Ask::Version]);
        assert_eq!(s.hellos.load(SeqCst), 1);
    }

    /// The error `connection` gives, which must not take the whole wait.
    fn refusal(s: &Server) -> String {
        let (_dir, file) = token_file("tok");
        let (link, _rx) = link(FAST, s.port, &file);
        let client = Client::new(link, s.port, "/x/server.log".into());
        let start = Instant::now();
        let why = client.connection(Duration::from_secs(15)).err().unwrap();
        assert!(start.elapsed() < Duration::from_secs(5), "{why:?}");
        // It keeps trying.
        let tried = s.asks().len();
        std::thread::sleep(Duration::from_millis(400));
        assert!(s.asks().len() > tried);
        why.message
    }

    #[test]
    fn a_newer_server_is_left_alone_and_said_so() {
        let s = Server::versioned("tok", "999.0.0", None);
        assert_eq!(
            refusal(&s),
            format!(
                "The hmux server (999.0.0) is newer than this app ({}). Open the newer hmux.",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert!(
            s.asks().iter().all(|a| *a == Ask::Version),
            "{:?}",
            s.asks()
        );
        assert_eq!(s.hellos.load(SeqCst), 0);
    }

    #[test]
    fn a_server_still_older_after_the_restart_is_said_so_not_asked_again() {
        let s = Server::versioned("tok", "0.0.1", None);
        assert_eq!(
            refusal(&s),
            format!(
                "The hmux server is still version 0.0.1; this app is {}.",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert_eq!(s.asks().iter().filter(|a| **a == Ask::Exit).count(), 1);
        assert_eq!(s.hellos.load(SeqCst), 0);
    }

    #[test]
    fn asks_for_the_state_when_it_comes_up() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok\n");
        let (link, rx) = link(TIMES, s.port, &file);
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(next(), up());
        assert_eq!(link.token().as_deref(), Some("tok"));
        assert_eq!(next(), counts());
    }

    #[test]
    fn asks_again_after_an_error_answer() {
        let s = Server::start_failing(0, "tok", 2);
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(TIMES, s.port, &file);
        let next = || rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(next(), up());
        assert_eq!(next(), counts());
        let calls = s.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 3);
        for pair in calls.windows(2) {
            assert!(pair[1] - pair[0] >= Duration::from_millis(400));
        }
    }

    #[test]
    fn the_token_is_never_repeated_from_the_peer() {
        let frame = json!({ "type": "error", "code": "bad s3cret", "message": "got s3cret!" });
        let why = peer_error(&frame, "s3cret");
        assert_eq!(why, "the server says bad …: got …!");

        // A program that greets us with our own token.
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = other.local_addr().unwrap().port();
        let (_dir, file) = token_file("s3cret");
        let (_link, rx) = link(FAST, port, &file);
        let mut ws = tungstenite::accept(other.accept().unwrap().0).unwrap();
        let _ = ws.read().unwrap();
        let control = ServerFrame::Control {
            version: env!("CARGO_PKG_VERSION").into(),
            protocol: PROTOCOL,
            build: BUILD.into(),
        };
        reply(&mut ws, &control);
        let _ = ws.read().unwrap();
        let welcome = json!({ "type": "welcome", "daemon_version": "1 s3cret" });
        ws.send(Message::Text(welcome.to_string().into())).unwrap();
        let version = "1 …".to_string();
        assert_eq!(next(&rx), LinkEvent::Up { version });
    }

    #[test]
    fn an_empty_token_file_is_not_a_token() {
        let s = Server::start(0, "");
        let (_dir, file) = token_file("\n");
        let (_link, rx) = link(FAST, s.port, &file);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }

    /// The `app_active` values the stand-in has been sent.
    fn reported(s: &Server) -> Vec<bool> {
        let frames = s.received.lock().unwrap();
        let active = |f: &ClientFrame| match f {
            ClientFrame::AppActive { active } => Some(*active),
            _ => None,
        };
        frames.iter().filter_map(active).collect()
    }

    fn reports(s: &Server, want: &[bool], within: Duration) {
        let end = Instant::now() + within;
        while reported(s) != want {
            assert!(Instant::now() < end, "{:?}, not {want:?}", reported(s));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn tells_the_server_whether_the_window_is_active() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        let (link, rx) = link(FAST, s.port, &file);
        assert_eq!(next(&rx), up());
        reports(&s, &[false], Duration::from_secs(3));
        link.set_active(true);
        reports(&s, &[false, true], Duration::from_millis(500));
        link.set_active(true);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reported(&s), [false, true]);

        let port = s.port;
        drop(s);
        assert_eq!(next(&rx), LinkEvent::Down);
        let s = Server::start(port, "tok");
        assert_eq!(next(&rx), up());
        reports(&s, &[true], Duration::from_secs(3));
    }

    #[test]
    fn a_poll_read_from_before_a_focus_event_does_not_count() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        let (link, rx) = link(FAST, s.port, &file);
        assert_eq!(next(&rx), up());
        reports(&s, &[false], Duration::from_secs(3));
        let client = Client::new(link, s.port, PathBuf::new());
        client.polled_active(client.focus_events(), true);
        reports(&s, &[false, true], Duration::from_secs(3));
        // The window loses focus while the next poll is reading.
        let since = client.focus_events();
        client.set_active(false);
        reports(&s, &[false, true, false], Duration::from_secs(3));
        client.polled_active(since, true);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(reported(&s), [false, true, false]);
        client.polled_active(client.focus_events(), true);
        reports(&s, &[false, true, false, true], Duration::from_secs(3));
    }

    #[test]
    fn a_toast_with_a_sound_becomes_a_sound() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(TIMES, s.port, &file);
        assert_eq!(next(&rx), up());
        s.event("agent-toast", json!({ "sound": false }));
        s.event("agent-toast", json!({ "sound": true }));
        assert_eq!(next(&rx), LinkEvent::Sound(Tone::Agent));
        s.event("agent-toast", json!({ "sound": true, "tone": "command" }));
        assert_eq!(next(&rx), LinkEvent::Sound(Tone::Command));
        std::thread::sleep(Duration::from_millis(300));
        assert!(rx.try_iter().all(|e| !matches!(e, LinkEvent::Sound(_))));
    }

    #[test]
    fn saved_settings_come_with_their_theme() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(TIMES, s.port, &file);
        assert_eq!(next(&rx), up());
        // What does not parse says nothing.
        s.event("settings-changed", json!(null));
        s.event("settings-changed", json!("dark"));
        s.event("settings-changed", json!({ "theme": 3 }));
        let saved = Settings {
            theme: "nord".into(),
            ..Settings::default()
        };
        s.event("settings-changed", serde_json::to_value(&saved).unwrap());
        assert_eq!(next(&rx), LinkEvent::Settings(saved));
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
        for (sound, tone, ticket) in [
            (true, Tone::Command, None),
            (
                false,
                Tone::Agent,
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
                tone,
                ticket,
                needs_owner: Some(About::Everyone),
            };
            s.event(REMOTE_BANNER_EVENT, banner_payload(&b, None));
            assert_eq!(next(&rx), LinkEvent::Banner(b));
        }
    }

    /// The ids the server was told were shown.
    fn confirmed(s: &Server) -> Vec<String> {
        let calls = s.asked_of_us.lock().unwrap();
        calls
            .iter()
            .filter(|(_, method, _)| method == "alert_shown")
            .map(|(_, _, args)| args["alertId"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn an_alert_is_confirmed_each_time_and_shown_once() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        // What the server had been told while the banner was being shown.
        let (seen, shown) = channel();
        let ctl = s.ctl.clone();
        let _link = Link::start_with(TIMES, s.port, file, BUILD.into(), move |e| {
            if let LinkEvent::Banner(b) = e {
                std::thread::sleep(Duration::from_millis(50));
                let calls = ctl.asked_of_us.lock().unwrap().len();
                let _ = seen.send((b.title, calls));
            }
        });
        let alert = |title: &str, id| {
            let b = Banner {
                agent_id: "a1".into(),
                title: title.into(),
                body: "b".into(),
                sound: false,
                tone: Default::default(),
                ticket: None,
                needs_owner: Some(About::Agent("a1".into())),
            };
            s.event(REMOTE_BANNER_EVENT, banner_payload(&b, id));
        };
        let within = Duration::from_secs(5);
        alert("one", Some("1-1"));
        assert_eq!(shown.recv_timeout(within).unwrap(), ("one".into(), 0));
        // Sent again, as after a lost link.
        alert("one", Some("1-1"));
        alert("news", None);
        assert_eq!(shown.recv_timeout(within).unwrap().0, "news");
        alert("two", Some("1-2"));
        assert_eq!(shown.recv_timeout(within).unwrap().0, "two");
        let end = Instant::now() + within;
        while confirmed(&s).len() < 3 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(confirmed(&s), ["1-1", "1-1", "1-2"]);
        assert_eq!(*s.client.lock().unwrap(), hmux_daemon::attention::APP_LINK);
    }

    #[test]
    fn an_alert_of_another_macs_tab_is_confirmed_and_not_shown() {
        let s = Server::start(0, "tok");
        let (_dir, file) = token_file("tok");
        let (_link, rx) = link(TIMES, s.port, &file);
        assert_eq!(next(&rx), up());
        // It knows whose tab is whose once it has read the state.
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)), Ok(counts()));
        let alert = |agent: &str| {
            let b = Banner {
                agent_id: agent.into(),
                title: agent.into(),
                body: "b".into(),
                sound: true,
                tone: Tone::Agent,
                ticket: None,
                needs_owner: Some(About::Agent(agent.into())),
            };
            s.event(REMOTE_BANNER_EVENT, banner_payload(&b, Some(agent)));
            s.event(REMOTE_BANNER_EVENT, banner_payload(&b, None));
            s.event("agent-toast", json!({ "agentId": agent, "sound": true }));
            b
        };
        alert("far");
        let near = alert("near");
        assert_eq!(next(&rx), LinkEvent::Banner(near.clone()));
        assert_eq!(next(&rx), LinkEvent::Banner(near));
        assert_eq!(next(&rx), LinkEvent::Sound(Tone::Agent));
        let end = Instant::now() + Duration::from_secs(5);
        while confirmed(&s).len() < 2 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(confirmed(&s), ["far", "near"]);
    }

    #[test]
    fn asked_to_open_again_the_window_stays_hidden_only_while_it_starts_hidden() {
        let at = Instant::now();
        let after = |secs| at + Duration::from_secs(secs);
        let hidden = Launch::new(true, at);
        assert!(!hidden.shows(after(0)));
        assert!(!hidden.shows(after(14)));
        assert!(hidden.shows(after(15)));
        hidden.linked(after(3));
        // The server may have asked just before it saw the link.
        assert!(!hidden.shows(after(4)));
        assert!(hidden.shows(after(5)));
        // Only the first link counts, and never beyond the 15 s.
        hidden.linked(after(10));
        assert!(hidden.shows(after(11)));
        let slow = Launch::new(true, at);
        slow.linked(after(14));
        assert!(slow.shows(after(15)));
        assert!(Launch::new(false, at).shows(after(0)));
    }

    #[test]
    fn disowning_removes_the_file_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("store.json"), "{}").unwrap();
        for there in [true, false] {
            if there {
                std::fs::write(dir.path().join(SERVER_OWNED), "").unwrap();
            }
            disown(dir.path());
            let left: Vec<_> = std::fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(left, ["store.json"]);
        }
    }

    #[test]
    fn a_removed_server_owns_nothing_and_one_that_stays_does() {
        for removed in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let owned = dir.path().join(SERVER_OWNED);
            std::fs::write(&owned, "").unwrap();
            let uninstall = |_| {
                ensure!(removed, "not permitted");
                Ok(())
            };
            assert_eq!(
                remove_server(dir.path(), true, uninstall, || false),
                removed
            );
            assert_eq!(owned.exists(), !removed);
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
        assert!(err.message.contains("/x/server.log"), "{err:?}");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_taken_port_ends_the_wait_early_but_a_free_one_does_not() {
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = other.local_addr().unwrap().port();
        let (_dir, file) = token_file("tok");
        let (link, _rx) = link(FAST, port, &file);
        let client = Client::new(link, port, "/x/server.log".into());
        let start = Instant::now();
        let asked = |p| {
            assert_eq!(p, port);
            true
        };
        let long = Duration::from_secs(30);
        assert!(client.connection_unless(long, asked).is_err());
        let took = start.elapsed();
        assert!(took >= TAKEN_AFTER && took < long / 3, "{took:?}");
        // Nobody has it: the whole wait, counted from the start.
        let wait = TAKEN_AFTER * 2;
        assert!(client.connection_unless(wait, |_| false).is_err());
        assert!(start.elapsed() >= wait);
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
        assert_eq!(
            client.connection(wait),
            Err("switched off".to_string().into())
        );
        // It came up after all (switched on in System Settings).
        let _s = Server::start(port, "tok");
        assert_eq!(next(&rx), up());
        assert_eq!(client.connection(wait), Ok((port, "tok".into())));
    }

    #[test]
    fn a_retry_asks_an_older_server_once_more() {
        let (_dir, file) = token_file("tok");
        let s = Server::versioned("tok", "0.0.1", None);
        let (link, _rx) = link(FAST, s.port, &file);
        let client = Client::new(link, s.port, "/x/server.log".into());
        let asked = || {
            let asks = s.asks.lock().unwrap();
            asks.iter().filter(|a| matches!(a, Ask::Exit)).count()
        };
        let older = client.connection(Duration::from_secs(3)).err().unwrap();
        assert_eq!(older.refused, Some((Verdict::StillOlder, "0.0.1".into())));
        assert_eq!(asked(), 1);
        client.retry(|| Ok(()));
        let again = client.connection(Duration::from_secs(3)).err().unwrap();
        assert_eq!(again.refused, older.refused);
        assert_eq!(asked(), 2);
    }

    // ---- the mode ----

    const TEST: Run = Run {
        flavor: Flavor::Qa,
        test: true,
        bundled: true,
    };
    const QA: Run = Run {
        test: false,
        ..TEST
    };

    #[test]
    fn each_case_has_its_mode() {
        use Flavor::{Dev, Prod, Qa};
        let own = |flavor| Run { flavor, ..QA };
        let test = |flavor| Run { flavor, ..TEST };
        let loose = |flavor| Run {
            bundled: false,
            ..own(flavor)
        };
        let server = Some(Method::SmApp);
        for (run, env, file, want) in [
            (own(Prod), None, None, server),
            (own(Dev), None, None, server),
            (own(Qa), None, None, server),
            // Never beside the server.
            (own(Prod), Some("off"), Some("off"), server),
            (own(Dev), Some("off"), Some("off"), server),
            (own(Prod), Some("plist"), Some("nonsense"), server),
            (own(Qa), Some("off"), None, None),
            (own(Qa), None, Some("off"), None),
            (own(Qa), Some("smapp"), Some("off"), server),
            (test(Prod), None, None, None),
            (test(Qa), None, None, None),
            (test(Prod), Some("plist"), None, Some(Method::Plist)),
            (loose(Prod), None, None, None),
            (loose(Dev), Some("smapp"), None, None),
            (loose(Qa), None, Some("smapp"), None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(MODE_FILE);
            if let Some(text) = file {
                std::fs::write(&path, text).unwrap();
            }
            let mode = choose_mode(env, dir.path(), run).unwrap();
            assert_eq!(mode.method, want, "{run:?} {env:?} {file:?}");
            if run.flavor != Qa && !run.test {
                let left = std::fs::read_to_string(&path).ok();
                assert_eq!(left.as_deref(), file, "{run:?} {env:?}");
                assert_eq!(mode.note.is_some(), run.bundled && env.is_some());
            }
        }
    }

    /// The method of a test run, which may use either.
    fn mode(env: Option<&str>, dir: &Path) -> Option<Method> {
        let c = choose_mode(env, dir, TEST).unwrap();
        assert_eq!(c.note, None);
        c.method
    }

    #[test]
    fn the_mode_is_remembered_until_it_is_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        // Not created yet, as on a first start.
        let dir = dir.path().join("data");
        let file = dir.join("server-mode");
        assert_eq!(mode(None, &dir), None);
        for (word, m) in [("smapp", Method::SmApp), ("plist", Method::Plist)] {
            assert_eq!(mode(Some(word), &dir), Some(m));
            assert_eq!(std::fs::read_to_string(&file).unwrap(), word);
            assert_eq!(mode(None, &dir), Some(m));
            assert_eq!(mode(Some(""), &dir), Some(m));
        }
        assert_eq!(mode(Some("off"), &dir), None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "off");
        assert_eq!(mode(Some("off"), &dir), None);
        assert_eq!(mode(None, &dir), None);
    }

    #[test]
    fn an_unknown_variable_keeps_the_remembered_mode_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("server-mode");
        let c = choose_mode(Some("launchd"), dir.path(), TEST).unwrap();
        assert_eq!(c.method, None);
        assert!(c.note.unwrap().contains("launchd"));
        assert!(!file.exists());
        std::fs::write(&file, "plist\n").unwrap();
        let c = choose_mode(Some("launchd"), dir.path(), TEST).unwrap();
        assert_eq!(c.method, Some(Method::Plist));
        assert!(c.note.unwrap().contains("launchd"));
    }

    /// Normal mode would run agents beside the server.
    #[test]
    fn a_mode_file_that_makes_no_sense_stops_the_start() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("server-mode");
        let refused = |env| {
            let err = format!("{:#}", choose_mode(env, dir.path(), TEST).err().unwrap());
            assert!(err.contains(&file.display().to_string()), "{err}");
        };
        for text in ["bogus", ""] {
            std::fs::write(&file, text).unwrap();
            refused(None);
            refused(Some("launchd"));
        }
        std::fs::write(&file, [0xff, 0xfe]).unwrap();
        refused(None);
        // Saying what to do is a way out.
        assert_eq!(
            choose_mode(Some("plist"), dir.path(), TEST).unwrap().method,
            Some(Method::Plist)
        );
        std::fs::write(&file, "bogus").unwrap();
        assert_eq!(
            choose_mode(Some("off"), dir.path(), TEST).unwrap().method,
            None
        );
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        refused(None);
    }

    #[test]
    fn the_plist_method_is_for_test_runs() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("server-mode");
        let err = choose_mode(Some("plist"), dir.path(), QA).err();
        let err = format!("{:#}", err.expect("plist accepted"));
        assert!(err.contains("smapp"), "{err}");
        assert!(!file.exists());
        // Remembered from before: smapp from now on, and the old plist goes.
        std::fs::write(&file, "plist").unwrap();
        for env in [None, Some("launchd")] {
            let c = choose_mode(env, dir.path(), QA).unwrap();
            assert_eq!(c.method, Some(Method::SmApp));
            assert!(c.note.is_some());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "smapp");
            std::fs::write(&file, "plist").unwrap();
        }
        let m = choose_mode(None, dir.path(), QA).unwrap().method;
        let (calls, done) = run_switch(m.unwrap(), true, Ok(()));
        assert_eq!(calls, [("remove", Method::Plist), ("add", Method::SmApp)]);
        assert_eq!(done, Ok(()));
    }

    type Calls = Vec<(&'static str, Method)>;

    /// What a switch did, with `removing` as the removal's answer.
    fn run_switch(
        m: Method,
        plist_there: bool,
        removing: Result<(), &'static str>,
    ) -> (Calls, Result<(), String>) {
        let calls = std::cell::RefCell::new(Vec::new());
        let done = switch(
            m,
            plist_there,
            |m| {
                calls.borrow_mut().push(("remove", m));
                removing.map_err(anyhow::Error::msg)
            },
            |m| {
                calls.borrow_mut().push(("add", m));
                Ok(())
            },
        );
        (calls.into_inner(), done.map_err(|e| format!("{e:#}")))
    }

    // ---- installing ----

    #[test]
    fn a_test_run_gets_its_own_agent() {
        let dir = Path::new("/data");
        let s = spec("/app/hmux-daemon".into(), dir, false, Some("sock".into()));
        assert_eq!(s.label, FLAVOR.server_label());
        assert_eq!(s.port, FLAVOR.server_port());
        assert_eq!(s.tmux_socket, None);
        assert_eq!(s.data_dir, dir);
        assert_eq!(s.log, dir.join("server.log"));
        let s = spec("/app/hmux-daemon".into(), dir, true, Some("sock".into()));
        assert_eq!(s.label, format!("{}.test", FLAVOR.server_label()));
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
    fn only_smapp_removes_a_plist_first() {
        let (sm, plist) = (Method::SmApp, Method::Plist);
        for plist_there in [false, true] {
            let (calls, _) = run_switch(plist, plist_there, Ok(()));
            assert_eq!(calls, [("add", plist)]);
        }
        // The plist job would keep the label.
        let (calls, done) = run_switch(sm, true, Err("busy"));
        assert_eq!(calls, [("remove", plist)]);
        assert!(done.unwrap_err().contains("busy"));
        // Without a plist of ours, the loaded job is SMAppService's.
        let (calls, _) = run_switch(sm, false, Ok(()));
        assert_eq!(calls, [("add", sm)]);
        let failed = switch(sm, false, |_| Ok(()), |_| anyhow::bail!("no"));
        assert_eq!(failed.unwrap_err().to_string(), "no");
    }
    impl Link {
        /// Entries left behind by calls.
        fn waiting(&self) -> usize {
            let calls = lock(&self.0.calls);
            calls
                .as_ref()
                .map_or(0, |c| c.waiting.len() + c.queue.len())
        }
    }

    impl Server {
        /// The calls left for the test, once there are `n`.
        fn waiting_for(&self, n: usize) -> Vec<(u64, String, Value)> {
            let end = Instant::now() + Duration::from_secs(3);
            loop {
                let calls = self.asked_of_us.lock().unwrap().clone();
                if calls.len() >= n {
                    return calls;
                }
                assert!(Instant::now() < end, "{} calls", calls.len());
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        /// Answer `id` with the `name` it was called with.
        fn answer(&self, id: u64, ok: Value) {
            self.send(json!({ "type": "result", "id": id, "ok": ok }));
        }
    }

    /// A link that has come up and counted once.
    fn up_link(s: &Server) -> (Arc<Link>, Receiver<LinkEvent>, tempfile::TempDir) {
        let (dir, file) = token_file("tok");
        let (link, rx) = link(TIMES, s.port, &file);
        assert_eq!(next(&rx), up());
        let count = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(count, counts());
        (Arc::new(link), rx, dir)
    }

    fn call(link: &Arc<Link>, name: &str, wait: Duration) -> JoinHandle<Result<Value, String>> {
        let (link, args) = (link.clone(), json!({ "name": name }));
        std::thread::spawn(move || link.call("path", args, wait))
    }

    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn overlapping_calls_each_get_their_own_answer() {
        for reversed in [false, true] {
            let s = Server::start(0, "tok");
            let (link, _rx, _dir) = up_link(&s);
            let (a, b) = (call(&link, "a", LONG), call(&link, "b", LONG));
            let mut calls = s.waiting_for(2);
            if reversed {
                calls.reverse();
            }
            assert_ne!(calls[0].0, calls[1].0);
            for (id, method, args) in calls {
                assert_eq!(method, "path");
                s.answer(id, args["name"].clone());
            }
            assert_eq!(a.join().unwrap(), Ok(json!("a")));
            assert_eq!(b.join().unwrap(), Ok(json!("b")));
            assert_eq!(link.waiting(), 0);
        }
    }

    #[test]
    fn an_error_answer_is_its_message() {
        let s = Server::start(0, "tok");
        let (link, _rx, _dir) = up_link(&s);
        let a = call(&link, "a", LONG);
        let id = s.waiting_for(1)[0].0;
        s.send(json!({ "type": "error", "id": id, "code": "failed", "message": "unknown workspace x" }));
        assert_eq!(a.join().unwrap(), Err("unknown workspace x".into()));
        assert_eq!(link.waiting(), 0);
        // Not an error of the count's: it is not asked for again.
        let asked = s.calls.lock().unwrap().len();
        std::thread::sleep(REFETCH_EVERY * 2);
        assert_eq!(s.calls.lock().unwrap().len(), asked);
    }

    #[test]
    fn a_call_that_is_not_answered_times_out_and_a_late_answer_is_dropped() {
        let s = Server::start(0, "tok");
        let (link, rx, _dir) = up_link(&s);
        let why = link
            .call("path", json!({}), Duration::from_millis(300))
            .unwrap_err();
        assert!(why.contains("did not answer"), "{why}");
        assert_eq!(link.waiting(), 0);
        s.answer(s.waiting_for(1)[0].0, json!("late"));
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
        // The link is still in use.
        let a = call(&link, "a", LONG);
        s.answer(s.waiting_for(2)[1].0, json!("a"));
        assert_eq!(a.join().unwrap(), Ok(json!("a")));
    }

    #[test]
    fn a_dropped_link_ends_a_waiting_call_and_refuses_the_next() {
        let s = Server::start(0, "tok");
        let (link, rx, _dir) = up_link(&s);
        let a = call(&link, "a", Duration::from_secs(30));
        s.waiting_for(1);
        let start = Instant::now();
        drop(s);
        let why = a.join().unwrap().unwrap_err();
        assert!(why.contains("lost"), "{why}");
        assert_eq!(next(&rx), LinkEvent::Down);
        let why = link.call("path", json!({}), LONG).unwrap_err();
        assert!(why.contains("not connected"), "{why}");
        assert!(start.elapsed() < LONG);
    }

    /// A link that lost its server with a call `a` waiting, and is up again on
    /// a new one; and that call's id.
    fn reconnected() -> (Server, Arc<Link>, tempfile::TempDir, u64) {
        let s = Server::start(0, "tok");
        let port = s.port;
        let (link, rx, dir) = up_link(&s);
        let a = call(&link, "a", LONG);
        let id = s.waiting_for(1)[0].0;
        drop(s);
        assert!(a.join().unwrap().is_err());
        assert_eq!(next(&rx), LinkEvent::Down);
        let s = Server::start(port, "tok");
        assert_eq!(next(&rx), up());
        (s, link, dir, id)
    }

    #[test]
    fn a_call_after_a_reconnect_is_answered() {
        let (s, link, _dir, _) = reconnected();
        let b = call(&link, "b", LONG);
        s.answer(s.waiting_for(1)[0].0, json!("b"));
        assert_eq!(b.join().unwrap(), Ok(json!("b")));
        assert_eq!(link.waiting(), 0);
    }

    /// A caller that times out as the link reconnects removes its own id, which
    /// must not be a newer call's.
    #[test]
    fn a_calls_id_is_never_used_again_after_a_reconnect() {
        let (s, link, _dir, old) = reconnected();
        let b = call(&link, "b", LONG);
        let new = s.waiting_for(1)[0].0;
        assert_ne!(new, old);
        s.answer(new, json!("b"));
        assert_eq!(b.join().unwrap(), Ok(json!("b")));
    }

    #[test]
    fn a_call_before_the_link_is_up_errs_at_once() {
        let s = Server::start(0, "tok");
        s.hold_welcome.store(true, SeqCst);
        let (_dir, file) = token_file("tok");
        let (link, _rx) = link(TIMES, s.port, &file);
        let start = Instant::now();
        let why = link.call("path", json!({}), LONG).unwrap_err();
        assert!(why.contains("not connected"), "{why}");
        assert!(start.elapsed() < Duration::from_secs(1));
        s.hold_welcome.store(false, SeqCst);
    }

    #[test]
    fn working_leaves_out_shells_and_subagents() {
        let agent = |status: &str, kind: &str, extra: Value| {
            let mut a = json!({ "status": status, "kind": kind, "claudeActive": false });
            a.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            a
        };
        let state = json!({ "workspaces": [
            { "agents": [
                agent("running", "claude", json!({})),
                agent("running", "shell", json!({})),
                // A terminal running Claude Code is an agent.
                agent("running", "shell", json!({ "claudeActive": true })),
                agent("running", "acp", json!({ "parentId": "a1" })),
                agent("needs_you", "claude", json!({})),
            ] },
            { "agents": [agent("running", "acp", json!({})), agent("idle", "acp", json!({}))] },
        ] });
        assert_eq!(working(&state), 3);
        assert_eq!(working(&json!(null)), 0);
    }

    struct FakeSteps {
        fail_at: &'static str,
        ran: std::cell::RefCell<Vec<&'static str>>,
    }

    impl FakeSteps {
        fn step(&self, name: &'static str) -> Result<(), String> {
            self.ran.borrow_mut().push(name);
            assert_ne!(self.fail_at, "panic");
            if self.fail_at == name {
                return Err(format!("{name} failed"));
            }
            Ok(())
        }
    }

    impl Steps for FakeSteps {
        fn server(&self) -> Result<(), String> {
            self.step("server")
        }
        fn uninstall(&self) -> Result<(), String> {
            self.step("uninstall")
        }
        fn gone(&self) -> Result<(), String> {
            self.step("gone")
        }
        fn quit(&self) {
            let _ = self.step("quit");
        }
    }

    #[test]
    fn stop_runs_in_order_and_ends_at_the_first_failure() {
        let all = ["server", "uninstall", "gone", "quit"];
        for (fail_at, ran) in [("", 4), ("server", 1), ("uninstall", 2), ("gone", 3)] {
            let steps = FakeSteps {
                fail_at,
                ran: Default::default(),
            };
            let result = run_stop(&steps);
            assert_eq!(steps.ran.take(), all[..ran], "{fail_at}");
            let want = (!fail_at.is_empty()).then(|| format!("{fail_at} failed"));
            assert_eq!(result.err(), want);
        }
    }

    #[test]
    fn a_report_with_failures_is_a_failed_stop() {
        assert_eq!(stop_report(&json!({ "stopped": 2, "failed": [] })), Ok(()));
        let report = json!({ "stopped": 1, "failed": ["tab a1", "tab a2"] });
        assert_eq!(stop_report(&report), Err("tab a1\ntab a2".into()));
        assert!(stop_report(&json!(null)).is_err());
    }

    /// A client whose link is up.
    fn up_client(s: &Server) -> (Arc<Client>, Receiver<LinkEvent>, tempfile::TempDir) {
        let (dir, file) = token_file("tok");
        let (link, rx) = link(FAST, s.port, &file);
        assert_eq!(next(&rx), up());
        let client = Client::new(link, s.port, "/x/server.log".into());
        (Arc::new(client), rx, dir)
    }

    fn steps(fail_at: &'static str) -> FakeSteps {
        FakeSteps {
            fail_at,
            ran: Default::default(),
        }
    }

    /// Answers the `n`th call, which must be `reopened`.
    fn hear_reopened(s: &Server, n: usize) {
        let (id, method, _) = s.waiting_for(n)[n - 1].clone();
        assert_eq!(method, "reopened");
        s.answer(id, json!(null));
    }

    /// No call beyond the first `n` comes.
    fn no_more_than(s: &Server, n: usize) {
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.asked_of_us.lock().unwrap().len(), n);
    }

    #[test]
    fn a_stop_cancelled_before_reopened_was_sent_sends_it() {
        let s = Server::start(0, "tok");
        let (client, _rx, _dir) = up_client(&s);
        let steps = steps("");
        let cancel = || {
            // The first Up comes while the owner reads the alert.
            client.reopen();
            no_more_than(&s, 0);
            false
        };
        assert_eq!(client.stop(cancel, &steps), Stop::Cancelled);
        assert!(steps.ran.take().is_empty());
        assert!(!client.stopping());
        hear_reopened(&s, 1);
        // The server knows: a stop called off changes nothing.
        drop(lock(&client.telling));
        assert_eq!(client.stop(|| false, &steps), Stop::Cancelled);
        client.reopen();
        no_more_than(&s, 1);
    }

    #[test]
    fn a_stop_that_fails_at_any_step_sends_reopened_again() {
        let s = Server::start(0, "tok");
        let (client, _rx, _dir) = up_client(&s);
        client.reopen_detached();
        hear_reopened(&s, 1);
        for (n, step) in [(2, "server"), (3, "uninstall"), (4, "gone")] {
            let why = format!("{step} failed");
            assert_eq!(client.stop(|| true, &steps(step)), Stop::Failed(why));
            assert!(!client.stopping());
            hear_reopened(&s, n);
        }
        no_more_than(&s, 4);
    }

    #[test]
    fn a_stop_that_panics_is_over_and_sends_reopened_again() {
        use std::panic::{catch_unwind, AssertUnwindSafe};
        let s = Server::start(0, "tok");
        let (client, _rx, _dir) = up_client(&s);
        client.reopen_detached();
        hear_reopened(&s, 1);
        // In a step, after the owner said yes.
        let steps = steps("panic");
        let stop = catch_unwind(AssertUnwindSafe(|| client.stop(|| true, &steps)));
        assert!(stop.is_err());
        assert!(!client.stopping());
        hear_reopened(&s, 2);
        // In the alert: nothing was stopped, but the next stop works.
        let stop = catch_unwind(AssertUnwindSafe(|| client.stop(|| panic!("alert"), &steps)));
        assert!(stop.is_err());
        assert!(!client.stopping());
        assert_eq!(client.stop(|| false, &steps), Stop::Cancelled);
    }

    #[test]
    fn a_stop_holds_quits_until_90_s_after_the_yes() {
        let s = Server::start(0, "tok");
        let (client, _rx, _dir) = up_client(&s);
        client.reopen_detached();
        hear_reopened(&s, 1);
        let holds = |secs| client.holds_quits(Instant::now() + Duration::from_secs(secs));
        assert!(!holds(0));
        // However long the alert is open.
        let alert = || {
            assert!(holds(0) && holds(3600));
            false
        };
        assert_eq!(client.stop(alert, &steps("")), Stop::Cancelled);
        assert!(!holds(0));
        // The stop has not ended until hmux has quit.
        assert_eq!(client.stop(|| true, &steps("")), Stop::Quitting);
        assert!(client.stopping());
        assert!(holds(0) && holds(89));
        assert!(!holds(90));
    }

    #[test]
    fn nothing_is_sent_while_hmux_quits_after_a_stop() {
        let s = Server::start(0, "tok");
        let (client, _rx, _dir) = up_client(&s);
        assert_eq!(client.stop(|| true, &steps("")), Stop::Quitting);
        assert!(client.stopping());
        client.reopen();
        no_more_than(&s, 0);
        let again = || panic!("asked during a stop");
        assert_eq!(client.stop(again, &steps("")), Stop::Busy);
    }

    #[test]
    fn a_reopened_that_fails_is_tried_until_it_works() {
        let s = Server::start(0, "tok");
        let (client, _rx, _dir) = up_client(&s);
        client.reopen_detached();
        let id = s.waiting_for(1)[0].0;
        s.send(json!({ "type": "error", "id": id, "code": "failed", "message": "disk full" }));
        hear_reopened(&s, 2);
        no_more_than(&s, 2);
    }

    #[test]
    fn a_reopened_without_a_link_waits_for_the_next_up() {
        let (_dir, file) = token_file("tok");
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let (link, rx) = link(FAST, port, &file);
        let client = Arc::new(Client::new(link, port, "/x/server.log".into()));
        // Returns: there is nobody to tell.
        client.reopen();
        let s = Server::start(port, "tok");
        assert_eq!(next(&rx), up());
        client.reopen_detached();
        hear_reopened(&s, 1);
    }

    #[test]
    fn a_stop_waits_for_a_reopened_on_its_way_and_for_an_install() {
        let s = Server::start(0, "tok");
        let (client, _rx, _dir) = up_client(&s);
        client.reopen_detached();
        s.waiting_for(1);
        let installing = client.installing.lock().unwrap();
        let stop = {
            let client = client.clone();
            std::thread::spawn(move || {
                let steps = steps("");
                let end = client.stop(|| true, &steps);
                (end, steps.ran.take().len())
            })
        };
        std::thread::sleep(Duration::from_millis(200));
        assert!(!stop.is_finished());
        hear_reopened(&s, 1);
        std::thread::sleep(Duration::from_millis(200));
        assert!(!stop.is_finished());
        drop(installing);
        assert_eq!(stop.join().unwrap(), (Stop::Quitting, 4));
    }

    #[test]
    fn a_retry_does_nothing_during_a_stop_or_an_install() {
        let s = Server::start(0, "tok");
        let (client, _rx, _dir) = up_client(&s);
        client.install_failed("before".into());
        let never = || panic!("installed");
        client.stop(
            || {
                client.retry(never);
                false
            },
            &steps(""),
        );
        let installing = client.installing.lock().unwrap();
        client.retry(never);
        drop(installing);
        assert_eq!(lock(&client.install_error).as_deref(), Some("before"));
        client.retry(|| Ok(()));
        assert_eq!(*lock(&client.install_error), None);
        client.retry(|| anyhow::bail!("no"));
        assert_eq!(lock(&client.install_error).as_deref(), Some("no"));
    }

    #[test]
    fn a_refusal_from_before_a_retry_does_not_count() {
        let shared = Shared::default();
        let why = Failure {
            message: "older".into(),
            refused: Some((Verdict::StillOlder, "0.0.1".into())),
        };
        let round = shared.round();
        shared.refuse(round, Some(why.clone()));
        assert_eq!(*lock(&shared.refused), Some(why.clone()));
        shared.forget();
        shared.refuse(round, Some(why.clone()));
        assert_eq!(*lock(&shared.refused), None);
        shared.refuse(shared.round(), Some(why.clone()));
        assert_eq!(*lock(&shared.refused), Some(why));
    }

    #[test]
    fn the_wait_counts_from_the_start_the_lost_link_or_a_retry() {
        let took = |client: &Client, wait| {
            let start = Instant::now();
            assert!(client.connection(Duration::from_millis(wait)).is_err());
            start.elapsed()
        };
        let short = Duration::from_millis(250);
        let s = Server::start(0, "tok");
        let (client, rx, _dir) = up_client(&s);
        std::thread::sleep(Duration::from_millis(500));
        drop(s);
        while next(&rx) != LinkEvent::Down {}
        // Long after the start, but just after the link went down.
        assert!(took(&client, 500) >= short);
        // A late question is answered at once.
        assert!(took(&client, 500) < short);
        client.retry(|| Ok(()));
        assert!(took(&client, 500) >= short);
        assert!(took(&client, 500) < short);
    }

    #[test]
    fn the_count_is_only_read_from_get_state_answers() {
        let s = Server::start(0, "tok");
        let (link, rx, _dir) = up_link(&s);
        let a = call(&link, "a", LONG);
        s.answer(s.waiting_for(1)[0].0, json!("/x"));
        assert_eq!(a.join().unwrap(), Ok(json!("/x")));
        // One nobody waits for any more.
        s.answer(s.waiting_for(1)[0].0, json!("/x"));
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
        // And a count still gets through afterwards.
        s.event("agent-status", json!({}));
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), counts());
    }
}
