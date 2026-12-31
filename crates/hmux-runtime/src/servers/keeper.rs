//! Keeping one server connected: what its state becomes, and the thread that
//! looks at its master and starts one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use super::list::Server;
use super::ssh::{self, Failure};
use super::Shared;
use crate::app_state::{lock, now_ms};
use crate::eventlog;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum State {
    /// Not used yet, and only connected from then on.
    Idle,
    Connecting,
    Connected,
    SignIn,
    HostKeyChanged {
        message: String,
    },
    Offline {
        message: String,
    },
}

/// Milliseconds; tests use shorter ones.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Between looks at a master.
    pub check: u64,
    /// The same for [`Timing::soon_for`] after a shell was opened.
    pub soon: u64,
    pub soon_for: u64,
    /// A shell that was just opened connects by itself: no master is started
    /// beside it for this long.
    pub hold: u64,
    pub first_retry: u64,
    pub max_retry: u64,
    /// Asleep this much longer than asked: the Mac slept.
    pub slept: u64,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            check: 3_000,
            soon: 1_000,
            soon_for: 60_000,
            hold: 10_000,
            first_retry: 5_000,
            max_retry: 300_000,
            slept: 30_000,
        }
    }
}

/// One server's state and its retries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub state: State,
    /// The wait after the next network failure.
    wait: u64,
    /// While offline: when to try again (Unix ms).
    retry_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// A look found a master, or none.
    Found,
    Missing,
    /// The master hmux started ended with this.
    Failed(Failure),
    TryAgain,
    /// A shell was opened.
    Used,
    /// The Mac slept.
    Woke,
}

impl Link {
    pub fn new(always: bool, t: &Timing) -> Link {
        Link {
            state: if always {
                State::Connecting
            } else {
                State::Idle
            },
            wait: t.first_retry,
            retry_at: 0,
        }
    }

    fn to(self, state: State) -> Link {
        Link { state, ..self }
    }
}

/// What a server's state becomes. While it is Connecting, a master is started.
pub fn next(link: Link, input: Input, now: u64, t: &Timing) -> Link {
    use State as S;
    match (&link.state, input) {
        (_, Input::Found) => Link {
            state: S::Connected,
            wait: t.first_retry,
            retry_at: 0,
        },
        (S::Connected, Input::Missing) => link.to(S::Connecting),
        (S::Offline { .. }, Input::Missing) if now >= link.retry_at => link.to(S::Connecting),
        (S::Connecting, Input::Failed(f)) => match f {
            Failure::SignIn => link.to(S::SignIn),
            Failure::HostKeyChanged(message) => link.to(S::HostKeyChanged { message }),
            Failure::Offline(message) => Link {
                retry_at: now + link.wait,
                wait: (link.wait * 2).min(t.max_retry),
                state: S::Offline { message },
            },
        },
        // The network may need a moment more: short waits again.
        (S::Offline { .. }, Input::Woke | Input::TryAgain) => Link {
            state: S::Connecting,
            wait: t.first_retry,
            ..link
        },
        (S::SignIn | S::HostKeyChanged { .. }, Input::TryAgain) | (S::Idle, Input::Used) => {
            link.to(S::Connecting)
        }
        _ => link,
    }
}

/// Runs ssh with these arguments until it ends, or until the flag is set: its
/// exit code and what it wrote to stderr.
pub type RunSsh =
    Arc<dyn Fn(&[String], &AtomicBool) -> std::io::Result<(i32, String)> + Send + Sync>;

/// The longest any ssh call of the keeper may take.
const LIMIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(20);

/// The real thing. stderr goes through a file in `dir`: a master stays in the
/// background, and helpers it started could hold a pipe open for ever.
pub fn run_ssh(program: String, dir: PathBuf) -> RunSsh {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::AtomicU64;
    static N: AtomicU64 = AtomicU64::new(0);

    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    Arc::new(move |args, cancel| {
        let n = N.fetch_add(1, Ordering::Relaxed);
        let errors = Gone(dir.join(format!("{}-{n}.err", std::process::id())));
        let mut child = Command::new(&program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&errors.0)?)
            // A group of its own: a jump host's ssh lives on with the master
            // when hmux ends, and goes with it when it is given up here.
            .process_group(0)
            .spawn()?;
        let started = std::time::Instant::now();
        let code = loop {
            if let Some(status) = child.try_wait()? {
                break status.code().unwrap_or(-1);
            }
            let over = started.elapsed() > LIMIT;
            if over || cancel.load(Ordering::SeqCst) {
                // SAFETY: the group of a child not yet waited for.
                unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
                let _ = child.wait();
                let why = if over { ssh::NO_END } else { "" };
                return Ok((-1, why.into()));
            }
            std::thread::sleep(POLL);
        };
        let text = std::fs::read(&errors.0).unwrap_or_default();
        Ok((code, String::from_utf8_lossy(&text).into_owned()))
    })
}

/// A socket nothing listens on, left by a master that was killed. ssh would
/// take it for a running one, and connect without offering its own.
fn clear_stale(socket: &Path) {
    use std::io::ErrorKind::ConnectionRefused;
    let tried = std::os::unix::net::UnixStream::connect(socket);
    if tried.is_err_and(|e| e.kind() == ConnectionRefused) {
        let _ = std::fs::remove_file(socket);
    }
}

impl Shared {
    /// The thread of one server, until it is removed or hmux ends.
    pub(super) fn keep(self: Arc<Self>, id: String) {
        loop {
            if !self.look(&id) {
                return;
            }
            if !self.wait(&id) {
                return;
            }
        }
    }

    /// Wait for the next look. False: the server is gone.
    fn wait(&self, id: &str) -> bool {
        let mut inner = lock(&self.inner);
        loop {
            let paused = inner.paused;
            let Some(e) = inner.entries.get_mut(id).filter(|_| !self.over()) else {
                return false;
            };
            if std::mem::take(&mut e.kick) && !paused {
                return true;
            }
            let now = now_ms();
            let every = match now < e.soon_until {
                true => self.timing.soon,
                false => self.timing.check,
            };
            let nap = Duration::from_millis(every);
            let (guard, timeout) = self
                .wake
                .wait_timeout(inner, nap)
                .unwrap_or_else(|e| e.into_inner());
            inner = guard;
            // The wall clock goes on while the Mac sleeps.
            if now_ms().saturating_sub(now) > every + self.timing.slept {
                drop(inner);
                self.step(id, None, Input::Woke);
                return true;
            }
            if timeout.timed_out() && !inner.paused {
                return true;
            }
        }
    }

    /// Look for the master, and start one if the state asks for it. False: the
    /// server is gone.
    fn look(&self, id: &str) -> bool {
        let Some((gen, cancel, busy)) = self.ticket(id) else {
            return !self.over() && lock(&self.inner).entries.contains_key(id);
        };
        let _busy = lock(&busy);
        let Some(server) = self.list.get(id) else {
            return false;
        };
        let socket = match ssh::socket_path(&self.dir, &server) {
            Ok(s) => s,
            Err(message) => {
                self.step(id, Some(gen), Input::Failed(Failure::Offline(message)));
                return true;
            }
        };
        if self.found(&server, &socket, &cancel) {
            self.step(id, Some(gen), Input::Found);
            return true;
        }
        if cancel.load(Ordering::SeqCst) {
            return true;
        }
        let Some(link) = self.step(id, Some(gen), Input::Missing) else {
            return true;
        };
        if link.state != State::Connecting || self.held(id) {
            return true;
        }
        clear_stale(&socket);
        let result = (self.run)(&ssh::master_argv(&server, &socket), &cancel);
        if cancel.load(Ordering::SeqCst) {
            return true;
        }
        let failed = match result {
            Ok((0, _)) if self.found(&server, &socket, &cancel) => None,
            // It is up without its socket: a shell's connection came first, or
            // something is wrong with the folder. Not at once again.
            Ok((0, _)) => Some(Failure::Offline("SSH did not share the connection.".into())),
            Ok((_, stderr)) => Some(ssh::failure(&stderr)),
            Err(e) => Some(Failure::Offline(format!("ssh did not start: {e}"))),
        };
        if cancel.load(Ordering::SeqCst) {
            return true;
        }
        let input = failed.map_or(Input::Found, Input::Failed);
        if let Some(link) = self.step(id, Some(gen), input) {
            let state = match link.state {
                State::Connected => "connected",
                State::SignIn => "needs a sign-in",
                State::HostKeyChanged { .. } => "has another host key",
                _ => "offline",
            };
            eventlog::log(format!("server {id} {state}"));
        }
        true
    }

    fn found(&self, server: &Server, socket: &Path, cancel: &AtomicBool) -> bool {
        // Without a socket there is nothing to ask.
        std::fs::symlink_metadata(socket).is_ok()
            && (self.run)(
                &ssh::control_argv(&server.address(), socket, "check"),
                cancel,
            )
            .is_ok_and(|(code, _)| code == 0)
    }

    /// Whether a shell opened a moment ago is connecting by itself.
    fn held(&self, id: &str) -> bool {
        let inner = lock(&self.inner);
        inner.paused
            || inner
                .entries
                .get(id)
                .is_none_or(|e| now_ms() < e.hold_until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Timing = Timing {
        check: 1,
        soon: 1,
        soon_for: 1,
        hold: 1,
        first_retry: 5_000,
        max_retry: 300_000,
        slept: 1,
    };

    fn link(state: State) -> Link {
        Link {
            state,
            wait: T.first_retry,
            retry_at: 100,
        }
    }

    fn offline() -> State {
        State::Offline {
            message: "gone".into(),
        }
    }

    fn changed() -> State {
        State::HostKeyChanged {
            message: "other".into(),
        }
    }

    fn after(state: State, input: Input, now: u64) -> State {
        next(link(state), input, now, &T).state
    }

    #[test]
    fn a_found_master_is_connected_from_any_state() {
        for s in [
            State::Idle,
            State::Connecting,
            State::Connected,
            State::SignIn,
            changed(),
            offline(),
        ] {
            assert_eq!(after(s, Input::Found, 0), State::Connected);
        }
    }

    #[test]
    fn a_lost_master_is_replaced_at_once() {
        assert_eq!(
            after(State::Connected, Input::Missing, 0),
            State::Connecting
        );
        assert_eq!(
            after(State::Connecting, Input::Missing, 0),
            State::Connecting
        );
    }

    #[test]
    fn a_failure_says_what_it_needs() {
        let fail = |f| after(State::Connecting, Input::Failed(f), 0);
        assert_eq!(fail(Failure::SignIn), State::SignIn);
        assert_eq!(fail(Failure::HostKeyChanged("other".into())), changed());
        assert_eq!(fail(Failure::Offline("gone".into())), offline());
    }

    #[test]
    fn offline_tries_again_when_it_is_time() {
        assert_eq!(after(offline(), Input::Missing, 99), offline());
        assert_eq!(after(offline(), Input::Missing, 100), State::Connecting);
        assert_eq!(after(offline(), Input::Woke, 0), State::Connecting);
        assert_eq!(after(offline(), Input::TryAgain, 0), State::Connecting);
        // Once awake, a failure is soon tried again, however long the wait was.
        for i in [Input::Woke, Input::TryAgain] {
            let mut l = link(offline());
            l.wait = T.max_retry;
            l = next(l, i, 0, &T);
            l = next(l, Input::Failed(Failure::Offline("x".into())), 0, &T);
            assert_eq!(l.retry_at, T.first_retry);
        }
    }

    #[test]
    fn a_refusal_waits_for_the_owner() {
        for s in [State::SignIn, changed()] {
            for i in [Input::Missing, Input::Woke, Input::Used] {
                assert_eq!(after(s.clone(), i, u64::MAX), s);
            }
            assert_eq!(after(s, Input::TryAgain, 0), State::Connecting);
        }
    }

    #[test]
    fn idle_waits_for_its_first_use() {
        for i in [Input::Missing, Input::Woke, Input::TryAgain] {
            assert_eq!(after(State::Idle, i, u64::MAX), State::Idle);
        }
        assert_eq!(after(State::Idle, Input::Used, 0), State::Connecting);
    }

    #[test]
    fn waits_grow_and_reset() {
        let mut l = Link::new(true, &T);
        let mut waits = vec![];
        for _ in 0..8 {
            l = next(l, Input::Failed(Failure::Offline("x".into())), 1_000, &T);
            waits.push((l.retry_at - 1_000) / 1_000);
            l = next(l.clone(), Input::Missing, l.retry_at, &T);
            assert_eq!(l.state, State::Connecting);
        }
        assert_eq!(waits, [5, 10, 20, 40, 80, 160, 300, 300]);
        l = next(l, Input::Found, 0, &T);
        l = next(l, Input::Missing, 0, &T);
        l = next(l, Input::Failed(Failure::Offline("x".into())), 0, &T);
        assert_eq!(l.retry_at, 5_000);
    }
}
