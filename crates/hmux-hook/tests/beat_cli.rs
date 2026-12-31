//! The programs a Mac runs on a remote over ssh leave when the Mac goes silent,
//! though nothing is closed.
#![cfg(debug_assertions)] // Only such a build's beat can be shortened.

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const MS: fn(u64) -> Duration = Duration::from_millis;
/// Silence is three of these.
const EVERY: &str = "300";

struct Hook(Child);

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Hook {
    fn start(args: &[&str]) -> Hook {
        let child = Command::new(env!("CARGO_BIN_EXE_hmux-hook"))
            .args(args)
            .env("HMUX_TEST_BEAT_MS", EVERY)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Hook(child)
    }

    fn send(&mut self, bytes: &[u8]) {
        self.0.stdin.as_mut().unwrap().write_all(bytes).unwrap();
    }

    fn beat_for(&mut self, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.send(b"\0");
            std::thread::sleep(MS(100));
        }
    }

    fn running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }

    /// Its input stays open.
    fn leaves(&mut self) {
        let end = Instant::now() + Duration::from_secs(10);
        while self.running() {
            assert!(Instant::now() < end, "still there");
            std::thread::sleep(MS(10));
        }
    }
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[test]
fn a_quiet_command_runs_on_while_the_mac_beats_and_ends_when_it_stops() {
    let d = tempfile::tempdir().unwrap();
    let mut hook = Hook::start(&["remote-tools"]);
    hook.send(format!("{{\"root\":\"{}\"}}\n", d.path().display()).as_bytes());
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"Bash","arguments":{"command":"echo $$ > pid; exec sleep 60"}}}"#;
    hook.send(format!("\0{call}\n").as_bytes());
    let mut sleep = None;
    let end = Instant::now() + Duration::from_secs(10);
    while sleep.is_none() {
        assert!(Instant::now() < end, "the command never ran");
        hook.beat_for(MS(100));
        let pid = std::fs::read_to_string(d.path().join("pid")).unwrap_or_default();
        sleep = pid.trim().parse().ok();
    }
    let sleep: i32 = sleep.unwrap();
    hook.beat_for(MS(2_000));
    assert!(hook.running() && alive(sleep), "ended while the Mac beat");
    hook.leaves();
    assert!(!alive(sleep));
    let mut said = String::new();
    let mut stderr = hook.0.stderr.take().unwrap();
    stderr.read_to_string(&mut said).unwrap();
    assert!(said.contains("nothing from the Mac for"), "{said}");
}

#[test]
fn hmuxs_own_tools_leave_with_a_silent_mac_too() {
    let mut hook = Hook::start(&["mcp", "--header"]);
    hook.send(b"{\"env\":{}}\n\0");
    hook.beat_for(MS(1_500));
    // A beat before a message does not spoil it.
    hook.send(b"\0{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n");
    let mut line = String::new();
    BufReader::new(hook.0.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.contains("\"result\""), "{line}");
    hook.leaves();
}

#[test]
fn without_a_link_there_is_no_silence() {
    let mut hook = Hook::start(&["mcp"]);
    std::thread::sleep(MS(1_800));
    assert!(hook.running());
}
