//! Poll Claude Code's own (experimental) `get_usage` control request.
//!
//! Everything that depends on that API lives in this file: the reply shape,
//! the method name, the process framing. See `docs/usage-probe-spike.md`.
//! hmux never reads tokens; Claude Code resolves its own login.

use serde_json::Value;

use crate::usage::{number, Usage, UsageSource, UsageWindow};

/// What one probe produced.
#[derive(Debug, Clone, PartialEq)]
pub enum ProbeOutcome {
    /// Fresh usage (`source == ClaudeCode`).
    Usage(Usage),
    /// Claude Code has no plan usage to give (logged out, API key, disabled).
    Unavailable,
    /// The usage endpoint answered 429.
    RateLimited { retry_after_secs: Option<u64> },
}

/// A per-model weekly window (`seven_day_opus`, `seven_day_sonnet`).
#[derive(Debug, Clone, PartialEq)]
pub struct ModelScoped {
    pub name: String,
    pub pct: f64,
    pub resets_at: Option<u64>,
}

/// Turn the inner `response` object of a successful `get_usage` reply into an
/// outcome. Never panics on unexpected shapes.
pub fn parse_reply(response: &Value, observed_ms: u64) -> ProbeOutcome {
    if response.get("rate_limits_available") == Some(&Value::Bool(false)) {
        return ProbeOutcome::Unavailable;
    }
    let Some(limits) = response.get("rate_limits").filter(|l| l.is_object()) else {
        return ProbeOutcome::Unavailable;
    };
    let five_hour = window(limits.get("five_hour"));
    let seven_day = window(limits.get("seven_day"));
    if five_hour.is_none() && seven_day.is_none() {
        return ProbeOutcome::Unavailable;
    }
    ProbeOutcome::Usage(Usage {
        five_hour,
        seven_day,
        observed_ms,
        source: UsageSource::ClaudeCode,
    })
}

/// Per-model weekly windows present (non-null) in the reply.
pub fn parse_model_scoped(response: &Value) -> Vec<ModelScoped> {
    let Some(limits) = response.get("rate_limits") else {
        return Vec::new();
    };
    [("opus", "seven_day_opus"), ("sonnet", "seven_day_sonnet")]
        .into_iter()
        .filter_map(|(name, key)| {
            window(limits.get(key)).map(|w| ModelScoped {
                name: name.to_string(),
                pct: w.pct,
                resets_at: w.resets_at,
            })
        })
        .collect()
}

/// Classify the text of an error `control_response`: 429 / rate-limit wording
/// → [`ProbeOutcome::RateLimited`] (with a `retry-after` seconds value when the
/// text carries one), anything else → [`ProbeOutcome::Unavailable`].
pub fn parse_error(message: &str) -> ProbeOutcome {
    let lower = message.to_ascii_lowercase();
    if !(lower.contains("429") || lower.contains("rate limit") || lower.contains("rate-limit")) {
        return ProbeOutcome::Unavailable;
    }
    let retry_after_secs = ["retry-after", "retry after"].iter().find_map(|k| {
        let rest = &lower[lower.find(k)? + k.len()..];
        let digits: String = rest
            .trim_start_matches(|c: char| !c.is_ascii_digit())
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        digits.parse().ok()
    });
    ProbeOutcome::RateLimited { retry_after_secs }
}

/// `{utilization, resets_at (ISO8601)}` → a window. `utilization` is a percent.
fn window(v: Option<&Value>) -> Option<UsageWindow> {
    let v = v?;
    let pct = number(v.get("utilization")?)?;
    Some(UsageWindow {
        pct: pct.clamp(0.0, 100.0),
        resets_at: v.get("resets_at").and_then(Value::as_str).and_then(iso8601_secs),
    })
}

/// `2026-11-30T13:00:00.116664+00:00` (fraction optional; `Z` or `±HH:MM`) →
/// Unix seconds. `None` for anything else or a date before 1970.
fn iso8601_secs(s: &str) -> Option<u64> {
    let (date, time) = s.trim().split_once(['T', ' '])?;
    let mut d = date.splitn(3, '-');
    let (y, m, day): (i64, i64, i64) =
        (d.next()?.parse().ok()?, d.next()?.parse().ok()?, d.next()?.parse().ok()?);
    let (clock, offset_secs) = match time.find(['Z', '+', '-']) {
        Some(i) if time[i..].starts_with('Z') => (&time[..i], 0),
        Some(i) => {
            let sign = if time[i..].starts_with('-') { -1 } else { 1 };
            let (oh, om) = time[i + 1..].split_once(':')?;
            (&time[..i], sign * (oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60))
        }
        None => (time, 0),
    };
    let mut t = clock.splitn(3, ':');
    let (hh, mm): (i64, i64) = (t.next()?.parse().ok()?, t.next()?.parse().ok()?);
    let ss: i64 = t.next()?.split('.').next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + hh * 3600 + mm * 60 + ss - offset_secs).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::UsageSource;

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/usage_reply_full.json")).unwrap()
    }

    fn json(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn parse_full_reply() {
        let ProbeOutcome::Usage(u) = parse_reply(&fixture(), 77) else {
            panic!("expected usage");
        };
        let five = u.five_hour.unwrap();
        assert_eq!(five.pct, 0.0);
        assert_eq!(five.resets_at, Some(1_796_043_600));
        let week = u.seven_day.unwrap();
        assert_eq!(week.pct, 76.0);
        assert_eq!(week.resets_at, Some(1_796_151_599));
        assert_eq!(u.observed_ms, 77);
        assert_eq!(u.source, UsageSource::ClaudeCode);
    }

    #[test]
    fn parse_one_window_null() {
        let r = json(
            r#"{"rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":12,"resets_at":"2026-11-30T14:00:00+00:00"},"seven_day":null}}"#,
        );
        let ProbeOutcome::Usage(u) = parse_reply(&r, 1) else { panic!("expected usage") };
        assert_eq!(u.five_hour.unwrap().resets_at, Some(1_796_047_200));
        assert_eq!(u.seven_day, None);
    }

    #[test]
    fn parse_model_scoped_rows() {
        let r = json(
            r#"{"rate_limits":{"five_hour":null,"seven_day":null,
                "seven_day_opus":{"utilization":41.5,"resets_at":"2026-11-30T14:00:00Z"},
                "seven_day_sonnet":{"utilization":3,"resets_at":null},
                "seven_day_cowork":null,"tangelo":null}}"#,
        );
        assert_eq!(
            parse_model_scoped(&r),
            vec![
                ModelScoped { name: "opus".into(), pct: 41.5, resets_at: Some(1_796_047_200) },
                ModelScoped { name: "sonnet".into(), pct: 3.0, resets_at: None },
            ]
        );
        assert!(parse_model_scoped(&fixture()).is_empty(), "all null in the fixture");
    }

    #[test]
    fn parse_unavailable_is_none() {
        for r in [
            r#"{"rate_limits_available":false,"rate_limits":null}"#,
            r#"{"rate_limits_available":true,"rate_limits":null}"#,
            r#"{"rate_limits":{"five_hour":null,"seven_day":null}}"#,
            r#"{}"#,
        ] {
            assert_eq!(parse_reply(&json(r), 1), ProbeOutcome::Unavailable, "{r}");
        }
    }

    #[test]
    fn parse_rate_limited_reads_retry_after() {
        assert_eq!(
            parse_error("Request failed with status 429 (retry-after: 90)"),
            ProbeOutcome::RateLimited { retry_after_secs: Some(90) }
        );
        assert_eq!(
            parse_error("rate limit exceeded"),
            ProbeOutcome::RateLimited { retry_after_secs: None }
        );
        assert_eq!(parse_error("something else broke"), ProbeOutcome::Unavailable);
    }

    #[test]
    fn parse_garbage_never_panics() {
        for r in [
            r#"null"#,
            r#"[1,2]"#,
            r#""text""#,
            r#"{"rate_limits":"x"}"#,
            r#"{"rate_limits":{"five_hour":[],"seven_day":7}}"#,
            r#"{"rate_limits":{"five_hour":{"utilization":{"a":1}}}}"#,
            r#"{"rate_limits":{"seven_day_opus":"?"}}"#,
        ] {
            let v = json(r);
            assert_eq!(parse_reply(&v, 1), ProbeOutcome::Unavailable, "{r}");
            assert!(parse_model_scoped(&v).is_empty(), "{r}");
        }
        // Tolerated oddities.
        let r = json(
            r#"{"rate_limits":{"five_hour":{"utilization":"73","resets_at":"not a date"},"seven_day":{"utilization":250,"resets_at":12}}}"#,
        );
        let ProbeOutcome::Usage(u) = parse_reply(&r, 1) else { panic!("expected usage") };
        let five = u.five_hour.unwrap();
        assert_eq!((five.pct, five.resets_at), (73.0, None));
        let week = u.seven_day.unwrap();
        assert_eq!((week.pct, week.resets_at), (100.0, None));
    }
}
