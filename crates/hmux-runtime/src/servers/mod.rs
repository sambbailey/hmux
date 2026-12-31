//! Saved servers: machines reached with plain ssh, on which nothing of hmux
//! runs. A connection to each is kept open, so a terminal there opens at the
//! prompt. The connections outlive hmux, as terminals do, and are found again
//! by their control sockets in `<data dir>/ssh/`.

pub mod keeper;
pub mod list;
pub mod ssh;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::app_state::{lock, now_ms};
use crate::eventlog;

use keeper::{next, Input, Link};
pub use keeper::{run_ssh, RunSsh, State, Timing};
use list::List;
pub use list::{Server, ServerInput, StayConnected};

/// No payload; the list or a state changed.
pub const EVENT: &str = "servers-changed";

/// The ssh of the terminals, and the one the keeper runs.
#[derive(Clone)]
pub struct Ssh {
    pub program: String,
    pub run: RunSsh,
}

struct Entry {
    link: Link,
    /// Look now.
    kick: bool,
    soon_until: u64,
    hold_until: u64,
    /// Ends the ssh call running now; replaced along with `gen`.
    cancel: Arc<AtomicBool>,
    /// What a look found counts only while this is unchanged.
    gen: u64,
    /// Held while the server's thread runs ssh.
    busy: Arc<Mutex<()>>,
}

impl Entry {
    /// Give up what its thread does now, and what comes of it.
    fn interrupt(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        self.cancel = Arc::default();
        self.gen += 1;
        self.kick = true;
    }
}

#[derive(Default)]
struct Inner {
    entries: HashMap<String, Entry>,
    /// Everything was stopped: no connection is made.
    paused: bool,
}

/// What the threads share. `inner` is taken after the list's lock, and no lock
/// of the rest of hmux is taken under it.
pub(crate) struct Shared {
    list: List,
    /// The control sockets.
    dir: PathBuf,
    run: RunSsh,
    timing: Timing,
    inner: Mutex<Inner>,
    wake: Condvar,
    ended: AtomicBool,
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    fn over(&self) -> bool {
        self.ended.load(Ordering::SeqCst)
    }

    /// What a look at `id` needs; None while it must not look.
    fn ticket(&self, id: &str) -> Option<(u64, Arc<AtomicBool>, Arc<Mutex<()>>)> {
        let inner = lock(&self.inner);
        let e = inner
            .entries
            .get(id)
            .filter(|_| !inner.paused && !self.over())?;
        Some((e.gen, e.cancel.clone(), e.busy.clone()))
    }

    /// Take `input` in and tell of a change. None: the server is gone, or was
    /// changed since `gen`.
    fn step(&self, id: &str, gen: Option<u64>, input: Input) -> Option<Link> {
        let (link, news) = {
            let mut inner = lock(&self.inner);
            let e = inner.entries.get_mut(id)?;
            if gen.is_some_and(|g| g != e.gen) {
                return None;
            }
            let link = next(e.link.clone(), input, now_ms(), &self.timing);
            let news = link.state != e.link.state;
            e.link = link.clone();
            (link, news)
        };
        if news {
            (self.changed)();
        }
        Some(link)
    }
}

pub struct Servers {
    shared: Arc<Shared>,
    /// What the terminals run.
    program: String,
}

impl Servers {
    /// Load the list and connect to the servers that are to stay connected.
    /// `paused`: only after [`Servers::resume`]. `changed` runs on any thread,
    /// with no lock of this held.
    pub fn start(
        data_dir: &Path,
        ssh: Ssh,
        timing: Timing,
        paused: bool,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Servers {
        let dir = data_dir.join("ssh");
        if let Err(e) = make_private(&dir) {
            eventlog::log(format!("{} not made: {e}", dir.display()));
        }
        let shared = Arc::new(Shared {
            list: List::load(data_dir.join("servers.json")),
            dir,
            run: ssh.run,
            timing,
            inner: Mutex::new(Inner {
                paused,
                ..Inner::default()
            }),
            wake: Condvar::new(),
            ended: AtomicBool::new(false),
            changed: Box::new(changed),
        });
        let servers = Servers {
            shared,
            program: ssh.program,
        };
        servers.end_strays();
        for s in servers.shared.list.all() {
            servers.watch(&s);
        }
        servers
    }

    /// The real ssh, for hmux's data folder.
    pub fn real_ssh(data_dir: &Path) -> Ssh {
        Ssh {
            program: "ssh".into(),
            run: run_ssh("ssh".into(), data_dir.join("ssh")),
        }
    }

    /// End the masters no saved server has: hmux ended before it could, or the
    /// list was edited by hand.
    fn end_strays(&self) {
        let shared = self.shared.clone();
        let own = |s: &Server| ssh::socket_path(&shared.dir, s).ok();
        let known: Vec<PathBuf> = shared.list.all().iter().filter_map(own).collect();
        let found = std::fs::read_dir(&shared.dir).into_iter().flatten();
        let strays: Vec<PathBuf> = found
            .filter_map(|f| f.ok().map(|f| f.path()))
            // With a dot: what an ssh wrote, or a socket still being made.
            .filter(|p| p.extension().is_none() && !known.contains(p))
            .collect();
        if strays.is_empty() {
            return;
        }
        std::thread::spawn(move || {
            for socket in strays {
                let args = ssh::control_argv("stray", &socket, "exit");
                let _ = (shared.run)(&args, &AtomicBool::new(false));
                let _ = std::fs::remove_file(&socket);
                eventlog::log("connection to a server that is not saved ended");
            }
        });
    }

    fn watch(&self, s: &Server) {
        let link = Link::new(
            s.stay_connected == StayConnected::Always,
            &self.shared.timing,
        );
        let entry = Entry {
            link,
            kick: false,
            soon_until: 0,
            hold_until: 0,
            cancel: Arc::default(),
            gen: 0,
            busy: Arc::default(),
        };
        lock(&self.shared.inner).entries.insert(s.id.clone(), entry);
        let (shared, id) = (self.shared.clone(), s.id.clone());
        let spawned = std::thread::Builder::new()
            .name(format!("hmux-server-{id}"))
            .spawn(move || shared.keep(id));
        if let Err(e) = spawned {
            eventlog::log(format!("server {} not watched: {e}", s.id));
        }
    }

    pub fn list(&self) -> &List {
        &self.shared.list
    }

    pub fn state(&self, id: &str) -> State {
        let inner = lock(&self.shared.inner);
        let state = inner.entries.get(id).map(|e| e.link.state.clone());
        state.unwrap_or(State::Idle)
    }

    pub fn add(&self, i: ServerInput) -> Result<Server, String> {
        let s = self.shared.list.add(i)?;
        self.watch(&s);
        (self.shared.changed)();
        Ok(s)
    }

    /// Second value: it is reached another way now, and its connection ended.
    pub fn edit(&self, id: &str, i: ServerInput) -> Result<(Server, bool), String> {
        let before = self.shared.list.get(id);
        let (s, moved) = self.shared.list.edit(id, i)?;
        let always = s.stay_connected == StayConnected::Always;
        if moved {
            let link = Link::new(always, &self.shared.timing);
            self.disconnect(&before.unwrap_or_else(|| s.clone()), Some(link));
        }
        if let Some(e) = lock(&self.shared.inner).entries.get_mut(id) {
            if always && e.link.state == State::Idle {
                e.link = Link::new(true, &self.shared.timing);
            }
            e.kick = true;
        }
        self.shared.wake.notify_all();
        (self.shared.changed)();
        Ok((s, moved))
    }

    pub fn remove(&self, id: &str) -> Result<Server, String> {
        let s = self.shared.list.remove(id)?;
        self.disconnect(&s, None);
        lock(&self.shared.inner).entries.remove(id);
        self.shared.wake.notify_all();
        (self.shared.changed)();
        Ok(s)
    }

    /// Connect now, also after a refused sign-in or a changed host key.
    pub fn try_again(&self, id: &str) {
        self.shared.step(id, None, Input::TryAgain);
        if let Some(e) = lock(&self.shared.inner).entries.get_mut(id) {
            e.kick = true;
            e.hold_until = 0;
        }
        self.shared.wake.notify_all();
    }

    /// A shell is about to be opened there. It connects by itself if it has
    /// to, so an attempt of the keeper's is given up: of two that finish
    /// together, one would be left without a socket.
    pub fn used(&self, id: &str) {
        self.shared.step(id, None, Input::Used);
        if let Some(e) = lock(&self.shared.inner).entries.get_mut(id) {
            let now = now_ms();
            e.soon_until = now + self.shared.timing.soon_for;
            if e.link.state != State::Connected {
                e.hold_until = now + self.shared.timing.hold;
                e.interrupt();
            }
        }
        self.shared.wake.notify_all();
    }

    /// A shell there ended as one does whose connection is lost: look now,
    /// and don't say Connected meanwhile.
    pub fn lost(&self, id: &str) {
        if self.state(id) != State::Connected {
            return;
        }
        self.shared.step(id, None, Input::Missing);
        if let Some(e) = lock(&self.shared.inner).entries.get_mut(id) {
            e.kick = true;
        }
        self.shared.wake.notify_all();
    }

    /// The command of a terminal on this server.
    pub fn shell_command(&self, id: &str) -> Result<Vec<String>, String> {
        let s = self
            .shared
            .list
            .get(id)
            .ok_or("This server is not saved any more.")?;
        let socket = ssh::socket_path(&self.shared.dir, &s)?;
        let mut command = vec![self.program.clone()];
        command.extend(ssh::shell_argv(&s, &socket));
        Ok(command)
    }

    /// End the server's connection, with every shell that shares it. `link`:
    /// how it goes on, set before its thread can look again.
    fn disconnect(&self, s: &Server, link: Option<Link>) {
        let busy = {
            let mut inner = lock(&self.shared.inner);
            inner.entries.get_mut(&s.id).map(|e| {
                e.interrupt();
                e.link = link.unwrap_or(e.link.clone());
                e.busy.clone()
            })
        };
        // Its thread lets go at once, now that it was interrupted. A master it
        // had just started is up by then, and ends here.
        let busy = busy.unwrap_or_default();
        let _busy = lock(&busy);
        let Ok(socket) = ssh::socket_path(&self.shared.dir, s) else {
            return;
        };
        if std::fs::symlink_metadata(&socket).is_err() {
            return;
        }
        let args = ssh::control_argv(&s.address(), &socket, "exit");
        match (self.shared.run)(&args, &AtomicBool::new(false)) {
            Ok((0, _)) => eventlog::log(format!("server {} disconnected", s.id)),
            Ok((_, e)) => eventlog::log(format!("server {} not disconnected: {e}", s.id)),
            Err(e) => eventlog::log(format!("server {} not disconnected: {e}", s.id)),
        }
        // Whatever it answered, no new shell may join it.
        let _ = std::fs::remove_file(&socket);
    }

    /// End every connection, and make none until [`Servers::resume`].
    pub fn stop_all(&self) {
        lock(&self.shared.inner).paused = true;
        for s in self.shared.list.all() {
            self.disconnect(&s, Some(Link::new(false, &self.shared.timing)));
        }
        (self.shared.changed)();
    }

    /// hmux was opened again after [`Servers::stop_all`].
    pub fn resume(&self) {
        let list = self.shared.list.all();
        {
            let mut inner = lock(&self.shared.inner);
            if !std::mem::take(&mut inner.paused) {
                return;
            }
            for s in list {
                if let Some(e) = inner.entries.get_mut(&s.id) {
                    let always = s.stay_connected == StayConnected::Always;
                    e.link = Link::new(always, &self.shared.timing);
                    e.kick = true;
                }
            }
        }
        self.shared.wake.notify_all();
        (self.shared.changed)();
    }
}

/// The connections stay: only the watching ends.
impl Drop for Servers {
    fn drop(&mut self) {
        self.shared.ended.store(true, Ordering::SeqCst);
        for e in lock(&self.shared.inner).entries.values_mut() {
            e.interrupt();
        }
        self.shared.wake.notify_all();
    }
}

/// A folder only the owner can read.
fn make_private(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[cfg(test)]
mod tests;
