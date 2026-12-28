//! Whether a hook that finds no app opens one. `HMUX_RELAUNCH_CMD` stands in
//! for the app.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A permission prompt of an agent whose app does not answer. Whether the
/// app was opened within `within`.
fn opens_the_app(dir: &Path, within: Duration) -> bool {
    let opened = dir.join("opened");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hmux-hook"));
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if ["HMUX_", "MAVVY_", "AGMEN_"]
            .iter()
            .any(|p| name.starts_with(p))
        {
            cmd.env_remove(&key);
        }
    }
    let mut child = cmd
        .arg("PermissionRequest")
        .env("HMUX_AGENT_ID", "a1")
        .env("HMUX_SOCKET", dir.join("hmux.sock"))
        .env("HMUX_SPOOL", dir.join("spool.jsonl"))
        .env("HMUX_RELAUNCH_CMD", format!("touch '{}'", opened.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(br#"{"tool_name":"Bash"}"#).unwrap();
    drop(stdin);
    assert!(child.wait().unwrap().success());
    assert!(dir.join("spool.jsonl").exists(), "kept for the next start");
    let end = Instant::now() + within;
    while Instant::now() < end && !opened.exists() {
        std::thread::sleep(Duration::from_millis(20));
    }
    opened.exists()
}

#[test]
fn agents_of_a_server_never_open_the_app() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("server-owned"), "").unwrap();
    assert!(!opens_the_app(dir.path(), Duration::from_secs(2)));
}

#[test]
fn without_a_server_it_opens_as_before() {
    let dir = tempfile::tempdir().unwrap();
    assert!(opens_the_app(dir.path(), Duration::from_secs(10)));
}
