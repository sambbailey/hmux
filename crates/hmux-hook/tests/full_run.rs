//! `hmux full-run` against a lock of its own.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn full_run(dir: &Path, script: &str) -> Child {
    Command::new(env!("CARGO_BIN_EXE_hmux-cli"))
        .args(["full-run", "--", "/bin/sh", "-c", script])
        .current_dir(dir)
        .env("HMUX_FULL_RUN_LOCK", dir.join("lock"))
        .env_remove("HMUX_FULL_RUN_HELD")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn wait_for(path: &Path) {
    let until = Instant::now() + Duration::from_secs(20);
    while !path.exists() {
        assert!(Instant::now() < until, "no {}", path.display());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn finished(mut child: Child) -> (Option<i32>, String) {
    let until = Instant::now() + Duration::from_secs(20);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > until {
            let _ = child.kill();
            panic!("full-run did not finish");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn the_second_run_waits_for_the_first() {
    let d = tempfile::tempdir().unwrap();
    let first = full_run(
        d.path(),
        "touch started; while [ ! -e go ]; do sleep 0.05; done; echo first >> log",
    );
    wait_for(&d.path().join("started"));
    let second = full_run(d.path(), "echo second >> log");
    std::thread::sleep(Duration::from_millis(500));
    assert!(!d.path().join("log").exists(), "the second did not wait");
    std::fs::write(d.path().join("go"), "").unwrap();
    assert_eq!(finished(first).0, Some(0));
    let (code, said) = finished(second);
    assert_eq!(code, Some(0));
    assert!(said.contains("waiting for another full run"), "{said}");
    let log = std::fs::read_to_string(d.path().join("log")).unwrap();
    assert_eq!(log, "first\nsecond\n");
}

#[test]
fn a_killed_run_frees_the_queue() {
    let d = tempfile::tempdir().unwrap();
    // `exec` so the kill leaves no shell behind.
    let mut first = full_run(d.path(), "touch started; exec sleep 5");
    wait_for(&d.path().join("started"));
    first.kill().unwrap();
    first.wait().unwrap();
    assert_eq!(finished(full_run(d.path(), "true")).0, Some(0));
}

#[test]
fn a_stopped_run_stops_its_command_and_frees_the_queue() {
    let d = tempfile::tempdir().unwrap();
    let first = full_run(d.path(), "touch started; exec sleep 60");
    wait_for(&d.path().join("started"));
    // SAFETY: our own child.
    unsafe { libc::kill(first.id() as i32, libc::SIGTERM) };
    assert_eq!(finished(first).0, Some(128 + libc::SIGTERM));
    assert_eq!(finished(full_run(d.path(), "true")).0, Some(0));
}

#[test]
fn a_run_inside_a_run_does_not_deadlock_and_codes_pass_through() {
    let d = tempfile::tempdir().unwrap();
    let cli = env!("CARGO_BIN_EXE_hmux-cli");
    let nested = format!("'{cli}' full-run -- /bin/sh -c 'exit 7'");
    assert_eq!(finished(full_run(d.path(), &nested)).0, Some(7));
}
