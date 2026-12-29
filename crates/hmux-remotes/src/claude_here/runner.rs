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
use std::sync::{Arc, Mutex, MutexGuard};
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
const POLL: Duration = Duration::from_millis(30);
/// How long a process group has to leave after being asked to.
const GRACE: Duration = Duration::from_millis(500);
/// The end of the adapter's stderr that is kept.
const STDERR_KEEP: usize = 4096;
const TOOLS_HEADER: &str = "tools.header.json";
const HMUX_HEADER: &str = "hmux.header.json";
const SESSIONS: &str = "sessions";

/// What a remote asks for: a Claude for one of its tabs.
#[derive(Clone, Serialize, Deserialize)]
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
    LinkLost,
    Crashed { detail: String },
}

/// Told the remote's id, the agent's id and why.
pub type OnEnd = Arc<dyn Fn(&str, &str, End) + Send + Sync>;

/// Remote id and agent id.
type Key = (String, String);
type Runs = Arc<Mutex<HashMap<Key, Arc<Run>>>>;

pub struct Runner {
    /// Holds a folder per remote and tab.
    base: PathBuf,
    /// The `hmux-hook` on this Mac.
    hook: PathBuf,
    ssh: PathBuf,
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
            on_end,
            runs: Runs::default(),
        }
    }

    #[cfg(test)]
    fn with_ssh(mut self, ssh: PathBuf) -> Runner {
        self.ssh = ssh;
        self
    }

    /// Start `adapter` for the tab, in place of one already running for it. It
    /// returns at once; `on_end` tells of a join or an adapter that failed.
    pub fn start(
        &self,
        remote_id: &str,
        target: Target,
        w: Wanted,
        mut adapter: Command,
    ) -> Result<(), String> {
        if !plain(remote_id) {
            return Err(format!("not a valid remote id: {remote_id:?}"));
        }
        if !plain(&w.agent_id) {
            return Err(format!("not a valid agent id: {:?}", w.agent_id));
        }
        ssh_tunnel::validate(&target)?;

        // Held throughout, so two starts cannot both run for one tab.
        let mut runs = lock(&self.runs);
        let key = (remote_id.to_string(), w.agent_id.clone());
        if let Some(old) = runs.remove(&key) {
            old.end();
        }
        let (join, config) = self
            .prepare(remote_id, &target, &w)
            .map_err(|e| format!("could not prepare the tab's folder: {e}"))?;
        adapter
            .envs(ADAPTER_ENV)
            .current_dir(&config.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let tab = self.base.join(remote_id).join(&w.agent_id);
        let run = Arc::new(Run {
            tab,
            state: Mutex::default(),
        });
        runs.insert(key.clone(), run.clone());

        let (runs_of, on_end) = (self.runs.clone(), self.on_end.clone());
        let supervisor = std::thread::Builder::new()
            .name("hmux-claude-here".into())
            .spawn(move || {
                let why = supervise(&run, join, adapter, config);
                // `None` or an already ended run: we were stopped or replaced.
                let Some(why) = why.filter(|_| run.end()) else {
                    return;
                };
                let mut runs = lock(&runs_of);
                if runs.get(&key).is_some_and(|r| Arc::ptr_eq(r, &run)) {
                    runs.remove(&key);
                }
                drop(runs);
                on_end(&key.0, &key.1, why);
            });
        if let Err(e) = supervisor {
            if let Some(run) = runs.remove(&(remote_id.to_string(), w.agent_id)) {
                run.end();
            }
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
        let tools_header = header(
            TOOLS_HEADER,
            format!("{hook} remote-tools"),
            json!({"root": w.root}),
        )?;
        let hmux_header = (!w.mcp_env.is_empty())
            .then(|| {
                header(
                    HMUX_HEADER,
                    format!("{hook} mcp --header"),
                    json!({"env": w.mcp_env}),
                )
            })
            .transpose()?;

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
        let mut runs = lock(&self.runs);
        runs.retain(|key, run| {
            let stop = which(key);
            if stop {
                run.end();
            }
            !stop
        });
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
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    ended: bool,
    /// Each leads a process group, and is reaped only when the group is ended.
    ssh: Option<Child>,
    adapter: Option<Child>,
}

impl Run {
    /// Stop both process groups and delete the headers. `false` if that was
    /// already done.
    fn end(&self) -> bool {
        let mut state = lock(&self.state);
        if state.ended {
            return false;
        }
        state.ended = true;
        state.adapter.take().into_iter().for_each(end_group);
        state.ssh.take().into_iter().for_each(end_group);
        remove_headers(&self.tab);
        true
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
    // SAFETY: filled in by waitid for a child, zero when none has exited.
    unsafe { info.si_pid() != 0 }
}

/// End a child's process group, asking first, and reap the child.
fn end_group(mut child: Child) {
    let group = child.id() as libc::pid_t;
    // SAFETY: the unreaped child leads this group, so the id is still ours.
    unsafe { libc::killpg(group, libc::SIGTERM) };
    let deadline = Instant::now() + GRACE;
    while !exited(&child) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    // SAFETY: as above.
    unsafe { libc::killpg(group, libc::SIGKILL) };
    let _ = child.wait();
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
/// is not held up by writing to it.
fn writer(mut to: impl Write + Send + 'static) -> SyncSender<String> {
    let (tx, rx) = mpsc::sync_channel::<String>(QUEUED);
    std::thread::spawn(move || {
        for mut line in rx {
            line.push('\n');
            if to.write_all(line.as_bytes()).is_err() || to.flush().is_err() {
                return;
            }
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

fn join(run: &Run, ssh: &mut Command) -> Option<Result<Joined, End>> {
    let deadline = Instant::now() + JOIN_FOR;
    loop {
        let (input, lines) = {
            let mut state = lock(&run.state);
            if state.ended {
                return None;
            }
            let Ok(mut child) = ssh.spawn() else {
                return Some(Err(End::LinkLost));
            };
            let (Some(input), Some(out)) = (child.stdin.take(), child.stdout.take()) else {
                end_group(child);
                return Some(Err(End::LinkLost));
            };
            state.ssh = Some(child);
            (input, remote_lines(out))
        };
        loop {
            match lines.recv_timeout(POLL) {
                // A login shell may print things of its own first.
                Ok(Some(line)) if !line.starts_with('{') => {}
                Ok(Some(line)) => return Some(Ok((writer(input), lines, line))),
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
            state.ssh.take().into_iter().for_each(end_group);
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
    mut adapter: Command,
    config: GuardConfig,
) -> Option<End> {
    let (to_remote, from_remote, first) = match join(run, &mut ssh)? {
        Ok(joined) => joined,
        Err(end) => return Some(end),
    };

    let (input, output, errors) = {
        let mut state = lock(&run.state);
        if state.ended {
            return None;
        }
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
            end_group(child);
            return failed("no pipes".into());
        };
        state.adapter = Some(child);
        (i, o, e)
    };

    let guard = Arc::new(Mutex::new(Guard::new(config)));
    let to_adapter = writer(input);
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
        Some(Broken::Link) => return Some(End::LinkLost),
        Some(Broken::Adapter(what)) => what,
        None => "the adapter exited",
    };
    // All it left behind must go before its stderr can end.
    {
        let mut state = lock(&run.state);
        if state.ended {
            return None;
        }
        state.adapter.take().into_iter().for_each(end_group);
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
            let sent = match out {
                ToAdapter::Pass(line) => to_adapter.send(line),
                ToAdapter::Refuse(line) => to_remote.send(line),
                ToAdapter::Drop => Ok(()),
            };
            if sent.is_err() {
                return;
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
        let ended = each_line(output, |line| {
            let out = lock(&guard).from_adapter(&line);
            match out {
                FromAdapter::Pass { line, new_session } => {
                    // Saved before the remote can ask for it again.
                    if let Some(id) = new_session {
                        run.save_session(&id);
                    }
                    to_remote.send(line).is_ok()
                }
                FromAdapter::Answer(line) => to_adapter.send(line).is_ok(),
                FromAdapter::Drop => true,
            }
        });
        let _ = broke.send(Broken::Adapter(match ended {
            Ok(()) => "the adapter closed its output",
            Err(()) => "the adapter sent a message over 32 MiB",
        }));
    });
}

#[cfg(test)]
mod tests;
