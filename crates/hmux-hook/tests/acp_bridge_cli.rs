//! The real processes: they exit although a thread is still blocked on stdin.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn hook(name: &str, dir: &std::path::Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_hmux-hook"))
        .args([name, "--dir"])
        .arg(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn exit_code(c: &mut Child) -> Option<i32> {
    let t = Instant::now();
    loop {
        if let Some(status) = c.try_wait().unwrap() {
            return status.code();
        }
        if t.elapsed() > Duration::from_secs(10) {
            let _ = c.kill();
            panic!("did not exit");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_bridge_and_join_exit_with_their_stdin_still_open() {
    let d = tempfile::tempdir().unwrap();
    let mut bridge = hook("acp-bridge", d.path());
    let t = Instant::now();
    while !d.path().join("bridge.sock").exists() {
        assert!(t.elapsed() < Duration::from_secs(10), "no bridge.sock");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(20));
    let mut join = hook("acp-join", d.path());
    let mut got = [0; 6];

    let bridge_in = bridge.stdin.as_mut().unwrap();
    bridge_in.write_all(b"hello\n").unwrap();
    join.stdout.as_mut().unwrap().read_exact(&mut got).unwrap();
    assert_eq!(&got, b"hello\n");
    let join_in = join.stdin.as_mut().unwrap();
    join_in.write_all(b"world\n").unwrap();
    bridge
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut got)
        .unwrap();
    assert_eq!(&got, b"world\n");

    // ssh drops; the bridge's stdin is never closed.
    let join_in = join.stdin.take();
    drop(join_in);
    assert_eq!(exit_code(&mut join), Some(0));
    assert_eq!(exit_code(&mut bridge), Some(0));
    assert!(!d.path().join("bridge.sock").exists());
}
