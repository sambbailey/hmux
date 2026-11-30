//! Append-only spool for hook messages while the app is down. Implemented in Task 5.

use std::ffi::OsString;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::hook_event::HookMessage;

/// Append one JSON line (O_APPEND, single write, mode 0600 on create).
///
/// Holds an exclusive `flock` while writing, and only writes once the open
/// fd is still the file at `path`: a drain may have renamed it away between
/// our open and our lock, in which case we retry on the fresh path.
pub fn append(path: &Path, msg: &HookMessage) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let mut line = serde_json::to_vec(msg).map_err(std::io::Error::other)?;
    line.push(b'\n');
    loop {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)?;
        f.lock()?;
        let ours = f.metadata()?;
        let same = match std::fs::metadata(path) {
            Ok(m) => m.dev() == ours.dev() && m.ino() == ours.ino(),
            Err(e) if e.kind() == ErrorKind::NotFound => false,
            Err(e) => return Err(e),
        };
        if !same {
            continue; // renamed by a drain; reopen
        }
        // One write_all of a small buffer on an O_APPEND fd: concurrent hooks
        // won't interleave partial lines.
        return f.write_all(&line);
    }
}

fn draining_path(path: &Path) -> PathBuf {
    let mut s: OsString = path.as_os_str().to_owned();
    s.push(".draining");
    PathBuf::from(s)
}

/// Read and delete a file's messages; missing file → empty. Takes the
/// file's lock first so an appender mid-write (opened before the rename)
/// finishes before we read.
fn take(path: &Path, out: &mut Vec<HookMessage>) -> std::io::Result<()> {
    use std::io::Read;
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    f.lock()?;
    let mut text = Vec::new();
    f.read_to_end(&mut text)?;
    for line in text.split(|b| *b == b'\n') {
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match serde_json::from_slice::<HookMessage>(line) {
            Ok(m) => out.push(m),
            Err(e) => eprintln!("hmux spool: skipping malformed line: {e}"),
        }
    }
    std::fs::remove_file(path)
}

/// Atomically take all spooled messages: rename to `<path>.draining`, read, delete.
/// Malformed lines are skipped. Missing spool → `[]`. A `.draining` file left by
/// an interrupted earlier drain is read first so nothing is lost.
pub fn drain(path: &Path) -> std::io::Result<Vec<HookMessage>> {
    let draining = draining_path(path);
    let mut out = Vec::new();
    take(&draining, &mut out)?;
    match std::fs::rename(path, &draining) {
        Ok(()) => take(&draining, &mut out)?,
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook_event::HookEvent;

    fn msg(i: u64) -> HookMessage {
        HookMessage {
            agent_id: "a000001".into(),
            event: HookEvent::PermissionRequested {
                tool_name: "Bash".into(),
            },
            ts_ms: i,
            pane: None,
            sub: None,
            origin: None,
        }
    }

    #[test]
    fn spool_append_drain_roundtrip() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("spool.jsonl");
        append(&p, &msg(1)).unwrap();
        append(&p, &msg(2)).unwrap();
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(drain(&p).unwrap(), vec![msg(1), msg(2)]);
        assert!(!p.exists());
        assert!(!dir.path().join("spool.jsonl.draining").exists());
        assert_eq!(drain(&p).unwrap(), vec![]);
    }

    #[test]
    fn concurrent_append_and_drain_lose_nothing() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let dir = tempfile::tempdir().unwrap();
        let p = Arc::new(dir.path().join("spool.jsonl"));
        let done = Arc::new(AtomicBool::new(false));
        let drainer = {
            let (p, done) = (p.clone(), done.clone());
            std::thread::spawn(move || {
                let mut got = Vec::new();
                while !done.load(Ordering::SeqCst) {
                    got.extend(drain(&p).unwrap());
                }
                got
            })
        };
        let writers: Vec<_> = (0..8u64)
            .map(|t| {
                let p = p.clone();
                std::thread::spawn(move || {
                    for i in 0..250u64 {
                        append(&p, &msg(t * 1000 + i)).unwrap();
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        done.store(true, Ordering::SeqCst);
        let mut got = drainer.join().unwrap();
        got.extend(drain(&p).unwrap());
        let mut ts: Vec<u64> = got.iter().map(|m| m.ts_ms).collect();
        ts.sort();
        ts.dedup();
        assert_eq!(got.len(), 2000, "drained {} of 2000", got.len());
        assert_eq!(ts.len(), 2000);
    }

    #[test]
    fn drain_missing_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(drain(&dir.path().join("nope.jsonl")).unwrap(), vec![]);
    }

    #[test]
    fn drain_recovers_interrupted_draining_file() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("spool.jsonl");
        let leftover = dir.path().join("spool.jsonl.draining");
        append(&leftover, &msg(1)).unwrap();
        append(&p, &msg(2)).unwrap();
        assert_eq!(drain(&p).unwrap(), vec![msg(1), msg(2)]);
        assert!(!leftover.exists());
    }

    #[test]
    fn drain_skips_malformed() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("spool.jsonl");
        append(&p, &msg(1)).unwrap();
        {
            let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
            f.write_all(b"garbage\n{\"half\":\n\n").unwrap();
        }
        append(&p, &msg(3)).unwrap();
        assert_eq!(drain(&p).unwrap(), vec![msg(1), msg(3)]);
    }
}
