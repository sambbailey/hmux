//! `ssh -N -L` without an `ssh`: iOS has none. Takes the same arguments as
//! the Mac's tunnel gives it, so `ssh_tunnel.rs` runs unchanged.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use russh::client::{self, Handle};
use russh::keys::known_hosts::{known_host_keys_path, learn_known_hosts_path};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{Channel, ChannelOpenFailure};
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

use hmux_remotes::remotes::{Connection, Remotes};
use hmux_remotes::ssh_tunnel::{Proc, Spawn};

/// The owner hears why within ten seconds.
const CONNECT_WITHIN: Duration = Duration::from_secs(8);

fn runtime() -> &'static Runtime {
    static RT: OnceLock<Runtime> = OnceLock::new();
    RT.get_or_init(|| Runtime::new().expect("a runtime"))
}

/// By host and hmux's port there: a Mac may run more than one hmux.
type Reasons = HashMap<(String, u16), String>;

pub struct Ssh {
    key: Arc<PrivateKey>,
    /// Hosts seen before, as OpenSSH writes them.
    known_hosts: PathBuf,
    port: u16,
    why: Mutex<Reasons>,
}

fn silent(host: &str) -> String {
    format!("{host} did not answer. Check that WireGuard is on and the machine is awake.")
}

/// Open the tunnel, or say why not as soon as SSH knows. After a failure
/// nothing goes on trying: the owner does, from the list.
pub fn connect(
    remotes: &Arc<Remotes>,
    ssh: &Ssh,
    id: &str,
    host: &str,
    port: u16,
) -> Result<Connection, String> {
    ssh.clear(host, port);
    let (tx, rx) = std::sync::mpsc::channel();
    let (all, wanted) = (remotes.clone(), id.to_string());
    std::thread::spawn(move || tx.send(all.connect(&wanted)));
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(c)) => return Ok(c),
            Ok(Err(e)) => {
                remotes.disconnect(id);
                return Err(ssh.why(host, port).unwrap_or(e));
            }
            Err(_) => {
                if let Some(why) = ssh.why(host, port) {
                    remotes.disconnect(id);
                    return Err(why);
                }
            }
        }
    }
}

/// What the tunnel's arguments ask for.
struct Forward {
    user: String,
    host: String,
    local: u16,
    remote: u16,
}

fn read(args: &[String]) -> Option<Forward> {
    let spec = &args[args.iter().position(|a| a == "-L")? + 1];
    let ports: Vec<&str> = spec.split(':').collect();
    let (user, host) = args.last()?.split_once('@')?;
    Some(Forward {
        user: user.into(),
        host: host.into(),
        local: ports.get(1)?.parse().ok()?,
        remote: ports.get(3)?.parse().ok()?,
    })
}

impl Ssh {
    pub fn new(key: PrivateKey, known_hosts: PathBuf, port: u16) -> Arc<Ssh> {
        Arc::new(Ssh {
            key: Arc::new(key),
            known_hosts,
            port,
            why: Mutex::default(),
        })
    }

    pub fn spawner(self: &Arc<Self>) -> Spawn {
        let ssh = self.clone();
        Arc::new(move |args| {
            let f = read(args)
                .ok_or_else(|| io::Error::other("the address needs a user: user@host"))?;
            let ssh = ssh.clone();
            let task = runtime().spawn(async move {
                let r = ssh.forward(&f).await;
                let why = r.err().unwrap_or("The connection was lost.".into());
                ssh.reasons().insert((f.host, f.remote), why);
            });
            Ok(Box::new(Task(task)) as Box<dyn Proc>)
        })
    }

    /// Why hmux on `port` of `host` could not be reached last time.
    pub fn why(&self, host: &str, port: u16) -> Option<String> {
        self.reasons().get(&(host.to_string(), port)).cloned()
    }

    /// Its key is learned anew next time.
    pub fn forget(&self, host: &str) -> Result<(), String> {
        let name = match self.port {
            22 => host.to_string(),
            p => format!("[{host}]:{p}"),
        };
        let Ok(text) = std::fs::read_to_string(&self.known_hosts) else {
            return Ok(());
        };
        let kept: String = text
            .lines()
            .filter(|l| l.split_whitespace().next() != Some(&name))
            .map(|l| format!("{l}\n"))
            .collect();
        std::fs::write(&self.known_hosts, kept).map_err(|e| e.to_string())
    }

    fn reasons(&self) -> MutexGuard<'_, Reasons> {
        self.why.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn clear(&self, host: &str, port: u16) {
        self.reasons().remove(&(host.to_string(), port));
    }

    async fn connect(&self, f: &Forward) -> Result<Handle<Host>, String> {
        let mut config = client::Config::default();
        config.keepalive_interval = Some(Duration::from_secs(10));
        config.keepalive_max = 2;
        config.nodelay = true;
        let config = Arc::new(config);
        let refused = Arc::new(Mutex::new(None));
        let host = Host {
            host: f.host.clone(),
            port: self.port,
            known: self.known_hosts.clone(),
            refused: refused.clone(),
        };
        let mut session = client::connect(config, (f.host.as_str(), self.port), host)
            .await
            .map_err(|e| {
                let refused = refused.lock().unwrap_or_else(|p| p.into_inner()).take();
                refused.unwrap_or_else(|| match &e {
                    russh::Error::IO(io) if io.kind() == io::ErrorKind::ConnectionRefused => {
                        format!("{} refused SSH. On a Mac, turn on Remote Login.", f.host)
                    }
                    russh::Error::IO(_) => silent(&f.host),
                    _ => format!("No SSH connection to {}: {e}.", f.host),
                })
            })?;
        let key = PrivateKeyWithHashAlg::new(self.key.clone(), None);
        let auth = session
            .authenticate_publickey(&f.user, key)
            .await
            .map_err(|e| e.to_string())?;
        if !auth.success() {
            return Err(format!(
                "{} did not accept this phone's key for {}. Add its line to ~/.ssh/authorized_keys there.",
                f.host, f.user
            ));
        }
        Ok(session)
    }

    /// Until the connection ends. The local port opens only once it is up.
    async fn forward(self: &Arc<Self>, f: &Forward) -> Result<(), String> {
        let session = tokio::time::timeout(CONNECT_WITHIN, async {
            let session = self.connect(f).await?;
            let ch = through(&session, &f.host, f.remote).await?;
            let _ = ch.close().await;
            Ok::<_, String>(session)
        })
        .await
        .map_err(|_| silent(&f.host))??;
        let local = TcpListener::bind(("127.0.0.1", f.local))
            .await
            .map_err(|e| e.to_string())?;
        let session = Arc::new(session);
        // Dropping the set ends what is still open.
        let mut open = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                c = local.accept() => {
                    let (c, _) = c.map_err(|e| e.to_string())?;
                    open.spawn(self.clone().pass(session.clone(), c, f.host.clone(), f.remote));
                }
                Some(_) = open.join_next() => {}
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
            if session.is_closed() {
                return Ok(());
            }
        }
    }

    async fn pass(
        self: Arc<Self>,
        session: Arc<Handle<Host>>,
        mut c: TcpStream,
        host: String,
        port: u16,
    ) {
        c.set_nodelay(true).ok();
        match through(&session, &host, port).await {
            Ok(ch) => {
                self.clear(&host, port);
                let _ = copy_bidirectional(&mut c, &mut ch.into_stream()).await;
            }
            Err(why) => {
                self.reasons().insert((host, port), why);
            }
        }
    }
}

/// A way through to hmux on the machine, or why there is none.
async fn through(
    session: &Handle<Host>,
    host: &str,
    port: u16,
) -> Result<Channel<client::Msg>, String> {
    session
        .channel_open_direct_tcpip("127.0.0.1", port.into(), "127.0.0.1", 0)
        .await
        .map_err(|e| match e {
            russh::Error::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited) => {
                format!("{host} does not let this phone reach port {port}. Copy this remote's line again and replace the old one in ~/.ssh/authorized_keys there.")
            }
            russh::Error::ChannelOpenFailure(_) => {
                format!("SSH works, but hmux did not answer on port {port} of {host}. Check that it is running.")
            }
            _ => "The connection was lost.".into(),
        })
}

/// The server's key: kept the first time, and the same ever after.
struct Host {
    host: String,
    port: u16,
    known: PathBuf,
    refused: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Host {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let why = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                // Any key already kept for it counts, whatever its type: russh's own
                // check takes a key of another type for a host never seen.
                match known_host_keys_path(&self.host, self.port, &self.known) {
                    Ok(kept) if kept.iter().any(|(_, k)| k == key) => return Ok(true),
                    Ok(kept) if kept.is_empty() => match learn_known_hosts_path(&self.host, self.port, key, &self.known) {
                        Ok(()) => return Ok(true),
                        Err(e) => format!("Could not keep {}'s key: {e}", self.host),
                    },
                    Ok(_) => format!("{}'s SSH key has changed, so it may not be your machine. If you set it up anew, remove it here and add it again.", self.host),
                    Err(e) => format!("Could not read the key kept for {}: {e}", self.host),
                }
            }
            _ => format!("{} sent a certificate, not a key", self.host),
        };
        *self.refused.lock().unwrap_or_else(|p| p.into_inner()) = Some(why);
        Ok(false)
    }
}

struct Task(JoinHandle<()>);

impl Proc for Task {
    fn exited(&mut self) -> bool {
        self.0.is_finished()
    }
    fn kill(&mut self) {
        self.0.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmux_remotes::ssh_tunnel::{tcp_probe, Status, Target, Tunnel};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    /// A real sshd of our own, on loopback, that lets one key in.
    struct Sshd {
        dir: tempfile::TempDir,
        port: u16,
        child: Child,
    }
    impl Drop for Sshd {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn keygen(path: &std::path::Path) {
        keygen_of("ed25519", path);
    }

    fn keygen_of(kind: &str, path: &std::path::Path) {
        let _ = std::fs::remove_file(path);
        let ok = Command::new("ssh-keygen")
            .args(["-q", "-t", kind, "-N", "", "-f"])
            .arg(path)
            .status()
            .unwrap();
        assert!(ok.success());
    }

    fn start(dir: &std::path::Path, port: u16) -> Child {
        let conf = dir.join("sshd_config");
        let d = dir.display();
        std::fs::write(&conf, format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nAuthorizedKeysFile {d}/authorized\nStrictModes no\nUsePAM no\nPidFile none\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n"
        )).unwrap();
        let child = Command::new("/usr/sbin/sshd")
            .args(["-D", "-f"])
            .arg(&conf)
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < end, "sshd did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        child
    }

    fn sshd(allowed: &PrivateKey) -> Sshd {
        let dir = tempfile::tempdir().unwrap();
        keygen(&dir.path().join("host"));
        std::fs::write(
            dir.path().join("authorized"),
            allowed.public_key().to_openssh().unwrap(),
        )
        .unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let child = start(dir.path(), port);
        Sshd { dir, port, child }
    }

    fn echo() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                std::thread::spawn(move || {
                    let mut out = s.try_clone().unwrap();
                    let _ = std::io::copy(&mut s, &mut out);
                });
            }
        });
        port
    }

    fn open(ssh: &Arc<Ssh>, daemon_port: u16) -> Tunnel {
        let t = Target {
            host: "127.0.0.1".into(),
            user: Some(std::env::var("USER").unwrap()),
            daemon_port,
        };
        Tunnel::open(
            &t,
            ssh.spawner(),
            tcp_probe(),
            Duration::from_millis(200),
            Duration::from_millis(20),
        )
        .unwrap()
    }

    fn last(ssh: &Ssh) -> Option<String> {
        ssh.why.lock().unwrap().values().next().cloned()
    }

    fn until(within: u64, what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(within);
        while !f() {
            assert!(Instant::now() < end, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn says_back(port: u16, n: usize) {
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let sent: Vec<u8> = (0..n).map(|i| (i % 251) as u8).collect();
        let (mut w, copy) = (c.try_clone().unwrap(), sent.clone());
        let t = std::thread::spawn(move || w.write_all(&copy).unwrap());
        let mut got = vec![0; n];
        c.read_exact(&mut got).unwrap();
        t.join().unwrap();
        assert!(got == sent);
    }

    fn known(d: &Sshd) -> PathBuf {
        d.dir.path().join("known")
    }

    #[test]
    fn forwards_several_connections_at_once() {
        let key = crate::keys::generate();
        let d = sshd(&key);
        let t = open(&Ssh::new(key, known(&d), d.port), echo());
        until(10, "up", || t.status() == Status::Up);
        let port = t.local_port;
        let many: Vec<_> = (0..4)
            .map(|_| std::thread::spawn(move || says_back(port, 3_000_000)))
            .collect();
        for m in many {
            m.join().unwrap();
        }
    }

    #[test]
    fn stopping_frees_the_port() {
        let key = crate::keys::generate();
        let d = sshd(&key);
        let t = open(&Ssh::new(key, known(&d), d.port), echo());
        until(10, "up", || t.status() == Status::Up);
        let port = t.local_port;
        drop(t);
        until(5, "port free", || {
            TcpStream::connect(("127.0.0.1", port)).is_err()
        });
    }

    #[test]
    fn a_key_that_is_not_allowed_says_so() {
        let d = sshd(&crate::keys::generate());
        let ssh = Ssh::new(crate::keys::generate(), known(&d), d.port);
        let t = open(&ssh, echo());
        until(10, "a reason", || last(&ssh).is_some());
        assert!(last(&ssh).unwrap().contains("key"), "{:?}", last(&ssh));
        assert_ne!(t.status(), Status::Up);
    }

    /// A server that is set up anew, with a key of `kind`.
    fn refuses_new_key(kind: &str) {
        let key = crate::keys::generate();
        let mut d = sshd(&key);
        let ssh = Ssh::new(key, known(&d), d.port);
        let t = open(&ssh, echo());
        until(10, "up", || t.status() == Status::Up);
        drop(t);
        let _ = d.child.kill();
        let _ = d.child.wait();
        keygen_of(kind, &d.dir.path().join("host"));
        d.child = start(d.dir.path(), d.port);
        let t = open(&ssh, echo());
        until(10, "a reason", || last(&ssh).is_some());
        assert!(last(&ssh).unwrap().contains("changed"), "{:?}", last(&ssh));
        assert_ne!(t.status(), Status::Up);
    }

    #[test]
    fn another_host_key_is_refused() {
        refuses_new_key("ed25519");
    }

    #[test]
    fn a_host_key_of_another_type_is_refused() {
        refuses_new_key("rsa");
    }

    #[test]
    fn comes_back_when_the_server_does() {
        let key = crate::keys::generate();
        let mut d = sshd(&key);
        let t = open(&Ssh::new(key, known(&d), d.port), echo());
        until(10, "up", || t.status() == Status::Up);
        // The session is a child of the listener's: end the whole family.
        let _ = Command::new("pkill")
            .args(["-P", &d.child.id().to_string()])
            .status();
        let _ = d.child.kill();
        let _ = d.child.wait();
        until(10, "down", || t.status() != Status::Up);
        d.child = start(d.dir.path(), d.port);
        until(10, "up again", || t.status() == Status::Up);
        says_back(t.local_port, 1000);
    }

    struct Tokens;
    impl hmux_remotes::remotes::SecretStore for Tokens {
        fn get(&self, _: &str) -> Option<String> {
            Some("tok".into())
        }
        fn set(&self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn delete(&self, _: &str) {}
    }

    /// Connects as the app does; the error and how long it took.
    fn failure(ssh: &Arc<Ssh>, host: &str) -> (String, Duration) {
        failure_at(ssh, host, "me", 1)
    }

    fn failure_at(ssh: &Arc<Ssh>, host: &str, user: &str, port: u16) -> (String, Duration) {
        let dir = tempfile::tempdir().unwrap();
        let remotes = Arc::new(Remotes::load(
            dir.path().join("remotes.json"),
            Arc::new(Tokens),
            ssh.spawner(),
            tcp_probe(),
        ));
        let input = hmux_remotes::remotes::RemoteInput {
            name: "x".into(),
            ssh_host: host.into(),
            ssh_user: Some(user.into()),
            daemon_port: port,
            claude_here: None,
        };
        let id = remotes.add(&input, "tok").unwrap().id;
        let start = Instant::now();
        let e = connect(&remotes, ssh, &id, host, port).unwrap_err();
        assert_eq!(remotes.status(&id), None, "it does not go on trying");
        (e, start.elapsed())
    }

    #[test]
    fn a_refused_connection_says_ssh_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let ssh = Ssh::new(crate::keys::generate(), dir.path().join("known"), port);
        let (e, took) = failure(&ssh, "127.0.0.1");
        assert_eq!(e, "127.0.0.1 refused SSH. On a Mac, turn on Remote Login.");
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    fn closed_port() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    }

    #[test]
    fn says_when_ssh_works_and_hmux_does_not() {
        let key = crate::keys::generate();
        let d = sshd(&key);
        let ssh = Ssh::new(key, known(&d), d.port);
        let port = closed_port();
        let user = std::env::var("USER").unwrap();
        let (e, _) = failure_at(&ssh, "127.0.0.1", &user, port);
        assert_eq!(
            e,
            format!("SSH works, but hmux did not answer on port {port} of 127.0.0.1. Check that it is running.")
        );
    }

    #[test]
    fn says_when_the_keys_line_is_for_another_port() {
        let key = crate::keys::generate();
        let d = sshd(&key);
        let line = std::fs::read_to_string(d.dir.path().join("authorized")).unwrap();
        std::fs::write(
            d.dir.path().join("authorized"),
            format!("restrict,port-forwarding,permitopen=\"127.0.0.1:1\" {line}"),
        )
        .unwrap();
        let ssh = Ssh::new(key, known(&d), d.port);
        let port = echo();
        let user = std::env::var("USER").unwrap();
        let (e, _) = failure_at(&ssh, "127.0.0.1", &user, port);
        assert!(e.contains("does not let this phone reach port"), "{e}");
        assert!(e.contains(&port.to_string()), "{e}");
    }

    /// hmux ends while the tunnel stays up, then comes back.
    #[test]
    fn knows_why_a_tunnel_that_is_up_leads_nowhere() {
        let key = crate::keys::generate();
        let d = sshd(&key);
        let ssh = Ssh::new(key, known(&d), d.port);
        let hmux = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = hmux.local_addr().unwrap().port();
        let t = open(&ssh, port);
        until(10, "up", || t.status() == Status::Up);
        assert_eq!(ssh.why("127.0.0.1", port), None);
        drop(hmux);
        until(5, "a reason", || {
            let _ = TcpStream::connect(("127.0.0.1", t.local_port));
            ssh.why("127.0.0.1", port).is_some()
        });
        assert_eq!(
            ssh.why("127.0.0.1", port + 1),
            None,
            "another hmux on that machine"
        );
        let _hmux = TcpListener::bind(("127.0.0.1", port)).unwrap();
        until(5, "no reason", || {
            let _ = TcpStream::connect(("127.0.0.1", t.local_port));
            ssh.why("127.0.0.1", port).is_none()
        });
    }

    #[test]
    fn a_silent_host_says_so_within_ten_seconds() {
        // Takes the connection and never says a word.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let ssh = Ssh::new(
            crate::keys::generate(),
            dir.path().join("known"),
            l.local_addr().unwrap().port(),
        );
        let (e, took) = failure(&ssh, "127.0.0.1");
        assert_eq!(
            e,
            "127.0.0.1 did not answer. Check that WireGuard is on and the machine is awake."
        );
        assert!(took < Duration::from_secs(10), "{took:?}");
    }

    #[test]
    fn a_forgotten_host_may_have_a_new_key() {
        let key = crate::keys::generate();
        let mut d = sshd(&key);
        let ssh = Ssh::new(key, known(&d), d.port);
        let t = open(&ssh, echo());
        until(10, "up", || t.status() == Status::Up);
        drop(t);
        let _ = d.child.kill();
        let _ = d.child.wait();
        keygen(&d.dir.path().join("host"));
        d.child = start(d.dir.path(), d.port);
        std::fs::write(
            known(&d),
            std::fs::read_to_string(known(&d)).unwrap() + "other ssh-ed25519 AAAA\n",
        )
        .unwrap();
        ssh.forget("127.0.0.1").unwrap();
        assert_eq!(
            std::fs::read_to_string(known(&d)).unwrap().trim(),
            "other ssh-ed25519 AAAA"
        );
        let t = open(&ssh, echo());
        until(10, "up with the new key", || t.status() == Status::Up);
    }
}
