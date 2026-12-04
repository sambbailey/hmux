//! SQLite table `usage_samples` in `hmux.db`. Own connection and own table:
//! the ticket board's `MIGRATIONS` / `schema_version` are not involved.

use std::path::Path;

use anyhow::{Context, Result};
use hmux_core::usage::UsageSource;
use rusqlite::{params, Connection, OptionalExtension, Row};

use super::recorder::Sample;

/// Rows older than this are pruned.
pub const RETENTION_MS: u64 = 90 * 86_400_000;

pub struct HistoryDb {
    conn: Connection,
}

fn source_name(s: UsageSource) -> &'static str {
    match s {
        UsageSource::Statusline => "statusline",
        UsageSource::ClaudeCode => "claude_code",
        UsageSource::Desktop => "desktop",
    }
}

fn source_from(s: &str) -> UsageSource {
    match s {
        "claude_code" => UsageSource::ClaudeCode,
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
                source TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS usage_samples_t ON usage_samples (t_ms);",
        )?;
        Ok(HistoryDb { conn })
    }

    pub fn insert(&self, s: &Sample) -> Result<()> {
        self.conn.execute(
            "INSERT INTO usage_samples (t_ms, five_hour_pct, seven_day_pct, five_hour_resets_at, seven_day_resets_at, source)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                s.t_ms,
                s.five_hour_pct,
                s.seven_day_pct,
                s.five_hour_resets_at,
                s.seven_day_resets_at,
                source_name(s.source)
            ],
        )?;
        Ok(())
    }

    /// The newest row (by time, then insertion).
    pub fn last(&self) -> Result<Option<Sample>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM usage_samples ORDER BY t_ms DESC, id DESC LIMIT 1"),
                [],
                row_sample,
            )
            .optional()?)
    }

    pub fn first_t_ms(&self) -> Result<Option<u64>> {
        Ok(self
            .conn
            .query_row("SELECT MIN(t_ms) FROM usage_samples", [], |r| {
                r.get::<_, Option<u64>>(0)
            })?)
    }

    /// Rows with `from_ms <= t_ms <= to_ms`, oldest first.
    pub fn range(&self, from_ms: u64, to_ms: u64) -> Result<Vec<Sample>> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLS} FROM usage_samples WHERE t_ms >= ?1 AND t_ms <= ?2 ORDER BY t_ms, id"
        ))?;
        let rows = st.query_map(params![from_ms, to_ms], row_sample)?;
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
        db.insert(&s(300, 3.0)).unwrap();
        db.insert(&s(100, 1.0)).unwrap();
        db.insert(&s(200, 2.0)).unwrap();
        let got = db.range(100, 250).unwrap();
        assert_eq!(got, vec![s(100, 1.0), s(200, 2.0)]);
        assert_eq!(db.last().unwrap(), Some(s(300, 3.0)));
        assert_eq!(db.first_t_ms().unwrap(), Some(100));
    }

    #[test]
    fn same_t_ms_keeps_both_rows() {
        let (_d, db) = db();
        db.insert(&s(100, 1.0)).unwrap();
        db.insert(&s(100, 2.0)).unwrap();
        let got = db.range(0, 1000).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[1].seven_day_pct, Some(2.0));
    }

    #[test]
    fn prune_removes_only_older_rows() {
        let (_d, db) = db();
        db.insert(&s(100, 1.0)).unwrap();
        db.insert(&s(200, 2.0)).unwrap();
        assert_eq!(db.prune(200).unwrap(), 1);
        assert_eq!(db.range(0, 1000).unwrap(), vec![s(200, 2.0)]);
    }

    #[test]
    fn open_twice_is_fine() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("hmux.db");
        let a = HistoryDb::open(&p).unwrap();
        a.insert(&s(1, 1.0)).unwrap();
        let b = HistoryDb::open(&p).unwrap();
        assert_eq!(b.last().unwrap(), Some(s(1, 1.0)));
    }

    #[test]
    fn empty_db_has_no_last_or_first() {
        let (_d, db) = db();
        assert_eq!(db.last().unwrap(), None);
        assert_eq!(db.first_t_ms().unwrap(), None);
    }
}
