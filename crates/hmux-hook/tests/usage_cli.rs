//! `hmux-hook usage` as a process: silent, exit 0, fast, no agent id needed.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PAYLOAD: &str = r#"{"session_id":"s","rate_limits":{"five_hour":{"used_percentage":26,"resets_at":1764445800},"seven_day":{"used_percentage":71.5,"resets_at":1764576000}}}"#;

fn run(data_dir: &std::path::Path, stdin: &[u8]) -> (std::process::Output, Duration) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hmux-hook"));
    cmd.arg("usage").env("HMUX_DATA_DIR", data_dir);
    for p in ["HMUX_", "MAVVY_", "AGMEN_"] {
        for s in ["AGENT_ID", "SOCKET", "SPOOL", "RELAUNCH_CMD"] {
            cmd.env_remove(format!("{p}{s}"));
        }
    }
    let start = Instant::now();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    (out, start.elapsed())
}

#[test]
fn writes_usage_file_when_app_is_down() {
    let dir = tempfile::tempdir().unwrap();
    let (out, took) = run(dir.path(), PAYLOAD.as_bytes());
    assert!(out.status.success());
    assert!(out.stdout.is_empty(), "stdout must stay empty");
    assert!(took < Duration::from_millis(500), "took {took:?}");
    let saved = hmux_core::usage::load(&dir.path().join("usage.json")).expect("usage.json");
    assert_eq!(saved.five_hour.unwrap().pct, 26.0);
    assert_eq!(saved.seven_day.unwrap().resets_at, Some(1764576000));
    let names: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        names,
        vec![std::ffi::OsString::from("usage.json")],
        "no spool, no temp"
    );
}

#[test]
fn garbage_is_a_silent_noop() {
    let dir = tempfile::tempdir().unwrap();
    for bad in [&b""[..], b"garbage", b"{\"rate_limits\":{}}"] {
        let (out, _) = run(dir.path(), bad);
        assert!(out.status.success());
        assert!(out.stdout.is_empty());
    }
    assert!(!dir.path().join("usage.json").exists());
}
