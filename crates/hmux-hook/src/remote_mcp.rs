//! `hmux-hook remote-mcp --header <file>`: an MCP server of a Claude on this
//! Mac that is really on a remote. The file is
//! `{"ssh": [argv], "header": {…}}`: ssh is started, sent the header line, and
//! stdio is copied through it. The file stays: Claude starts its MCP servers
//! again for each session.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

pub const ARG: &str = "remote-mcp";

pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(2).collect();
    match args.as_slice() {
        [flag, file] if flag == "--header" => {
            forward(&PathBuf::from(file), std::io::stdin(), std::io::stdout())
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

/// ssh's exit code. It ends with ssh, whether or not `input` has: with the
/// link gone there is nothing to fall back to, and a call must fail.
fn forward(
    header_file: &Path,
    mut input: impl Read + Send + 'static,
    mut output: impl Write,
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
    let (Some(mut to), Some(mut from)) = (child.stdin.take(), child.stdout.take()) else {
        return failed("no pipes to ssh");
    };
    // May stay blocked reading `input` until the process exits.
    std::thread::spawn(move || {
        if writeln!(to, "{header}").is_ok() {
            let _ = std::io::copy(&mut input, &mut to);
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
    use std::sync::{Arc, Mutex};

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
            assert_eq!(forward(&p, &b"one\ntwo\n"[..], out.clone()), 0);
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
        assert_eq!(forward(&p, input, Out::default()), 7);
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
            assert_eq!(forward(&p, &b""[..], Out::default()), 1);
        }
        assert_eq!(forward(&d.path().join("none"), &b""[..], Out::default()), 1);
    }
}
