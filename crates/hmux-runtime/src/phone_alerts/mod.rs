//! Alerts on the owner's iPhone when an agent waits for them.

pub mod presence;
mod rule;
#[cfg(test)]
mod rule_tests;
pub mod store;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rule::Retry;
use serde::Serialize;
use store::{Book, NewPhone, Phone};

use crate::app_state::now_ms;
use crate::eventlog;
use crate::host::Host;

const TICK: Duration = Duration::from_secs(5);

/// A token was 64 hex characters for years and is longer in the simulator.
const MAX_TOKEN: usize = 400;

/// Where a message goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub token: String,
    pub sandbox: bool,
}

impl Target {
    fn of(p: &Phone) -> Target {
        Target {
            token: p.token.clone(),
            sandbox: p.sandbox,
        }
    }
}

/// All that ever goes through Apple.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Message {
    /// This many questions are open.
    Waiting(u32),
    Test,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PushError {
    /// The app is no longer on that phone.
    Gone,
    /// Trying again will not help. The text is for the owner.
    Refused(String),
    Retry(String),
}

pub trait Push: Send + Sync {
    fn send(&self, to: &Target, msg: Message) -> Result<(), PushError>;
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneDto {
    pub id: String,
    pub name: String,
    pub last_alert_ms: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PhoneAlertsDto {
    pub on: bool,
    pub phones: Vec<PhoneDto>,
    pub removed: Vec<String>,
}

pub struct PhoneAlerts {
    file: PathBuf,
    book: Mutex<Book>,
    /// Phones the owner asked a test for.
    tests: Mutex<Vec<String>>,
    /// When the owner was last at their Mac, `None` once they locked it. The
    /// start counts: the Mac app needs a moment to say so again.
    here: Mutex<Option<Instant>>,
    retries: Mutex<HashMap<String, Retry>>,
    /// Told questions that are not open, and since when.
    absent: Mutex<HashMap<String, Instant>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl PhoneAlerts {
    pub fn load(file: PathBuf) -> PhoneAlerts {
        PhoneAlerts::load_at(file, Instant::now())
    }

    fn load_at(file: PathBuf, now: Instant) -> PhoneAlerts {
        PhoneAlerts {
            book: Mutex::new(Book::load(&file)),
            file,
            tests: Mutex::default(),
            here: Mutex::new(Some(now)),
            retries: Mutex::default(),
            absent: Mutex::default(),
        }
    }

    /// Change the book and save it. Whether it changed.
    fn change(&self, f: impl FnOnce(&mut Book)) -> bool {
        let mut b = lock(&self.book);
        let before = b.clone();
        f(&mut b);
        if *b == before {
            return false;
        }
        if let Err(e) = b.save(&self.file) {
            eventlog::log(format!("phones.json not written: {e}"));
        }
        true
    }

    /// `(registered, changed)`.
    pub fn register(&self, p: NewPhone, open: &BTreeSet<String>) -> Result<(bool, bool), String> {
        let hex = p.token.bytes().all(|b| b.is_ascii_hexdigit());
        if p.phone_id.is_empty() || p.phone_id.len() > MAX_TOKEN {
            return Err("not a phone id".into());
        }
        if p.token.is_empty()
            || p.token.len() > MAX_TOKEN
            || !p.token.len().is_multiple_of(2)
            || !hex
        {
            return Err("not a push token".into());
        }
        let mut registered = false;
        let changed = self.change(|b| registered = b.register(p, open));
        Ok((registered, changed))
    }

    pub fn sync(&self, on: bool, removed: Vec<String>) -> bool {
        self.change(|b| b.sync(on, removed))
    }

    pub fn view(&self) -> PhoneAlertsDto {
        let b = lock(&self.book);
        PhoneAlertsDto {
            on: b.on,
            phones: b
                .phones
                .iter()
                .map(|(id, p)| PhoneDto {
                    id: id.clone(),
                    name: p.name.clone(),
                    last_alert_ms: p.last_alert_ms,
                    error: p.error.clone(),
                })
                .collect(),
            removed: b.removed.iter().cloned().collect(),
        }
    }

    /// Send a test with the next look.
    pub fn ask_test(&self, id: &str) -> Result<(), String> {
        if !lock(&self.book).phones.contains_key(id) {
            return Err("this machine does not know that phone".into());
        }
        let mut t = lock(&self.tests);
        if !t.iter().any(|x| x == id) {
            t.push(id.into());
        }
        Ok(())
    }

    pub fn owner_here(&self) {
        self.owner_here_at(Instant::now());
    }

    fn owner_here_at(&self, now: Instant) {
        *lock(&self.here) = Some(now);
    }

    pub fn owner_left(&self) {
        *lock(&self.here) = None;
    }

    /// Whether a question reaches some phone, to be answered there.
    pub fn alerting(&self) -> bool {
        let b = lock(&self.book);
        b.on && !b.phones.is_empty()
    }

    /// One look at what is `open`. Whether [`PhoneAlerts::view`] changed. No
    /// lock is held while `push` sends.
    fn tick(&self, now: Instant, open: &BTreeSet<String>, quiet: bool, push: &dyn Push) -> bool {
        let mut changed = false;
        for id in std::mem::take(&mut *lock(&self.tests)) {
            let to = lock(&self.book).phones.get(&id).map(Target::of);
            if let Some(to) = to {
                let went = push.send(&to, Message::Test);
                changed |= self.went(&id, &to, went, None);
            }
        }
        if quiet {
            return changed;
        }
        self.change(|b| rule::settle(b, open, &mut lock(&self.absent), now));
        let behind = rule::behind(&lock(&self.book), open);
        lock(&self.retries).retain(|id, _| behind.iter().any(|(b, _)| b == id));
        if !rule::is_away(*lock(&self.here), now) {
            return changed;
        }
        for (id, to) in behind {
            if !rule::may_try(&lock(&self.retries), &id, now) {
                continue;
            }
            let went = push.send(&to, Message::Waiting(open.len() as u32));
            {
                let mut r = lock(&self.retries);
                if matches!(went, Err(PushError::Retry(_))) {
                    let next = Retry::after(r.get(&id), now);
                    r.insert(id.clone(), next);
                } else {
                    r.remove(&id);
                }
            }
            changed |= self.went(&id, &to, went, Some(open));
        }
        changed
    }

    /// Note how a send went. `open`: what it was about; `None` for a test. A
    /// phone that was removed or registered anew meanwhile is left alone.
    fn went(
        &self,
        id: &str,
        to: &Target,
        went: Result<(), PushError>,
        open: Option<&BTreeSet<String>>,
    ) -> bool {
        self.change(|b| {
            let Some(p) = b.phones.get_mut(id).filter(|p| Target::of(p) == *to) else {
                return;
            };
            let told = !matches!(went, Err(PushError::Retry(_)));
            if let Some(open) = open.filter(|_| told) {
                p.told.extend(open.iter().cloned());
            }
            match went {
                Ok(()) => {
                    p.last_alert_ms = Some(now_ms());
                    p.error = None;
                }
                Err(PushError::Gone) => {
                    b.phones.remove(id);
                }
                Err(PushError::Refused(e) | PushError::Retry(e)) => p.error = Some(e),
            }
        })
    }
}

/// Look every few seconds, for as long as the server runs.
pub fn start<H: Host>(host: H, push: Arc<dyn Push>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(TICK);
        let state = host.state();
        if lock(&state.phone_alerts.book).phones.is_empty() {
            continue;
        }
        // Not known is not the same as none open.
        let Ok(open) = crate::api::open_questions(&host, crate::api::NoArgs {}) else {
            continue;
        };
        let open = open.into_iter().map(|q| q.lasting).collect();
        if state
            .phone_alerts
            .tick(Instant::now(), &open, state.quiet(), &*push)
        {
            host.emit(crate::api::phone_alerts::CHANGED, serde_json::Value::Null);
        }
    });
}
