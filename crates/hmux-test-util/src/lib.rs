//! What the tests of several crates share. A dev-dependency only. Unix only, as
//! hmux is: it needs `sh` and `cp`.
//!
//! # Programs a test writes and then runs
//!
//! A test that writes a script and runs it at once can fail with "Text file
//! busy" (`ETXTBSY`, os error 26). The kernel refuses to run a file that any
//! process still holds open for writing, and a process another test thread
//! forks in the moment this one writes inherits the open file, and keeps it
//! until it execs. So the test's own writing is what makes the script busy.
//!
//! The helpers here never open the file in the test's own process: a child
//! writes it, and has exited, with the file closed, before they return. No
//! other thread's fork can then have inherited it.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Longest text [`write_executable`] takes: it goes to the child as an argument.
const MAX_TEXT: usize = 64 * 1024;

/// Write `text` to `path` (replacing what is there) and make it executable.
/// It can be run as soon as this returns.
///
/// Panics when it cannot be written, as `std::fs::write(..).unwrap()` does.
pub fn write_executable(path: impl AsRef<Path>, text: impl AsRef<str>) {
    let (path, text) = (path.as_ref(), text.as_ref());
    assert!(
        text.len() <= MAX_TEXT,
        "{} bytes is too long for write_executable: write it elsewhere and use copy_executable",
        text.len()
    );
    // $1 is the text, $2 the file: neither is read as part of the command. The
    // shell opens the file itself, with no other process forked in between.
    let status = Command::new("sh")
        .args(["-c", r#"printf '%s' "$1" > "$2""#, "sh", text])
        .arg(plain(path))
        .status()
        .unwrap_or_else(|e| panic!("sh: {e}"));
    assert!(status.success(), "writing {}: {status}", path.display());
    make_executable(path);
}

/// Copy the program `from` to `to` (replacing what is there). It can be run as
/// soon as this returns.
pub fn copy_executable(from: impl AsRef<Path>, to: impl AsRef<Path>) {
    let (from, to) = (from.as_ref(), to.as_ref());
    let status = Command::new("cp")
        .arg(plain(from))
        .arg(plain(to))
        .status()
        .unwrap_or_else(|e| panic!("cp: {e}"));
    assert!(
        status.success(),
        "copying {} to {}: {status}",
        from.display(),
        to.display()
    );
    make_executable(to);
}

/// `path` as a program's argument, never read as one of its options.
fn plain(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        Path::new(".").join(path)
    }
}

fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(path, mode)
        .unwrap_or_else(|e| panic!("chmod {}: {e}", path.display()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// Run `path` as a program, and say whether it was refused as busy.
    fn busy(path: &Path) -> bool {
        match Command::new(path).status() {
            Ok(status) => {
                assert!(status.success(), "{}: {status}", path.display());
                false
            }
            // Text file busy.
            Err(e) if e.raw_os_error() == Some(26) => true,
            Err(e) => panic!("{}: {e}", path.display()),
        }
    }

    /// Threads that start programs all the while, as tests running side by
    /// side do. Stopped when dropped.
    struct Forking {
        stop: Arc<AtomicBool>,
        threads: Vec<std::thread::JoinHandle<()>>,
    }

    impl Forking {
        fn start() -> Forking {
            let stop = Arc::new(AtomicBool::new(false));
            let threads = (0..6)
                .map(|_| {
                    let stop = stop.clone();
                    std::thread::spawn(move || {
                        while !stop.load(Ordering::Relaxed) {
                            let _ = Command::new("true").status();
                        }
                    })
                })
                .collect();
            Forking { stop, threads }
        }
    }

    impl Drop for Forking {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.threads.drain(..).for_each(|t| {
                let _ = t.join();
            });
        }
    }

    /// Several threads write and run programs while others fork: how many
    /// runs were refused as busy.
    fn refused(write: impl Fn(&Path) + Sync) -> usize {
        let dir = tempfile::tempdir().unwrap();
        let _forking = Forking::start();
        std::thread::scope(|s| {
            let writers: Vec<_> = (0..4)
                .map(|w| {
                    let (dir, write) = (dir.path(), &write);
                    s.spawn(move || {
                        (0..150)
                            .filter(|i| {
                                let path = dir.join(format!("p{w}-{i}"));
                                write(&path);
                                busy(&path)
                            })
                            .count()
                    })
                })
                .collect();
            writers.into_iter().map(|w| w.join().unwrap()).sum()
        })
    }

    #[test]
    fn a_written_program_runs_at_once() {
        let n = refused(|p| write_executable(p, "#!/bin/sh\nexit 0\n"));
        assert_eq!(n, 0, "runs refused as busy");
    }

    #[test]
    fn a_copied_program_runs_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("original");
        write_executable(&original, "#!/bin/sh\nexit 0\n");
        let n = refused(|p| copy_executable(&original, p));
        assert_eq!(n, 0, "runs refused as busy");
    }

    #[test]
    fn what_is_written_is_what_is_read_and_it_is_executable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p");
        // Quotes, backslashes, a dollar sign, no final newline, and text that
        // looks like an option.
        let text = "#!/bin/sh\necho \"a 'b' \\n $HOME %s -n\"\n\n# end";
        write_executable(&path, text);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o755);
        // Replaced, not added to or left longer.
        write_executable(&path, "#!/bin/sh\n");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "#!/bin/sh\n");
        write_executable(&path, "");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    }

    #[test]
    fn a_copy_is_the_same_and_executable() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        write_executable(&from, "#!/bin/sh\nexit 0\n");
        copy_executable(&from, &to);
        assert_eq!(std::fs::read(&from).unwrap(), std::fs::read(&to).unwrap());
        assert_eq!(to.metadata().unwrap().permissions().mode() & 0o777, 0o755);
    }

    #[test]
    fn a_path_is_never_taken_for_an_option() {
        assert_eq!(plain(Path::new("-p")), Path::new("./-p"));
        assert_eq!(plain(Path::new("a/-p")), Path::new("./a/-p"));
        assert_eq!(plain(Path::new("/tmp/-p")), Path::new("/tmp/-p"));
    }

    #[test]
    #[should_panic(expected = "writing")]
    fn a_file_that_cannot_be_written_panics() {
        let dir = tempfile::tempdir().unwrap();
        write_executable(dir.path().join("missing/p"), "#!/bin/sh\n");
    }

    #[test]
    #[should_panic(expected = "copying")]
    fn a_program_that_cannot_be_copied_panics() {
        let dir = tempfile::tempdir().unwrap();
        copy_executable(dir.path().join("missing"), dir.path().join("to"));
    }
}
