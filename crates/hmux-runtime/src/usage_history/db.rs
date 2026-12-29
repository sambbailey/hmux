//! SQLite table `usage_samples` in `hmux.db`. Own connection and own table:
//! the ticket board's `MIGRATIONS` / `schema_version` are not involved.

use std::path::Path;

use anyhow::{Context, Result};
use hmux_core::usage::{UsageSource, SAME_WINDOW_SECS};
use rusqlite::{params, Connection, OptionalExtension, Row};

use super::recorder::Sample;

/// The weekly window of one account always resets at the same time of the week.
const WEEK_SECS: u64 = 7 * 86_400;

/// Rows older than this are pruned.
pub const RETENTION_MS: u64 = 90 * 86_400_000;

pub struct HistoryDb {
    conn: Connection,
}

fn source_name(s: UsageSource) -> &'static str {
    match s {
        UsageSource::Statusline => "statusline",
        UsageSource::ClaudeCode => "claude_code",
        UsageSource::ClaudeTab => "claude_tab",
        UsageSource::Desktop => "desktop",
    }
}

fn source_from(s: &str) -> UsageSource {
    match s {
        "claude_code" => UsageSource::ClaudeCode,
        "claude_tab" => UsageSource::ClaudeTab,
        "desktop" => UsageSource::Desktop,
        _ => UsageSource::Statusline,
    }
}

const COLS: &str =
    "t_ms, five_hour_pct, seven_day_pct, five_hour_resets_at, seven_day_resets_at, source";

fn row_sample(r: &Row) -> rusqlite::Result<Sample> {
    Ok(Sample {
        t_ms: r.get(0)?,
        five_hour_pct: r.get(1)?,
        seven_day_pct: r.get(2)?,
        five_hour_resets_at: r.get(3)?,
        seven_day_resets_at: r.get(4)?,
        source: source_from(&r.get::<_, String>(5)?),
    })
}

impl HistoryDb {
    pub fn open(path: &Path) -> Result<HistoryDb> {
        let conn = Connection::open(path)
            .with_context(|| format!("open usage history db {}", path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS usage_samples (
                id INTEGER PRIMARY KEY,
                t_ms INTEGER NOT NULL,
                five_hour_pct REAL,
                seven_day_pct REAL,
                five_hour_resets_at INTEGER,
                seven_day_resets_at INTEGER,
                source TEXT NOT NULL,
                account TEXT
            );
            CREATE INDEX IF NOT EXISTS usage_samples_t ON usage_samples (t_ms);",
        )?;
        // Tables from before readings were kept per account.
        let has_account = conn
            .prepare("SELECT 1 FROM pragma_table_info('usage_samples') WHERE name = 'account'")?
            .exists([])?;
        if !has_account {
            conn.execute_batch("ALTER TABLE usage_samples ADD COLUMN account TEXT")?;
        }
        Ok(HistoryDb { conn })
    }

    /// Store `s` as a reading of `account` (`None`: not known).
    pub fn insert(&self, s: &Sample, account: Option<&str>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO usage_samples (t_ms, five_hour_pct, seven_day_pct, five_hour_resets_at, seven_day_resets_at, source, account)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                s.t_ms,
                s.five_hour_pct,
                s.seven_day_pct,
                s.five_hour_resets_at,
                s.seven_day_resets_at,
                source_name(s.source),
                account
            ],
        )?;
        Ok(())
    }

    /// Give `account` the rows without one whose week resets at the same time of the
    /// week as `resets_at` (Unix seconds). Two accounts' weeks don't line up like that.
    pub fn claim(&self, account: &str, resets_at: u64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE usage_samples SET account = ?1
             WHERE account IS NULL AND seven_day_resets_at IS NOT NULL
               AND (abs(seven_day_resets_at - ?2) + ?3) % ?4 <= 2 * ?3",
            params![account, resets_at, SAME_WINDOW_SECS, WEEK_SECS],
        )?)
    }

    /// The newest row of `account` (by time, then insertion).
    pub fn last(&self, account: Option<&str>) -> Result<Option<Sample>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM usage_samples WHERE account IS ?1 ORDER BY t_ms DESC, id DESC LIMIT 1"),
                [account],
                row_sample,
            )
            .optional()?)
    }

    /// When the first row of `account` was read.
    pub fn first_t_ms(&self, account: Option<&str>) -> Result<Option<u64>> {
        Ok(self.conn.query_row(
            "SELECT MIN(t_ms) FROM usage_samples WHERE account IS ?1",
            [account],
            |r| r.get::<_, Option<u64>>(0),
        )?)
    }

    /// Rows of `account` with `from_ms <= t_ms <= to_ms`, oldest first.
    pub fn range(&self, account: Option<&str>, from_ms: u64, to_ms: u64) -> Result<Vec<Sample>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLS} FROM usage_samples WHERE t_ms >= ?1 AND t_ms <= ?2 AND account IS ?3 ORDER BY t_ms, id"
        ))?;
        let rows = st.query_map(params![from_ms, to_ms, account], row_sample)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Delete rows older than `before_ms`; returns how many.
    pub fn prune(&self, before_ms: u64) -> Result<usize> {
        Ok(self.conn.execute(
            "DELETE FROM usage_samples WHERE t_ms < ?1",
            params![before_ms],
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t_ms: u64, pct: f64) -> Sample {
        Sample {
            t_ms,
            five_hour_pct: Some(1.0),
            seven_day_pct: Some(pct),
            five_hour_resets_at: Some(5),
            seven_day_resets_at: None,
            source: UsageSource::ClaudeCode,
        }
    }

    fn db() -> (tempfile::TempDir, HistoryDb) {
        let d = tempfile::tempdir().unwrap();
        let db = HistoryDb::open(&d.path().join("hmux.db")).unwrap();
        (d, db)
    }

    #[test]
    fn insert_then_range_orders_by_time() {
        let (_d, db) = db();
        db.insert(&s(300, 3.0), None).unwrap();
        db.insert(&s(100, 1.0), None).unwrap();
        db.insert(&s(200, 2.0), None).unwrap();
        let got = db.range(None, 100, 250).unwrap();
        assert_eq!(got, vec![s(100, 1.0), s(200, 2.0)]);
        assert_eq!(db.last(None).unwrap(), Some(s(300, 3.0)));
        assert_eq!(db.first_t_ms(None).unwrap(), Some(100));
    }

    #[test]
    fn same_t_ms_keeps_both_rows() {
        let (_d, db) = db();
        db.insert(&s(100, 1.0), None).unwrap();
        db.insert(&s(100, 2.0), None).unwrap();
        let got = db.range(None, 0, 1000).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].seven_day_pct, Some(2.0));
    }

    #[test]
    fn prune_removes_only_older_rows() {
        let (_d, db) = db();
        db.insert(&s(100, 1.0), None).unwrap();
        db.insert(&s(200, 2.0), None).unwrap();
        assert_eq!(db.prune(200).unwrap(), 1);
        assert_eq!(db.range(None, 0, 1000).unwrap(), vec![s(200, 2.0)]);
    }

    #[test]
    fn open_twice_is_fine() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("hmux.db");
        let a = HistoryDb::open(&p).unwrap();
        a.insert(&s(1, 1.0), None).unwrap();
        let b = HistoryDb::open(&p).unwrap();
        assert_eq!(b.last(None).unwrap(), Some(s(1, 1.0)));
    }

    #[test]
    fn empty_db_has_no_last_or_first() {
        let (_d, db) = db();
        assert_eq!(db.last(None).unwrap(), None);
        assert_eq!(db.first_t_ms(None).unwrap(), None);
    }

    #[test]
    fn each_account_has_its_own_rows() {
        let (_d, db) = db();
        db.insert(&s(100, 1.0), Some("a")).unwrap();
        db.insert(&s(200, 2.0), Some("b")).unwrap();
        db.insert(&s(300, 3.0), None).unwrap();
        assert_eq!(db.range(Some("a"), 0, 1000).unwrap(), vec![s(100, 1.0)]);
        assert_eq!(db.last(Some("b")).unwrap(), Some(s(200, 2.0)));
        assert_eq!(db.first_t_ms(Some("b")).unwrap(), Some(200));
        assert_eq!(db.last(None).unwrap(), Some(s(300, 3.0)));
    }

    #[test]
    fn an_old_table_gains_the_account_and_keeps_its_rows() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("hmux.db");
        let old = Connection::open(&p).unwrap();
        old.execute_batch(
            "CREATE TABLE usage_samples (
                id INTEGER PRIMARY KEY, t_ms INTEGER NOT NULL, five_hour_pct REAL,
                seven_day_pct REAL, five_hour_resets_at INTEGER,
                seven_day_resets_at INTEGER, source TEXT NOT NULL);
             INSERT INTO usage_samples VALUES (1, 100, 1.0, 1.0, 5, NULL, 'claude_code');",
        )
        .unwrap();
        drop(old);
        let db = HistoryDb::open(&p).unwrap();
        assert_eq!(db.range(None, 0, 1000).unwrap(), vec![s(100, 1.0)]);
    }

    #[test]
    fn claim_takes_only_rows_of_the_same_weekly_reset() {
        let (_d, db) = db();
        let at = 1_798_570_800;
        let row = |t_ms, resets| Sample {
            seven_day_resets_at: resets,
            ..s(t_ms, 1.0)
        };
        db.insert(&row(1, Some(at - 2 * WEEK_SECS - 1)), None)
            .unwrap();
        db.insert(&row(2, Some(at + WEEK_SECS + 1)), None).unwrap();
        db.insert(&row(3, Some(at + 4 * 86_400)), None).unwrap();
        db.insert(&row(4, None), None).unwrap();
        db.insert(&row(5, Some(at)), Some("b")).unwrap();
        assert_eq!(db.claim("a", at).unwrap(), 2);
        let mine = db.range(Some("a"), 0, 10).unwrap();
        assert_eq!(mine.iter().map(|r| r.t_ms).collect::<Vec<_>>(), [1, 2]);
    }
}
