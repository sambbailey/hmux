//! Poll Claude Code's own (experimental) `get_usage` control request.
//!
//! Everything that depends on that API lives in this file: the reply shape,
//! the method name, the process framing. See `docs/usage-probe-spike.md`.
//! hmux never reads tokens; Claude Code resolves its own login.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{bail, Context};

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

/// How to spawn the probe.
#[derive(Debug, Clone)]
pub struct ProbeConfig {
    /// The `claude` executable.
    pub claude_bin: PathBuf,
    /// `PATH` for the child (the user's login PATH).
    pub path_env: String,
    /// Neutral working directory (the app data dir).
    pub cwd: PathBuf,
    /// Whole-probe deadline.
    pub timeout: Duration,
}

impl ProbeConfig {
    /// `claude` on the login PATH, 15 s timeout.
    pub fn new(cwd: &Path) -> ProbeConfig {
        ProbeConfig {
            claude_bin: PathBuf::from("claude"),
            path_env: crate::paths::login_path(),
            cwd: cwd.to_path_buf(),
            timeout: Duration::from_secs(15),
        }
    }
}

const INIT_REQUEST: &str =
    r#"{"type":"control_request","request_id":"init1","request":{"subtype":"initialize"}}"#;
const USAGE_REQUEST: &str = r#"{"type":"control_request","request_id":"u1","request":{"subtype":"get_usage","skip_behaviors":true}}"#;

/// Kills the child's process group and reaps it, whatever path we leave by.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        // process_group(0) made the child its own group leader.
        unsafe { libc::killpg(self.0.id() as i32, libc::SIGKILL) };
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Server data older than this is a cached reading, not a live one: Claude Code
/// answers from its cache, as a success, when its own usage fetch fails.
pub const STALE_DATA_SECS: u64 = 120;

/// Spawn `claude`, send `initialize` then `get_usage`, return the parsed
/// outcome. `now_ms` stamps `observed_ms` at probe start; a cached reading keeps
/// the time it was read. Always kills the child; never sends a user message.
pub fn run_probe(cfg: &ProbeConfig, now_ms: impl Fn() -> u64) -> anyhow::Result<ProbeOutcome> {
    run_probe_logged(cfg, now_ms, &|_| {})
}

/// [`run_probe`], reporting why a reply gave no usage (the error text, or
/// what the reply lacked) and when its data is over [`STALE_DATA_SECS`] old.
pub fn run_probe_logged(
    cfg: &ProbeConfig,
    now_ms: impl Fn() -> u64,
    log: &dyn Fn(String),
) -> anyhow::Result<ProbeOutcome> {
    let observed_ms = now_ms();
    let deadline = Instant::now() + cfg.timeout;
    let mut cmd = Command::new(&cfg.claude_bin);
    cmd.args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--strict-mcp-config",
        "--settings",
        r#"{"disableAllHooks":true}"#,
    ])
    .current_dir(&cfg.cwd)
    .env("PATH", &cfg.path_env)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .process_group(0);
    for (k, _) in std::env::vars_os() {
        let name = k.to_string_lossy();
        if ["HMUX_", "MAVVY_", "AGMEN_"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            cmd.env_remove(&k);
        }
    }
    let mut child = ChildGuard(
        cmd.spawn()
            .with_context(|| format!("spawning {}", cfg.claude_bin.display()))?,
    );
    let stdout = child.0.stdout.take().context("no stdout")?;
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    {
        let stdin = child.0.stdin.as_mut().context("no stdin")?;
        writeln!(stdin, "{INIT_REQUEST}")
            .and_then(|_| writeln!(stdin, "{USAGE_REQUEST}"))
            .and_then(|_| stdin.flush())
            .context("claude closed stdin before the requests were sent")?;
    }
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = match rx.recv_timeout(left) {
            Ok(l) => l,
            Err(RecvTimeoutError::Timeout) => {
                bail!("claude did not answer get_usage in {:?}", cfg.timeout)
            }
            Err(RecvTimeoutError::Disconnected) => bail!("claude exited without a get_usage reply"),
        };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let resp = &v["response"];
        if v["type"] != "control_response" || resp["request_id"] != "u1" {
            continue;
        }
        if resp["subtype"] != "success" {
            let error = resp["error"].as_str().unwrap_or(&line);
            log(format!("get_usage error: {}", clip(error)));
            return Ok(parse_error(error));
        }
        let reply = &resp["response"];
        let mut outcome = parse_reply(reply, observed_ms);
        match &mut outcome {
            ProbeOutcome::Usage(u) => {
                let now = now_ms();
                if let Some(age) = data_age_secs(reply, now).filter(|a| *a > STALE_DATA_SECS) {
                    log(format!("get_usage data is {age}s old"));
                    u.observed_ms = (now / 1000).saturating_sub(age) * 1000;
                }
            }
            _ => log(format!(
                "get_usage gave no usage: {}",
                describe_unavailable(reply)
            )),
        }
        return Ok(outcome);
    }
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
        no_session: five_hour.is_none() && seven_day.is_some(),
        five_hour,
        seven_day,
        observed_ms,
        source: UsageSource::ClaudeCode,
    })
}

/// Seconds between the server's `rate_limits.seven_day_breakdown.as_of` and `now_ms`
/// (0 when the server is ahead). `None` without that field.
pub fn data_age_secs(response: &Value, now_ms: u64) -> Option<u64> {
    let as_of = iso8601_secs(
        response
            .get("rate_limits")?
            .get("seven_day_breakdown")?
            .get("as_of")?
            .as_str()?,
    )?;
    Some((now_ms / 1000).saturating_sub(as_of))
}

/// Why a successful reply held no usage, for the event log.
pub fn describe_unavailable(response: &Value) -> String {
    let field = |k: &str| match response.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => "?".to_string(),
    };
    let limits = match response.get("rate_limits") {
        Some(l) if l.is_object() => "no windows",
        _ => "missing",
    };
    format!(
        "rate_limits_available={} subscription_type={} rate_limits={limits}",
        field("rate_limits_available"),
        field("subscription_type"),
    )
}

/// At most 300 characters, for log lines.
fn clip(s: &str) -> String {
    s.chars().take(300).collect()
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
        poll_only: false,
        pct: pct.clamp(0.0, 100.0),
        resets_at: v
            .get("resets_at")
            .and_then(Value::as_str)
            .and_then(iso8601_secs),
    })
}

/// `2026-11-30T13:00:00.116664+00:00` (fraction optional; `Z` or `±HH:MM`) →
/// Unix seconds. `None` for anything else or a date before 1970.
fn iso8601_secs(s: &str) -> Option<u64> {
    let (date, time) = s.trim().split_once(['T', ' '])?;
    let mut d = date.splitn(3, '-');
    let (y, m, day): (i64, i64, i64) = (
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
        d.next()?.parse().ok()?,
    );
    let (clock, offset_secs) = match time.find(['Z', '+', '-']) {
        Some(i) if time[i..].starts_with('Z') => (&time[..i], 0),
        Some(i) => {
            let sign = if time[i..].starts_with('-') { -1 } else { 1 };
            let (oh, om) = time[i + 1..].split_once(':')?;
            (
                &time[..i],
                sign * (oh.parse::<i64>().ok()? * 3600 + om.parse::<i64>().ok()? * 60),
            )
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
        let ProbeOutcome::Usage(u) = parse_reply(&r, 1) else {
            panic!("expected usage")
        };
        assert_eq!(u.five_hour.unwrap().resets_at, Some(1_796_047_200));
        assert_eq!(u.seven_day, None);
    }

    #[test]
    fn parse_reply_without_a_session_window() {
        let no_session = |r: &Value| match parse_reply(r, 1) {
            ProbeOutcome::Usage(u) => u.no_session,
            other => panic!("expected usage, got {other:?}"),
        };
        let week = r#""seven_day":{"utilization":20,"resets_at":null}"#;
        for limits in [format!(r#""five_hour":null,{week}"#), week.to_string()] {
            assert!(no_session(&json(&format!(
                r#"{{"rate_limits":{{{limits}}}}}"#
            ))));
        }
        assert!(!no_session(&fixture()));
        assert!(!no_session(&json(
            r#"{"rate_limits":{"five_hour":{"utilization":0,"resets_at":null}}}"#
        )));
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
                ModelScoped {
                    name: "opus".into(),
                    pct: 41.5,
                    resets_at: Some(1_796_047_200)
                },
                ModelScoped {
                    name: "sonnet".into(),
                    pct: 3.0,
                    resets_at: None
                },
            ]
        );
        assert!(
            parse_model_scoped(&fixture()).is_empty(),
            "all null in the fixture"
        );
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
            ProbeOutcome::RateLimited {
                retry_after_secs: Some(90)
            }
        );
        assert_eq!(
            parse_error("rate limit exceeded"),
            ProbeOutcome::RateLimited {
                retry_after_secs: None
            }
        );
        assert_eq!(
            parse_error("something else broke"),
            ProbeOutcome::Unavailable
        );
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
        let ProbeOutcome::Usage(u) = parse_reply(&r, 1) else {
            panic!("expected usage")
        };
        let five = u.five_hour.unwrap();
        assert_eq!((five.pct, five.resets_at), (73.0, None));
        let week = u.seven_day.unwrap();
        assert_eq!((week.pct, week.resets_at), (100.0, None));
    }

    #[test]
    fn data_age_from_breakdown_as_of() {
        let r = json(
            r#"{"rate_limits":{"seven_day_breakdown":{"as_of":"2026-11-30T14:00:00.490590+00:00"}}}"#,
        );
        assert_eq!(data_age_secs(&r, 1_796_047_200_000 + 125_000), Some(125));
        assert_eq!(
            data_age_secs(&r, 1_796_047_200_000 - 5_000),
            Some(0),
            "clock skew"
        );
        assert!(
            data_age_secs(&fixture(), u64::MAX).is_some(),
            "found in a real reply"
        );
        assert_eq!(data_age_secs(&json(r#"{}"#), 1), None);
        assert_eq!(
            data_age_secs(&json(r#"{"rate_limits":{"seven_day_breakdown":null}}"#), 1),
            None
        );
    }

    #[test]
    fn describe_no_limits_reply() {
        let r = json(r#"{"subscription_type":"pro","rate_limits_available":false}"#);
        assert_eq!(
            describe_unavailable(&r),
            "rate_limits_available=false subscription_type=pro rate_limits=missing"
        );
        let r = json(r#"{"rate_limits":{"five_hour":null,"seven_day":null}}"#);
        assert_eq!(
            describe_unavailable(&r),
            "rate_limits_available=? subscription_type=? rate_limits=no windows"
        );
    }
}
