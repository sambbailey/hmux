//! `hmux full-run` against a lock of its own.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn full_run(dir: &Path, script: &str) -> Child {
    full_run_with(dir, script, &[])
}

fn full_run_with(dir: &Path, script: &str, envs: &[(&str, &str)]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_hmux-cli"))
        .args(["full-run", "--", "/bin/sh", "-c", script])
        .current_dir(dir)
        .env("HMUX_FULL_RUN_LOCK", dir.join("lock"))
        .env("HMUX_MACHINE_CONF", dir.join("machine.conf"))
        .env_remove("HMUX_FULL_RUN_HELD")
        .env_remove("HMUX_FULL_RUN_SLOT")
        .env_remove("HMUX_FULL_RUNS")
        .envs(envs.iter().copied())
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

/// Says which slot it is in, then holds it until `go` exists.
fn holding(dir: &Path, name: &str) -> String {
    format!(
        "echo $HMUX_FULL_RUN_SLOT > {name}; while [ ! -e '{}' ]; do sleep 0.05; done",
        dir.join("go").display()
    )
}

fn slot_of(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    let until = Instant::now() + Duration::from_secs(20);
    loop {
        match std::fs::read_to_string(&path) {
            Ok(text) if text.ends_with('\n') => return text.trim().to_string(),
            _ => assert!(Instant::now() < until, "no {}", path.display()),
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn two_slots_run_together_and_a_third_waits() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("machine.conf"), "HMUX_FULL_RUNS=2\n").unwrap();
    let first = full_run(d.path(), &holding(d.path(), "a"));
    assert_eq!(slot_of(d.path(), "a"), "1");
    let second = full_run(d.path(), &holding(d.path(), "b"));
    assert_eq!(slot_of(d.path(), "b"), "2");
    let third = full_run(d.path(), "touch third");
    std::thread::sleep(Duration::from_millis(500));
    assert!(!d.path().join("third").exists(), "the third did not wait");
    std::fs::write(d.path().join("go"), "").unwrap();
    assert_eq!(finished(first).0, Some(0));
    assert_eq!(finished(second).0, Some(0));
    assert_eq!(finished(third).0, Some(0));
    assert!(d.path().join("third").exists());
}

#[test]
fn the_environment_beats_the_file_and_a_bad_value_is_one() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("machine.conf"), "HMUX_FULL_RUNS=2\n").unwrap();
    for (runs, noted) in [("1", false), ("many", true)] {
        let env = [("HMUX_FULL_RUNS", runs)];
        let _ = std::fs::remove_file(d.path().join("go"));
        let _ = std::fs::remove_file(d.path().join("a"));
        let first = full_run_with(d.path(), &holding(d.path(), "a"), &env);
        slot_of(d.path(), "a");
        let second = full_run_with(d.path(), "true", &env);
        std::thread::sleep(Duration::from_millis(500));
        std::fs::write(d.path().join("go"), "").unwrap();
        assert_eq!(finished(first).0, Some(0));
        let (code, said) = finished(second);
        assert_eq!(code, Some(0));
        assert!(said.contains("waiting for another full run"), "{said}");
        let note = "HMUX_FULL_RUNS=many is not 1 to 8: using 1";
        assert_eq!(said.contains(note), noted, "{said}");
    }
}

#[test]
fn a_killed_run_frees_the_second_slot() {
    let d = tempfile::tempdir().unwrap();
    let env = [("HMUX_FULL_RUNS", "2")];
    let first = full_run_with(d.path(), &holding(d.path(), "a"), &env);
    assert_eq!(slot_of(d.path(), "a"), "1");
    // `exec` so the kill leaves no shell behind.
    let mut second = full_run_with(d.path(), "echo $HMUX_FULL_RUN_SLOT > b; exec sleep 5", &env);
    assert_eq!(slot_of(d.path(), "b"), "2");
    second.kill().unwrap();
    second.wait().unwrap();
    let third = full_run_with(d.path(), "echo $HMUX_FULL_RUN_SLOT > c", &env);
    assert_eq!(finished(third).0, Some(0));
    assert_eq!(slot_of(d.path(), "c"), "2");
    std::fs::write(d.path().join("go"), "").unwrap();
    assert_eq!(finished(first).0, Some(0));
}

#[test]
fn a_run_inside_the_second_slot_does_not_wait() {
    let d = tempfile::tempdir().unwrap();
    let env = [("HMUX_FULL_RUNS", "2")];
    let first = full_run_with(d.path(), &holding(d.path(), "a"), &env);
    slot_of(d.path(), "a");
    let cli = env!("CARGO_BIN_EXE_hmux-cli");
    let nested = format!("'{cli}' full-run -- /bin/sh -c 'exit 7'");
    assert_eq!(finished(full_run_with(d.path(), &nested, &env)).0, Some(7));
    std::fs::write(d.path().join("go"), "").unwrap();
    assert_eq!(finished(first).0, Some(0));
}

#[test]
fn a_waiting_run_starts_when_the_number_goes_up() {
    let d = tempfile::tempdir().unwrap();
    let conf = d.path().join("machine.conf");
    std::fs::write(&conf, "# mine\nHMUX_FULL_RUNS=1\n").unwrap();
    let first = full_run(
        d.path(),
        "touch started; while [ ! -e go ]; do sleep 0.05; done",
    );
    wait_for(&d.path().join("started"));
    let second = full_run(d.path(), "echo \"$HMUX_FULL_RUN_SLOT\" > second");
    std::thread::sleep(Duration::from_millis(500));
    assert!(!d.path().join("second").exists(), "the second did not wait");
    hmux_core::full_run::save_limit(&conf, 2).unwrap();
    let (code, said) = finished(second);
    assert_eq!(code, Some(0), "{said}");
    let slot = std::fs::read_to_string(d.path().join("second")).unwrap();
    assert_eq!(slot.trim(), "2");
    std::fs::write(d.path().join("go"), "").unwrap();
    assert_eq!(finished(first).0, Some(0));
    assert_eq!(
        std::fs::read_to_string(&conf).unwrap(),
        "# mine\nHMUX_FULL_RUNS=2\n"
    );
}

fn disk_room(args: &[&str], envs: &[(&str, &str)]) -> (Option<i32>, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_hmux-cli"))
        .arg("disk-room")
        .args(args)
        .env("HMUX_MACHINE_CONF", "/nonexistent/machine.conf")
        .env_remove("HMUX_DISK_STOP_GB")
        .envs(envs.iter().copied())
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn disk_room_is_supported_and_off_at_zero() {
    assert_eq!(disk_room(&["--supported"], &[]).0, Some(0));
    let d = tempfile::tempdir().unwrap();
    let path = d.path().to_str().unwrap();
    assert_eq!(disk_room(&[path], &[("HMUX_DISK_STOP_GB", "0")]).0, Some(0));
}

/// A stop level of 500 GB makes almost any disk low, without filling one.
#[test]
fn disk_room_says_so_when_low() {
    let d = tempfile::tempdir().unwrap();
    let free = hmux_core::disk::free_bytes(d.path()).unwrap();
    if free > 500 * hmux_core::disk::GB {
        println!("more than 500 GB free; skipping");
        return;
    }
    let path = d.path().to_str().unwrap();
    let (code, out) = disk_room(&[path], &[("HMUX_DISK_STOP_GB", "500")]);
    assert_eq!(code, Some(75), "{out}");
    assert!(out.starts_with("hmux: waiting for disk space: "), "{out}");
    assert!(out.contains("full checks start at 505 GB"), "{out}");
}
