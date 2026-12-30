//! Plan usage over time: what to store, the SQLite table, and the weekly analysis.

pub mod analysis;
pub mod db;
pub mod recorder;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use anyhow::Result;
use hmux_core::usage::Usage;

use crate::eventlog;
use db::HistoryDb;
pub(crate) use db::RETENTION_MS;
use recorder::{Recorder, Sample};

const PRUNE_EVERY_MS: u64 = 86_400_000;

enum Msg {
    Insert(Sample, Option<String>),
    Flush(Sender<()>),
}

/// Whose readings are being recorded.
struct Current {
    /// `None`: hmux does not know who is logged in.
    account: Option<String>,
    /// `None` between an account change and learning the new account: nothing is
    /// recorded or shown then.
    recorder: Option<Recorder>,
}

/// Records accepted usage readings into `usage_samples` through a writer thread.
/// Each account has its own history: their windows have nothing to do with each other.
pub struct UsageHistory {
    path: PathBuf,
    current: Mutex<Current>,
    tx: Mutex<Sender<Msg>>,
}

fn wall_ms() -> u64 {
    crate::app_state::now_ms()
}

impl UsageHistory {
    /// Open (creating the table), prune, and start the writer thread, recording `account`.
    pub fn start(path: &Path, account: Option<String>) -> Result<UsageHistory> {
        let db = HistoryDb::open(path)?;
        let last = db.last(account.as_deref())?;
        let now = wall_ms();
        if let Err(e) = db.prune(now.saturating_sub(RETENTION_MS)) {
            eventlog::log(format!("usage history prune failed: {e:#}"));
        }
        let (tx, rx) = channel::<Msg>();
        std::thread::spawn(move || {
            let mut last_prune = now;
            let mut claimed: Option<String> = None;
            for msg in rx {
                match msg {
                    Msg::Insert(s, account) => {
                        if let Err(e) = db.insert(&s, account.as_deref()) {
                            eventlog::log(format!("usage history write failed: {e:#}"));
                        }
                        // Rows from before accounts were recorded: its week tells which are its.
                        if let (Some(a), Some(at)) = (&account, s.seven_day_resets_at) {
                            if claimed.as_ref() != Some(a) {
                                match db.claim(a, at) {
                                    Ok(_) => claimed = account,
                                    Err(e) => {
                                        eventlog::log(format!("usage history claim failed: {e:#}"))
                                    }
                                }
                            }
                        }
                        let now = wall_ms();
                        if now.saturating_sub(last_prune) >= PRUNE_EVERY_MS {
                            last_prune = now;
                            if let Err(e) = db.prune(now.saturating_sub(RETENTION_MS)) {
                                eventlog::log(format!("usage history prune failed: {e:#}"));
                            }
                        }
                    }
                    Msg::Flush(done) => {
                        let _ = done.send(());
                    }
                }
            }
        });
        Ok(UsageHistory {
            path: path.to_path_buf(),
            current: Mutex::new(Current {
                account,
                recorder: Some(Recorder::new(last)),
            }),
            tx: Mutex::new(tx),
        })
    }

    fn current(&self) -> std::sync::MutexGuard<'_, Current> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The account changed: record nothing until [`Self::set_account`] names the new one.
    pub fn forget_account(&self) {
        self.current().recorder = None;
    }

    /// Record and show `account` from here on. Cheap when it already is the current one.
    pub fn set_account(&self, account: Option<&str>) {
        let mut cur = self.current();
        if cur.recorder.is_some() && cur.account.as_deref() == account {
            return;
        }
        self.flush();
        let last = HistoryDb::open(&self.path).and_then(|db| db.last(account));
        let last = last.unwrap_or_else(|e| {
            eventlog::log(format!("usage history read failed: {e:#}"));
            None
        });
        *cur = Current {
            account: account.map(str::to_string),
            recorder: Some(Recorder::new(last)),
        };
    }

    /// Offer a reading taken at `t_ms`; stored when the recorder accepts it.
    /// Never blocks on the db and never fails the caller.
    pub fn record(&self, u: &Usage, t_ms: u64) {
        let mut cur = self.current();
        let sample = cur.recorder.as_mut().and_then(|r| r.consider(u, t_ms));
        if let Some(s) = sample {
            let tx = self.tx.lock().unwrap_or_else(|e| e.into_inner());
            if tx.send(Msg::Insert(s, cur.account.clone())).is_err() {
                eventlog::log("usage history writer stopped");
            }
        }
    }

    /// Block until everything queued so far is written.
    pub fn flush(&self) {
        let (done_tx, done_rx) = channel();
        let sent = self
            .tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Msg::Flush(done_tx))
            .is_ok();
        if sent {
            let _ = done_rx.recv();
        }
    }

    /// The current account's samples in `[from_ms, to_ms]` plus its first-ever sample time.
    pub fn read(&self, from_ms: u64, to_ms: u64) -> Result<(Vec<Sample>, Option<u64>)> {
        let account = {
            let cur = self.current();
            if cur.recorder.is_none() {
                return Ok((Vec::new(), None));
            }
            cur.account.clone()
        };
        self.flush();
        let db = HistoryDb::open(&self.path)?;
        let account = account.as_deref();
        Ok((db.range(account, from_ms, to_ms)?, db.first_t_ms(account)?))
    }
}

#[cfg(test)]
mod tests {
    use hmux_core::usage::{UsageSource, UsageWindow};

    use super::*;

    const T: u64 = 1_800_000_000_000;

    fn usage(t: u64, pct: f64) -> Usage {
        Usage {
            five_hour: None,
            seven_day: Some(UsageWindow {
                poll_only: false,
                pct,
                resets_at: Some(4_000_000_000),
            }),
            observed_ms: t,
            source: UsageSource::Statusline,
            no_session: false,
        }
    }

    #[test]
    fn record_then_read_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let h = UsageHistory::start(&d.path().join("hmux.db"), None).unwrap();
        h.record(&usage(1_000, 5.0), 1_000);
        h.record(&usage(2_000, 6.0), 2_000);
        let (rows, first) = h.read(0, 10_000).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].seven_day_pct, Some(6.0));
        assert_eq!(first, Some(1_000));
    }

    #[test]
    fn restart_continues_from_last_stored_sample() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("hmux.db");
        let h = UsageHistory::start(&p, None).unwrap();
        h.record(&usage(T, 5.0), T);
        h.flush();
        drop(h);
        let h = UsageHistory::start(&p, None).unwrap();
        h.record(&usage(T, 5.0), T); // same reading: not stored twice
        h.record(&usage(T - 500, 9.0), T - 500); // older: ignored
        assert_eq!(h.read(0, T + 10_000).unwrap().0.len(), 1);
    }
}
