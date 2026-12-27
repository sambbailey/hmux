//! Schedules: rules that create board tickets by themselves. The UI says
//! "schedule"; the code says `trigger`. Storage is in `db`.

use anyhow::{anyhow, bail, Result};
use jiff::{civil, tz::TimeZone, Timestamp};
use serde::{Deserialize, Serialize};

use super::Ticket;

const HOUR_MS: u64 = 60 * 60 * 1000;
const MAX_HOURS: u32 = 168;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "every", rename_all = "snake_case")]
pub enum Schedule {
    Hours {
        n: u32,
    },
    /// ISO weekdays, 1 = Monday to 7 = Sunday; `at` is "HH:MM".
    Days {
        days: Vec<u8>,
        at: String,
    },
}

impl Schedule {
    pub fn validate(&self) -> Result<()> {
        match self {
            Schedule::Hours { n } => {
                if !(1..=MAX_HOURS).contains(n) {
                    bail!("hours must be between 1 and {MAX_HOURS}");
                }
            }
            Schedule::Days { days, at } => {
                if days.is_empty() {
                    bail!("pick at least one day");
                }
                if days.iter().any(|d| !(1..=7).contains(d)) {
                    bail!("days are 1 (Monday) to 7 (Sunday)");
                }
                parse_at(at)?;
            }
        }
        Ok(())
    }
}

/// "HH:MM", 24-hour, two digits each.
fn parse_at(at: &str) -> Result<(i8, i8)> {
    let two = |s: &str, max: i8| {
        (s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<i8>().ok())
            .flatten()
            .filter(|v| *v <= max)
    };
    at.split_once(':')
        .and_then(|(h, m)| Some((two(h, 23)?, two(m, 59)?)))
        .ok_or_else(|| anyhow!("time must be HH:MM, got {at:?}"))
}

/// The first due time after `now_ms`. `prev_due_ms` anchors `Hours`.
pub fn next_due(s: &Schedule, prev_due_ms: Option<u64>, now_ms: u64, tz: &TimeZone) -> Result<u64> {
    s.validate()?;
    match s {
        Schedule::Hours { n } => {
            let period = u64::from(*n) * HOUR_MS;
            Ok(match prev_due_ms {
                Some(prev) if prev > now_ms => prev,
                Some(prev) => prev + ((now_ms - prev) / period + 1) * period,
                None => now_ms + period,
            })
        }
        Schedule::Days { days, at } => {
            let (hour, minute) = parse_at(at)?;
            let mut date: civil::Date = Timestamp::from_millisecond(i64::try_from(now_ms)?)?
                .to_zoned_datetime(tz.clone())
                .date();
            // Today and the next 7 dates: a week on covers "today, but passed".
            for _ in 0..8 {
                let weekday = date.weekday().to_monday_one_offset();
                if days.iter().any(|d| i16::from(*d) == i16::from(weekday)) {
                    // Compatible: a skipped time shifts later, a repeated one
                    // takes the first.
                    let due = tz.to_zoned_datetime(date.at(hour, minute, 0, 0))?;
                    let due = u64::try_from(due.timestamp().as_millisecond())?;
                    if due > now_ms {
                        return Ok(due);
                    }
                }
                date = date.tomorrow()?;
            }
            bail!("no due time in the next week")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerInput {
    pub name: String,
    pub schedule: Schedule,
    pub description: String,
    pub acceptance: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trigger {
    pub id: u32,
    pub project_id: String,
    pub name: String,
    pub schedule: Schedule,
    pub description: String,
    pub acceptance: String,
    pub enabled: bool,
    pub next_run_ms: Option<u64>,
    pub last_ticket_id: Option<u32>,
    pub last_ms: Option<u64>,
    pub skipped_ms: Option<u64>,
}

/// What firing a schedule did.
#[derive(Debug, Clone, PartialEq)]
// Short-lived and returned once; boxing the ticket would buy nothing.
#[allow(clippy::large_enum_variant)]
pub enum Fired {
    Created(Ticket),
    /// Its last ticket is still open.
    Skipped,
    NotDue,
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn ms(tz: &TimeZone, y: i16, mo: i8, d: i8, h: i8, mi: i8) -> u64 {
        let z = tz
            .to_zoned_datetime(date(y, mo, d).at(h, mi, 0, 0))
            .unwrap();
        u64::try_from(z.timestamp().as_millisecond()).unwrap()
    }

    /// 2026-12-28 is a Monday.
    fn utc(mo: i8, d: i8, h: i8, mi: i8) -> u64 {
        ms(&TimeZone::UTC, 2026, mo, d, h, mi)
    }

    fn daily(at: &str) -> Schedule {
        days(&[1, 2, 3, 4, 5, 6, 7], at)
    }

    fn days(d: &[u8], at: &str) -> Schedule {
        Schedule::Days {
            days: d.to_vec(),
            at: at.into(),
        }
    }

    fn next(s: &Schedule, prev: Option<u64>, now: u64) -> u64 {
        next_due(s, prev, now, &TimeZone::UTC).unwrap()
    }

    #[test]
    fn hours_from_now_without_anchor() {
        let s = Schedule::Hours { n: 6 };
        assert_eq!(next(&s, None, utc(12, 28, 10, 0)), utc(12, 28, 16, 0));
    }

    #[test]
    fn hours_keep_their_anchor_after_downtime() {
        let s = Schedule::Hours { n: 6 };
        let prev = Some(utc(12, 28, 4, 0));
        assert_eq!(next(&s, prev, utc(12, 28, 17, 30)), utc(12, 28, 22, 0));
        // Exactly on a slot: the one after it.
        assert_eq!(next(&s, prev, utc(12, 28, 16, 0)), utc(12, 28, 22, 0));
        // An anchor still ahead is itself the next time.
        assert_eq!(next(&s, prev, utc(12, 28, 3, 0)), utc(12, 28, 4, 0));
    }

    #[test]
    fn days_later_today() {
        let s = daily("02:00");
        assert_eq!(next(&s, None, utc(12, 28, 1, 0)), utc(12, 28, 2, 0));
    }

    #[test]
    fn days_tomorrow_when_passed() {
        let s = daily("02:00");
        assert_eq!(next(&s, None, utc(12, 28, 2, 0)), utc(12, 29, 2, 0));
    }

    #[test]
    fn weekdays_skip_the_weekend() {
        let s = days(&[1, 2, 3, 4, 5], "06:00");
        // Friday 2027-01-01 to Monday 2027-01-04.
        let now = ms(&TimeZone::UTC, 2027, 1, 1, 7, 0);
        assert_eq!(next(&s, None, now), ms(&TimeZone::UTC, 2027, 1, 4, 6, 0));
    }

    #[test]
    fn one_day_a_week_waits_a_full_week() {
        let s = days(&[1], "02:00");
        let want = ms(&TimeZone::UTC, 2027, 1, 4, 2, 0);
        assert_eq!(next(&s, None, utc(12, 28, 2, 0)), want);
    }

    #[test]
    fn crosses_year_end() {
        let s = daily("02:00");
        let want = ms(&TimeZone::UTC, 2027, 1, 1, 2, 0);
        assert_eq!(next(&s, None, utc(12, 31, 3, 0)), want);
    }

    #[test]
    fn spring_gap_shifts() {
        let tz = TimeZone::get("Europe/London").unwrap();
        let now = ms(&tz, 2027, 3, 28, 0, 0);
        let got = next_due(&daily("01:30"), None, now, &tz).unwrap();
        // 02:30 BST is 01:30 UTC.
        assert_eq!(got, ms(&TimeZone::UTC, 2027, 3, 28, 1, 30));
    }

    #[test]
    fn autumn_repeat_runs_once() {
        let tz = TimeZone::get("Europe/London").unwrap();
        // The first 01:30 (BST) is 00:30 UTC.
        let now = ms(&TimeZone::UTC, 2027, 10, 31, 0, 30);
        let got = next_due(&daily("01:30"), None, now, &tz).unwrap();
        assert_eq!(got, ms(&tz, 2027, 11, 1, 1, 30));
    }

    #[test]
    fn validate_accepts_good_schedules() {
        for s in [
            Schedule::Hours { n: 1 },
            Schedule::Hours { n: 168 },
            daily("00:00"),
            days(&[7], "23:59"),
        ] {
            s.validate().unwrap();
        }
    }

    #[test]
    fn validate_rejects_bad_schedules() {
        for s in [
            Schedule::Hours { n: 0 },
            Schedule::Hours { n: 169 },
            days(&[], "02:00"),
            days(&[0], "02:00"),
            days(&[8], "02:00"),
            daily("25:00"),
            daily("02:60"),
            daily("2:00"),
            daily("+2:00"),
            daily(""),
        ] {
            assert!(s.validate().is_err(), "{s:?}");
        }
    }

    #[test]
    fn schedule_json_shape() {
        let json = serde_json::to_value(days(&[1], "02:00")).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"every": "days", "days": [1], "at": "02:00"})
        );
        let hours: Schedule = serde_json::from_str(r#"{"every":"hours","n":6}"#).unwrap();
        assert_eq!(hours, Schedule::Hours { n: 6 });
    }
}
