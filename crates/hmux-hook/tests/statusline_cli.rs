//! `hmux-hook statusline` as a process: one line on stdout, exit 0, fast,
//! and the usage forwarded like `hmux-hook usage`.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn run(
    data_dir: &std::path::Path,
    home: &std::path::Path,
    stdin: &[u8],
) -> (std::process::Output, Duration) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hmux-hook"));
    cmd.arg("statusline")
        .env("HMUX_DATA_DIR", data_dir)
        .env("HOME", home)
        .current_dir(home);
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

fn plain(b: &[u8]) -> String {
    let s = String::from_utf8_lossy(b);
    let mut out = String::new();
    let mut esc = false;
    for c in s.chars() {
        match (esc, c) {
            (false, '\x1b') => esc = true,
            (true, 'm') => esc = false,
            (true, _) => {}
            (false, c) => out.push(c),
        }
    }
    out
}

#[test]
fn prints_one_line_and_forwards_usage() {
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let home_path = home.path().canonicalize().unwrap();
    let proj = home_path.join("Developer").join("Remux");
    std::fs::create_dir_all(proj.join(".git")).unwrap();
    std::fs::write(proj.join(".git/HEAD"), "ref: refs/heads/master\n").unwrap();
    let payload = serde_json::json!({
        "workspace": {"current_dir": proj},
        "model": {"display_name": "Opus 5.5"},
        "context_window": {"used_percentage": 7},
        "rate_limits": {
            "five_hour": {"used_percentage": 26, "resets_at": 4_102_444_800u64},
            "seven_day": {"used_percentage": 71}
        }
    });
    let (out, took) = run(data.path(), &home_path, payload.to_string().as_bytes());
    assert!(out.status.success());
    assert!(took < Duration::from_millis(1000), "took {took:?}");
    let text = plain(&out.stdout);
    assert_eq!(text.lines().count(), 1, "{text:?}");
    let line = text.trim_end();
    // Fake .git (no objects): git status fails → no dirty star.
    assert!(
        line.starts_with("~/Developer/Remux (master) · Opus 5.5 · ctx 7% · 5h 26% ↻"),
        "{line}"
    );
    assert!(line.ends_with(" · wk 71%"), "{line}");
    let saved = hmux_core::usage::load(&data.path().join("usage.json")).expect("usage.json");
    assert_eq!(saved.five_hour.unwrap().pct, 26.0);
}

#[test]
fn garbage_still_prints_a_minimal_line() {
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    for bad in [&b""[..], b"garbage", b"{\"rate_limits\":{}}", b"[1]"] {
        let (out, _) = run(data.path(), home.path(), bad);
        assert!(out.status.success());
        let text = plain(&out.stdout);
        assert_eq!(text.lines().count(), 1, "{text:?}");
        assert!(!text.trim().is_empty());
    }
    assert!(!data.path().join("usage.json").exists());
}
