//! Simulators on screen: one `hmux-sim` per device, its video going to every
//! pane that shows it. See docs/superpowers/specs/2026-12-28-simulator-pane-design.md.

use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hmux_runtime::sim_control::{SimDriver, SimPicture, SimStep};
use serde_json::{json, Value};

use crate::hub::{ClientOut, Out};
use crate::protocol::pty_frame;

/// A viewer with more than this waiting to be sent gets no more video.
const MAX_QUEUED: usize = 128 * 1024;
/// The largest message taken from the helper.
const MAX_MESSAGE: usize = 32 * 1024 * 1024;
const MAX_HEIGHT: u32 = 1400;
const MIN_HEIGHT: u32 = 100;
/// How long a helper that nobody watches is kept, for a quick return.
const LINGER: Duration = Duration::from_secs(30);
/// A second crash within this of the last one is not tried again.
const CRASH_WINDOW: Duration = Duration::from_secs(60);
/// The helper gives a sign of life twice a second. One that is silent for this
/// long while it is listened to hangs.
const HUNG: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(2);
/// iOS reads the clipboard after ⌘V, not at it: the next paste waits.
const PASTE_GAP: Duration = Duration::from_millis(100);
/// The helper answers within 2 s; it may have to start first.
const LOOK_WAIT: Duration = Duration::from_secs(5);
const ENDED: &str = "the simulator helper ended";

/// What the helper sends: the first byte of each message.
const INFO: u8 = 1;
const FULL: u8 = 2;
const DELTA: u8 = 3;
const ERROR: u8 = 4;
/// A sign of life; not for the views.
const ALIVE: u8 = 5;
/// The answer to a look; not for the views.
const STILL: u8 = 6;

/// Puts a text (second) on the clipboard of a device (first).
pub type Paste = Arc<dyn Fn(&str, &str) -> Result<(), String> + Send + Sync>;
/// Told the device that was found shut down.
pub type OnState = Arc<dyn Fn(&str) + Send + Sync>;

/// Every simulator that is on screen, by device ID.
#[derive(Clone)]
pub struct SimHub {
    inner: Arc<Inner>,
    linger: Duration,
    hung: Duration,
}

struct Inner {
    helper: PathBuf,
    paste: Paste,
    on_state: OnState,
    /// Locked before a device's own state, never after.
    devices: Mutex<HashMap<String, Arc<Device>>>,
    /// How far each device was last turned. Kept without a helper, until the
    /// device is shut down.
    turned: Mutex<HashMap<String, u64>>,
}

struct Device {
    udid: String,
    hub: Arc<Inner>,
    linger: Duration,
    hung: Duration,
    /// Since when the helper is listened to without a word; None while it is not.
    silent_since: Mutex<Option<Instant>>,
    state: Mutex<State>,
    /// The running helper's stdin.
    stdin: Mutex<Option<ChildStdin>>,
    jobs: Mutex<Sender<Job>>,
}

#[derive(Default)]
struct State {
    views: Vec<View>,
    next_key: u64,
    /// The last info message, for views that come later.
    info: Option<Vec<u8>>,
    child: Option<Child>,
    /// Counts the helpers started.
    runs: u64,
    /// What the helper was last told.
    height: u32,
    /// Counts the times the helper was left without views.
    left: u64,
    /// Looks that wait for their picture, by the number sent with each.
    looks: HashMap<u64, Sender<SimPicture>>,
    next_look: u64,
    /// The helper's own word for why it ends. None is started after one.
    why: Option<String>,
    stopping: bool,
}

struct View {
    key: u64,
    id: u32,
    out: ClientOut,
    height: u32,
    /// It has missed a picture: only a full one makes sense to it.
    needs_full: bool,
}

enum Job {
    Line(Value),
    Paste(String),
    Wait(Duration),
}

impl Job {
    /// What an event from a pane or an agent asks of the helper.
    fn of(event: &Value) -> Option<Job> {
        let text = || event["s"].as_str().unwrap_or_default().to_string();
        match event["t"].as_str()? {
            "paste" => Some(Job::Paste(text())),
            // What a US keyboard can't type goes by way of the clipboard.
            "text" if !text().chars().all(typeable) => Some(Job::Paste(text())),
            "touch" | "key" | "text" | "home" | "rotate" | "letgo" | "keyframe" => {
                Some(Job::Line(event.clone()))
            }
            _ => None,
        }
    }
}

/// One pane's look at a simulator. Dropping it closes it.
pub struct SimView {
    device: Arc<Device>,
    key: u64,
}

/// A binary frame that says why there are no pictures (any more).
pub fn error_frame(id: u32, code: &str, message: &str) -> Vec<u8> {
    let body = json!({"code": code, "message": message}).to_string();
    pty_frame(id, &[&[ERROR], body.as_bytes()].concat())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A device ID becomes an argument of a command.
pub fn is_udid(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

impl SimHub {
    pub fn new(helper: PathBuf, paste: Paste, on_state: OnState) -> SimHub {
        SimHub {
            inner: Arc::new(Inner {
                helper,
                paste,
                on_state,
                devices: Mutex::default(),
                turned: Mutex::default(),
            }),
            linger: LINGER,
            hung: HUNG,
        }
    }

    #[cfg(test)]
    fn set_linger(&mut self, d: Duration) {
        self.linger = d;
    }

    #[cfg(test)]
    fn set_hung(&mut self, d: Duration) {
        self.hung = d;
    }

    /// Sends `out` the pictures of a device as binary frames tagged `id`:
    /// first the info message, then a full picture. What goes wrong later
    /// comes as an error message the same way.
    pub fn open(
        &self,
        udid: &str,
        max_height: u32,
        id: u32,
        out: ClientOut,
    ) -> io::Result<SimView> {
        if !is_udid(udid) {
            return Err(io::Error::other("not a simulator ID"));
        }
        let mut devices = lock(&self.inner.devices);
        let (device, new) = self.entry(&mut devices, udid);
        let key = {
            let mut s = lock(&device.state);
            s.next_key += 1;
            let key = s.next_key;
            if let Some(i) = &s.info {
                out.push(Out::Binary(pty_frame(id, i)));
            }
            let alone = s.views.is_empty();
            s.views.push(View {
                key,
                id,
                out,
                height: max_height,
                needs_full: true,
            });
            if !new {
                device.fit(&mut s);
                // Turning it on starts with a full picture by itself.
                device.job(Job::Line(match alone {
                    true => json!({"t": "video", "on": true}),
                    false => json!({"t": "keyframe"}),
                }));
            }
            key
        };
        if new {
            // Started here: what the view asks for next must find it running.
            // A failure is told to the view.
            let _ = device.run();
        }
        Ok(SimView { device, key })
    }

    /// The device's entry, made if there is none; then, as the second value
    /// says, it has no helper yet.
    fn entry(&self, devices: &mut HashMap<String, Arc<Device>>, udid: &str) -> (Arc<Device>, bool) {
        if let Some(d) = devices.get(udid) {
            return (d.clone(), false);
        }
        let (tx, rx) = channel();
        let d = Arc::new(Device {
            udid: udid.to_string(),
            hub: self.inner.clone(),
            linger: self.linger,
            hung: self.hung,
            silent_since: Mutex::default(),
            state: Mutex::default(),
            stdin: Mutex::default(),
            jobs: Mutex::new(tx),
        });
        let weak = Arc::downgrade(&d);
        std::thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                let Some(d) = weak.upgrade() else { return };
                d.work(job);
            }
        });
        devices.insert(udid.to_string(), d.clone());
        (d, true)
    }

    /// The device with a helper, for a call that has no view. While the guard
    /// is held it is not let go, so what is queued now reaches it.
    #[allow(clippy::type_complexity)]
    fn reach(
        &self,
        udid: &str,
    ) -> Result<(MutexGuard<'_, HashMap<String, Arc<Device>>>, Arc<Device>), String> {
        if !is_udid(udid) {
            return Err("not a simulator ID".into());
        }
        let mut devices = lock(&self.inner.devices);
        let (device, new) = self.entry(&mut devices, udid);
        if let Some(Err(why)) = new.then(|| device.run()) {
            // At once, so that the next call tries again.
            device.forget(&mut devices);
            return Err(why);
        }
        device.renew(&mut lock(&device.state));
        Ok((devices, device))
    }
}

impl SimDriver for SimHub {
    fn look(&self, udid: &str) -> Result<SimPicture, String> {
        let (tx, rx) = channel();
        let (device, n) = {
            let (_devices, device) = self.reach(udid)?;
            let mut s = lock(&device.state);
            s.next_look += 1;
            let n = s.next_look;
            s.looks.insert(n, tx);
            device.job(Job::Line(json!({"t": "look", "n": n})));
            drop(s);
            (device, n)
        };
        let got = rx.recv_timeout(LOOK_WAIT);
        let mut s = lock(&device.state);
        s.looks.remove(&n);
        // Counted from the end of the call: it may have taken a while.
        device.renew(&mut s);
        got.map_err(|e| match e {
            RecvTimeoutError::Timeout => "the simulator showed no picture".into(),
            RecvTimeoutError::Disconnected => s.why.clone().unwrap_or_else(|| ENDED.into()),
        })
    }

    fn act(&self, udid: &str, steps: Vec<SimStep>) -> Result<(), String> {
        let (_devices, device) = self.reach(udid)?;
        // Held throughout, so that nothing gets in between the steps.
        let jobs = lock(&device.jobs);
        for step in steps {
            let job = match step {
                SimStep::Send(event) => Job::of(&event),
                SimStep::Wait(d) => Some(Job::Wait(d)),
            };
            if let Some(job) = job {
                let _ = jobs.send(job);
            }
        }
        Ok(())
    }
}

impl SimView {
    pub fn udid(&self) -> &str {
        &self.device.udid
    }

    /// Something the owner did in the picture. Never logged.
    pub fn input(&self, event: &Value) {
        // Not a job: those wait for a helper that may not be reading.
        if event["t"] == "restart" {
            return self.device.kill();
        }
        if let Some(job) = Job::of(event) {
            self.device.job(job);
        }
    }

    pub fn size(&self, max_height: u32) {
        let mut s = lock(&self.device.state);
        if let Some(v) = s.views.iter_mut().find(|v| v.key == self.key) {
            v.height = max_height;
        }
        self.device.fit(&mut s);
    }
}

/// As `key_for` in tools/hmux-sim/keys.m.
fn typeable(c: char) -> bool {
    matches!(c, ' '..='~' | '\n' | '\t')
}

impl Drop for SimView {
    fn drop(&mut self) {
        self.device.leave(self.key);
    }
}

/// How a helper's messages ended.
enum End {
    /// With an error of its own, sent on already.
    Said(String),
    Silent,
}

impl Device {
    fn job(&self, j: Job) {
        let _ = lock(&self.jobs).send(j);
    }

    /// Runs on the device's own thread, so everything keeps its order.
    fn work(&self, job: Job) {
        match job {
            Job::Line(v) => self.write(&v),
            Job::Wait(d) => std::thread::sleep(d),
            Job::Paste(text) => {
                if text.is_empty() {
                    return;
                }
                if let Err(e) = (self.hub.paste)(&self.udid, &text) {
                    eprintln!("simulator: paste: {e}");
                    return;
                }
                for (usage, down) in [(227, true), (25, true), (25, false), (227, false)] {
                    self.write(&json!({"t": "key", "usage": usage, "down": down}));
                }
                std::thread::sleep(PASTE_GAP);
            }
        }
    }

    fn write(&self, v: &Value) {
        if let Some(i) = lock(&self.stdin).as_mut() {
            // A helper that has ended is noticed where its messages are read.
            let _ = i.write_all(format!("{v}\n").as_bytes());
        }
    }

    /// The height the tallest view wants.
    fn wanted(s: &State) -> u32 {
        let tallest = s.views.iter().map(|v| v.height).max();
        tallest.unwrap_or(s.height).clamp(MIN_HEIGHT, MAX_HEIGHT)
    }

    fn fit(&self, s: &mut State) {
        let h = Device::wanted(s);
        if h != s.height {
            s.height = h;
            self.job(Job::Line(json!({"t": "size", "maxHeight": h})));
        }
    }

    fn leave(self: &Arc<Self>, key: u64) {
        let mut s = lock(&self.state);
        s.views.retain(|v| v.key != key);
        if !s.views.is_empty() {
            self.job(Job::Line(json!({"t": "letgo"})));
            self.fit(&mut s);
            return;
        }
        // This lets go too.
        self.job(Job::Line(json!({"t": "video", "on": false})));
        self.renew(&mut s);
    }

    /// Without views the helper is let go `linger` from now.
    fn renew(self: &Arc<Self>, s: &mut State) {
        if !s.views.is_empty() {
            return;
        }
        s.left += 1;
        let (left, d) = (s.left, self.clone());
        std::thread::spawn(move || {
            std::thread::sleep(d.linger);
            d.stop_if_left(left);
        });
    }

    /// Ends the helper unless somebody has looked since. A look that still
    /// waits sets the time anew when it is done.
    fn stop_if_left(self: &Arc<Self>, left: u64) {
        let mut devices = lock(&self.hub.devices);
        let mut s = lock(&self.state);
        if s.stopping || !s.views.is_empty() || !s.looks.is_empty() || s.left != left {
            return;
        }
        s.stopping = true;
        self.forget(&mut devices);
        drop((s, devices));
        // It ends when its input does; one that hangs is made to.
        lock(&self.stdin).take();
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end {
            let mut s = lock(&self.state);
            let running = |c: &mut Child| matches!(c.try_wait(), Ok(None));
            if !s.child.as_mut().is_some_and(running) {
                return;
            }
            drop(s);
            std::thread::sleep(Duration::from_millis(20));
        }
        self.end_child();
    }

    /// Seen by `supervise`, as a crash.
    fn kill(&self) {
        if let Some(c) = lock(&self.state).child.as_mut() {
            let _ = c.kill();
        }
    }

    /// Kills helper number `run` when it hangs.
    fn watch(&self, run: u64) {
        loop {
            std::thread::sleep(self.hung / 8);
            let mut s = lock(&self.state);
            if s.runs != run {
                return;
            }
            let Some(c) = s.child.as_mut() else { return };
            if lock(&self.silent_since).is_some_and(|t| t.elapsed() > self.hung) {
                eprintln!("simulator: the helper hangs");
                let _ = c.kill();
                return;
            }
        }
    }

    fn end_child(&self) {
        let mut s = lock(&self.state);
        // No answer will come: whoever waits for one is told now.
        s.looks.clear();
        let child = s.child.take();
        // Waited for without the lock: `act` must not wait on a helper.
        drop(s);
        if let Some(mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    /// The next `open` of this device starts afresh.
    fn forget(self: &Arc<Self>, devices: &mut HashMap<String, Arc<Device>>) {
        if devices
            .get(&self.udid)
            .is_some_and(|d| Arc::ptr_eq(d, self))
        {
            devices.remove(&self.udid);
        }
    }

    /// Follows the helper to its end, and starts it once more after a crash.
    fn supervise(self: Arc<Self>, mut started: io::Result<ChildStdout>) {
        let mut crashed: Option<Instant> = None;
        let why = loop {
            let end = match started {
                Ok(from) => self.pass_on(BufReader::new(from)),
                Err(e) => break Some(format!("the simulator helper didn't start: {e}")),
            };
            self.end_child();
            if lock(&self.state).stopping {
                return;
            }
            match end {
                End::Said(code) => {
                    if code == "shutdown" {
                        (self.hub.on_state)(&self.udid);
                    }
                    break None;
                }
                End::Silent if crashed.is_some_and(|t| t.elapsed() < CRASH_WINDOW) => {
                    break Some(ENDED.into());
                }
                End::Silent => crashed = Some(Instant::now()),
            }
            started = self.start();
        };
        let mut devices = lock(&self.hub.devices);
        let mut s = lock(&self.state);
        s.stopping = true;
        s.looks.clear();
        self.forget(&mut devices);
        if let Some(why) = why {
            for v in &s.views {
                v.out.push(Out::Binary(error_frame(v.id, "ended", &why)));
            }
        }
    }

    /// Starts the first helper and follows it.
    fn run(self: &Arc<Self>) -> Result<(), String> {
        let started = self.start();
        let failed = started
            .as_ref()
            .err()
            .map(|e| format!("the simulator helper didn't start: {e}"));
        let d = self.clone();
        std::thread::spawn(move || d.supervise(started));
        failed.map_or(Ok(()), Err)
    }

    fn start(self: &Arc<Self>) -> io::Result<ChildStdout> {
        let mut s = lock(&self.state);
        s.height = Device::wanted(&s);
        let turned = lock(&self.hub.turned).get(&self.udid).copied().unwrap_or(0);
        let mut c = Command::new(&self.hub.helper);
        c.args(["stream", &self.udid, "--max-height", &s.height.to_string()]);
        if turned != 0 {
            c.args(["--orientation", &turned.to_string()]);
        }
        let mut child = c
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().expect("piped");
        *lock(&self.stdin) = child.stdin.take();
        // Asked of the one before, while there was none to hear it.
        s.looks.clear();
        s.child = Some(child);
        s.runs += 1;
        *lock(&self.silent_since) = None;
        let (d, run) = (self.clone(), s.runs);
        std::thread::spawn(move || d.watch(run));
        for v in &mut s.views {
            v.needs_full = true;
        }
        if s.views.is_empty() {
            self.job(Job::Line(json!({"t": "video", "on": false})));
        }
        Ok(stdout)
    }

    /// Sends the helper's messages to the views until it ends.
    fn pass_on(self: &Arc<Self>, mut from: impl Read) -> End {
        let mut end = End::Silent;
        loop {
            *lock(&self.silent_since) = None;
            self.wait_for_room();
            *lock(&self.silent_since) = Some(Instant::now());
            let mut len = [0; 4];
            if from.read_exact(&mut len).is_err() {
                return end;
            }
            let len = u32::from_be_bytes(len) as usize;
            if len == 0 || len > MAX_MESSAGE {
                return End::Silent;
            }
            let mut m = vec![0; len];
            if from.read_exact(&mut m).is_err() {
                return end;
            }
            let mut s = lock(&self.state);
            match m[0] {
                ALIVE => continue,
                STILL => {
                    self.answer(&mut s, &m[1..]);
                    continue;
                }
                INFO => {
                    let i: Value = serde_json::from_slice(&m[1..]).unwrap_or_default();
                    let turned = i["orientation"].as_u64().unwrap_or(0);
                    lock(&self.hub.turned).insert(self.udid.clone(), turned);
                    s.info = Some(m.clone());
                }
                ERROR => {
                    let e: Value = serde_json::from_slice(&m[1..]).unwrap_or_default();
                    let code = e["code"].as_str().unwrap_or_default();
                    if code == "shutdown" {
                        // It starts upright.
                        lock(&self.hub.turned).remove(&self.udid);
                    }
                    end = End::Said(code.to_string());
                    s.why = e["message"].as_str().map(String::from);
                }
                _ => {}
            }
            for v in &mut s.views {
                self.send(v, &m);
            }
        }
    }

    /// Hands a picture to the look that asked for it.
    fn answer(&self, s: &mut State, payload: &[u8]) {
        let Some((len, rest)) = payload.split_first_chunk::<4>() else {
            return;
        };
        let Some((about, jpeg)) = rest.split_at_checked(u32::from_be_bytes(*len) as usize) else {
            return;
        };
        let about: Value = serde_json::from_slice(about).unwrap_or_default();
        let number = |k: &str| about[k].as_u64().unwrap_or(0) as u32;
        // An agent may have turned it while no video, and so no info, was sent.
        if let Some(turned) = about["orientation"].as_u64() {
            lock(&self.hub.turned).insert(self.udid.clone(), turned);
        }
        if let Some(to) = about["n"].as_u64().and_then(|n| s.looks.remove(&n)) {
            let _ = to.send(SimPicture {
                jpeg: jpeg.to_vec(),
                width: number("width"),
                height: number("height"),
                orientation: number("orientation"),
                input: about["input"].as_bool().unwrap_or(false),
            });
        }
    }

    fn send(self: &Arc<Self>, v: &mut View, m: &[u8]) {
        if matches!(m[0], FULL | DELTA) {
            if v.out.backlog() > MAX_QUEUED {
                if m[0] == FULL || !v.needs_full {
                    v.needs_full = true;
                    self.catch_up(v);
                }
                return;
            }
            if m[0] == DELTA && v.needs_full {
                return;
            }
            v.needs_full = false;
        }
        v.out.push(Out::Binary(pty_frame(v.id, m)));
    }

    /// Asks for a full picture once this view has room again: on a screen
    /// that stands still nothing else would bring one.
    fn catch_up(self: &Arc<Self>, v: &View) {
        let (d, key, out) = (self.clone(), v.key, v.out.clone());
        std::thread::spawn(move || {
            while out.backlog() > MAX_QUEUED && !out.lagged() {
                std::thread::sleep(POLL);
                if !lock(&d.state).views.iter().any(|v| v.key == key) {
                    return;
                }
            }
            d.job(Job::Line(json!({"t": "keyframe"})));
        });
    }

    /// While every view is behind nothing is read. The helper then encodes
    /// only the newest picture, so a lone slow view never misses one that the
    /// next depends on. A waiting look reads on: its answer is behind those.
    fn wait_for_room(&self) {
        loop {
            {
                let s = lock(&self.state);
                let behind = |v: &View| v.out.backlog() > MAX_QUEUED && !v.out.lagged();
                if s.stopping
                    || !s.looks.is_empty()
                    || s.views.is_empty()
                    || !s.views.iter().all(behind)
                {
                    return;
                }
            }
            std::thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::Out;
    use crate::protocol::split_pty_frame;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc::Receiver;

    const UDID: &str = "4CB7547A-2115-4210-B9E6-27E6E3EEE855";
    const SOON: Duration = Duration::from_secs(5);

    /// A stand-in for hmux-sim. It keeps a log of what it is told, and by
    /// default sends info, a full picture, and one more for each `keyframe`.
    const PRELUDE: &str = r#"#!/usr/bin/env python3
import json, os, struct, sys, time
here = os.path.dirname(os.path.abspath(__file__))
def log(s):
    with open(here + '/log', 'a') as f: f.write(s + '\n')
def send(kind, body=b''):
    try:
        os.write(1, struct.pack('>IB', len(body) + 1, kind) + body)
    except BrokenPipeError: sys.exit()
def info(**o): send(1, json.dumps(dict(o, orientation=o.get('orientation', 0))).encode())
def runs(): return open(here + '/log').read().count('start ')
def still(n, turned=0):
    j = json.dumps(dict(n=n, width=2, height=3, orientation=turned, input=True)).encode()
    send(6, struct.pack('>I', len(j)) + j + b'jpg%d' % n)
def lines(on=lambda o: None):
    for l in sys.stdin:
        o = json.loads(l)
        log(l.strip())
        if o['t'] == 'keyframe' or o.get('on'): send(2, b'full')
        on(o)
    log('end')
log('start ' + ' '.join(sys.argv[1:]))
"#;

    struct Fx {
        dir: tempfile::TempDir,
        hub: SimHub,
        pasted: Arc<Mutex<Vec<String>>>,
        states: Arc<Mutex<Vec<String>>>,
    }

    fn fx(body: &str) -> Fx {
        fx_with(body, Duration::from_secs(30))
    }

    fn fx_with(body: &str, linger: Duration) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("helper");
        std::fs::write(&p, format!("{PRELUDE}{body}")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (pasted, states) = (Arc::new(Mutex::new(vec![])), Arc::new(Mutex::new(vec![])));
        let (pa, st, log) = (pasted.clone(), states.clone(), dir.path().join("log"));
        let mut hub = SimHub::new(
            p,
            Arc::new(move |_: &str, text: &str| {
                pa.lock().unwrap().push(text.to_string());
                // The helper has been given everything before this.
                if text == "é" {
                    let had = || std::fs::read_to_string(&log).unwrap_or_default();
                    eventually("a first", || had().contains(r#""s":"a""#));
                }
                let mut f = std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(&log)
                    .unwrap();
                writeln!(f, "paste").unwrap();
                Ok(())
            }),
            Arc::new(move |u: &str| st.lock().unwrap().push(u.to_string())),
        );
        hub.set_linger(linger);
        Fx {
            dir,
            hub,
            pasted,
            states,
        }
    }

    impl Fx {
        fn open(&self, id: u32, h: u32) -> (SimView, ClientOut, Receiver<Out>) {
            let (out, rx) = ClientOut::channel(4096);
            let v = self.hub.open(UDID, h, id, out.clone()).unwrap();
            (v, out, rx)
        }
        fn log(&self) -> String {
            std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
        }
        fn logged(&self, what: &str) {
            eventually(what, || self.log().contains(what));
        }
        fn starts(&self) -> usize {
            self.log().matches("start ").count()
        }
    }

    fn eventually(what: &str, done: impl Fn() -> bool) {
        let end = Instant::now() + SOON;
        while !done() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The next message: stream, kind, payload. It counts as sent.
    fn next(out: &ClientOut, rx: &Receiver<Out>) -> (u32, u8, Vec<u8>) {
        let Ok(Out::Binary(b)) = rx.recv_timeout(SOON) else {
            panic!("no message")
        };
        out.sent(b.len());
        let (id, m) = split_pty_frame(&b).unwrap();
        (id, m[0], m[1..].to_vec())
    }

    fn error_code(m: (u32, u8, Vec<u8>)) -> String {
        assert_eq!(m.1, ERROR, "{m:?}");
        let v: Value = serde_json::from_slice(&m.2).unwrap();
        v["code"].as_str().unwrap().to_string()
    }

    #[test]
    fn two_views_share_one_helper() {
        let f = fx("info(name='x')\nsend(2, b'first')\nlines()");
        let (_a, ao, ar) = f.open(7, 1000);
        assert_eq!(next(&ao, &ar).1, INFO);
        assert_eq!(next(&ao, &ar), (7, FULL, b"first".to_vec()));
        let (_b, bo, br) = f.open(9, 1000);
        assert_eq!(next(&bo, &br).1, INFO);
        assert_eq!(next(&bo, &br), (9, FULL, b"full".to_vec()));
        assert_eq!(f.starts(), 1);
    }

    #[test]
    fn the_tallest_view_sets_the_size() {
        let f = fx("info()\nlines()");
        let (a, _ao, _ar) = f.open(1, 600);
        f.logged("--max-height 600");
        let (b, _bo, _br) = f.open(2, 9000);
        f.logged(r#""maxHeight":1400"#);
        a.size(700);
        drop(b);
        f.logged(r#""maxHeight":700"#);
    }

    #[test]
    fn a_slow_view_skips_to_the_next_full_picture_and_the_other_misses_nothing() {
        let f = fx("info()\nsend(2, b'0')\n\
             def on(o):\n  if o['t'] == 'touch':\n    for i in range(20): send(3, bytes([i]) * 20000)\n\
             lines(on)");
        let (a, ao, ar) = f.open(1, 800);
        let (_b, bo, br) = f.open(2, 800);
        for (o, r) in [(&ao, &ar), (&bo, &br)] {
            while next(o, r).1 != FULL {}
        }
        // The second one's full picture reaches the first one too.
        eventually("both at rest", || ao.backlog() == 0 || next(&ao, &ar).1 > 0);
        a.input(&json!({"t": "touch"}));
        let mut deltas = 0;
        while deltas < 20 {
            deltas += usize::from(next(&ao, &ar).1 == DELTA);
        }
        assert!(bo.backlog() < MAX_QUEUED + 30_000, "{}", bo.backlog());
        // It reads again: some deltas, then nothing but a full picture.
        let mut kinds = vec![];
        while kinds.last() != Some(&FULL) || kinds.len() < 3 {
            kinds.push(next(&bo, &br).1);
        }
        assert!(kinds.iter().filter(|k| **k == DELTA).count() < 20);
        assert_eq!(*kinds.last().unwrap(), FULL);
    }

    #[test]
    fn a_lone_slow_view_holds_the_helper_back() {
        let f = fx("info()\nsend(2, b'0')\nfor i in range(100): send(3, bytes([i]) * 20000)\nlog('all out')\nlines()");
        let (_v, out, rx) = f.open(1, 800);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!f.log().contains("all out"));
        assert!(out.backlog() < MAX_QUEUED + 30_000);
        assert!(
            out.push(Out::Close) && !out.lagged(),
            "terminals still get through"
        );
        let mut want = 0;
        while want < 100 {
            match rx.recv_timeout(SOON).unwrap() {
                Out::Binary(b) => {
                    out.sent(b.len());
                    let (_, m) = split_pty_frame(&b).unwrap();
                    if m[0] == DELTA {
                        assert_eq!(m[1], want, "none is skipped");
                        want += 1;
                    }
                }
                _ => continue,
            }
        }
    }

    #[test]
    fn without_views_video_is_off_and_the_helper_ends_after_the_wait() {
        let f = fx_with("info()\nlines()", Duration::from_millis(200));
        let (v, _o, _r) = f.open(1, 800);
        f.logged("start");
        drop(v);
        f.logged(r#""on":false"#);
        assert!(!f.log().contains("end"));
        f.logged("end");
        let (_v, o, r) = f.open(2, 800);
        assert_eq!(next(&o, &r).1, INFO);
        assert_eq!(f.starts(), 2);
    }

    #[test]
    fn reopening_in_time_reuses_it() {
        let f = fx_with("info()\nlines()", Duration::from_millis(300));
        let (v, o, r) = f.open(1, 800);
        assert_eq!(next(&o, &r).1, INFO);
        drop(v);
        let (_v, o, r) = f.open(2, 800);
        assert_eq!((next(&o, &r).1, next(&o, &r).1), (INFO, FULL));
        f.logged(r#""on":true"#);
        std::thread::sleep(Duration::from_millis(500));
        assert!(!f.log().contains("end"));
        assert_eq!(f.starts(), 1);
    }

    #[test]
    fn a_crash_restarts_it_once_then_reports_ended() {
        let f = fx("info(orientation=270)\nsend(2, b'p')\ntime.sleep(.05)");
        let (_v, o, r) = f.open(1, 800);
        let kinds: Vec<u8> = (0..4).map(|_| next(&o, &r).1).collect();
        assert_eq!(kinds, [INFO, FULL, INFO, FULL]);
        assert_eq!(error_code(next(&o, &r)), "ended");
        assert_eq!(f.starts(), 2);
        assert!(f.log().ends_with("--orientation 270\n"), "{}", f.log());
        // Try again.
        let (_v, o, r) = f.open(2, 800);
        assert_eq!(next(&o, &r).1, INFO);
    }

    #[test]
    fn a_turned_device_is_still_turned_after_the_helper_was_let_go() {
        let f = fx_with(
            "info(orientation=90)\ndef on(o):\n  if o['t'] == 'home':\n    send(4, json.dumps(dict(code='shutdown', message='m')).encode())\n    sys.exit()\nlines(on)",
            Duration::from_millis(50),
        );
        let (v, o, r) = f.open(1, 800);
        assert_eq!(next(&o, &r).1, INFO);
        drop(v);
        f.logged("end");
        let (v, o, r) = f.open(2, 800);
        assert_eq!(next(&o, &r).1, INFO);
        assert_eq!(f.log().matches("--orientation 90").count(), 1);
        // It starts upright.
        v.input(&json!({"t": "home"}));
        while next(&o, &r).1 != ERROR {}
        drop(v);
        eventually("the shutdown is told", || {
            !f.states.lock().unwrap().is_empty()
        });
        let (_v, o, r) = f.open(3, 800);
        assert_eq!(next(&o, &r).1, INFO);
        assert_eq!(f.starts(), 3);
        assert_eq!(f.log().matches("--orientation 90").count(), 1);
    }

    #[test]
    fn a_helper_that_hangs_counts_as_crashed() {
        let mut f = fx("info()\nsend(2, b'p')\ntime.sleep(60)");
        f.hub.set_hung(Duration::from_millis(400));
        let (_v, o, r) = f.open(1, 800);
        let kinds: Vec<u8> = (0..4).map(|_| next(&o, &r).1).collect();
        assert_eq!(kinds, [INFO, FULL, INFO, FULL]);
        assert_eq!(error_code(next(&o, &r)), "ended");
        assert_eq!(f.starts(), 2);
    }

    #[test]
    fn a_still_screen_is_not_a_hang_and_its_signs_of_life_stay_here() {
        let mut f =
            fx("info()\nfor i in range(20):\n  time.sleep(.05)\n  send(5)\nsend(2, b'p')\nlines()");
        f.hub.set_hung(Duration::from_millis(500));
        let (_v, o, r) = f.open(1, 800);
        assert_eq!((next(&o, &r).1, next(&o, &r).1), (INFO, FULL));
        assert_eq!(f.starts(), 1);
    }

    #[test]
    fn a_pane_can_have_a_helper_that_shows_nothing_replaced() {
        let f = fx("info()\nif runs() == 1: time.sleep(60)\nlines()");
        let (v, o, r) = f.open(1, 800);
        assert_eq!(next(&o, &r).1, INFO);
        // More than a pipe holds: a line to it is stuck.
        v.input(&json!({"t": "text", "s": "x".repeat(200_000)}));
        v.input(&json!({"t": "restart"}));
        drop(v);
        eventually("a new one", || f.starts() == 2);
        let (_v, o, r) = f.open(2, 800);
        while next(&o, &r).1 != FULL {}
        assert_eq!(f.starts(), 2);
        assert!(!f.log().contains("restart"));
    }

    #[test]
    fn shutdown_and_unsupported_are_not_retried() {
        for code in ["shutdown", "unsupported"] {
            let f = fx(&format!(
                "send(4, json.dumps(dict(code='{code}', message='m')).encode())"
            ));
            let (_v, o, r) = f.open(1, 800);
            assert_eq!(error_code(next(&o, &r)), code);
            assert!(r.recv_timeout(Duration::from_millis(300)).is_err());
            assert_eq!(f.starts(), 1);
            let told = f.states.lock().unwrap().clone();
            assert_eq!(told.len(), usize::from(code == "shutdown"));
        }
    }

    #[test]
    fn a_helper_that_is_not_there_says_so() {
        let f = fx("");
        std::fs::remove_file(f.dir.path().join("helper")).unwrap();
        let (_v, o, r) = f.open(1, 800);
        assert_eq!(error_code(next(&o, &r)), "ended");
    }

    #[test]
    fn text_and_paste_keep_their_order() {
        let f = fx("info()\nlines()");
        let (v, _o, _r) = f.open(1, 800);
        for s in ["a", "é", "b"] {
            v.input(&json!({"t": "text", "s": s}));
        }
        v.input(&json!({"t": "paste", "s": "plain"}));
        v.input(&json!({"t": "home"}));
        f.logged("home");
        let log = f.log();
        let at = |s: &str| log.find(s).unwrap_or_else(|| panic!("{s}: {log}"));
        assert!(at(r#""s":"a""#) < at("paste"));
        assert!(at("paste") < at(r#""usage":227"#));
        assert!(at(r#""usage":227"#) < at(r#""s":"b""#));
        assert_eq!(*f.pasted.lock().unwrap(), ["é", "plain"]);
        assert!(!log.contains("plain"));
    }

    #[test]
    fn a_pane_can_not_give_the_helper_the_servers_own_orders() {
        let f = fx("info()\nlines()");
        let (v, _o, _r) = f.open(1, 800);
        v.input(&json!({"t": "video", "on": false}));
        v.input(&json!({"t": "size", "maxHeight": 5}));
        v.input(&json!("nonsense"));
        v.input(&json!({"t": "home"}));
        f.logged("home");
        assert!(!f.log().contains("video") && !f.log().contains("size"));
    }

    #[test]
    fn a_view_that_closes_lets_go_of_what_it_held() {
        let f = fx("info()\nlines()");
        let (a, _ao, _ar) = f.open(1, 800);
        let (_b, _bo, _br) = f.open(2, 800);
        a.input(&json!({"t": "touch", "phase": "down", "x": 0.5, "y": 0.5}));
        drop(a);
        f.logged("letgo");
        assert!(!f.log().contains(r#""on":false"#));
    }

    #[test]
    fn an_id_that_is_not_a_udid_is_refused() {
        let f = fx("lines()");
        for bad in ["", "-x", "a b", "../x", "--help"] {
            let (out, _rx) = ClientOut::channel(4);
            assert!(f.hub.open(bad, 800, 1, out).is_err(), "{bad}");
        }
        assert_eq!(f.starts(), 0);
    }

    #[test]
    fn a_helper_that_does_not_listen_is_ended_too() {
        let f = fx_with(
            "log('pid=%d.' % os.getpid())\ninfo()\ntime.sleep(60)",
            Duration::from_millis(50),
        );
        let (v, _o, _r) = f.open(1, 800);
        f.logged(".");
        let log = f.log();
        let pid = log.split("pid=").nth(1).unwrap().split('.').next().unwrap();
        drop(v);
        eventually("the helper ends", || {
            let ps = Command::new("ps").args(["-p", pid]).output().unwrap();
            !ps.status.success()
        });
    }

    /// Answers every look.
    const LOOKS: &str = "info()\ndef on(o):\n  if o['t'] == 'look': still(o['n'], 90)\nlines(on)";

    fn send(v: Value) -> SimStep {
        SimStep::Send(v)
    }

    #[test]
    fn a_look_without_a_view_starts_a_helper_and_lets_it_go() {
        let f = fx_with(LOOKS, Duration::from_millis(200));
        let p = f.hub.look(UDID).unwrap();
        assert_eq!(p.jpeg, b"jpg1");
        assert_eq!(
            (p.width, p.height, p.orientation, p.input),
            (2, 3, 90, true)
        );
        // Kept for the next helper, as what a pane is told is.
        assert_eq!(lock(&f.hub.inner.turned).get(UDID), Some(&90));
        f.logged(r#""on":false"#);
        f.logged("end");
        assert_eq!(f.starts(), 1);
    }

    #[test]
    fn each_call_puts_off_the_end() {
        let f = fx_with(LOOKS, Duration::from_secs(1));
        for i in 0..5 {
            std::thread::sleep(Duration::from_millis(400));
            match i % 2 {
                0 => drop(f.hub.look(UDID).unwrap()),
                _ => f.hub.act(UDID, vec![send(json!({"t": "home"}))]).unwrap(),
            }
        }
        assert!(!f.log().contains("end"), "{}", f.log());
        assert_eq!(f.starts(), 1);
        f.logged("end");
    }

    #[test]
    fn a_look_beside_a_view_shares_its_helper() {
        let f = fx(
            "info()\ndef on(o):\n  if o['t'] == 'look': still(o['n'])\n  if o['t'] == 'home': send(2, b'after')\nlines(on)",
        );
        let (v, o, r) = f.open(1, 800);
        assert_eq!(v.udid(), UDID);
        assert_eq!(next(&o, &r).1, INFO);
        f.hub.look(UDID).unwrap();
        v.input(&json!({"t": "home"}));
        loop {
            let (_, kind, body) = next(&o, &r);
            assert_ne!(kind, STILL);
            if body == b"after" {
                break;
            }
        }
        assert_eq!(f.starts(), 1);
    }

    #[test]
    fn a_pane_that_does_not_read_does_not_hold_a_look_back() {
        let f = fx(
            "info()\ndef on(o):\n  if o['t'] == 'look':\n    for i in range(30): send(3, bytes([i]) * 20000)\n    still(o['n'])\nlines(on)",
        );
        let (_v, _o, _r) = f.open(1, 800);
        assert_eq!(f.hub.look(UDID).unwrap().jpeg, b"jpg1");
    }

    #[test]
    fn two_looks_get_their_own_answers() {
        let f = fx(
            "asked = []\ndef on(o):\n  if o['t'] == 'look':\n    asked.append(o['n'])\n    if len(asked) == 2:\n      for n in reversed(asked): still(n)\nlines(on)",
        );
        std::thread::scope(|s| {
            let a = s.spawn(|| f.hub.look(UDID).unwrap().jpeg);
            f.logged(r#""n":1"#);
            let b = s.spawn(|| f.hub.look(UDID).unwrap().jpeg);
            assert_eq!(a.join().unwrap(), b"jpg1");
            assert_eq!(b.join().unwrap(), b"jpg2");
        });
    }

    #[test]
    fn steps_keep_their_order_and_their_pauses() {
        let f = fx("info()\nsend(2, b'0')\ndef on(o):\n  log('at %s %f' % (o.get('phase', o['t']), time.time()))\nlines(on)");
        let (v, o, r) = f.open(1, 800);
        // It is up and reading.
        while next(&o, &r).1 != FULL {}
        let touch = |phase: &str| send(json!({"t": "touch", "phase": phase}));
        f.hub
            .act(
                UDID,
                vec![
                    touch("down"),
                    SimStep::Wait(Duration::from_millis(300)),
                    touch("up"),
                ],
            )
            .unwrap();
        v.input(&json!({"t": "home"}));
        f.logged("at home");
        let log = f.log();
        let at = |what: &str| -> (usize, f64) {
            let i = log.find(&format!("at {what} ")).expect(what);
            let t = log[i..].split_whitespace().nth(2).unwrap();
            (i, t.parse().unwrap())
        };
        let (down, up, home) = (at("down"), at("up"), at("home"));
        assert!(down.0 < up.0 && up.0 < home.0, "{log}");
        assert!(up.1 - down.1 >= 0.2, "{log}");
    }

    #[test]
    fn text_that_a_us_keyboard_lacks_is_pasted_for_agents_too() {
        let f = fx("lines()");
        let text = |s: &str| send(json!({"t": "text", "s": s}));
        f.hub.act(UDID, vec![text("a"), text("é")]).unwrap();
        eventually("pasted", || *f.pasted.lock().unwrap() == ["é"]);
    }

    #[test]
    fn a_look_fails_when_the_helper_ends() {
        let f = fx("def on(o):\n  if o['t'] == 'look': sys.exit()\nlines(on)");
        // Not the error of a look that ran out of time.
        assert_eq!(f.hub.look(UDID).unwrap_err(), ENDED);
        for d in lock(&f.hub.inner.devices).values() {
            assert!(lock(&d.state).looks.is_empty());
        }
    }

    #[test]
    fn a_look_says_why_the_helper_gave_up() {
        let f = fx(
            "def on(o):\n  if o['t'] == 'look':\n    send(4, json.dumps(dict(code='shutdown', message='it is off')).encode())\n    sys.exit()\nlines(on)",
        );
        assert_eq!(f.hub.look(UDID).unwrap_err(), "it is off");
    }

    #[test]
    fn a_look_that_outlasts_the_linger_is_still_answered() {
        // Longer than the linger and the second a helper gets to end.
        let f = fx_with(
            "def on(o):\n  if o['t'] == 'look':\n    time.sleep(1.5)\n    still(o['n'])\nlines(on)",
            Duration::from_millis(100),
        );
        assert_eq!(f.hub.look(UDID).unwrap().jpeg, b"jpg1");
        f.logged("end");
    }

    #[test]
    fn a_pane_that_joins_a_looks_helper_gets_info_and_a_picture_at_its_size() {
        let f = fx(LOOKS);
        f.hub.look(UDID).unwrap();
        let (_v, o, r) = f.open(1, 800);
        assert_eq!((next(&o, &r).1, next(&o, &r).1), (INFO, FULL));
        f.logged(r#""maxHeight":800"#);
        assert_eq!(f.starts(), 1);
    }

    #[test]
    fn a_call_that_can_not_start_a_helper_says_so() {
        let f = fx("");
        assert!(f.hub.look("--help").is_err());
        assert!(f.hub.act("--help", vec![]).is_err());
        std::fs::remove_file(f.dir.path().join("helper")).unwrap();
        assert!(f
            .hub
            .act(UDID, vec![])
            .unwrap_err()
            .contains("didn't start"));
        assert!(f.hub.look(UDID).unwrap_err().contains("didn't start"));
    }
}
