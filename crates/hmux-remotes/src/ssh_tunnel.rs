//! An `ssh -L` tunnel to a remote's daemon. The daemon listens on its own
//! loopback only; this forwards a free local port from [`TUNNEL_PORTS`] to it.

use std::collections::BTreeSet;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Hostname, IP or an `~/.ssh/config` alias.
    pub host: String,
    pub user: Option<String>,
    pub daemon_port: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// ssh is (re)starting.
    Connecting,
    Up,
    /// ssh exited; the next attempt is pending.
    Down,
    Stopped,
}

fn name_ok(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Host and user become one ssh argument, so keep them to plain names: no
/// leading `-` (an option), no `@`, spaces, quotes or shell characters.
pub fn validate_destination(host: &str, user: Option<&str>) -> Result<(), String> {
    if !name_ok(host, 253) {
        return Err(format!("not a valid ssh host: {host:?}"));
    }
    if let Some(u) = user {
        if !name_ok(u, 64) {
            return Err(format!("not a valid ssh user: {u:?}"));
        }
    }
    Ok(())
}

/// [`validate_destination`], and a port to go to there.
pub fn validate(t: &Target) -> Result<(), String> {
    validate_destination(&t.host, t.user.as_deref())?;
    if t.daemon_port == 0 {
        return Err("daemon port must be 1-65535".into());
    }
    Ok(())
}

/// macOS: take a passphrase-protected key's passphrase from the Keychain (no
/// prompt), including after a reboot. Other systems ignore these.
pub const KEYCHAIN: [&str; 6] = [
    "-o",
    "IgnoreUnknown=UseKeychain",
    "-o",
    "UseKeychain=yes",
    "-o",
    "AddKeysToAgent=yes",
];

/// The one argument naming where ssh goes; `t` must have passed [`validate`].
fn destination(t: &Target) -> String {
    match &t.user {
        Some(u) => format!("{u}@{}", t.host),
        None => t.host.clone(),
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// The ssh arguments (never through a shell) forwarding `local_port` to the
/// daemon. `BatchMode` makes a missing key fail instead of prompting; on macOS
/// `UseKeychain` supplies a protected key's passphrase so it never needs to.
pub fn argv(t: &Target, local_port: u16) -> Vec<String> {
    let mut v = strings(&[
        "-N",
        "-T",
        "-o",
        "ExitOnForwardFailure=yes",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "-o",
        "BatchMode=yes",
    ]);
    v.extend(strings(&KEYCHAIN));
    v.push("-L".into());
    v.push(format!(
        "127.0.0.1:{local_port}:127.0.0.1:{}",
        t.daemon_port
    ));
    v.push("--".into());
    v.push(destination(t));
    v
}

/// The ssh arguments running `command` in the remote's shell, its stdio ours.
/// The remote gets nothing else of this Mac: no agent, display or forwarded
/// port, whatever `~/.ssh/config` says. A connection of its own, so that
/// losing it is noticed.
pub fn run_argv(t: &Target, command: &str) -> Vec<String> {
    let mut v = strings(&[
        "-T",
        "-a",
        "-x",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "ControlPath=none",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=3",
    ]);
    v.extend(strings(&KEYCHAIN));
    v.push("--".into());
    v.push(destination(t));
    v.push(command.to_string());
    v
}

/// A running ssh, as far as the supervisor needs.
pub trait Proc: Send {
    /// `true` once the process has exited.
    fn exited(&mut self) -> bool;
    fn kill(&mut self);
}

impl Proc for Child {
    fn exited(&mut self) -> bool {
        !matches!(self.try_wait(), Ok(None))
    }
    fn kill(&mut self) {
        let _ = Child::kill(self);
        let _ = self.wait();
    }
}

pub type Spawn = Arc<dyn Fn(&[String]) -> io::Result<Box<dyn Proc>> + Send + Sync>;

/// Whether something accepts connections on this local port.
pub type Probe = Arc<dyn Fn(u16) -> bool + Send + Sync>;

/// The real check: a TCP connect to the forwarded port.
pub fn tcp_probe() -> Probe {
    Arc::new(|port| {
        std::net::TcpStream::connect_timeout(
            &(Ipv4Addr::LOCALHOST, port).into(),
            Duration::from_millis(300),
        )
        .is_ok()
    })
}

/// The real `ssh`.
pub fn ssh_spawn() -> Spawn {
    Arc::new(|args| {
        let child = Command::new("ssh")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Box::new(child) as Box<dyn Proc>)
    })
}

/// The only local ports a tunnel uses. The webview's CSP (`connect-src` in
/// tauri.conf.json and its dev and QA overlays) allows WebSockets to exactly
/// these, so the page cannot reach any other local service; a test keeps the
/// two in step. One port per connected remote, so this is also the limit on
/// remotes connected at once.
pub const TUNNEL_PORTS: std::ops::RangeInclusive<u16> = 47610..=47625;

/// Ports held by this process's tunnels. A port is not bound until ssh
/// starts, so without this two tunnels opened together would pick the same one.
static LEASED: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());

/// A port from [`TUNNEL_PORTS`], held until dropped.
#[derive(Debug)]
struct Lease(u16);

impl Drop for Lease {
    fn drop(&mut self) {
        LEASED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

/// The first pool port no tunnel of ours holds and nothing else listens on.
fn lease_port() -> io::Result<Lease> {
    let mut held = LEASED.lock().unwrap_or_else(|e| e.into_inner());
    for port in TUNNEL_PORTS {
        if !held.contains(&port) && TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            held.insert(port);
            return Ok(Lease(port));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        format!(
            "all local tunnel ports ({}-{}) are in use; disconnect a remote first",
            TUNNEL_PORTS.start(),
            TUNNEL_PORTS.end()
        ),
    ))
}

pub struct Tunnel {
    pub local_port: u16,
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// Declared last: released after `Drop` has stopped ssh.
    _lease: Lease,
}

impl Tunnel {
    /// Start the tunnel and keep it up: when ssh exits it is started again
    /// after `retry`. `poll` is how often the supervisor looks at the process.
    pub fn open(
        t: &Target,
        spawn: Spawn,
        probe: Probe,
        retry: Duration,
        poll: Duration,
    ) -> Result<Tunnel, String> {
        validate(t)?;
        let lease = lease_port().map_err(|e| format!("no free port: {e}"))?;
        let local_port = lease.0;
        let args = argv(t, local_port);
        let status = Arc::new(Mutex::new(Status::Connecting));
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp) = (status.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("hmux-ssh-tunnel".into())
            .spawn(move || supervise(&args, &spawn, &probe, local_port, retry, poll, &st, &sp))
            .map_err(|e| e.to_string())?;
        Ok(Tunnel {
            local_port,
            status,
            stop,
            thread: Some(thread),
            _lease: lease,
        })
    }

    pub fn status(&self) -> Status {
        *self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.stop();
    }
}

fn set(status: &Mutex<Status>, s: Status) {
    *status.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

/// Sleep up to `d`, waking early when `stop` is set.
fn nap(d: Duration, stop: &AtomicBool) {
    let step = Duration::from_millis(5);
    let mut left = d;
    while !left.is_zero() && !stop.load(Ordering::SeqCst) {
        let n = left.min(step);
        std::thread::sleep(n);
        left -= n;
    }
}

#[allow(clippy::too_many_arguments)]
fn supervise(
    args: &[String],
    spawn: &Spawn,
    probe: &Probe,
    port: u16,
    retry: Duration,
    poll: Duration,
    status: &Mutex<Status>,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::SeqCst) {
        set(status, Status::Connecting);
        if let Ok(mut p) = spawn(args) {
            // `Up` only once our ssh is alive and something answers on the
            // port. ssh exits at once when it cannot bind (ExitOnForwardFailure),
            // so a live ssh plus an answering port means the forward is ours,
            // not another local process squatting on it.
            while !stop.load(Ordering::SeqCst) && !p.exited() {
                // Read by itself, so that the lock is plainly free for the rest:
                // `exited` can take other locks, whose holders may want this one.
                let up = *status.lock().unwrap_or_else(|e| e.into_inner()) == Status::Up;
                if !up && probe(port) && !p.exited() {
                    set(status, Status::Up);
                }
                nap(poll, stop);
            }
            p.kill();
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        set(status, Status::Down);
        nap(retry, stop);
    }
    set(status, Status::Stopped);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn t(host: &str, user: Option<&str>) -> Target {
        Target {
            host: host.into(),
            user: user.map(String::from),
            daemon_port: 7777,
        }
    }

    #[test]
    fn argv_forwards_loopback_to_loopback_without_a_shell() {
        let a = argv(&t("box.example.com", Some("sam")), 51000);
        assert_eq!(
            a,
            [
                "-N",
                "-T",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
                "-o",
                "BatchMode=yes",
                "-o",
                "IgnoreUnknown=UseKeychain",
                "-o",
                "UseKeychain=yes",
                "-o",
                "AddKeysToAgent=yes",
                "-L",
                "127.0.0.1:51000:127.0.0.1:7777",
                "--",
                "sam@box.example.com",
            ]
        );
    }

    #[test]
    fn hosts_and_users_that_could_be_options_or_shell_are_refused() {
        for bad in [
            "",
            "-oProxyCommand=x",
            "a b",
            "a;b",
            "a@b",
            "a'b",
            "$(x)",
            "a/b",
        ] {
            assert!(validate(&t(bad, None)).is_err(), "host {bad:?}");
            assert!(validate(&t("ok", Some(bad))).is_err(), "user {bad:?}");
        }
        for good in ["box", "box.example.com", "10.0.0.5", "my-box_1"] {
            assert!(validate(&t(good, Some("sam"))).is_ok(), "{good}");
        }
        let mut z = t("box", None);
        z.daemon_port = 0;
        assert!(validate(&z).is_err());
    }

    struct Fake {
        gone: Arc<AtomicBool>,
        killed: Arc<AtomicUsize>,
    }
    impl Proc for Fake {
        fn exited(&mut self) -> bool {
            self.gone.load(Ordering::SeqCst)
        }
        fn kill(&mut self) {
            self.killed.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn yes() -> Probe {
        Arc::new(|_| true)
    }

    fn wait_for(f: impl Fn() -> bool) {
        // Waits for what must happen are long: they are there to catch a hang, not load.
        let end = std::time::Instant::now() + Duration::from_secs(60);
        while !f() {
            assert!(std::time::Instant::now() < end, "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn the_tunnel_restarts_ssh_when_it_exits_and_stops_cleanly() {
        let spawned = Arc::new(AtomicUsize::new(0));
        let killed = Arc::new(AtomicUsize::new(0));
        let gone = Arc::new(AtomicBool::new(false));
        let seen_args = Arc::new(Mutex::new(Vec::<String>::new()));
        let spawn: Spawn = {
            let (spawned, killed, gone, seen) = (
                spawned.clone(),
                killed.clone(),
                gone.clone(),
                seen_args.clone(),
            );
            Arc::new(move |args: &[String]| {
                spawned.fetch_add(1, Ordering::SeqCst);
                *seen.lock().unwrap() = args.to_vec();
                gone.store(false, Ordering::SeqCst);
                Ok(Box::new(Fake {
                    gone: gone.clone(),
                    killed: killed.clone(),
                }) as Box<dyn Proc>)
            })
        };
        let mut tun = Tunnel::open(
            &t("box", None),
            spawn,
            yes(),
            Duration::from_millis(1),
            Duration::from_millis(1),
        )
        .unwrap();
        wait_for(|| spawned.load(Ordering::SeqCst) == 1 && tun.status() == Status::Up);
        assert!(seen_args
            .lock()
            .unwrap()
            .contains(&format!("127.0.0.1:{}:127.0.0.1:7777", tun.local_port)));
        gone.store(true, Ordering::SeqCst); // ssh dies
        wait_for(|| spawned.load(Ordering::SeqCst) >= 2);
        wait_for(|| tun.status() == Status::Up);
        tun.stop();
        assert_eq!(tun.status(), Status::Stopped);
        assert!(killed.load(Ordering::SeqCst) >= 2, "each ssh is reaped");
    }

    #[test]
    fn a_failing_spawn_keeps_retrying_and_open_refuses_a_bad_host() {
        let tries = Arc::new(AtomicUsize::new(0));
        let spawn: Spawn = {
            let tries = tries.clone();
            Arc::new(move |_| {
                tries.fetch_add(1, Ordering::SeqCst);
                Err(io::Error::other("no ssh"))
            })
        };
        let mut tun = Tunnel::open(
            &t("box", None),
            spawn.clone(),
            yes(),
            Duration::from_millis(1),
            Duration::from_millis(1),
        )
        .unwrap();
        wait_for(|| tries.load(Ordering::SeqCst) >= 3);
        tun.stop();
        assert!(Tunnel::open(
            &t("-oX=y", None),
            spawn,
            yes(),
            Duration::from_millis(1),
            Duration::from_millis(1)
        )
        .is_err());
    }

    #[test]
    fn the_tunnel_is_not_up_until_ssh_is_alive_and_the_port_answers() {
        let answering = Arc::new(AtomicBool::new(false));
        let spawn: Spawn = Arc::new(|_| {
            Ok(Box::new(Fake {
                gone: Arc::new(AtomicBool::new(false)),
                killed: Arc::new(AtomicUsize::new(0)),
            }) as Box<dyn Proc>)
        });
        let probe: Probe = {
            let a = answering.clone();
            Arc::new(move |_| a.load(Ordering::SeqCst))
        };
        let mut tun = Tunnel::open(
            &t("box", None),
            spawn,
            probe,
            Duration::from_millis(1),
            Duration::from_millis(1),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(
            tun.status(),
            Status::Connecting,
            "ssh alive but nothing on the port"
        );
        answering.store(true, Ordering::SeqCst);
        wait_for(|| tun.status() == Status::Up);
        tun.stop();
    }

    #[test]
    fn a_port_that_answers_while_ssh_is_already_dead_is_not_up() {
        // Another process squatting on the port: ssh could not bind and exited.
        let spawn: Spawn = Arc::new(|_| {
            Ok(Box::new(Fake {
                gone: Arc::new(AtomicBool::new(true)),
                killed: Arc::new(AtomicUsize::new(0)),
            }) as Box<dyn Proc>)
        });
        let mut tun = Tunnel::open(
            &t("box", None),
            spawn,
            yes(),
            Duration::from_millis(1),
            Duration::from_millis(1),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(80));
        assert_ne!(tun.status(), Status::Up);
        tun.stop();
    }

    #[test]
    fn leases_are_different_pool_ports_held_until_dropped() {
        let a = lease_port().unwrap();
        let b = lease_port().unwrap();
        assert_ne!(a.0, b.0);
        assert!(TUNNEL_PORTS.contains(&a.0) && TUNNEL_PORTS.contains(&b.0));
        // Other tests lease ports at the same time, so a freed port may be
        // taken again at once: only the still-held one can be checked.
        drop(a);
        assert!(LEASED.lock().unwrap().contains(&b.0));
    }

    /// `exited` can end up waiting for someone who wants the status.
    #[test]
    fn the_status_is_free_while_a_tunnel_is_checked() {
        /// Only the supervisor may lock the status while it runs: the checks
        /// would also catch this test holding it. They count the looks once up.
        struct Asks(Arc<Mutex<Status>>, Arc<AtomicUsize>);
        impl Proc for Asks {
            fn exited(&mut self) -> bool {
                let now = self.0.try_lock().map(|s| *s);
                assert!(now.is_ok(), "locked while asking the process");
                if matches!(now, Ok(Status::Up)) {
                    self.1.fetch_add(1, Ordering::SeqCst);
                }
                false
            }
            fn kill(&mut self) {}
        }
        let status = Arc::new(Mutex::new(Status::Connecting));
        let looks = Arc::new(AtomicUsize::new(0));
        let (at_spawn, at_probe, seen) = (status.clone(), status.clone(), looks.clone());
        let spawn: Spawn =
            Arc::new(move |_| Ok(Box::new(Asks(at_spawn.clone(), seen.clone())) as Box<dyn Proc>));
        let probe: Probe = Arc::new(move |_| {
            assert!(at_probe.try_lock().is_ok(), "locked while probing");
            true
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp) = (status.clone(), stop.clone());
        let ms = Duration::from_millis;
        let t =
            std::thread::spawn(move || supervise(&[], &spawn, &probe, 1, ms(5), ms(5), &st, &sp));
        // Waits for what must happen are long: they are there to catch a hang, not load.
        let end = std::time::Instant::now() + Duration::from_secs(60);
        // Up, and looked at again since.
        while looks.load(Ordering::SeqCst) < 2 && !t.is_finished() {
            assert!(std::time::Instant::now() < end, "never up");
            std::thread::sleep(ms(5));
        }
        stop.store(true, Ordering::SeqCst);
        t.join().unwrap();
        assert_eq!(*status.lock().unwrap(), Status::Stopped);
    }
}
