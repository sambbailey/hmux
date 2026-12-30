//! Tauri commands for Remotes. They act on this machine (tunnel, keychain),
//! so the daemon never serves them.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};

use hmux_remotes::claude_here::runner::{too_many, End, OnEnd, Runner, Wanted, MAX_RUNS};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::remotes::{Connection, Remote, RemoteInput, Remotes};
use crate::ssh_tunnel::Status;

type CmdResult<T> = Result<T, String>;

/// A tab's Claude here ended, or could not be started.
const EVENT_ENDED: &str = "remote-claude-ended";
const INSTALL_ID_FILE: &str = "install-id";
/// The longest Mac name a remote is given.
const NAME_MAX: usize = 64;

/// Makes the adapter's command, or says why Claude can't run here: a reason
/// that goes to the log, so it names no account, token or output.
pub type Adapter = Arc<dyn Fn() -> Result<Command, String> + Send + Sync>;
type Log = Box<dyn Fn(&str) + Send + Sync>;
/// Sends an [`Ended`] to the windows.
pub type Tell = Arc<dyn Fn(Ended) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ended {
    remote_id: String,
    agent_id: String,
    reason: &'static str,
    /// The adapter's own words. For this Mac's windows only: never logged,
    /// never sent to the remote.
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

/// A saved edit, as the window that made it is told.
#[derive(Debug, Serialize)]
pub struct Updated {
    #[serde(flatten)]
    remote: Remote,
    /// The connection was dropped: a link through it is dead.
    dropped: bool,
}

/// This app, as a remote knows it.
#[derive(Debug, Clone, Serialize)]
pub struct Install {
    id: String,
    name: String,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn computer_name() -> String {
    #[cfg(target_os = "macos")]
    let out = Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output();
    #[cfg(not(target_os = "macos"))]
    let out = Command::new("hostname").output();
    let said = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let name: String = said
        .unwrap_or_default()
        .trim()
        .chars()
        .take(NAME_MAX)
        .collect();
    match name.trim() {
        "" => "This Mac".into(),
        name => name.into(),
    }
}

/// Remote id and agent id.
type Key = (String, String);

/// Passes on the end of a tab's current run, and of no other.
struct Reports {
    /// The number of each tab's current run.
    current: Mutex<HashMap<Key, u64>>,
    tell: Tell,
}

impl Reports {
    fn ended(&self, remote_id: &str, agent_id: &str, number: u64, end: End) {
        let key = (remote_id.to_string(), agent_id.to_string());
        if lock(&self.current).get(&key) != Some(&number) {
            return;
        }
        let (reason, detail) = match end {
            End::LinkLost => ("link_lost", None),
            // The tab's own state says what comes next.
            End::Closed => return,
            End::Crashed { detail } => ("crashed", Some(detail)),
        };
        self.say(remote_id, agent_id, reason, detail);
    }

    fn say(&self, remote_id: &str, agent_id: &str, reason: &'static str, detail: Option<String>) {
        (self.tell)(Ended {
            remote_id: remote_id.into(),
            agent_id: agent_id.into(),
            reason,
            detail,
        });
    }
}

#[derive(Default)]
struct Gate {
    quitting: bool,
    /// The number of the last start.
    last: u64,
    /// Per remote, how often its runs were stopped.
    stopped: HashMap<String, u64>,
    searching: Vec<Search>,
}

/// A start looking for its adapter.
#[derive(PartialEq)]
struct Search {
    remote_id: String,
    wanted: Wanted,
    /// The remote's `stopped` when it began.
    seen: u64,
}

/// The Claudes this app runs for its remotes' tabs.
pub struct ClaudeHere {
    runner: Runner,
    remotes: Arc<Remotes>,
    data_dir: PathBuf,
    adapter: Adapter,
    reports: Arc<Reports>,
    /// Held to start or stop runs, so that a stop cannot miss a start under way.
    gate: Mutex<Gate>,
    install: Mutex<()>,
    log: Log,
}

impl ClaudeHere {
    pub fn new(
        data_dir: PathBuf,
        hook: PathBuf,
        remotes: Arc<Remotes>,
        adapter: Adapter,
        tell: Tell,
    ) -> ClaudeHere {
        // The adapter runs elsewhere and is given paths into it.
        let data_dir = std::path::absolute(&data_dir).unwrap_or(data_dir);
        let reports = Arc::new(Reports {
            current: Mutex::default(),
            tell,
        });
        let theirs = reports.clone();
        let on_end: OnEnd =
            Arc::new(move |remote, agent, number, end| theirs.ended(remote, agent, number, end));
        ClaudeHere {
            runner: Runner::new(data_dir.clone(), hook, on_end),
            remotes,
            data_dir,
            adapter,
            reports,
            gate: Mutex::default(),
            install: Mutex::default(),
            log: Box::new(|line| eprintln!("{line}")),
        }
    }

    #[cfg(test)]
    fn with_log(mut self, log: impl Fn(&str) + Send + Sync + 'static) -> ClaudeHere {
        self.log = Box::new(log);
        self
    }

    /// Stop the runs of a remote whose connection is lost.
    pub fn watch(self: &Arc<Self>) {
        let here = self.clone();
        self.remotes.on_lost(move |id| here.stop_remote(id));
    }

    #[cfg(test)]
    fn with_ssh(mut self, ssh: PathBuf) -> ClaudeHere {
        self.runner = self.runner.with_ssh(ssh);
        self
    }

    #[cfg(test)]
    fn current(&self, remote_id: &str, agent_id: &str) -> Option<u64> {
        let key = (remote_id.to_string(), agent_id.to_string());
        lock(&self.reports.current).get(&key).copied()
    }

    /// Run the Claude a tab of a saved remote asks for. The remote is not
    /// trusted: ssh goes where this Mac saved, never where `wanted` says.
    ///
    /// `false` when this call ran nothing: it was overtaken by a stop, or
    /// another is looking for the same.
    pub fn start(&self, remote_id: &str, wanted: Wanted) -> CmdResult<bool> {
        let Some(search) = self.search(remote_id, &wanted)? else {
            return Ok(false);
        };
        // Outside the gate: finding it may ask the login shell.
        let adapter = (self.adapter)();
        let mut gate = lock(&self.gate);
        if let Some(at) = gate.searching.iter().position(|s| *s == search) {
            gate.searching.swap_remove(at);
        }
        if gate.quitting {
            return Err("hmux is quitting".into());
        }
        // Stopped meanwhile: the tab is asked for again on the next connect.
        if gate.stopped.get(remote_id).copied().unwrap_or(0) != search.seen {
            return Ok(false);
        }
        let remote = self.remotes.list().into_iter().find(|r| r.id == remote_id);
        let remote = remote.ok_or("no such remote")?;
        if !remote.claude_here {
            return Err("this remote does not run Claude on this Mac".into());
        }
        // Every window asks.
        if self.runner.is_joining(remote_id, &wanted) {
            return Ok(true);
        }
        let agent_id = wanted.agent_id.clone();
        let key = (remote.id.clone(), agent_id.clone());
        gate.last += 1;
        // Noted first: the run may end before `start` returns.
        let before = lock(&self.reports.current).insert(key.clone(), gate.last);
        let adapter = match adapter {
            Ok(adapter) => adapter,
            Err(why) => {
                self.runner.stop(remote_id, &agent_id);
                drop(gate);
                (self.log)(&format!("hmux: a remote's Claude can't run here: {why}"));
                self.reports
                    .say(remote_id, &agent_id, "not_installed", None);
                return Ok(true);
            }
        };
        self.runner
            .start(remote_id, remote.target(), wanted, gate.last, adapter)
            .map(|()| true)
            .inspect_err(|_| {
                let mut current = lock(&self.reports.current);
                match before {
                    Some(n) => current.insert(key, n),
                    None => current.remove(&key),
                };
            })
    }

    /// Note a search for the adapter; `None` when the same one is under way.
    /// Searches count towards the cap, so a remote can't make many at once.
    fn search(&self, remote_id: &str, wanted: &Wanted) -> CmdResult<Option<Search>> {
        let mut gate = lock(&self.gate);
        let search = || Search {
            remote_id: remote_id.into(),
            wanted: wanted.clone(),
            seen: gate.stopped.get(remote_id).copied().unwrap_or(0),
        };
        let (new, noted) = (search(), search());
        // Every window asks.
        if gate.searching.contains(&new) {
            return Ok(None);
        }
        let theirs = || gate.searching.iter().filter(|s| s.remote_id == remote_id);
        let runs = self.runner.agents(remote_id).into_iter();
        let others =
            runs.filter(|a| *a != wanted.agent_id && theirs().all(|s| s.wanted.agent_id != *a));
        if theirs().count() + others.count() >= MAX_RUNS {
            return Err(too_many());
        }
        gate.searching.push(noted);
        Ok(Some(new))
    }

    /// Save an edit of a remote. Its runs go on unless the edit is about them.
    pub fn update(&self, id: &str, input: &RemoteInput, token: Option<&str>) -> CmdResult<Updated> {
        let edited = self.remotes.update(id, input, token)?;
        if edited.stop_runs {
            self.stop_remote(id);
        }
        Ok(Updated {
            remote: edited.remote,
            dropped: edited.dropped,
        })
    }

    /// Forget a remote, and stop its runs.
    pub fn remove(&self, id: &str) -> CmdResult<()> {
        self.remotes.remove(id)?;
        self.stop_remote(id);
        Ok(())
    }

    /// Close a remote's connection, and stop its runs.
    pub fn disconnect(&self, id: &str) {
        self.remotes.disconnect(id);
        self.stop_remote(id);
    }

    /// Stop a remote's runs: it is gone, changed or out of reach.
    pub fn stop_remote(&self, remote_id: &str) {
        let mut gate = lock(&self.gate);
        *gate.stopped.entry(remote_id.to_string()).or_default() += 1;
        lock(&self.reports.current).retain(|(r, _), _| r != remote_id);
        self.runner.stop_remote(remote_id);
    }

    /// The app is quitting: nothing starts from now on, and nothing is left.
    pub fn quit(&self) {
        let mut gate = lock(&self.gate);
        gate.quitting = true;
        self.runner.stop_all();
    }

    /// This app's id, made once and kept, and this Mac's name.
    pub fn install_id(&self) -> CmdResult<Install> {
        let _one = lock(&self.install);
        let id =
            kept_id(&self.data_dir).map_err(|e| format!("could not keep the app's id: {e}"))?;
        Ok(Install {
            id,
            name: computer_name(),
        })
    }
}

fn kept_id(dir: &Path) -> io::Result<String> {
    let file = dir.join(INSTALL_ID_FILE);
    match std::fs::read_to_string(&file) {
        Ok(id) if plain_id(&id) => return Ok(id),
        Err(e)
            if !matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            return Err(e)
        }
        _ => {}
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::create_dir_all(dir)?;
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, &id)?;
    std::fs::rename(&tmp, &file)?;
    Ok(id)
}

/// The app's [`ClaudeHere`]: the adapter a local Claude tab would run, and the
/// runs of a remote whose connection is lost stopped.
pub fn claude_here(app: &AppHandle, remotes: Arc<Remotes>, data_dir: &Path) -> Arc<ClaudeHere> {
    let adapter: Adapter = Arc::new(|| {
        // The run gives it a folder of its own.
        let spec = hmux_runtime::acp_runtime::app::build_spec(crate::FLAVOR, Path::new("/"));
        spec.map(|s| s.command()).map_err(|e| e.to_string())
    });
    let app = app.clone();
    let tell: Tell = Arc::new(move |ended| {
        let _ = app.emit(EVENT_ENDED, ended);
    });
    let hook = hmux_runtime::boot::exe_dir().join("hmux-hook");
    let here = Arc::new(ClaudeHere::new(
        data_dir.to_path_buf(),
        hook,
        remotes,
        adapter,
        tell,
    ));
    here.watch();
    here
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn remotes_list(remotes: State<'_, Arc<Remotes>>) -> Vec<Remote> {
    remotes.list()
}

/// `token` is the daemon's token (`daemon-token` in its data dir).
#[tauri::command]
pub fn remote_add(
    remotes: State<'_, Arc<Remotes>>,
    input: RemoteInput,
    token: String,
) -> CmdResult<Remote> {
    remotes.add(&input, &token)
}

#[tauri::command]
pub async fn remote_update(
    here: State<'_, Arc<ClaudeHere>>,
    id: String,
    input: RemoteInput,
    token: Option<String>,
) -> CmdResult<Updated> {
    let here = here.inner().clone();
    blocking(move || here.update(&id, &input, token.as_deref())).await?
}

#[tauri::command]
pub async fn remote_remove(here: State<'_, Arc<ClaudeHere>>, id: String) -> CmdResult<()> {
    let here = here.inner().clone();
    blocking(move || here.remove(&id)).await?
}

/// Bring the tunnel up and return the local port and token to connect with.
/// It waits for ssh (up to 15 s), so it runs off the UI thread.
#[tauri::command]
pub async fn remote_connect(remotes: State<'_, Arc<Remotes>>, id: String) -> CmdResult<Connection> {
    let remotes = remotes.inner().clone();
    tauri::async_runtime::spawn_blocking(move || remotes.connect(&id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn remote_disconnect(here: State<'_, Arc<ClaudeHere>>, id: String) -> CmdResult<()> {
    let here = here.inner().clone();
    blocking(move || here.disconnect(&id)).await
}

/// The tunnel's state: `connecting`, `up`, `down`, or none when not connected.
#[tauri::command]
pub fn remote_status(remotes: State<'_, Arc<Remotes>>, id: String) -> Option<&'static str> {
    remotes.status(&id).map(|s| match s {
        Status::Connecting => "connecting",
        Status::Up => "up",
        Status::Down => "down",
        Status::Stopped => "stopped",
    })
}

#[tauri::command]
pub async fn app_install_id(here: State<'_, Arc<ClaudeHere>>) -> CmdResult<Install> {
    let here = here.inner().clone();
    blocking(move || here.install_id()).await?
}

/// Run here the Claude that a tab of the remote `id` asks for.
#[tauri::command]
pub async fn remote_claude_start(
    here: State<'_, Arc<ClaudeHere>>,
    id: String,
    wanted: Wanted,
) -> CmdResult<bool> {
    let here = here.inner().clone();
    blocking(move || here.start(&id, wanted)).await?
}

/// Stop every Claude run here for the remote `id`.
#[tauri::command]
pub async fn remote_claude_stop(here: State<'_, Arc<ClaudeHere>>, id: String) -> CmdResult<()> {
    let here = here.inner().clone();
    blocking(move || here.stop_remote(&id)).await
}

/// The hosts `~/.ssh/config` names, for the Add dialog.
#[tauri::command]
pub fn ssh_config_hosts(remotes: State<'_, Arc<Remotes>>) -> Vec<String> {
    let home = dirs::home_dir();
    home.map(|h| remotes.ssh_config_hosts(&h.join(".ssh/config")))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remotes::SecretStore;
    use crate::ssh_tunnel::{Proc, Spawn};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    /// A stand-in for the join: the remote speaks once `speak` is there.
    const SSH: &str = r#"#!/bin/sh
dir=$(dirname "$0")
printf '%s\n' "$*" >> "$dir/joins"
echo $$ > "$dir/ssh.pid"
while [ ! -e "$dir/speak" ]; do [ -d "$dir" ] || exit 1; sleep 0.02; done
echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}'
exec sleep 100
"#;

    const ADAPTER: &str = "#!/bin/sh\necho $$ >> \"$1/adapters\"\nexec sleep 100\n";

    struct Mem;
    impl SecretStore for Mem {
        fn get(&self, _: &str) -> Option<String> {
            Some("t".into())
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self, _: &str) {}
    }

    /// A tunnel's ssh that is up until the file is there.
    struct Link(PathBuf);
    impl Proc for Link {
        fn exited(&mut self) -> bool {
            self.0.exists()
        }
        fn kill(&mut self) {}
    }

    struct Rig {
        tmp: tempfile::TempDir,
        here: Arc<ClaudeHere>,
        logged: Arc<Mutex<Vec<String>>>,
        ends: mpsc::Receiver<Ended>,
        /// The saved remote that runs Claude here.
        id: String,
    }

    /// `watch` keeps `here` alive, so its runs are ended here.
    impl Drop for Rig {
        fn drop(&mut self) {
            self.here.quit();
        }
    }

    fn input(name: &str, claude_here: bool) -> RemoteInput {
        RemoteInput {
            name: name.into(),
            ssh_host: format!("{name}.example"),
            ssh_user: None,
            daemon_port: 7777,
            claude_here: Some(claude_here),
        }
    }

    impl Rig {
        fn new() -> Rig {
            Rig::with(true)
        }

        fn with(installed: bool) -> Rig {
            let tmp = tempfile::tempdir().unwrap();
            let d = tmp.path();
            for (name, text) in [("ssh", SSH), ("adapter", ADAPTER)] {
                std::fs::write(d.join(name), text).unwrap();
                let mode = std::fs::Permissions::from_mode(0o755);
                std::fs::set_permissions(d.join(name), mode).unwrap();
            }
            let lost = d.join("lost");
            let spawn: Spawn = Arc::new(move |_| Ok(Box::new(Link(lost.clone())) as Box<dyn Proc>));
            let remotes = Arc::new(Remotes::load(
                d.join("remotes.json"),
                Arc::new(Mem),
                spawn,
                Arc::new(|_| true),
            ));
            let id = remotes.add(&input("box", true), "t").unwrap().id;
            let (tx, ends) = mpsc::channel();
            let dir = d.to_path_buf();
            let adapter: Adapter = Arc::new(move || {
                // While `hold` is there, the adapter is still being looked for.
                if dir.join("hold").exists() {
                    let file = dir.join("looking");
                    let mut looks = std::fs::OpenOptions::new();
                    let mut looks = looks.create(true).append(true).open(file).unwrap();
                    std::io::Write::write_all(&mut looks, b"x\n").unwrap();
                    until("the hold to go", || !dir.join("hold").exists());
                }
                if !installed {
                    return Err("Claude Code isn't installed".into());
                }
                let mut c = Command::new(dir.join("adapter"));
                c.arg(&dir);
                Ok(c)
            });
            let tell: Tell = Arc::new(move |e| {
                let _ = tx.send(e);
            });
            let here = ClaudeHere::new(
                d.join("data"),
                "/opt/hmux-hook".into(),
                remotes,
                adapter,
                tell,
            )
            .with_ssh(d.join("ssh"));
            let logged = Arc::new(Mutex::new(Vec::new()));
            let lines = logged.clone();
            let here = Arc::new(here.with_log(move |line| lock(&lines).push(line.into())));
            here.watch();
            Rig {
                tmp,
                logged,
                here,
                ends,
                id,
            }
        }

        fn lines(&self, file: &str) -> Vec<String> {
            let text = std::fs::read_to_string(self.tmp.path().join(file)).unwrap_or_default();
            text.lines().map(String::from).collect()
        }

        fn speak(&self) {
            std::fs::write(self.tmp.path().join("speak"), "").unwrap();
        }

        fn start(&self) -> Result<bool, String> {
            self.here.start(&self.id, wanted())
        }
    }

    fn wanted() -> Wanted {
        serde_json::from_value(serde_json::json!({
            "agentId": "agent-1",
            "root": "/srv/project",
            "dir": "/srv/tab",
            "hook": "/srv/hmux-hook",
            "mcpEnv": {},
            "projectRules": "",
        }))
        .unwrap()
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        // Waits for what must happen are long: they are there to catch a hang, not load.
        let end = Instant::now() + Duration::from_secs(60);
        while !f() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn alive(pid: &str) -> bool {
        // SAFETY: signal 0 only asks whether the process is there.
        unsafe { libc::kill(pid.parse().unwrap(), 0) == 0 }
    }

    #[test]
    fn the_install_id_is_kept() {
        let rig = Rig::new();
        let first: Vec<Install> = std::thread::scope(|s| {
            let asks: Vec<_> = (0..8).map(|_| s.spawn(|| rig.here.install_id())).collect();
            asks.into_iter()
                .map(|a| a.join().unwrap().unwrap())
                .collect()
        });
        let id = &first[0].id;
        assert!(first.iter().all(|i| &i.id == id), "one id for every window");
        assert!(plain_id(id), "{id}");
        let name = &first[0].name;
        assert!(!name.is_empty() && name.chars().count() <= 64 && name == name.trim());
        let file = rig.tmp.path().join("data/install-id");
        assert_eq!(&std::fs::read_to_string(&file).unwrap(), id);
        assert_eq!(&rig.here.install_id().unwrap().id, id);
        std::fs::write(&file, "../not an id").unwrap();
        let new = rig.here.install_id().unwrap().id;
        assert!(plain_id(&new) && &new != id, "{new}");
    }

    #[test]
    fn the_same_start_twice_is_one_run() {
        let rig = Rig::new();
        rig.start().unwrap();
        until("the join", || rig.lines("joins").len() == 1);
        rig.start().unwrap();
        rig.speak();
        until("the adapter", || rig.lines("adapters").len() == 1);
        assert_eq!(rig.lines("joins").len(), 1);
        // Joined: a start now replaces it.
        rig.start().unwrap();
        until("the new adapter", || rig.lines("adapters").len() == 2);
        assert!(!alive(&rig.lines("adapters")[0]));
        assert!(rig.ends.try_recv().is_err());
        rig.here.stop_remote(&rig.id);
        assert!(!alive(&rig.lines("adapters")[1]));
    }

    #[test]
    fn only_a_saved_remote_that_runs_claude_here_is_joined() {
        let rig = Rig::new();
        let off = rig.here.remotes.add(&input("off", false), "t").unwrap().id;
        assert!(rig.here.start(&off, wanted()).is_err());
        assert!(rig.here.start("r00000000", wanted()).is_err());
        assert!(rig.lines("joins").is_empty());
        // Where ssh goes is what this Mac saved.
        rig.start().unwrap();
        until("the join", || rig.lines("joins").len() == 1);
        assert!(rig.lines("joins")[0].contains(" -- box.example "));
    }

    /// A remote ends a joined bridge to reload or restart the tab; a window told
    /// of a lost link would show that in place of the tab starting.
    #[test]
    fn a_joined_run_the_remote_ends_tells_the_windows_nothing() {
        let rig = Rig::new();
        rig.speak();
        rig.start().unwrap();
        until("the adapter", || rig.lines("adapters").len() == 1);
        let ssh = rig.lines("ssh.pid")[0].clone();
        // SAFETY: the fake ssh this test's runner started.
        unsafe { libc::kill(ssh.parse().unwrap(), libc::SIGKILL) };
        until("the adapter to end", || !alive(&rig.lines("adapters")[0]));
        assert!(rig.ends.recv_timeout(Duration::from_secs(2)).is_err());
    }

    /// Whether a joined run is still there after the remote is edited.
    fn runs_after(edit: impl Fn(&mut RemoteInput), token: Option<&str>) -> bool {
        let rig = Rig::new();
        rig.speak();
        rig.start().unwrap();
        until("the adapter", || rig.lines("adapters").len() == 1);
        let mut to = input("box", true);
        edit(&mut to);
        let saved = rig.here.update(&rig.id, &to, token).unwrap();
        assert_eq!(saved.remote.name, to.name);
        // A stop returns once the run is gone.
        alive(&rig.lines("adapters")[0])
    }

    /// The window's own list may be behind: it is told whether the connection went.
    #[test]
    fn an_edit_says_whether_the_connection_was_dropped() {
        let rig = Rig::new();
        let said = |to: &RemoteInput| {
            let saved = rig.here.update(&rig.id, to, None).unwrap();
            serde_json::to_value(saved).unwrap()
        };
        let same = said(&input("box", true));
        assert_eq!(
            (&same["dropped"], &same["sshHost"]),
            (&false.into(), &"box.example".into())
        );
        let mut moved = input("box", true);
        moved.daemon_port = 7778;
        assert_eq!(said(&moved)["dropped"], true);
        // Claude turned off stops the runs, and the connection stays.
        moved.claude_here = Some(false);
        assert_eq!(said(&moved)["dropped"], false);
    }

    #[test]
    fn an_edit_that_keeps_the_address_keeps_the_runs() {
        assert!(runs_after(|_| {}, None), "no change");
        assert!(runs_after(|_| {}, Some("  ")), "no new token");
        assert!(runs_after(|i| i.name = "Renamed".into(), None), "a rename");
        assert!(runs_after(|i| i.claude_here = None, None), "not said");
    }

    #[test]
    fn an_edit_of_the_address_or_token_stops_the_runs() {
        assert!(!runs_after(|i| i.ssh_host = "new.example".into(), None));
        assert!(!runs_after(|i| i.ssh_user = Some("me".into()), None));
        assert!(!runs_after(|i| i.daemon_port = 7778, None));
        assert!(!runs_after(|_| {}, Some("new")));
    }

    #[test]
    fn turning_claude_here_off_stops_the_runs() {
        assert!(!runs_after(|i| i.claude_here = Some(false), None));
    }

    #[test]
    fn a_stale_end_is_ignored() {
        let rig = Rig::new();
        rig.start().unwrap();
        let first = rig.here.current(&rig.id, "agent-1").unwrap();
        rig.speak();
        until("the adapter", || rig.lines("adapters").len() == 1);
        rig.start().unwrap();
        let second = rig.here.current(&rig.id, "agent-1").unwrap();
        assert_ne!(first, second);
        let crashed = || End::Crashed {
            detail: "why".into(),
        };
        rig.here.reports.ended(&rig.id, "agent-1", first, crashed());
        assert!(rig.ends.try_recv().is_err());
        rig.here
            .reports
            .ended(&rig.id, "agent-1", second, crashed());
        let e = rig.ends.try_recv().unwrap();
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            serde_json::json!({"remoteId": rig.id, "agentId": "agent-1", "reason": "crashed", "detail": "why"})
        );
        rig.here
            .reports
            .ended(&rig.id, "agent-1", second, End::LinkLost);
        assert_eq!(
            serde_json::to_value(rig.ends.try_recv().unwrap()).unwrap(),
            serde_json::json!({"remoteId": rig.id, "agentId": "agent-1", "reason": "link_lost"})
        );
        rig.here.stop_remote(&rig.id);
        rig.here
            .reports
            .ended(&rig.id, "agent-1", second, End::LinkLost);
        assert!(rig.ends.try_recv().is_err(), "stopped");
    }

    #[test]
    fn nothing_starts_once_the_app_is_quitting() {
        let rig = Rig::new();
        rig.speak();
        rig.start().unwrap();
        until("the adapter", || rig.lines("adapters").len() == 1);
        rig.here.quit();
        assert!(!alive(&rig.lines("adapters")[0]));
        assert!(rig.start().is_err());
        assert_eq!(rig.lines("joins").len(), 1);
    }

    #[test]
    fn a_missing_claude_is_not_installed() {
        let rig = Rig::with(false);
        rig.start().unwrap();
        assert_eq!(
            serde_json::to_value(rig.ends.try_recv().unwrap()).unwrap(),
            serde_json::json!({"remoteId": rig.id, "agentId": "agent-1", "reason": "not_installed"})
        );
        assert!(rig.lines("joins").is_empty());
        // Why is kept here, naming no tab's secrets.
        assert_eq!(
            *lock(&rig.logged),
            ["hmux: a remote's Claude can't run here: Claude Code isn't installed"]
        );
    }

    /// The pid of a joined run's adapter.
    fn joined(rig: &Rig) -> String {
        rig.speak();
        rig.start().unwrap();
        until("the adapter", || rig.lines("adapters").len() == 1);
        rig.lines("adapters")[0].clone()
    }

    #[test]
    fn a_removal_stops_the_runs() {
        let rig = Rig::new();
        let pid = joined(&rig);
        rig.here.remove(&rig.id).unwrap();
        assert!(!alive(&pid));
        assert!(rig.here.remotes.list().is_empty());
        assert!(rig.here.remove(&rig.id).is_err());
    }

    #[test]
    fn a_disconnect_stops_the_runs() {
        let rig = Rig::new();
        let pid = joined(&rig);
        rig.here.remotes.connect(&rig.id).unwrap();
        rig.here.disconnect(&rig.id);
        assert!(!alive(&pid));
        assert_eq!(rig.here.remotes.status(&rig.id), None);
    }

    #[test]
    fn a_lost_tunnel_stops_the_runs() {
        let rig = Rig::new();
        let pid = joined(&rig);
        rig.here.remotes.connect(&rig.id).unwrap();
        assert!(alive(&pid));
        std::fs::write(rig.tmp.path().join("lost"), "").unwrap();
        until("the run to stop", || !alive(&pid));
    }

    /// A start still looking for its adapter has no run to stop.
    #[test]
    fn a_stop_while_the_adapter_is_looked_for_leaves_no_run() {
        for stop in ["disconnect", "remove", "stop", "update"] {
            let rig = Rig::new();
            rig.speak();
            std::fs::write(rig.tmp.path().join("hold"), "").unwrap();
            std::thread::scope(|s| {
                let (here, id) = (&rig.here, &rig.id);
                let start = s.spawn(move || here.start(id, wanted()));
                until("the search", || rig.tmp.path().join("looking").exists());
                match stop {
                    "disconnect" => rig.here.disconnect(&rig.id),
                    "remove" => rig.here.remove(&rig.id).unwrap(),
                    "stop" => rig.here.stop_remote(&rig.id),
                    _ => {
                        let mut to = input("box", true);
                        to.daemon_port = 7778;
                        rig.here.update(&rig.id, &to, None).unwrap();
                    }
                }
                std::fs::remove_file(rig.tmp.path().join("hold")).unwrap();
                // It says nothing ran.
                assert_eq!(start.join().unwrap(), Ok(false), "{stop}");
            });
            assert!(rig.here.current(&rig.id, "agent-1").is_none(), "{stop}");
            assert!(rig.lines("joins").is_empty(), "{stop}");
            // The next one runs.
            if stop != "remove" {
                rig.start().unwrap();
                until("the adapter", || rig.lines("adapters").len() == 1);
            }
        }
    }

    /// Looking for the adapter may ask the login shell: a remote gets no more
    /// searches at once than it may have runs.
    #[test]
    fn searches_count_towards_the_cap() {
        let rig = Rig::with(false);
        std::fs::write(rig.tmp.path().join("hold"), "").unwrap();
        let ask = |agent: usize, dir: &str| {
            let mut w = wanted();
            w.agent_id = format!("agent-{agent}");
            w.dir = dir.into();
            w
        };
        let looks = || rig.lines("looking").len();
        std::thread::scope(|s| {
            let (here, id) = (&rig.here, &rig.id);
            // One tab asked in many ways counts each time.
            for n in 0..16 {
                let (one, other) = (ask(n, "/srv/a"), ask(99, &format!("/srv/{n}")));
                s.spawn(move || here.start(id, one));
                s.spawn(move || here.start(id, other));
            }
            until("32 searches", || looks() == 32);
            // Every window asks the same: one search.
            assert_eq!(here.start(id, ask(0, "/srv/a")), Ok(false));
            assert_eq!(
                here.start(id, ask(40, "/srv/a")),
                Err("this remote already runs 32 Claudes on this Mac: close one first".into())
            );
            assert_eq!(looks(), 32);
            // After a stop the same ask is a new one; the old searches still count.
            here.stop_remote(id);
            assert!(here.start(id, ask(0, "/srv/a")).is_err());
            std::fs::remove_file(rig.tmp.path().join("hold")).unwrap();
        });
        // Their places are free again.
        assert_eq!(rig.here.start(&rig.id, ask(40, "/srv/a")), Ok(true));
    }
}
