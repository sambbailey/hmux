//! `hmux-hook remote-mcp --header <file>`: an MCP server of a Claude on this
//! Mac that is really on a remote. The file is
//! `{"ssh": [argv], "header": {…}}`: ssh is started, sent the header line, and
//! stdio is copied through it. The file stays: Claude starts its MCP servers
//! again for each session. Beats go with it while it lasts (see [`crate::beat`]).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::beat;

pub const ARG: &str = "remote-mcp";

pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(2).collect();
    match args.as_slice() {
        [flag, file] if flag == "--header" => {
            let (input, output) = (std::io::stdin(), std::io::stdout());
            forward(&PathBuf::from(file), input, output, beat::every())
        }
        _ => {
            eprintln!("usage: hmux-hook remote-mcp --header <file>");
            2
        }
    }
}

/// The ssh command and the header line that the file holds.
fn read_header(path: &Path) -> Option<(Vec<String>, String)> {
    let mut v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let ssh: Vec<String> = serde_json::from_value(v.get_mut("ssh")?.take()).ok()?;
    let header = v.get("header").filter(|h| h.is_object())?;
    Some((ssh, header.to_string()))
}

/// Write to ssh; false, and nothing more ever, once it takes no more or its
/// input was ended.
fn send(to: &Mutex<Option<ChildStdin>>, bytes: &[u8]) -> bool {
    let mut to = to.lock().unwrap_or_else(|e| e.into_inner());
    let sent = to
        .as_mut()
        .is_some_and(|w| w.write_all(bytes).and_then(|_| w.flush()).is_ok());
    if !sent {
        *to = None;
    }
    sent
}

/// ssh's exit code. It ends with ssh, whether or not `input` has: with the
/// link gone there is nothing to fall back to, and a call must fail.
fn forward(
    header_file: &Path,
    mut input: impl Read + Send + 'static,
    mut output: impl Write,
    every: Duration,
) -> i32 {
    let failed = |what: &str| {
        eprintln!("hmux-hook remote-mcp: {what}");
        1
    };
    let Some((ssh, header)) = read_header(header_file) else {
        return failed("the header file is not usable");
    };
    let Some((program, args)) = ssh.split_first() else {
        return failed("the header file is not usable");
    };
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return failed("could not start ssh");
    };
    let (Some(to), Some(mut from)) = (child.stdin.take(), child.stdout.take()) else {
        return failed("no pipes to ssh");
    };
    // May stay blocked reading `input` until the process exits.
    let to = Arc::new(Mutex::new(Some(to)));
    let beating = to.clone();
    std::thread::spawn(move || {
        let mut sent = send(&to, format!("{header}\n").as_bytes());
        let mut buf = [0u8; 64 * 1024];
        while sent {
            sent = match input.read(&mut buf) {
                Ok(n @ 1..) => send(&to, &buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => true,
                _ => break,
            };
        }
        // Closes ssh's input: the end of ours.
        *to.lock().unwrap_or_else(|e| e.into_inner()) = None;
    });
    std::thread::spawn(move || loop {
        std::thread::sleep(every);
        if !send(&beating, &[beat::BEAT]) {
            return;
        }
    });
    let mut buf = [0u8; 64 * 1024];
    while let Ok(n @ 1..) = from.read(&mut buf) {
        if output
            .write_all(&buf[..n])
            .and_then(|_| output.flush())
            .is_err()
        {
            let _ = child.kill();
            break;
        }
    }
    child.wait().ok().and_then(|s| s.code()).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::io::Write;

    const RARELY: Duration = Duration::from_secs(60);

    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);

    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn file(dir: &std::path::Path, v: Value) -> std::path::PathBuf {
        let p = dir.join("h.json");
        std::fs::write(&p, v.to_string()).unwrap();
        p
    }

    #[test]
    fn the_header_file_serves_a_second_start() {
        let d = tempfile::tempdir().unwrap();
        // The remote end echoes: what comes out is what it was sent.
        let p = file(
            d.path(),
            json!({"ssh": ["sh", "-c", "cat"], "header": {"root": "/p"}}),
        );
        for _ in 0..2 {
            let out = Out::default();
            assert_eq!(forward(&p, &b"one\ntwo\n"[..], out.clone(), RARELY), 0);
            assert_eq!(
                String::from_utf8(out.0.lock().unwrap().clone()).unwrap(),
                "{\"root\":\"/p\"}\none\ntwo\n"
            );
        }
        assert!(p.exists());
    }

    #[test]
    fn a_link_that_ends_ends_it_though_stdin_stays_open() {
        let d = tempfile::tempdir().unwrap();
        let p = file(
            d.path(),
            json!({"ssh": ["sh", "-c", "exit 7"], "header": {}}),
        );
        let (_keep, input) = std::os::unix::net::UnixStream::pair().unwrap();
        assert_eq!(forward(&p, input, Out::default(), RARELY), 7);
    }

    #[test]
    fn it_beats_while_its_input_is_quiet_and_stops_with_it() {
        let d = tempfile::tempdir().unwrap();
        let p = file(d.path(), json!({"ssh": ["cat"], "header": {}}));
        let (mut claude, input) = std::os::unix::net::UnixStream::pair().unwrap();
        let out = Out::default();
        let seen = out.clone();
        let every = Duration::from_millis(50);
        let link = std::thread::spawn(move || forward(&p, input, seen, every));
        std::thread::sleep(Duration::from_millis(400));
        claude.write_all(b"one\n").unwrap();
        drop(claude);
        // The input's end still ends it.
        assert_eq!(link.join().unwrap(), 0);
        let got = out.0.lock().unwrap().clone();
        let beats = got.iter().filter(|b| **b == beat::BEAT).count();
        assert!(beats >= 3, "{beats}");
        let rest: Vec<u8> = got.into_iter().filter(|b| *b != beat::BEAT).collect();
        assert_eq!(rest, b"{}\none\n");
    }

    #[test]
    fn a_bad_header_file_fails() {
        let d = tempfile::tempdir().unwrap();
        for bad in [
            json!({}),
            json!({"ssh": [], "header": {}}),
            json!({"ssh": ["cat"]}),
        ] {
            let p = file(d.path(), bad);
            assert_eq!(forward(&p, &b""[..], Out::default(), RARELY), 1);
        }
        let none = d.path().join("none");
        assert_eq!(forward(&none, &b""[..], Out::default(), RARELY), 1);
    }
}
