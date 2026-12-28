//! Remotes: servers running `hmux-daemon`, reached through an SSH tunnel.
//! The list lives in `remotes.json`; each token lives in the OS keychain,
//! never in that file.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ssh_tunnel::{self, Probe, Spawn, Status, Target, Tunnel};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub id: String,
    pub name: String,
    pub ssh_host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_user: Option<String>,
    pub daemon_port: u16,
}

impl Remote {
    fn target(&self) -> Target {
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
        };
        list.push(r.clone());
        if let Err(e) = self.save(&list) {
            list.pop();
            self.secrets.delete(&r.id);
            return Err(e);
        }
        Ok(r)
    }

    /// Edit a remote; a new `token` replaces the stored one. An open tunnel
    /// is dropped so the next connect uses the new address. Nothing changes
    /// unless the file was saved.
    pub fn update(
        &self,
        id: &str,
        input: &RemoteInput,
        token: Option<&str>,
    ) -> Result<Remote, String> {
        let i = check(input)?;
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
        };
        let mut next = list.clone();
        next[at] = updated.clone();
        self.save(&next)?;
        if let Some(t) = token.map(str::trim).filter(|t| !t.is_empty()) {
            if let Err(e) = self.secrets.set(id, t) {
                // Put the file back as it was: the edit did not happen.
                let _ = self.save(&list);
                return Err(e);
            }
        }
        *list = next;
        drop(list);
        lock(&self.tunnels).remove(id);
        Ok(updated)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut list = lock(&self.list);
        let before = list.len();
        list.retain(|r| r.id != id);
        if list.len() == before {
            return Err("no such remote".into());
        }
        self.save(&list)?;
        drop(list);
        lock(&self.tunnels).remove(id);
        self.secrets.delete(id);
        Ok(())
    }

    /// Bring the tunnel up (once) and return what the UI needs to connect.
    pub fn connect(&self, id: &str) -> Result<Connection, String> {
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
        if !tunnels.contains_key(id) {
            let t = Tunnel::open(
                &remote.target(),
                self.spawn.clone(),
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
        while self.status(id) != Some(Status::Up) {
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
        lock(&self.tunnels).clear();
    }

    pub fn disconnect(&self, id: &str) {
        lock(&self.tunnels).remove(id);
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
            .unwrap();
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
}
