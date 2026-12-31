//! Remotes: servers running `hmux-daemon`, reached through an SSH tunnel.
//! The list lives in `remotes.json`; each token lives in the OS keychain,
//! never in that file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ssh_tunnel::{self, Probe, Proc, Spawn, Status, Target, Tunnel};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub id: String,
    pub name: String,
    pub ssh_host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_user: Option<String>,
    pub daemon_port: u16,
    /// Claude tabs of this remote run their Claude on this Mac.
    #[serde(default)]
    pub claude_here: bool,
}

impl Remote {
    pub fn target(&self) -> Target {
        Target {
            host: self.ssh_host.clone(),
            user: self.ssh_user.clone(),
            daemon_port: self.daemon_port,
        }
    }
}

/// What the form sends for add and edit.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteInput {
    pub name: String,
    pub ssh_host: String,
    #[serde(default)]
    pub ssh_user: Option<String>,
    pub daemon_port: u16,
    /// Absent: off for a new remote, unchanged for a saved one.
    #[serde(default)]
    pub claude_here: Option<bool>,
}

/// A saved edit.
#[derive(Debug)]
pub struct Edited {
    pub remote: Remote,
    /// It is reached another way now: an open tunnel was dropped.
    pub dropped: bool,
    /// The Claudes run here for it are to stop: it is reached another way now,
    /// or no longer runs them here.
    pub stop_runs: bool,
}

/// Where tokens are kept.
pub trait SecretStore: Send + Sync {
    fn get(&self, id: &str) -> Option<String>;
    fn set(&self, id: &str, token: &str) -> Result<(), String>;
    fn delete(&self, id: &str);
}

/// The macOS keychain (one generic-password item per remote).
#[cfg(target_os = "macos")]
pub struct Keychain;

#[cfg(target_os = "macos")]
impl Keychain {
    fn entry(id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new("hmux-remote", id).map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "macos")]
impl SecretStore for Keychain {
    fn get(&self, id: &str) -> Option<String> {
        Self::entry(id).ok()?.get_password().ok()
    }
    fn set(&self, id: &str, token: &str) -> Result<(), String> {
        Self::entry(id)?
            .set_password(token)
            .map_err(|e| e.to_string())
    }
    fn delete(&self, id: &str) {
        if let Ok(e) = Self::entry(id) {
            let _ = e.delete_credential();
        }
    }
}

/// No keychain here: remotes cannot be saved.
#[cfg(not(target_os = "macos"))]
pub struct NoKeychain;

#[cfg(not(target_os = "macos"))]
impl SecretStore for NoKeychain {
    fn get(&self, _: &str) -> Option<String> {
        None
    }
    fn set(&self, _: &str, _: &str) -> Result<(), String> {
        Err("no secret store on this platform".into())
    }
    fn delete(&self, _: &str) {}
}

pub fn default_secrets() -> Arc<dyn SecretStore> {
    #[cfg(target_os = "macos")]
    return Arc::new(Keychain);
    #[cfg(not(target_os = "macos"))]
    return Arc::new(NoKeychain);
}

/// Everything the UI needs to open a WebSocket to a remote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub port: u16,
    pub token: String,
}

/// The hosts an ssh config file names, in its order; patterns are left out.
pub fn config_hosts(config: &Path) -> Vec<String> {
    // Not a pipe or device, which reading could wait on for ever.
    if !std::fs::metadata(config).is_ok_and(|m| m.is_file()) {
        return Vec::new();
    }
    let Ok(text) = std::fs::read(config) else {
        return Vec::new();
    };
    let mut hosts: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(&text).lines() {
        let line = line.trim();
        let Some(end) = line.find(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        let (word, rest) = line.split_at(end);
        if !word.eq_ignore_ascii_case("host") {
            continue;
        }
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest);
        for name in rest.split_whitespace().take_while(|n| !n.starts_with('#')) {
            let name = name.trim_matches('"');
            // Patterns are not names ssh could go to.
            if ssh_tunnel::validate_destination(name, None).is_ok()
                && !hosts.iter().any(|h| h == name)
            {
                hosts.push(name.to_string());
            }
        }
    }
    hosts
}

/// Told the id of a remote whose ssh exited by itself.
type Lost = Arc<dyn Fn(&str) + Send + Sync>;

/// A tunnel's ssh, telling of its exit.
struct Watched {
    proc: Box<dyn Proc>,
    id: String,
    /// Emptied once told.
    lost: Option<Lost>,
}

impl Proc for Watched {
    fn exited(&mut self) -> bool {
        let gone = self.proc.exited();
        if let Some(lost) = self.lost.take_if(|_| gone) {
            lost(&self.id);
        }
        gone
    }
    fn kill(&mut self) {
        self.proc.kill();
    }
}

pub struct Remotes {
    path: PathBuf,
    secrets: Arc<dyn SecretStore>,
    spawn: Spawn,
    probe: Probe,
    retry: Duration,
    /// How long `connect` waits for the tunnel to come up.
    up_timeout: Duration,
    list: Mutex<Vec<Remote>>,
    tunnels: Mutex<HashMap<String, Tunnel>>,
    /// Per remote, how often it was removed or reached another way.
    moves: Mutex<HashMap<String, u64>>,
    lost: OnceLock<Lost>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn check(i: &RemoteInput) -> Result<RemoteInput, String> {
    let name = i.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("name must be 1-40 characters".into());
    }
    let user = i
        .ssh_user
        .as_ref()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty());
    let out = RemoteInput {
        name,
        ssh_host: i.ssh_host.trim().to_string(),
        ssh_user: user,
        daemon_port: i.daemon_port,
        claude_here: i.claude_here,
    };
    ssh_tunnel::validate(&Target {
        host: out.ssh_host.clone(),
        user: out.ssh_user.clone(),
        daemon_port: out.daemon_port,
    })?;
    Ok(out)
}

impl Remotes {
    pub fn load(
        path: PathBuf,
        secrets: Arc<dyn SecretStore>,
        spawn: Spawn,
        probe: Probe,
    ) -> Remotes {
        // A missing or unreadable file is an empty list, never a startup failure.
        let list = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Remotes {
            path,
            secrets,
            spawn,
            probe,
            retry: Duration::from_secs(3),
            up_timeout: Duration::from_secs(15),
            list: Mutex::new(list),
            tunnels: Mutex::new(HashMap::new()),
            moves: Mutex::default(),
            lost: OnceLock::new(),
        }
    }

    fn save(&self, list: &[Remote]) -> Result<(), String> {
        let tmp = self.path.with_extension("tmp");
        let json = serde_json::to_string_pretty(list).map_err(|e| e.to_string())?;
        std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }

    pub fn list(&self) -> Vec<Remote> {
        lock(&self.list).clone()
    }

    pub fn add(&self, input: &RemoteInput, token: &str) -> Result<Remote, String> {
        let i = check(input)?;
        if token.trim().is_empty() {
            return Err("token is required".into());
        }
        let mut list = lock(&self.list);
        if list.iter().any(|r| r.name == i.name) {
            return Err(format!("a remote named {:?} already exists", i.name));
        }
        let mut buf = [0u8; 4];
        getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
        let id = format!("r{:02x}{:02x}{:02x}{:02x}", buf[0], buf[1], buf[2], buf[3]);
        self.secrets.set(&id, token.trim())?;
        let r = Remote {
            id,
            name: i.name,
            ssh_host: i.ssh_host,
            ssh_user: i.ssh_user,
            daemon_port: i.daemon_port,
            claude_here: i.claude_here.unwrap_or(false),
        };
        list.push(r.clone());
        if let Err(e) = self.save(&list) {
            list.pop();
            self.secrets.delete(&r.id);
            return Err(e);
        }
        Ok(r)
    }

    /// Edit a remote; a new `token` replaces the stored one. With a new address
    /// or token an open tunnel is dropped, so the next connect uses them.
    /// Nothing changes unless the file was saved.
    pub fn update(
        &self,
        id: &str,
        input: &RemoteInput,
        token: Option<&str>,
    ) -> Result<Edited, String> {
        let i = check(input)?;
        let token = token.map(str::trim).filter(|t| !t.is_empty());
        let mut list = lock(&self.list);
        if list.iter().any(|r| r.id != id && r.name == i.name) {
            return Err(format!("a remote named {:?} already exists", i.name));
        }
        let at = list
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| "no such remote".to_string())?;
        let updated = Remote {
            id: id.to_string(),
            name: i.name,
            ssh_host: i.ssh_host,
            ssh_user: i.ssh_user,
            daemon_port: i.daemon_port,
            claude_here: i.claude_here.unwrap_or(list[at].claude_here),
        };
        let moved = token.is_some() || list[at].target() != updated.target();
        if moved {
            // Before the new token is stored: a connect under way must not
            // send it where the old tunnel goes.
            self.note_move(id);
        }
        let mut next = list.clone();
        next[at] = updated.clone();
        self.save(&next)?;
        if let Some(t) = token {
            if let Err(e) = self.secrets.set(id, t) {
                // Put the file back as it was: the edit did not happen.
                let _ = self.save(&list);
                return Err(e);
            }
        }
        let old = std::mem::replace(&mut *list, next).swap_remove(at);
        // Out of the map before the list is let go, so that no connect finds it
        // with the new record; dropped once both locks are free.
        let gone = moved.then(|| lock(&self.tunnels).remove(id)).flatten();
        drop(list);
        drop(gone);
        Ok(Edited {
            dropped: moved,
            stop_runs: moved || (old.claude_here && !updated.claude_here),
            remote: updated,
        })
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut list = lock(&self.list);
        let before = list.len();
        list.retain(|r| r.id != id);
        if list.len() == before {
            return Err("no such remote".into());
        }
        self.save(&list)?;
        self.note_move(id);
        drop(list);
        self.disconnect(id);
        self.secrets.delete(id);
        Ok(())
    }

    fn note_move(&self, id: &str) {
        *lock(&self.moves).entry(id.to_string()).or_default() += 1;
    }

    fn moves(&self, id: &str) -> u64 {
        lock(&self.moves).get(id).copied().unwrap_or(0)
    }

    /// Call `f` with a remote's id when its tunnel's ssh exits by itself: the
    /// connection is lost, though the tunnel is tried again. `f` runs on the
    /// tunnel's thread, and only tunnels opened from now on are watched.
    pub fn on_lost(&self, f: impl Fn(&str) + Send + Sync + 'static) {
        let _ = self.lost.set(Arc::new(f));
    }

    fn watched(&self, id: &str) -> Spawn {
        let Some(lost) = self.lost.get().cloned() else {
            return self.spawn.clone();
        };
        let (spawn, id) = (self.spawn.clone(), id.to_string());
        Arc::new(move |args| {
            Ok(Box::new(Watched {
                proc: spawn(args)?,
                id: id.clone(),
                lost: Some(lost.clone()),
            }) as Box<dyn Proc>)
        })
    }

    /// The plain host names `Host` lines of the ssh config at `config` give,
    /// without those already saved. `Include` is not followed.
    pub fn ssh_config_hosts(&self, config: &Path) -> Vec<String> {
        let saved = self.list();
        let mut hosts = config_hosts(config);
        hosts.retain(|h| !saved.iter().any(|r| r.ssh_host == *h));
        hosts
    }

    /// Bring the tunnel up (once) and return what the UI needs to connect.
    pub fn connect(&self, id: &str) -> Result<Connection, String> {
        // Read before the address and token: it tells whether they still hold.
        let seen = self.moves(id);
        let changed = || "this remote changed while connecting: try again".to_string();
        let remote = lock(&self.list)
            .iter()
            .find(|r| r.id == id)
            .cloned()
            .ok_or_else(|| "no such remote".to_string())?;
        let token = self
            .secrets
            .get(id)
            .ok_or_else(|| "this remote's token is missing from the keychain: edit the remote and enter it again".to_string())?;
        let mut tunnels = lock(&self.tunnels);
        if self.moves(id) != seen {
            return Err(changed());
        }
        if !tunnels.contains_key(id) {
            let t = Tunnel::open(
                &remote.target(),
                self.watched(id),
                self.probe.clone(),
                self.retry,
                Duration::from_millis(50),
            )?;
            tunnels.insert(id.to_string(), t);
        }
        let port = tunnels[id].local_port;
        drop(tunnels);
        // Hand the port out only once our own ssh holds it: the token goes to
        // whatever listens there.
        let end = std::time::Instant::now() + self.up_timeout;
        loop {
            // Only this tunnel: a new one may go elsewhere, with another token.
            let status = lock(&self.tunnels)
                .get(id)
                .filter(|t| t.local_port == port && self.moves(id) == seen)
                .map(Tunnel::status);
            match status {
                Some(Status::Up) => break,
                Some(_) => {}
                None => return Err(changed()),
            }
            if std::time::Instant::now() >= end {
                return Err(format!(
                    "could not open the SSH tunnel to {}: check that `ssh {}` works without a prompt",
                    remote.ssh_host, remote.ssh_host
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(Connection { port, token })
    }

    /// Stop every tunnel (the app is quitting): no ssh is left behind.
    pub fn shutdown(&self) {
        // Dropped once the lock is free: stopping a tunnel waits for its ssh.
        let all = std::mem::take(&mut *lock(&self.tunnels));
        drop(all);
    }

    pub fn disconnect(&self, id: &str) {
        // As in `shutdown`.
        let gone = lock(&self.tunnels).remove(id);
        drop(gone);
    }

    pub fn status(&self, id: &str) -> Option<Status> {
        lock(&self.tunnels).get(id).map(|t| t.status())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh_tunnel::Proc;

    #[derive(Default)]
    struct Mem(Mutex<HashMap<String, String>>);
    impl SecretStore for Mem {
        fn get(&self, id: &str) -> Option<String> {
            lock(&self.0).get(id).cloned()
        }
        fn set(&self, id: &str, t: &str) -> Result<(), String> {
            lock(&self.0).insert(id.into(), t.into());
            Ok(())
        }
        fn delete(&self, id: &str) {
            lock(&self.0).remove(id);
        }
    }

    struct Idle;
    impl Proc for Idle {
        fn exited(&mut self) -> bool {
            false
        }
        fn kill(&mut self) {}
    }

    fn input(name: &str, host: &str) -> RemoteInput {
        RemoteInput {
            name: name.into(),
            ssh_host: host.into(),
            ssh_user: Some("sam".into()),
            daemon_port: 7777,
            claude_here: None,
        }
    }

    fn fx() -> (tempfile::TempDir, Arc<Mem>, Remotes) {
        let d = tempfile::tempdir().unwrap();
        let mem = Arc::new(Mem::default());
        let spawn: Spawn = Arc::new(|_| Ok(Box::new(Idle) as Box<dyn Proc>));
        let r = Remotes::load(
            d.path().join("remotes.json"),
            mem.clone(),
            spawn,
            Arc::new(|_| true),
        );
        (d, mem, r)
    }

    #[test]
    fn the_token_goes_to_the_keychain_not_the_file() {
        let (d, mem, r) = fx();
        let a = r.add(&input("Box", "box.example.com"), "s3cret").unwrap();
        assert_eq!(mem.get(&a.id).as_deref(), Some("s3cret"));
        let file = std::fs::read_to_string(d.path().join("remotes.json")).unwrap();
        assert!(!file.contains("s3cret"), "{file}");
        assert!(file.contains("box.example.com"));
    }

    #[test]
    fn the_list_survives_a_restart_and_a_corrupt_file_is_empty() {
        let (d, mem, r) = fx();
        let a = r.add(&input("Box", "box"), "t").unwrap();
        let spawn: Spawn = Arc::new(|_| Ok(Box::new(Idle) as Box<dyn Proc>));
        let again = Remotes::load(
            d.path().join("remotes.json"),
            mem.clone(),
            spawn.clone(),
            Arc::new(|_| true),
        );
        assert_eq!(again.list(), vec![a]);
        std::fs::write(d.path().join("remotes.json"), "{not json").unwrap();
        assert!(Remotes::load(
            d.path().join("remotes.json"),
            mem,
            spawn,
            Arc::new(|_| true)
        )
        .list()
        .is_empty());
    }

    #[test]
    fn add_refuses_bad_input_and_duplicate_names() {
        let (_d, mem, r) = fx();
        assert!(r.add(&input("", "box"), "t").is_err());
        assert!(r.add(&input("Box", "-oProxyCommand=x"), "t").is_err());
        assert!(r.add(&input("Box", "box"), "  ").is_err());
        assert!(lock(&mem.0).is_empty(), "nothing stored for refused input");
        r.add(&input("Box", "box"), "t").unwrap();
        assert!(r.add(&input("Box", "other"), "t").is_err());
    }

    #[test]
    fn connect_opens_one_tunnel_and_returns_port_and_token() {
        let (_d, _mem, r) = fx();
        let a = r.add(&input("Box", "box"), "tok").unwrap();
        let c1 = r.connect(&a.id).unwrap();
        let c2 = r.connect(&a.id).unwrap();
        assert_eq!(c1, c2, "one tunnel per remote");
        assert_eq!(c1.token, "tok");
        assert!(c1.port > 0);
        r.disconnect(&a.id);
        assert_eq!(r.status(&a.id), None);
    }

    #[test]
    fn connect_without_a_stored_token_says_how_to_fix_it() {
        let (_d, mem, r) = fx();
        let a = r.add(&input("Box", "box"), "tok").unwrap();
        mem.delete(&a.id);
        let e = r.connect(&a.id).unwrap_err();
        assert!(e.contains("token"), "{e}");
    }

    #[test]
    fn update_replaces_the_token_and_remove_forgets_everything() {
        let (d, mem, r) = fx();
        let a = r.add(&input("Box", "box"), "old").unwrap();
        r.connect(&a.id).unwrap();
        let b = r
            .update(&a.id, &input("Box2", "box2"), Some("new"))
            .unwrap()
            .remote;
        assert_eq!((b.name.as_str(), b.ssh_host.as_str()), ("Box2", "box2"));
        assert_eq!(mem.get(&a.id).as_deref(), Some("new"));
        assert_eq!(r.status(&a.id), None, "old tunnel dropped");
        r.update(&a.id, &input("Box2", "box2"), None).unwrap();
        assert_eq!(mem.get(&a.id).as_deref(), Some("new"), "no token = keep");
        r.remove(&a.id).unwrap();
        assert!(r.list().is_empty());
        assert_eq!(mem.get(&a.id), None);
        assert!(r.remove(&a.id).is_err());
        let file = std::fs::read_to_string(d.path().join("remotes.json")).unwrap();
        assert_eq!(file.trim(), "[]");
    }

    #[test]
    fn only_a_new_address_or_token_drops_the_tunnel() {
        let same = || input("Box", "box");
        // Whether the tunnel is still there, on its port, after the edit.
        let kept = |edit: &RemoteInput, token: Option<&str>| {
            let (_d, _mem, r) = fx();
            let id = r.add(&same(), "t").unwrap().id;
            let port = r.connect(&id).unwrap().port;
            r.update(&id, edit, token).unwrap();
            let kept = r.status(&id).is_some();
            assert!(!kept || r.connect(&id).unwrap().port == port);
            kept
        };
        let here = |on| RemoteInput {
            claude_here: Some(on),
            ..same()
        };
        assert!(kept(&same(), None), "no change");
        assert!(kept(&same(), Some(" ")), "no new token");
        assert!(kept(&input("Renamed", "box"), None), "a rename");
        assert!(kept(&here(true), None), "Claude here on");
        assert!(kept(&here(false), None), "Claude here off");
        let (mut user, mut port) = (same(), same());
        user.ssh_user = None;
        port.daemon_port = 7778;
        assert!(!kept(&input("Box", "box2"), None), "host");
        assert!(!kept(&user, None), "user");
        assert!(!kept(&port, None), "port");
        assert!(!kept(&same(), Some("new")), "token");
    }

    #[test]
    fn connect_waits_for_the_tunnel_and_says_what_to_check_when_it_never_comes_up() {
        let d = tempfile::tempdir().unwrap();
        let mem = Arc::new(Mem::default());
        let spawn: Spawn = Arc::new(|_| Ok(Box::new(Idle) as Box<dyn Proc>));
        let mut r = Remotes::load(
            d.path().join("remotes.json"),
            mem,
            spawn,
            Arc::new(|_| false),
        );
        r.up_timeout = Duration::from_millis(150);
        let a = r.add(&input("Box", "box"), "tok").unwrap();
        let e = r.connect(&a.id).unwrap_err();
        assert!(e.contains("ssh box"), "{e}");
    }

    #[test]
    fn shutdown_stops_every_tunnel() {
        let (_d, _mem, r) = fx();
        let a = r.add(&input("Box", "box"), "t").unwrap();
        r.connect(&a.id).unwrap();
        assert!(r.status(&a.id).is_some());
        r.shutdown();
        assert_eq!(r.status(&a.id), None);
    }

    /// Runs `f` after the next token read: an edit made while a connect is
    /// between reading the remote and opening its tunnel.
    #[derive(Default)]
    struct Between(Mem, Mutex<Option<Box<dyn FnOnce() + Send>>>);
    impl SecretStore for Between {
        fn get(&self, id: &str) -> Option<String> {
            let token = self.0.get(id);
            let then = lock(&self.1).take();
            if let Some(f) = then {
                f();
            }
            token
        }
        fn set(&self, id: &str, t: &str) -> Result<(), String> {
            self.0.set(id, t)
        }
        fn delete(&self, id: &str) {
            self.0.delete(id);
        }
    }

    fn loaded(d: &Path, secrets: Arc<dyn SecretStore>, spawn: Spawn, probe: Probe) -> Arc<Remotes> {
        Arc::new(Remotes::load(d.join("remotes.json"), secrets, spawn, probe))
    }

    fn until(f: impl Fn() -> bool) {
        // Waits for what must happen are long: they are there to catch a hang, not load.
        let end = std::time::Instant::now() + Duration::from_secs(60);
        while !f() {
            assert!(std::time::Instant::now() < end, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn an_edit_while_connecting_leaves_no_tunnel_to_the_old_address() {
        for (to, token) in [("box2", None), ("box", Some("new"))] {
            let d = tempfile::tempdir().unwrap();
            let secrets = Arc::new(Between::default());
            let spawn: Spawn = Arc::new(|_| Ok(Box::new(Idle) as Box<dyn Proc>));
            let r = loaded(d.path(), secrets.clone(), spawn, Arc::new(|_| true));
            let id = r.add(&input("Box", "box"), "old").unwrap().id;
            let (theirs, their_id) = (r.clone(), id.clone());
            *lock(&secrets.1) = Some(Box::new(move || {
                theirs.update(&their_id, &input("Box", to), token).unwrap();
            }));
            assert!(r.connect(&id).is_err(), "{to} {token:?}");
            assert_eq!(r.status(&id), None, "{to} {token:?}");
            assert!(r.connect(&id).is_ok(), "the next one");
        }
    }

    #[test]
    fn a_connect_still_waiting_does_not_get_a_newer_tunnels_port() {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        let d = tempfile::tempdir().unwrap();
        let up = Arc::new(AtomicBool::new(false));
        let flag = up.clone();
        let spawn: Spawn = Arc::new(|_| Ok(Box::new(Idle) as Box<dyn Proc>));
        let r = loaded(
            d.path(),
            Arc::new(Mem::default()),
            spawn,
            Arc::new(move |_| flag.load(SeqCst)),
        );
        let id = r.add(&input("Box", "box"), "t").unwrap().id;
        std::thread::scope(|s| {
            let first = s.spawn(|| r.connect(&id));
            until(|| r.status(&id).is_some());
            r.update(&id, &input("Box", "box2"), None).unwrap();
            let second = s.spawn(|| r.connect(&id));
            until(|| r.status(&id).is_some());
            up.store(true, SeqCst);
            assert!(second.join().unwrap().is_ok());
            assert!(first.join().unwrap().is_err());
        });
    }

    /// Stopping a tunnel waits for its ssh to go: not under the lock, where the
    /// window asking a status would wait too.
    #[test]
    fn a_status_is_not_held_up_by_a_tunnel_being_stopped() {
        use std::sync::mpsc;
        struct Slow(mpsc::Sender<()>, Arc<Mutex<mpsc::Receiver<()>>>);
        impl Proc for Slow {
            fn exited(&mut self) -> bool {
                false
            }
            fn kill(&mut self) {
                let _ = self.0.send(());
                let _ = lock(&self.1).recv_timeout(Duration::from_secs(60));
            }
        }
        for stop in ["disconnect", "update", "remove", "shutdown"] {
            let d = tempfile::tempdir().unwrap();
            let (killing, killed) = mpsc::channel();
            let (release, released) = mpsc::channel();
            let released = Arc::new(Mutex::new(released));
            let spawn: Spawn = Arc::new(move |_| {
                Ok(Box::new(Slow(killing.clone(), released.clone())) as Box<dyn Proc>)
            });
            let r = loaded(
                d.path(),
                Arc::new(Mem::default()),
                spawn,
                Arc::new(|_| true),
            );
            let id = r.add(&input("Box", "box"), "t").unwrap().id;
            r.connect(&id).unwrap();
            std::thread::scope(|s| {
                s.spawn(|| match stop {
                    "disconnect" => r.disconnect(&id),
                    "update" => drop(r.update(&id, &input("Box", "box2"), None).unwrap()),
                    "remove" => r.remove(&id).unwrap(),
                    _ => r.shutdown(),
                });
                killed.recv_timeout(Duration::from_secs(60)).unwrap();
                let asked = std::time::Instant::now();
                let _ = r.status(&id);
                // Held up, it would last as long as the kill above: 60 s.
                assert!(asked.elapsed() < Duration::from_secs(30), "{stop}");
                let _ = release.send(());
            });
        }
    }

    /// Tells when a new token is stored, and then waits for `go`.
    struct Storing {
        mem: Mem,
        stored: std::sync::mpsc::Sender<()>,
        go: Mutex<std::sync::mpsc::Receiver<()>>,
        /// Run by the next token read, before it reads.
        reading: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }
    impl SecretStore for Storing {
        fn get(&self, id: &str) -> Option<String> {
            let first = lock(&self.reading).take();
            if let Some(f) = first {
                f();
            }
            self.mem.get(id)
        }
        fn set(&self, id: &str, t: &str) -> Result<(), String> {
            self.mem.set(id, t)?;
            if t == "new" {
                let _ = self.stored.send(());
                let _ = lock(&self.go).recv_timeout(Duration::from_secs(60));
            }
            Ok(())
        }
        fn delete(&self, id: &str) {
            self.mem.delete(id);
        }
    }

    type Channel = std::sync::mpsc::Receiver<()>;

    /// A connected remote, what says a new token is stored, and what lets the
    /// edit go on from there.
    fn storing() -> (
        tempfile::TempDir,
        Arc<Storing>,
        Arc<Remotes>,
        String,
        Channel,
        std::sync::mpsc::Sender<()>,
    ) {
        let d = tempfile::tempdir().unwrap();
        let (stored, was_stored) = std::sync::mpsc::channel();
        let (go, gone) = std::sync::mpsc::channel();
        let secrets = Arc::new(Storing {
            mem: Mem::default(),
            stored,
            go: Mutex::new(gone),
            reading: Mutex::default(),
        });
        let spawn: Spawn = Arc::new(|_| Ok(Box::new(Idle) as Box<dyn Proc>));
        let r = loaded(d.path(), secrets.clone(), spawn, Arc::new(|_| true));
        let id = r.add(&input("Box", "box"), "old").unwrap().id;
        r.connect(&id).unwrap();
        (d, secrets, r, id, was_stored, go)
    }

    /// A connect already under way must not pair the old tunnel with a token
    /// stored meanwhile.
    #[test]
    fn a_connect_under_way_does_not_send_a_new_token_to_the_old_address() {
        let (_d, secrets, r, id, was_stored, go) = storing();
        let (reading, is_reading) = std::sync::mpsc::channel();
        *lock(&secrets.reading) = Some(Box::new(move || {
            let _ = reading.send(());
            was_stored.recv_timeout(Duration::from_secs(60)).unwrap();
        }));
        std::thread::scope(|s| {
            let connect = s.spawn(|| r.connect(&id));
            is_reading.recv_timeout(Duration::from_secs(60)).unwrap();
            let edit = s.spawn(|| r.update(&id, &input("Box", "box2"), Some("new")));
            let got = connect.join().unwrap();
            let _ = go.send(());
            edit.join().unwrap().unwrap();
            assert!(got.is_err(), "{got:?}");
        });
    }

    /// The edit shows only once the old tunnel is out of the map: a connect
    /// reading it cannot find that tunnel.
    #[test]
    fn an_edit_takes_the_old_tunnel_out_before_it_lets_the_list_go() {
        let (_d, _secrets, r, id, was_stored, go) = storing();
        std::thread::scope(|s| {
            let tunnels = lock(&r.tunnels);
            let edit = s.spawn(|| r.update(&id, &input("Box", "box2"), Some("new")));
            was_stored.recv_timeout(Duration::from_secs(60)).unwrap();
            go.send(()).unwrap();
            // Time to let the list go, if it would.
            std::thread::sleep(Duration::from_millis(200));
            let held = r.list.try_lock().is_err();
            drop(tunnels);
            edit.join().unwrap().unwrap();
            assert!(held);
        });
        assert_eq!(r.status(&id), None);
    }

    #[test]
    fn a_failed_save_leaves_the_edit_undone() {
        let (d, mem, r) = fx();
        let a = r.add(&input("Box", "box"), "old").unwrap();
        // The file cannot be replaced: a directory sits where the temp file goes.
        std::fs::create_dir(d.path().join("remotes.tmp")).unwrap();
        let e = r
            .update(&a.id, &input("Box2", "box2"), Some("new"))
            .unwrap_err();
        assert!(!e.is_empty());
        assert_eq!(r.list()[0].name, "Box", "list unchanged");
        assert_eq!(mem.get(&a.id).as_deref(), Some("old"), "token unchanged");
    }

    #[test]
    fn claude_here_defaults_off_for_saved_remotes() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("remotes.json");
        std::fs::write(
            &path,
            r#"[{"id":"r1","name":"Box","sshHost":"box","daemonPort":7777}]"#,
        )
        .unwrap();
        let spawn: Spawn = Arc::new(|_| Ok(Box::new(Idle) as Box<dyn Proc>));
        let r = Remotes::load(path, Arc::new(Mem::default()), spawn, Arc::new(|_| true));
        assert!(!r.list()[0].claude_here);
        let mut edit = input("Box", "box");
        assert_eq!(edit.claude_here, None);
        edit.claude_here = Some(true);
        assert!(r.update("r1", &edit, None).unwrap().remote.claude_here);
        // A form that does not say keeps what was saved.
        edit.claude_here = None;
        assert!(r.update("r1", &edit, None).unwrap().remote.claude_here);
        edit.claude_here = Some(false);
        assert!(!r.update("r1", &edit, None).unwrap().remote.claude_here);
        assert!(!r.add(&input("New", "new"), "t").unwrap().claude_here);
        edit = input("Here", "here");
        edit.claude_here = Some(true);
        assert!(r.add(&edit, "t").unwrap().claude_here);
    }

    #[test]
    fn ssh_config_hosts_skips_patterns_and_saved_remotes() {
        let (d, _mem, r) = fx();
        r.add(&input("Mine", "saved"), "t").unwrap();
        let config = d.path().join("config");
        std::fs::write(d.path().join("extra"), "Host included\n").unwrap();
        std::fs::write(
            &config,
            "# Host commented\nHost *\n  User x\nHost a b # c\nhost=d\n  HOST \"e\"\n\
             Host !x y? z* saved a\nHostName not-a-host\nMatch host m\nInclude extra\n",
        )
        .unwrap();
        assert_eq!(r.ssh_config_hosts(&config), ["a", "b", "d", "e"]);
        assert!(r.ssh_config_hosts(&d.path().join("missing")).is_empty());
        assert!(r.ssh_config_hosts(d.path()).is_empty(), "not a file");
    }

    #[test]
    fn config_hosts_skips_patterns() {
        let d = tempfile::tempdir().unwrap();
        let config = d.path().join("config");
        std::fs::write(&config, "Host web *.x !y\n").unwrap();
        assert_eq!(config_hosts(&config), ["web"]);
    }

    #[test]
    fn a_tunnel_whose_ssh_exits_is_told_and_one_we_stop_is_not() {
        struct Dies(Arc<std::sync::atomic::AtomicBool>);
        impl Proc for Dies {
            fn exited(&mut self) -> bool {
                self.0.load(std::sync::atomic::Ordering::SeqCst)
            }
            fn kill(&mut self) {}
        }
        let d = tempfile::tempdir().unwrap();
        let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = gone.clone();
        let spawn: Spawn = Arc::new(move |_| Ok(Box::new(Dies(flag.clone())) as Box<dyn Proc>));
        let r = Remotes::load(
            d.path().join("remotes.json"),
            Arc::new(Mem::default()),
            spawn,
            Arc::new(|_| true),
        );
        let (tx, lost) = std::sync::mpsc::channel();
        r.on_lost(move |id| {
            let _ = tx.send(id.to_string());
        });
        let a = r.add(&input("Box", "box"), "t").unwrap();
        r.connect(&a.id).unwrap();
        r.disconnect(&a.id);
        assert!(lost.try_recv().is_err(), "a stop of ours is not a loss");
        r.connect(&a.id).unwrap();
        gone.store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(lost.recv_timeout(Duration::from_secs(60)).unwrap(), a.id);
    }
}
