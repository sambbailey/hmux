//! Opens hmux when an agent needs the owner and no app is there, and keeps
//! the alert until the app has shown it. Only this Mac's own server has one.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hmux_runtime::notify::{About, Banner};

/// What the app calls itself in the `hello` of its own link. Its window's
/// connection says something else: that alone shows no alerts.
pub const APP_LINK: &str = "hmux-app-link";

/// After the server's start and after a lost link: an app that is starting,
/// updating or reconnecting needs no opening.
pub const GRACE: Duration = Duration::from_secs(20);
pub const RETRY: Duration = Duration::from_secs(2);
pub const MAX_TRIES: u32 = 6;
/// An ask this shortly before the last link went may not have been seen: the
/// app was closing. The owner has seen an older one.
pub const UNSEEN: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(500);

pub trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// Starts the app, hidden.
pub trait Opener: Send + Sync {
    fn open(&self);
}

/// What [`Attention`] asks of the server around it.
pub trait Server: Send + Sync {
    /// Everything was stopped and hmux was not opened since.
    fn quiet(&self) -> bool;
    fn still_needed(&self, about: &About) -> bool;
    /// To every connected client. `alert_id`: the app shows an id once.
    /// Must not take a core lock: whoever raises a banner may hold one.
    fn send(&self, banner: &Banner, alert_id: Option<&str>);
    /// Another machine alerts for this agent now.
    fn elsewhere(&self, _agent_id: &str) -> bool {
        false
    }
    /// The app shows this one by itself. As for `send`: no core lock.
    fn shown_in_app(&self, _banner: &Banner) {}
}

#[derive(Debug, Clone)]
struct Kept {
    id: String,
    banner: Banner,
    about: About,
}

struct Inner {
    /// Not confirmed by the app yet, oldest first.
    kept: Vec<Kept>,
    next: u64,
    /// Asks of the last [`UNSEEN`] that only the app showed, one for each asker.
    in_app: Vec<(Instant, About, Banner)>,
    /// Links that are up: a new one can come before the old one's end is seen.
    links: usize,
    /// A link came up: it has not been sent what is kept.
    resend: bool,
    /// The server's start, or the end of the last link.
    alone_since: Instant,
    /// Since the last new alert.
    tries: u32,
    last_try: Option<Instant>,
}

impl Inner {
    /// Its id. An earlier ask of the same agent or ticket has been answered, or
    /// this one is it again.
    fn keep(&mut self, run: u128, about: About, banner: Banner) -> String {
        if about != About::Everyone {
            self.kept.retain(|k| k.about != about);
        }
        let id = format!("{run}-{}", self.next);
        self.next += 1;
        self.kept.push(Kept {
            id: id.clone(),
            banner,
            about,
        });
        self.tries = 0;
        id
    }

    fn may_open(&self, now: Instant) -> bool {
        self.links == 0
            && !self.kept.is_empty()
            && self.tries < MAX_TRIES
            && now.saturating_duration_since(self.alone_since) >= GRACE
            && self
                .last_try
                .is_none_or(|t| now.saturating_duration_since(t) >= RETRY)
    }
}

/// Its own lock is never held while the server is asked something.
pub struct Attention {
    opener: Box<dyn Opener>,
    clock: Arc<dyn Clock>,
    /// Set by [`Attention::attach`]; the server itself needs this first.
    server: OnceLock<Arc<dyn Server>>,
    /// Starts every id, so that one from before a restart never comes again.
    run: u128,
    inner: Mutex<Inner>,
}

impl Attention {
    pub fn new(open: Box<dyn Opener>, clock: Arc<dyn Clock>) -> Attention {
        let run = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let inner = Mutex::new(Inner {
            kept: vec![],
            next: 1,
            in_app: vec![],
            links: 0,
            resend: false,
            alone_since: clock.now(),
            tries: 0,
            last_try: None,
        });
        Attention {
            opener: open,
            clock,
            server: OnceLock::new(),
            run,
            inner,
        }
    }

    /// The server is ready for apps: the wait for one counts from here.
    pub fn attach(&self, server: Arc<dyn Server>) {
        if self.server.set(server).is_ok() {
            let now = self.clock.now();
            self.inner().alone_since = now;
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Send a banner, and keep one that needs the owner until it is shown.
    pub fn raised(&self, b: Banner) {
        let server = self.server.get();
        let mut id = None;
        if let Some(about) = b.needs_owner.clone() {
            if !server.is_some_and(|s| s.quiet()) {
                let mut i = self.inner();
                i.in_app.retain(|(_, a, _)| *a != about);
                id = Some(i.keep(self.run, about, b.clone()));
            }
        }
        // Before it is attached nobody can be connected.
        if let Some(s) = server {
            s.send(&b, id.as_deref());
        }
    }

    /// `b` needs the owner and only the app shows it. Kept if the app is gone
    /// by now, or goes within [`UNSEEN`].
    pub fn in_app(&self, b: Banner) {
        if let Some(s) = self.server.get() {
            s.shown_in_app(&b);
        }
        let Some(about) = b.needs_owner.clone() else {
            return;
        };
        if self.server.get().is_some_and(|s| s.quiet()) {
            return;
        }
        let now = self.clock.now();
        let mut i = self.inner();
        i.in_app
            .retain(|(at, a, _)| *a != about && now.saturating_duration_since(*at) <= UNSEEN);
        if i.links == 0 {
            i.keep(self.run, about, b);
        } else {
            i.in_app.push((now, about, b));
        }
    }

    /// An app's link can receive events. What is kept follows on the next tick.
    pub fn link_up(&self) {
        let mut i = self.inner();
        i.links += 1;
        i.resend = true;
        // An app that comes up and goes again is not opened over and over.
        if i.tries > 0 {
            i.tries = MAX_TRIES;
        }
    }

    pub fn link_down(&self) {
        let quiet = self.server.get().is_some_and(|s| s.quiet());
        let now = self.clock.now();
        let mut i = self.inner();
        i.links = i.links.saturating_sub(1);
        if i.links > 0 {
            return;
        }
        i.alone_since = now;
        for (at, about, b) in std::mem::take(&mut i.in_app) {
            let unseen = now.saturating_duration_since(at) <= UNSEEN;
            if unseen && !quiet {
                i.keep(self.run, about, b);
            }
        }
    }

    /// The app has shown the alert `id`.
    pub fn shown(&self, id: &str) {
        self.inner().kept.retain(|k| k.id != id);
    }

    /// Send what is kept to a new link, or open the app. Asks the server
    /// about its agents: not to be called with a core lock held.
    pub fn tick(&self) {
        let Some(server) = self.server.get() else {
            return;
        };
        if server.quiet() {
            self.inner().kept.clear();
            return;
        }
        let (resend, kept) = {
            let mut i = self.inner();
            let resend = i.links > 0 && std::mem::take(&mut i.resend);
            if !resend && !i.may_open(self.clock.now()) {
                return;
            }
            (resend, i.kept.clone())
        };
        let over: HashSet<String> = kept
            .into_iter()
            .filter(|k| !server.still_needed(&k.about) || server.elsewhere(&k.banner.agent_id))
            .map(|k| k.id)
            .collect();
        let (send, open) = {
            let mut i = self.inner();
            i.kept.retain(|k| !over.contains(&k.id));
            let now = self.clock.now();
            // A link may have come up meanwhile.
            let open = i.may_open(now);
            if open {
                i.tries += 1;
                i.last_try = Some(now);
            }
            (if resend { i.kept.clone() } else { vec![] }, open)
        };
        for k in &send {
            server.send(&k.banner, Some(&k.id));
        }
        if open {
            self.opener.open();
        }
    }

    /// [`Attention::tick`] on a thread of its own, for as long as the server runs.
    pub fn start(self: &Arc<Self>) -> std::io::Result<()> {
        let this = self.clone();
        std::thread::Builder::new()
            .name("hmux-attention".into())
            .spawn(move || loop {
                std::thread::sleep(TICK);
                this.tick();
            })
            .map(drop)
    }
}

#[cfg(test)]
#[path = "attention_tests.rs"]
mod tests;
