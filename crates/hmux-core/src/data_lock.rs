//! One owner per data folder. Two hmux runtimes on one folder corrupt each
//! other, so the owner takes an exclusive lock on `hmux.lock` and holds it.

use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::Context;

/// Refused because another hmux holds the lock or the socket, so it is worth
/// trying again while that one exits.
#[derive(Debug)]
pub struct InUse(pub String);

impl std::fmt::Display for InUse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InUse {}

/// Exclusive lock on a data folder. Held until dropped. The lock file stays
/// on disk: the lock lives on the open file, not on the name.
#[derive(Debug)]
pub struct DataLock {
    _file: File,
}

impl DataLock {
    /// Take the folder's lock, creating the folder if needed. Fails with
    /// "another hmux is using <folder>" while another owner holds it.
    pub fn acquire(data_dir: &Path) -> anyhow::Result<DataLock> {
        std::fs::create_dir_all(data_dir)
            .with_context(|| format!("create {}", data_dir.display()))?;
        let path = data_dir.join("hmux.lock");
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(&path)
            .with_context(|| format!("open {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(DataLock { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) => {
                let msg = format!("another hmux is using {}", data_dir.display());
                Err(InUse(msg).into())
            }
            Err(std::fs::TryLockError::Error(e)) => {
                Err(e).with_context(|| format!("lock {}", path.display()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A process being spawned elsewhere in the test run holds a copy of the lock's file until its exec.
    fn acquire_soon(dir: &Path) -> DataLock {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match DataLock::acquire(dir) {
                Ok(lock) => return lock,
                Err(e) if Instant::now() >= deadline => panic!("still refused after 5 s: {e:#}"),
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    /// Kills and reaps the child when dropped, also on panic.
    struct KillOnDrop(std::process::Child);

    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn the_second_owner_is_refused_until_the_first_ends() {
        let d = tempfile::tempdir().unwrap();
        let first = DataLock::acquire(d.path()).unwrap();
        let e = DataLock::acquire(d.path()).unwrap_err().to_string();
        assert!(e.contains("another hmux is using"), "{e}");
        drop(first);
        acquire_soon(d.path());
    }

    #[test]
    fn a_lock_file_left_behind_does_not_block() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("hmux.lock"), "").unwrap();
        DataLock::acquire(d.path()).unwrap();
    }

    #[test]
    fn a_child_process_does_not_keep_the_lock() {
        let d = tempfile::tempdir().unwrap();
        let lock = DataLock::acquire(d.path()).unwrap();
        let _child = KillOnDrop(
            std::process::Command::new("sleep")
                .arg("30")
                .spawn()
                .unwrap(),
        );
        drop(lock);
        acquire_soon(d.path());
    }

    #[test]
    fn a_missing_folder_is_made_and_the_lock_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("a/b");
        let _lock = DataLock::acquire(&dir).unwrap();
        let mode = std::fs::metadata(dir.join("hmux.lock"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
