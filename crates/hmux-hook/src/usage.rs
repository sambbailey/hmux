//! `hmux-hook usage`: read the statusLine JSON on stdin, extract the plan
//! usage, send it to the app, or — when the app is down — save it to
//! `<data dir>/usage.json` for the next launch. Never relaunches the app,
//! never spools, never writes stdout, and needs no `HMUX_AGENT_ID` (the
//! statusline runs for every Claude session; usage is account-wide). When
//! `HMUX_AGENT_ID` is set (inside an hmux agent) the same line also carries
//! that agent's current model.

use std::path::{Path, PathBuf};
use std::time::Duration;

use hmux_core::ipc::{self, UsageMessage};
use hmux_core::paths::Paths;
use hmux_core::usage;

pub const ARG: &str = "usage";
/// The statusline payload is small; anything bigger is not it.
pub const STDIN_CAP: u64 = 1024 * 1024;
/// Keep the statusline fast.
const SEND_TIMEOUT: Duration = Duration::from_millis(30);

pub fn run() {
    let Some(input) = crate::read_stdin(STDIN_CAP) else {
        return;
    };
    forward(&input);
}

/// Forward the plan usage in a statusline payload (shared with
/// `hmux-hook statusline`), plus the agent's current model when run inside
/// an hmux agent (`HMUX_AGENT_ID`). Neither in it → nothing happens.
pub fn forward(input: &[u8]) {
    let agent = hmux_core::env::var("AGENT_ID");
    let Some(msg) = message(input, agent, crate::now_ms()) else {
        return;
    };
    let (socket, file) = targets();
    deliver_msg(&msg, &socket, &file);
}

/// The line to send for a statusline payload: its usage, and — with
/// `agent_id` — the agent's model (`model.id`, `model.display_name`).
/// `None` when there is nothing to send.
pub fn message(input: &[u8], agent_id: Option<String>, now_ms: u64) -> Option<UsageMessage> {
    let v: serde_json::Value = serde_json::from_slice(input).ok()?;
    let text = |key: &str| {
        v.get("model")
            .and_then(|m| m.get(key))
            .and_then(|s| s.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let mut msg = UsageMessage {
        usage: usage::from_statusline_value(&v, now_ms),
        ..Default::default()
    };
    if let Some(id) = agent_id.filter(|id| !id.is_empty()) {
        msg.model_id = text("id");
        msg.model_display = text("display_name");
        msg.effort = v
            .get("effort")
            .and_then(|e| e.get("level"))
            .and_then(|l| l.as_str())
            .filter(|l| hmux_core::models::valid_effort(l))
            .map(str::to_string);
        msg.context_pct = v
            .get("context_window")
            .and_then(|c| c.get("used_percentage"))
            .and_then(|p| p.as_f64())
            .filter(|p| p.is_finite() && *p >= 0.0)
            .map(|p| p.min(100.0));
        msg.context_window = v
            .get("context_window")
            .and_then(|c| c.get("context_window_size"))
            .and_then(|w| w.as_u64())
            .filter(|w| *w > 0);
        if msg.model_id.is_some()
            || msg.model_display.is_some()
            || msg.effort.is_some()
            || msg.context_pct.is_some()
        {
            msg.agent_id = Some(id);
        }
    }
    (msg.usage.is_some() || msg.agent_id.is_some()).then_some(msg)
}

/// Socket and fallback file. Inside an hmux agent `HMUX_SOCKET`/`HMUX_SPOOL`
/// point at the running app's; elsewhere the data-dir default
/// (`HMUX_DATA_DIR` or the platform data dir) is used.
fn targets() -> (PathBuf, PathBuf) {
    let paths = Paths::from_env().ok();
    let socket = hmux_core::env::var_os("SOCKET")
        .map(PathBuf::from)
        .or_else(|| paths.as_ref().map(|p| p.socket.clone()))
        .unwrap_or_default();
    let file = hmux_core::env::var_os("SPOOL")
        .and_then(|s| PathBuf::from(s).parent().map(|d| d.join("usage.json")))
        .or_else(|| paths.as_ref().map(|p| p.usage.clone()))
        .unwrap_or_default();
    (socket, file)
}

/// Send `msg` over the socket; on failure write its usage (if any) to the
/// file, only if newer. The model part needs a live app (it is in-memory
/// state there, and the next statusline update re-sends it anyway).
pub fn deliver_msg(msg: &UsageMessage, socket: &Path, file: &Path) {
    if !socket.as_os_str().is_empty() && ipc::send(socket, msg, SEND_TIMEOUT).is_ok() {
        return;
    }
    let Some(u) = &msg.usage else {
        return;
    };
    if file.as_os_str().is_empty() {
        return;
    }
    if let Err(e) = usage::save_if_newer(file, u) {
        eprintln!("hmux-hook usage: could not save {}: {e}", file.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmux_core::ipc::HookServer;
    use hmux_core::usage::{Usage, UsageWindow};
    use std::sync::{mpsc, Mutex};

    /// Plain usage, as an older hook (or a non-agent statusline) sends it.
    fn deliver(u: &Usage, socket: &Path, file: &Path) {
        let msg = UsageMessage {
            usage: Some(u.clone()),
            ..Default::default()
        };
        deliver_msg(&msg, socket, file);
    }

    fn sample(ms: u64) -> Usage {
        Usage {
            five_hour: Some(UsageWindow {
                poll_only: false,
                pct: 26.0,
                resets_at: Some(1_764_445_800),
            }),
            seven_day: Some(UsageWindow {
                poll_only: false,
                pct: 71.0,
                resets_at: None,
            }),
            observed_ms: ms,
            source: usage::UsageSource::default(),
            no_session: false,
        }
    }

    #[test]
    fn sends_to_live_app_without_touching_file() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let file = dir.path().join("usage.json");
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let _h = HookServer::bind(&sock).unwrap().spawn_with(
            |_| {},
            move |u| {
                let _ = tx.lock().unwrap().send(u);
            },
        );
        deliver(&sample(5), &sock, &file);
        let got = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(got.usage, Some(sample(5)));
        assert_eq!(got.agent_id, None);
        assert!(!file.exists());
    }

    const PAYLOAD: &str = r#"{"session_id":"s","model":{"id":"claude-opus-5-5","display_name":"Opus 5.5"},
        "rate_limits":{"five_hour":{"used_percentage":26,"resets_at":1764445800}}}"#;

    #[test]
    fn message_carries_model_only_inside_an_agent() {
        let m = message(PAYLOAD.as_bytes(), None, 9).unwrap();
        assert!(m.usage.is_some());
        assert_eq!(
            (m.agent_id, m.model_id, m.model_display),
            (None, None, None)
        );

        let m = message(PAYLOAD.as_bytes(), Some("a000001".into()), 9).unwrap();
        assert_eq!(m.usage.as_ref().unwrap().observed_ms, 9);
        assert_eq!(m.agent_id.as_deref(), Some("a000001"));
        assert_eq!(m.model_id.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(m.model_display.as_deref(), Some("Opus 5.5"));
    }

    #[test]
    fn message_model_without_usage_and_nothing_cases() {
        let no_limits = br#"{"model":{"id":"claude-sonnet-4-5","display_name":"Sonnet 4.5"}}"#;
        let m = message(no_limits, Some("a1".into()), 1).unwrap();
        assert_eq!(m.usage, None);
        assert_eq!(m.model_display.as_deref(), Some("Sonnet 4.5"));
        assert_eq!(message(no_limits, None, 1), None, "no usage, no agent");
        assert_eq!(
            message(br#"{"model":{"id":" "}}"#, Some("a1".into()), 1),
            None
        );
        assert_eq!(message(b"not json", Some("a1".into()), 1), None);
        assert_eq!(message(no_limits, Some(String::new()), 1), None);
    }

    #[test]
    fn model_only_message_reaches_app_and_never_writes_file() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("hmux.sock");
        let file = dir.path().join("usage.json");
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let _h = HookServer::bind(&sock).unwrap().spawn_with(
            |_| {},
            move |u| {
                let _ = tx.lock().unwrap().send(u);
            },
        );
        let msg = message(
            br#"{"model":{"display_name":"Haiku 4.5"}}"#,
            Some("a1".into()),
            1,
        )
        .unwrap();
        deliver_msg(&msg, &sock, &file);
        assert_eq!(rx.recv_timeout(Duration::from_secs(1)).unwrap(), msg);
        deliver_msg(&msg, &dir.path().join("none.sock"), &file);
        assert!(!file.exists(), "no usage → nothing saved");
    }

    #[test]
    fn app_down_writes_file_newest_wins() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("none.sock");
        let file = dir.path().join("usage.json");
        deliver(&sample(10), &sock, &file);
        assert_eq!(usage::load(&file), Some(sample(10)));
        deliver(&sample(3), &sock, &file);
        assert_eq!(usage::load(&file), Some(sample(10)), "older ignored");
        assert!(!dir.path().join("spool.jsonl").exists(), "never spools");
    }

    #[test]
    fn effort_level_is_forwarded_with_agent_id() {
        let p = br#"{"model":{"id":"claude-opus-5-5","display_name":"Opus 5.5"},"effort":{"level":"xhigh"}}"#;
        let m = message(p, Some("a1".into()), 1).unwrap();
        assert_eq!(m.effort.as_deref(), Some("xhigh"));
        assert_eq!(m.agent_id.as_deref(), Some("a1"));
        assert_eq!(m.model_display.as_deref(), Some("Opus 5.5"));
    }

    #[test]
    fn effort_without_agent_id_is_dropped() {
        let p = br#"{"effort":{"level":"high"},"rate_limits":{"five_hour":{"used_percentage":1,"resets_at":5}}}"#;
        let m = message(p, None, 1).unwrap();
        assert_eq!(m.effort, None);
        assert_eq!(m.agent_id, None);
    }

    #[test]
    fn unknown_effort_level_is_ignored() {
        for bad in [
            r#"{"effort":{"level":"ultracode"}}"#,
            r#"{"effort":{"level":""}}"#,
            r#"{"effort":{"level":3}}"#,
            r#"{"effort":"high"}"#,
            r#"{"effort":{}}"#,
        ] {
            assert_eq!(message(bad.as_bytes(), Some("a1".into()), 1), None, "{bad}");
        }
    }

    #[test]
    fn effort_only_line_still_carries_agent_id() {
        let m = message(br#"{"effort":{"level":"low"}}"#, Some("a1".into()), 1).unwrap();
        assert_eq!(m.usage, None);
        assert_eq!(m.agent_id.as_deref(), Some("a1"));
        assert_eq!(m.effort.as_deref(), Some("low"));
    }

    #[test]
    fn context_percentage_is_forwarded_with_agent_id() {
        let p = br#"{"model":{"id":"claude-opus-5-5","display_name":"Opus 5.5"},"context_window":{"used_percentage":6.4}}"#;
        let m = message(p, Some("a1".into()), 1).unwrap();
        assert_eq!(m.context_pct, Some(6.4));
        assert_eq!(m.agent_id.as_deref(), Some("a1"));
        assert_eq!(m.model_display.as_deref(), Some("Opus 5.5"));
    }

    #[test]
    fn context_window_size_is_forwarded() {
        let p = br#"{"model":{"id":"claude-opus-5-5"},"context_window":{"used_percentage":6,"context_window_size":400000}}"#;
        let m = message(p, Some("a1".into()), 1).unwrap();
        assert_eq!(m.model_window(), Some(("claude-opus-5-5", 400_000)));
        for bad in ["0", "-5", "\"big\"", "null", "1.5"] {
            let raw = format!(
                r#"{{"model":{{"id":"x"}},"context_window":{{"context_window_size":{bad}}}}}"#
            );
            let m = message(raw.as_bytes(), Some("a1".into()), 1).unwrap();
            assert_eq!(m.context_window, None, "{raw}");
        }
    }

    #[test]
    fn context_without_agent_id_is_dropped() {
        let p = br#"{"context_window":{"used_percentage":50},"rate_limits":{"five_hour":{"used_percentage":1,"resets_at":5}}}"#;
        let m = message(p, None, 1).unwrap();
        assert_eq!((m.context_pct, m.agent_id), (None, None));
    }

    #[test]
    fn context_null_string_nan_negative_over_100() {
        let line = |ctx: &str| {
            format!(
                r#"{{"model":{{"display_name":"Opus"}},"context_window":{{"used_percentage":{ctx}}}}}"#
            )
        };
        for (raw, want) in [
            ("null", None),
            ("\"x\"", None),
            ("-5", None),
            ("140", Some(100.0)),
            ("0", Some(0.0)),
            ("100", Some(100.0)),
        ] {
            let m = message(line(raw).as_bytes(), Some("a1".into()), 1).unwrap();
            assert_eq!(m.context_pct, want, "{raw}");
            assert_eq!(
                m.model_display.as_deref(),
                Some("Opus"),
                "the model still travels: {raw}"
            );
        }
    }

    #[test]
    fn payload_without_context_window_leaves_it_unset() {
        let m = message(
            br#"{"model":{"display_name":"Opus"}}"#,
            Some("a1".into()),
            1,
        )
        .unwrap();
        assert_eq!(m.context_pct, None);
        let m = message(
            br#"{"model":{"display_name":"Opus"},"context_window":{}}"#,
            Some("a1".into()),
            1,
        )
        .unwrap();
        assert_eq!(m.context_pct, None);
    }

    #[test]
    fn context_only_line_still_carries_agent_id() {
        let m = message(
            br#"{"context_window":{"used_percentage":12}}"#,
            Some("a1".into()),
            1,
        )
        .unwrap();
        assert_eq!(
            (m.agent_id.as_deref(), m.context_pct, m.usage),
            (Some("a1"), Some(12.0), None)
        );
    }
}
