//! Claude Desktop's `plan-usage-history.json` as a free, last-resort usage
//! source (percentages only; reset times come from what we already know).
//!
//! Real v2 shape: `{"version":2,"samples":[{"t":<ms>,"org":"…","u":{"fh":27,"sd":55,"xu":0}}]}`
//! (`fh` = 5-hour %, `sd` = 7-day %). The v1 shape was never seen on disk;
//! it is read as the same fields directly on the sample (no `u`).

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::usage::{number, Usage, UsageSource, UsageWindow};

/// Samples older than this are not trusted.
pub const MAX_AGE_MS: u64 = 30 * 60_000;

/// Where the desktop app keeps it (macOS).
pub fn default_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join("Claude").join("plan-usage-history.json"))
}

/// A usable sample.
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopRead {
    pub usage: Usage,
    pub org: Option<String>,
}

/// The newest sample (of `known_org` when given) if it is under 30 min old
/// at `now_ms`. Reset times are carried from `prev`.
pub fn read_desktop_usage(
    path: &Path,
    now_ms: u64,
    prev: Option<&Usage>,
    known_org: Option<&str>,
) -> Option<DesktopRead> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let (t, sample) = v
        .get("samples")?
        .as_array()?
        .iter()
        .filter(|s| known_org.is_none_or(|o| s.get("org").and_then(Value::as_str) == Some(o)))
        .filter_map(|s| Some((s.get("t").and_then(Value::as_u64)?, s)))
        .max_by_key(|(t, _)| *t)?;
    if now_ms.saturating_sub(t) > MAX_AGE_MS {
        return None;
    }
    // v2 nests the percentages under `u`; v1 (assumed) has them on the sample.
    let u = sample.get("u").unwrap_or(sample);
    let window = |key: &str, prev: Option<&UsageWindow>| {
        let pct = number(u.get(key)?)?.clamp(0.0, 100.0);
        Some(UsageWindow {
            poll_only: false,
            pct,
            resets_at: prev.and_then(|w| w.resets_at),
        })
    };
    let five_hour = window("fh", prev.and_then(|p| p.five_hour.as_ref()));
    let seven_day = window("sd", prev.and_then(|p| p.seven_day.as_ref()));
    if five_hour.is_none() && seven_day.is_none() {
        return None;
    }
    Some(DesktopRead {
        usage: Usage {
            five_hour,
            seven_day,
            observed_ms: t,
            source: UsageSource::Desktop,
            no_session: false,
        },
        org: sample
            .get("org")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_795_980_988_402 + 5 * 60_000;

    fn write(dir: &tempfile::TempDir, json: &str) -> PathBuf {
        let p = dir.path().join("plan-usage-history.json");
        std::fs::write(&p, json).unwrap();
        p
    }

    fn prev() -> Usage {
        Usage {
            five_hour: Some(UsageWindow {
                poll_only: false,
                pct: 1.0,
                resets_at: Some(1_796_043_600),
            }),
            seven_day: Some(UsageWindow {
                poll_only: false,
                pct: 2.0,
                resets_at: Some(1_796_151_599),
            }),
            observed_ms: 1,
            source: UsageSource::ClaudeCode,
            no_session: false,
        }
    }

    const V2: &str = r#"{"version":2,"samples":[
        {"t":1795770383291,"org":"o1","u":{"fh":27,"sd":55,"xu":0}},
        {"t":1795980988402,"org":"o1","u":{"fh":17,"sd":71,"xu":0,"so":3}}]}"#;

    #[test]
    fn reads_v1_and_v2_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let r = read_desktop_usage(&write(&dir, V2), NOW, None, None).unwrap();
        assert_eq!(r.org.as_deref(), Some("o1"));
        assert_eq!(
            r.usage.five_hour,
            Some(UsageWindow {
                poll_only: false,
                pct: 17.0,
                resets_at: None
            })
        );
        assert_eq!(
            r.usage.seven_day,
            Some(UsageWindow {
                poll_only: false,
                pct: 71.0,
                resets_at: None
            })
        );
        assert_eq!(r.usage.observed_ms, 1_795_980_988_402);
        assert_eq!(r.usage.source, UsageSource::Desktop);
        let v1 = r#"{"version":1,"samples":[{"t":1795980988402,"fh":40,"sd":"60.5"}]}"#;
        let r = read_desktop_usage(&write(&dir, v1), NOW, None, None).unwrap();
        assert_eq!(r.usage.five_hour.unwrap().pct, 40.0);
        assert_eq!(r.usage.seven_day.unwrap().pct, 60.5);
        assert_eq!(r.org, None);
    }

    #[test]
    fn ignores_file_older_than_30_min() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(&dir, V2);
        assert!(read_desktop_usage(&p, 1_795_980_988_402 + MAX_AGE_MS, None, None).is_some());
        assert!(read_desktop_usage(&p, 1_795_980_988_402 + MAX_AGE_MS + 1, None, None).is_none());
    }

    #[test]
    fn ignores_other_org() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(&dir, V2);
        assert!(read_desktop_usage(&p, NOW, None, Some("someone-else")).is_none());
        assert!(read_desktop_usage(&p, NOW, None, Some("o1")).is_some());
        // The newest sample of the known org wins even when another org is newer.
        let mixed = r#"{"version":2,"samples":[
            {"t":1795980988402,"org":"o1","u":{"fh":17,"sd":71}},
            {"t":1795980999999,"org":"o2","u":{"fh":99,"sd":99}}]}"#;
        let r = read_desktop_usage(&write(&dir, mixed), NOW, None, Some("o1")).unwrap();
        assert_eq!(r.usage.five_hour.unwrap().pct, 17.0);
    }

    #[test]
    fn keeps_last_known_reset_times() {
        let dir = tempfile::tempdir().unwrap();
        let r = read_desktop_usage(&write(&dir, V2), NOW, Some(&prev()), None).unwrap();
        assert_eq!(
            r.usage.five_hour,
            Some(UsageWindow {
                poll_only: false,
                pct: 17.0,
                resets_at: Some(1_796_043_600)
            })
        );
        assert_eq!(
            r.usage.seven_day,
            Some(UsageWindow {
                poll_only: false,
                pct: 71.0,
                resets_at: Some(1_796_151_599)
            })
        );
    }

    #[test]
    fn garbage_or_missing_file_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_desktop_usage(&dir.path().join("nope.json"), NOW, None, None).is_none());
        for bad in [
            "",
            "{",
            "[]",
            r#"{"samples":"x"}"#,
            r#"{"samples":[]}"#,
            r#"{"samples":[{"t":"soon","u":{"fh":1}}]}"#,
            r#"{"samples":[{"t":1795980988402,"u":{"xu":1}}]}"#,
        ] {
            assert!(
                read_desktop_usage(&write(&dir, bad), NOW, None, None).is_none(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn percentages_are_clamped() {
        let dir = tempfile::tempdir().unwrap();
        let j = r#"{"samples":[{"t":1795980988402,"u":{"fh":250,"sd":-4}}]}"#;
        let r = read_desktop_usage(&write(&dir, j), NOW, None, None).unwrap();
        assert_eq!(r.usage.five_hour.unwrap().pct, 100.0);
        assert_eq!(r.usage.seven_day.unwrap().pct, 0.0);
    }
}
