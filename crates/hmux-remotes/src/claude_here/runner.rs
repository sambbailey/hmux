//! Runs, on this Mac, the Claude of a tab that lives on a remote: ssh joins the
//! adapter started here to the remote's `acp-bridge`, and every line between
//! them goes through the [`Guard`].
//!
//! The remote is not trusted. What it sends in [`Wanted`] names things on the
//! remote only; no program, path or setting of this Mac comes from it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::guard::{FromAdapter, Guard, GuardConfig, ToAdapter, ADAPTER_ENV};
use crate::ssh_tunnel::{self, Target};

/// The longest line taken from either side: a prompt with a few pasted images
/// fits, and a remote cannot fill this Mac's memory.
const MAX_LINE: usize = 32 * 1024 * 1024;
/// Lines waiting for a slow reader before the other side is made to wait.
const QUEUED: usize = 4;
/// How long a refused join is tried again, and the pause between tries.
const JOIN_FOR: Duration = Duration::from_secs(5);
const JOIN_PAUSE: Duration = Duration::from_millis(250);
/// The remote's hook takes these out, and a link without them for three times
/// as long as lost (`beat.rs` in `hmux-hook`): a Mac that sleeps closes nothing.
const BEAT: &[u8] = &[0];
const BEAT_EVERY: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_millis(30);
/// The most runs one remote may have at once.
pub const MAX_RUNS: usize = 32;

/// What a remote is told past [`MAX_RUNS`].
pub fn too_many() -> String {
    format!("this remote already runs {MAX_RUNS} Claudes on this Mac: close one first")
}
/// How long a process group has to leave after being asked to.
const GRACE: Duration = Duration::from_millis(500);
/// How long a dead adapter's link has to be seen to go as well: then the link
/// is why the run ended, and it is no crash.
const LINK_GRACE: Duration = Duration::from_secs(2);
/// The end of the adapter's stderr that is kept.
const STDERR_KEEP: usize = 4096;
const TOOLS_HEADER: &str = "tools.header.json";
const HMUX_HEADER: &str = "hmux.header.json";
const SESSIONS: &str = "sessions";

/// What a remote asks for: a Claude for one of its tabs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wanted {
    pub agent_id: String,
    /// The project's folder, on the remote.
    pub root: String,
    /// The tab's folder on the remote, where its bridge listens.
    pub dir: String,
    /// The remote's `hmux-hook`.
    pub hook: String,
    /// For the hmux MCP server on the remote. Secret.
    pub mcp_env: BTreeMap<String, String>,
    pub project_rules: String,
}

/// Why a tab's Claude ended without being stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The remote could not be joined.
    LinkLost,
    /// A joined run's link ended. The remote sees that itself, and may have
    /// ended it on purpose, to start the tab again.
    Closed,
    Crashed {
        detail: String,
    },
}

/// Told the remote's id, the agent's id, the number given to
/// [`Runner::start`] and why.
pub type OnEnd = Arc<dyn Fn(&str, &str, u64, End) + Send + Sync>;

/// Remote id and agent id.
type Key = (String, String);
type Runs = Arc<Mutex<Table>>;

#[derive(Default)]
struct Table {
    /// The run each tab has.
    runs: HashMap<Key, Arc<Run>>,
    /// Runs taken from their tab whose processes may still be there.
    ending: Vec<(Key, Arc<Run>)>,
}

impl Table {
    /// Take and claim the runs of the tabs `which` matches. The claims also
    /// cover what others are still ending for those tabs, so that [`finish`]
    /// returns only when all of it is gone.
    fn take(&mut self, which: impl Fn(&Key) -> bool) -> Vec<Claim> {
        self.ending.retain(|(_, run)| !run.gone());
        let theirs = self.ending.iter().filter(|(key, _)| which(key));
        let mut claims: Vec<Claim> = theirs
            .map(|(_, run)| Claim {
                run: run.clone(),
                children: None,
            })
            .collect();
        let taken: Vec<Key> = self.runs.keys().filter(|k| which(k)).cloned().collect();
        for key in taken {
            if let Some(run) = self.runs.remove(&key) {
                claims.push(Run::claim(run.clone()));
                self.ending.push((key, run));
            }
        }
        claims
    }

    fn is_current(&self, key: &Key, run: &Arc<Run>) -> bool {
        self.runs.get(key).is_some_and(|r| Arc::ptr_eq(r, run))
    }
}

pub struct Runner {
    /// Holds a folder per remote and tab.
    base: PathBuf,
    /// The `hmux-hook` on this Mac.
    hook: PathBuf,
    ssh: PathBuf,
    beat: Duration,
    on_end: OnEnd,
    runs: Runs,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// An id that becomes a folder's name.
fn plain(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// `s` as one word of the remote's shell.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// A folder of ours, mode 0700. A symlink in its place could lead anywhere.
fn private_dir(path: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(io::Error::other(format!(
            "{}: not a folder",
            path.display()
        )));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

/// A new 0600 file, in place of whatever had the name.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let _ = fs::remove_file(path);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(text.as_bytes())
}

/// The folders in `dir`, not following symlinks.
fn folders(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
}

fn remove_headers(tab: &Path) {
    for name in [TOOLS_HEADER, HMUX_HEADER] {
        let _ = fs::remove_file(tab.join(name));
    }
}

impl Runner {
    pub fn new(data_dir: PathBuf, hook: PathBuf, on_end: OnEnd) -> Runner {
        let base = data_dir.join("remote-claude");
        // Left over from an app that did not get to tidy.
        if fs::symlink_metadata(&base).is_ok_and(|m| m.is_dir()) {
            folders(&base)
                .flat_map(|remote| folders(&remote))
                .for_each(|tab| remove_headers(&tab));
        }
        Runner {
            base,
            hook,
            ssh: "ssh".into(),
            beat: BEAT_EVERY,
            on_end,
            runs: Runs::default(),
        }
    }

    /// Run `ssh` in place of the one on `PATH`, for tests.
    pub fn with_ssh(mut self, ssh: PathBuf) -> Runner {
        self.ssh = ssh;
        self
    }

    /// Beat this often, for tests.
    pub fn with_beat(mut self, every: Duration) -> Runner {
        self.beat = every;
        self
    }

    /// Whether the tab has a run for exactly this ask that the remote has not
    /// joined yet.
    pub fn is_joining(&self, remote_id: &str, w: &Wanted) -> bool {
        let key = (remote_id.to_string(), w.agent_id.clone());
        lock(&self.runs).runs.get(&key).is_some_and(|run| {
            let state = lock(&run.state);
            run.wanted == *w && !state.ended && !state.joined
        })
    }

    /// The agents of the remote's tabs that have a run.
    pub fn agents(&self, remote_id: &str) -> Vec<String> {
        let table = lock(&self.runs);
        let theirs = table.runs.keys().filter(|k| k.0 == remote_id);
        theirs.map(|k| k.1.clone()).collect()
    }

    /// Start `adapter` for the tab, in place of one already running for it. It
    /// returns at once; `on_end` tells of a join or an adapter that failed, with
    /// `number`, so the caller can tell one start's end from another's.
    pub fn start(
        &self,
        remote_id: &str,
        target: Target,
        w: Wanted,
        number: u64,
        mut adapter: Command,
    ) -> Result<(), String> {
        if !plain(remote_id) {
            return Err(format!("not a valid remote id: {remote_id:?}"));
        }
        if !plain(&w.agent_id) {
            return Err(format!("not a valid agent id: {:?}", w.agent_id));
        }
        ssh_tunnel::validate(&target)?;

        let key = (remote_id.to_string(), w.agent_id.clone());
        // Held until the new run is in, so two cannot both run for one tab.
        let mut table = lock(&self.runs);
        // The remote asks: it must not fill this Mac with Claudes.
        let others = table.runs.keys().filter(|k| k.0 == key.0 && **k != key);
        if others.count() >= MAX_RUNS {
            return Err(too_many());
        }
        // Claimed before the new header files are written: ending a run
        // removes its own.
        let old = table.take(|k| *k == key);
        let prepared = self.prepare(remote_id, &target, &w).map(|(join, config)| {
            let run = Arc::new(Run {
                tab: self.base.join(remote_id).join(&w.agent_id),
                wanted: w.clone(),
                state: Mutex::default(),
                gone: Condvar::new(),
            });
            table.runs.insert(key.clone(), run.clone());
            (join, config, run)
        });
        drop(table);
        // Gone before the new one starts: both may hold one conversation.
        finish(old);
        let (join, config, run) =
            prepared.map_err(|e| format!("could not prepare the tab's folder: {e}"))?;
        adapter
            .envs(ADAPTER_ENV)
            .current_dir(&config.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);

        let (runs_of, on_end) = (self.runs.clone(), self.on_end.clone());
        let beat = self.beat;
        let failed = (run.clone(), key.clone());
        let supervisor = std::thread::Builder::new()
            .name("hmux-claude-here".into())
            .spawn(move || {
                // `None`: we were stopped or replaced.
                let Some(why) = supervise(&run, join, beat, adapter, config) else {
                    return;
                };
                let claim = Run::claim(run.clone());
                if claim.children.is_none() {
                    return;
                }
                finish(vec![claim]);
                // Ending took a while: only a run that is still the tab's
                // tells of its end.
                let mut table = lock(&runs_of);
                if !table.is_current(&key, &run) {
                    return;
                }
                table.runs.remove(&key);
                drop(table);
                on_end(&key.0, &key.1, number, why);
            });
        if let Err(e) = supervisor {
            let (run, key) = failed;
            let mut table = lock(&self.runs);
            // Not a newer start's run.
            let mine = table.is_current(&key, &run);
            let claims = mine.then(|| table.take(|k| *k == key));
            drop(table);
            finish(claims.unwrap_or_default());
            return Err(e.to_string());
        }
        Ok(())
    }

    /// The tab's folders and header files; the ssh that joins, and what the
    /// guard is to know.
    fn prepare(
        &self,
        remote_id: &str,
        target: &Target,
        w: &Wanted,
    ) -> io::Result<(Command, GuardConfig)> {
        let remote = self.base.join(remote_id);
        let tab = remote.join(&w.agent_id);
        let cwd = tab.join("cwd");
        fs::create_dir_all(self.base.parent().unwrap_or(Path::new("/")))?;
        for dir in [&self.base, &remote, &tab, &cwd] {
            private_dir(dir)?;
        }

        let hook = shell_quote(&w.hook);
        let header = |name: &str, command: String, header: serde_json::Value| {
            let mut ssh = vec![self.ssh.to_string_lossy().into_owned()];
            ssh.extend(ssh_tunnel::run_argv(target, &command));
            let path = tab.join(name);
            write_private(&path, &json!({"ssh": ssh, "header": header}).to_string())?;
            io::Result::Ok(path)
        };
        remove_headers(&tab);
        let headers = || {
            let tools = header(
                TOOLS_HEADER,
                format!("{hook} remote-tools"),
                json!({"root": w.root}),
            )?;
            let hmux = (!w.mcp_env.is_empty())
                .then(|| {
                    header(
                        HMUX_HEADER,
                        format!("{hook} mcp --header"),
                        json!({"env": w.mcp_env}),
                    )
                })
                .transpose()?;
            io::Result::Ok((tools, hmux))
        };
        // One may hold a token: none is left by a start that fails.
        let (tools_header, hmux_header) = headers().inspect_err(|_| remove_headers(&tab))?;

        let mut join = Command::new(&self.ssh);
        let command = format!("{hook} acp-join --dir {}", shell_quote(&w.dir));
        join.args(ssh_tunnel::run_argv(target, &command))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);

        Ok((
            join,
            GuardConfig {
                cwd,
                hook: self.hook.clone(),
                tools_header,
                hmux_header,
                project_rules: w.project_rules.clone(),
                remote_root: w.root.clone(),
                sessions: load_sessions(&tab),
            },
        ))
    }

    fn stop_where(&self, which: impl Fn(&Key) -> bool) {
        let claims = lock(&self.runs).take(which);
        finish(claims);
    }

    pub fn stop(&self, remote_id: &str, agent_id: &str) {
        self.stop_where(|(r, a)| r == remote_id && a == agent_id);
    }

    pub fn stop_remote(&self, remote_id: &str) {
        self.stop_where(|(r, _)| r == remote_id);
    }

    pub fn stop_all(&self) {
        self.stop_where(|_| true);
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop_all();
    }
}

fn load_sessions(tab: &Path) -> BTreeSet<String> {
    let path = tab.join(SESSIONS);
    if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return BTreeSet::new();
    }
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines().map(String::from).collect()
}

/// One tab's adapter and ssh.
struct Run {
    tab: PathBuf,
    /// What it was started for.
    wanted: Wanted,
    /// Never held while waiting for a process to leave.
    state: Mutex<State>,
    /// Told when an ended run's processes are gone.
    gone: Condvar,
}

#[derive(Default)]
struct State {
    ended: bool,
    gone: bool,
    /// The remote has spoken.
    joined: bool,
    /// Each leads a process group, and is reaped only when the group is ended.
    ssh: Option<Child>,
    adapter: Option<Child>,
}

/// An ended run whose processes may still be there.
struct Claim {
    run: Arc<Run>,
    /// `None` when another claimed it first and is ending them.
    children: Option<Vec<Child>>,
}

impl Run {
    /// Mark the run ended and delete its headers, without waiting. The claim
    /// is to be given to [`finish`].
    fn claim(run: Arc<Run>) -> Claim {
        let mut state = lock(&run.state);
        let children = (!state.ended).then(|| {
            state.ended = true;
            remove_headers(&run.tab);
            let both = [state.adapter.take(), state.ssh.take()];
            both.into_iter().flatten().collect()
        });
        drop(state);
        Claim { run, children }
    }

    fn gone(&self) -> bool {
        lock(&self.state).gone
    }

    fn ended(&self) -> bool {
        lock(&self.state).ended
    }

    fn save_session(&self, id: &str) {
        // Under the lock: an ended run must not write over its replacement's.
        let state = lock(&self.state);
        if state.ended {
            return;
        }
        let mut all = load_sessions(&self.tab);
        all.insert(id.to_string());
        let text: String = all.iter().map(|s| format!("{s}\n")).collect();
        let tmp = self.tab.join("sessions.new");
        if write_private(&tmp, &text)
            .and_then(|_| fs::rename(&tmp, self.tab.join(SESSIONS)))
            .is_err()
        {
            eprintln!("hmux: could not save a remote tab's conversation id");
        }
    }
}

/// Whether the child has exited, without reaping it: its id stays taken.
fn exited(child: &Child) -> bool {
    // SAFETY: an all-zero siginfo_t is valid, and waitid only writes to it.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` lives across the call.
    if unsafe { libc::waitid(libc::P_PID, child.id() as libc::id_t, &mut info, flags) } != 0 {
        return true;
    }
    // SAFETY: filled in by waitid for a child, zero when none has exited. macOS
    // also tells of one that is only stopped.
    let any = unsafe { info.si_pid() } != 0;
    let gone = [libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED];
    any && gone.contains(&info.si_code)
}

fn signal_group(child: &Child, signal: libc::c_int) {
    // SAFETY: the unreaped child leads this group, so the id is still ours.
    unsafe { libc::killpg(child.id() as libc::pid_t, signal) };
}

/// End a child's process group at once and reap the child.
fn kill_group(mut child: Child) {
    signal_group(&child, libc::SIGKILL);
    let _ = child.wait();
}

/// End the claimed processes, all asked at once and waited for once, and wait
/// for those that others are ending.
fn finish(mut claims: Vec<Claim>) {
    let children = || claims.iter().filter_map(|c| c.children.as_ref()).flatten();
    children().for_each(|c| signal_group(c, libc::SIGTERM));
    let deadline = Instant::now() + GRACE;
    while !children().all(exited) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    // All of ours first: two callers may each be waiting for the other's.
    let mut theirs = Vec::new();
    for claim in claims.drain(..) {
        let Some(children) = claim.children else {
            theirs.push(claim.run);
            continue;
        };
        children.into_iter().for_each(kill_group);
        lock(&claim.run.state).gone = true;
        claim.run.gone.notify_all();
    }
    for run in theirs {
        let state = lock(&run.state);
        drop(run.gone.wait_while(state, |s| !s.gone));
    }
}

/// What the threads that copy lines report.
enum Broken {
    /// The adapter closed its output, or sent too long a line.
    Adapter(&'static str),
    Link,
}

/// Send each line of `from` on, until it ends (`Ok`) or one is over
/// [`MAX_LINE`] (`Err`).
fn each_line(from: impl Read, mut f: impl FnMut(String) -> bool) -> Result<(), ()> {
    let mut from = BufReader::new(from);
    loop {
        let mut line = Vec::new();
        match (&mut from)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(n) if n > 0 => {}
            _ => return Ok(()),
        }
        if line.pop() != Some(b'\n') {
            return if line.len() >= MAX_LINE {
                Err(())
            } else {
                Ok(())
            };
        }
        // Not text, so not a message.
        if let Ok(line) = String::from_utf8(line) {
            if !f(line) {
                return Ok(());
            }
        }
    }
}

/// Lines written to `to` from a thread of their own, so that reading one side
/// is not held up by writing to it. With `beat`, it beats when there has been
/// nothing to write for that long.
fn writer(mut to: impl Write + Send + 'static, beat: Option<Duration>) -> SyncSender<String> {
    let (tx, rx) = mpsc::sync_channel::<String>(QUEUED);
    std::thread::spawn(move || loop {
        let next = match beat {
            Some(every) => rx.recv_timeout(every),
            None => rx.recv().map_err(Into::into),
        };
        let line = match next {
            Ok(line) => line + "\n",
            Err(mpsc::RecvTimeoutError::Timeout) => String::new(),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let bytes = if line.is_empty() {
            BEAT
        } else {
            line.as_bytes()
        };
        if to.write_all(bytes).is_err() || to.flush().is_err() {
            return;
        }
    });
    tx
}

/// The remote's lines; the first that could be a message is waited for before
/// the adapter is started.
fn remote_lines(out: ChildStdout) -> Receiver<Option<String>> {
    let (tx, rx) = mpsc::sync_channel(QUEUED);
    std::thread::spawn(move || {
        let too_long = each_line(out, |line| tx.send(Some(line)).is_ok()).is_err();
        if too_long {
            let _ = tx.send(None);
        }
    });
    rx
}

/// Join: the ssh running, and the remote's first message. A join that fails is
/// tried again for [`JOIN_FOR`]. `None` when the run has been ended.
type Joined = (SyncSender<String>, Receiver<Option<String>>, String);

fn join(run: &Run, ssh: &mut Command, beat: Duration) -> Option<Result<Joined, End>> {
    let deadline = Instant::now() + JOIN_FOR;
    loop {
        let (to_remote, lines) = {
            let mut state = lock(&run.state);
            if state.ended {
                return None;
            }
            let Ok(mut child) = ssh.spawn() else {
                return Some(Err(End::LinkLost));
            };
            let (Some(input), Some(out)) = (child.stdin.take(), child.stdout.take()) else {
                kill_group(child);
                return Some(Err(End::LinkLost));
            };
            state.ssh = Some(child);
            // From the start: the remote may be slow to say something.
            (writer(input, Some(beat)), remote_lines(out))
        };
        loop {
            match lines.recv_timeout(POLL) {
                // A login shell may print things of its own first.
                Ok(Some(line)) if !line.starts_with('{') => {}
                Ok(Some(line)) => return Some(Ok((to_remote, lines, line))),
                Ok(None) => return Some(Err(End::LinkLost)),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let state = lock(&run.state);
                    if state.ssh.as_ref().is_none_or(exited) {
                        break;
                    }
                }
            }
        }
        {
            let mut state = lock(&run.state);
            state.ssh.take().into_iter().for_each(kill_group);
        }
        if run.ended() {
            return None;
        }
        if Instant::now() + JOIN_PAUSE >= deadline {
            return Some(Err(End::LinkLost));
        }
        std::thread::sleep(JOIN_PAUSE);
    }
}

/// The last [`STDERR_KEEP`] bytes of the adapter's stderr, and word when it
/// has all been read.
fn keep_tail(mut from: ChildStderr) -> (Arc<Mutex<Vec<u8>>>, Receiver<()>) {
    let tail = Arc::new(Mutex::new(Vec::new()));
    let (done, finished) = mpsc::channel();
    let keep = tail.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n @ 1..) = from.read(&mut buf) {
            let mut tail = lock(&keep);
            tail.extend_from_slice(&buf[..n]);
            let over = tail.len().saturating_sub(STDERR_KEEP);
            tail.drain(..over);
        }
        drop(done);
    });
    (tail, finished)
}

/// Run one tab's Claude until it ends by itself; `None` when it was stopped.
fn supervise(
    run: &Arc<Run>,
    mut ssh: Command,
    beat: Duration,
    mut adapter: Command,
    config: GuardConfig,
) -> Option<End> {
    let (to_remote, from_remote, first) = match join(run, &mut ssh, beat)? {
        Ok(joined) => joined,
        Err(end) => return Some(end),
    };

    let (input, output, errors) = {
        let mut state = lock(&run.state);
        if state.ended {
            return None;
        }
        state.joined = true;
        let failed = |e: String| {
            Some(End::Crashed {
                detail: format!("could not start the adapter: {e}"),
            })
        };
        let mut child = match adapter.spawn() {
            Ok(c) => c,
            Err(e) => return failed(e.to_string()),
        };
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(i), Some(o), Some(e)) = pipes else {
            kill_group(child);
            return failed("no pipes".into());
        };
        state.adapter = Some(child);
        (i, o, e)
    };

    let guard = Arc::new(Mutex::new(Guard::new(config)));
    let to_adapter = writer(input, None);
    let (tail, tail_read) = keep_tail(errors);
    let (broke, broken) = mpsc::channel();
    remote_to_adapter(
        guard.clone(),
        first,
        from_remote,
        to_adapter.clone(),
        to_remote.clone(),
        broke.clone(),
    );
    adapter_to_remote(run.clone(), guard, output, to_adapter, to_remote, broke);

    let why = loop {
        let broke = broken.recv_timeout(POLL);
        let state = lock(&run.state);
        if state.ended {
            return None;
        }
        // Asked first: a dead adapter is why its pipes broke.
        if state.adapter.as_ref().is_none_or(exited) {
            break None;
        }
        if let Ok(broke) = broke {
            break Some(broke);
        }
        if state.ssh.as_ref().is_none_or(exited) {
            break Some(Broken::Link);
        }
    };
    let what = match why {
        Some(Broken::Link) => return Some(End::Closed),
        Some(Broken::Adapter(what)) => what,
        None => "the adapter exited",
    };
    // A dropped network also ends the adapter's links to its MCP servers, and
    // it may die of that before this link is seen to go.
    let deadline = Instant::now() + LINK_GRACE;
    loop {
        let broke = broken.recv_timeout(POLL);
        if matches!(broke, Err(mpsc::RecvTimeoutError::Disconnected)) {
            std::thread::sleep(POLL);
        }
        let state = lock(&run.state);
        if state.ended {
            return None;
        }
        // The remote is still read from: it is not this side that ended the link.
        if matches!(broke, Ok(Broken::Link)) || state.ssh.as_ref().is_none_or(exited) {
            return Some(End::Closed);
        }
        if Instant::now() >= deadline {
            break;
        }
    }
    // All it left behind must go before its stderr can end. It is reaped with
    // the rest of the run.
    {
        let state = lock(&run.state);
        if state.ended {
            return None;
        }
        state
            .adapter
            .iter()
            .for_each(|a| signal_group(a, libc::SIGKILL));
    }
    let _ = tail_read.recv_timeout(GRACE);
    let said = String::from_utf8_lossy(&lock(&tail)).trim().to_string();
    let detail = if said.is_empty() {
        what.to_string()
    } else {
        format!("{what}: {said}")
    };
    Some(End::Crashed { detail })
}

fn remote_to_adapter(
    guard: Arc<Mutex<Guard>>,
    first: String,
    lines: Receiver<Option<String>>,
    to_adapter: SyncSender<String>,
    to_remote: SyncSender<String>,
    broke: Sender<Broken>,
) {
    std::thread::spawn(move || {
        for line in std::iter::once(Some(first)).chain(lines) {
            let Some(line) = line else { break };
            let out = lock(&guard).to_adapter(&line);
            match out {
                // The adapter's end is the other thread's to report. The remote
                // is still read: its end tells a lost link from a crash.
                ToAdapter::Pass(line) => drop(to_adapter.send(line)),
                ToAdapter::Refuse(line) => {
                    if to_remote.send(line).is_err() {
                        break;
                    }
                }
                ToAdapter::Drop => {}
            }
        }
        let _ = broke.send(Broken::Link);
    });
}

fn adapter_to_remote(
    run: Arc<Run>,
    guard: Arc<Mutex<Guard>>,
    output: ChildStdout,
    to_adapter: SyncSender<String>,
    to_remote: SyncSender<String>,
    broke: Sender<Broken>,
) {
    std::thread::spawn(move || {
        let mut link_lost = false;
        let ended = each_line(output, |line| {
            let out = lock(&guard).from_adapter(&line);
            match out {
                FromAdapter::Pass { line, new_session } => {
                    // Saved before the remote can ask for it again.
                    if let Some(id) = new_session {
                        run.save_session(&id);
                    }
                    link_lost = to_remote.send(line).is_err();
                    !link_lost
                }
                FromAdapter::Answer(line) => to_adapter.send(line).is_ok(),
                FromAdapter::Drop => true,
            }
        });
        let _ = broke.send(match ended {
            _ if link_lost => Broken::Link,
            Ok(()) => Broken::Adapter("the adapter closed its output"),
            Err(()) => Broken::Adapter("the adapter sent a message over 32 MiB"),
        });
    });
}

#[cfg(test)]
mod tests;
