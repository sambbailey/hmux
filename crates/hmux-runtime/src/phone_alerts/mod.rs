//! Alerts on the owner's iPhone when an agent waits for them.

pub mod store;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use serde::Serialize;
use store::{Book, NewPhone};

use crate::eventlog;

/// A token is 64 hex characters today; Apple may make it longer.
const MAX_TOKEN: usize = 200;

/// Where a message goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub token: String,
    pub sandbox: bool,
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
    /// When the owner was last at their Mac. The start counts: the Mac app
    /// needs a moment to say so again.
    here: Mutex<Instant>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl PhoneAlerts {
    pub fn load(file: PathBuf) -> PhoneAlerts {
        PhoneAlerts {
            book: Mutex::new(Book::load(&file)),
            file,
            tests: Mutex::default(),
            here: Mutex::new(Instant::now()),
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
        if p.token.is_empty() || p.token.len() > MAX_TOKEN || p.token.len() % 2 != 0 || !hex {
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
        *lock(&self.here) = Instant::now();
    }
}
