//! The shared build cache of full check runs (`~/Library/Caches/hmux-checks`):
//! one cargo target folder per full-run slot, `target` for slot 1, then
//! `target-2` and so on (as `scripts/slot-suffix.sh` names them).
//!
//! Each folder is capped at [`CAP_GB`]. A run clears its own slot's folder
//! when it is over the cap, right after it takes its turn and before it starts:
//! holding the slot means no other full run builds there, and cargo's build
//! lock is tried as well, so nothing that builds in it or copies from it
//! (`scripts/warm-target.sh`) is cut short. Nothing else clears a cache: not
//! the disk guard, and not a low disk.

use std::ffi::OsString;
use std::fs::{File, TryLockError};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::full_run::{Slot, LOCK_ENV};

/// The cap of one slot's folder, in GB.
///
/// Measured: the shared cache was 22 GB with one slot on 2026-12-30, and 67 GB
/// over two slots on 2026-12-31, when it filled the disk; one ticket's own
/// target folder reached 6.7 GB. Cargo keeps every old build of hmux's own
/// packages, so a folder only grows. 15 GB keeps about two builds' worth warm
/// and clears a folder once old builds pile up.
pub const CAP_GB: u64 = 15;

/// Overrides the cache folder of slot 1 (the scripts add the slot suffix).
pub const TARGET_ENV: &str = "HMUX_CHECKS_TARGET";

/// `$HOME/Library/Caches/hmux-checks`. None when this process has a lock or
/// cache of its own ([`LOCK_ENV`], [`TARGET_ENV`]): a test can then never
/// clear the real cache.
pub fn real_root() -> Option<PathBuf> {
    real_root_with(|k| std::env::var_os(k))
}

fn real_root_with(get: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |k: &str| get(k).is_some_and(|v| !v.is_empty());
    if set(LOCK_ENV) || set(TARGET_ENV) {
        return None;
    }
    let home = get("HOME").filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join("Library/Caches/hmux-checks"))
}

/// The folder of `slot` under `root`.
pub fn slot_dir(root: &Path, slot: usize) -> PathBuf {
    if slot <= 1 {
        root.join("target")
    } else {
        root.join(format!("target-{slot}"))
    }
}

/// Clear this turn's own folder under `root` when it holds more than `cap`
/// bytes, and any half-cleared copies of it a killed run left. Only for a turn
/// that holds the lock itself: a nested or unqueued one never clears. The
/// bytes freed, or None when nothing was.
pub fn trim(slot: &Slot, root: &Path, cap: u64) -> Option<u64> {
    if !slot.holds_lock() {
        return None;
    }
    let dir = slot_dir(root, slot.number());
    let name = dir.file_name()?.to_string_lossy().into_owned();
    let mut freed = leftovers(root, &name);
    let is_dir = std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir());
    if is_dir && over(&dir, cap) {
        freed += clear(root, &dir, &name).unwrap_or(0);
    }
    (freed > 0).then_some(freed)
}

/// Delete `<name>.clearing-*` folders a killed run left behind.
fn leftovers(root: &Path, name: &str) -> u64 {
    let prefix = format!("{name}.clearing-");
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    let mut freed = 0;
    for e in entries.flatten() {
        if !e.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let path = e.path();
        let size = allocated(&path, u64::MAX);
        if remove(&path) {
            freed += size;
        }
    }
    freed
}

/// Rename `dir` out of the way and delete it, unless something builds in it.
fn clear(root: &Path, dir: &Path, name: &str) -> Option<u64> {
    // Held by cargo while it builds, and by warm-target.sh while it copies.
    let _build = match File::open(dir.join("debug/.cargo-build-lock")) {
        Ok(f) => match f.try_lock() {
            Ok(()) => Some(f),
            Err(TryLockError::WouldBlock) => return None,
            Err(TryLockError::Error(_)) => None,
        },
        Err(_) => None,
    };
    let size = allocated(dir, u64::MAX);
    let gone = root.join(format!("{name}.clearing-{}", std::process::id()));
    std::fs::rename(dir, &gone).ok()?;
    remove(&gone).then_some(size)
}

/// Remove `path`: a folder with everything in it, never what a link points at.
fn remove(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path).is_ok(),
        Ok(_) => std::fs::remove_file(path).is_ok(),
        Err(_) => false,
    }
}

fn over(dir: &Path, cap: u64) -> bool {
    allocated(dir, cap) > cap
}

/// The disk space under `dir`, counted until it passes `stop`. Links are
/// counted as themselves, never followed.
fn allocated(dir: &Path, stop: u64) -> u64 {
    let mut total = 0u64;
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let Ok(m) = std::fs::symlink_metadata(&d) else {
            continue;
        };
        total = total.saturating_add(m.blocks() * 512);
        if total > stop {
            return total;
        }
        if !m.is_dir() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        todo.extend(entries.flatten().map(|e| e.path()));
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::full_run::{self, Inherited};

    const KB: u64 = 1024;

    fn take(lock_dir: &Path) -> Slot {
        full_run::try_take(&lock_dir.join("lock"), 2, "test", None)
            .unwrap()
            .unwrap()
    }

    fn fill(dir: &Path, files: usize) {
        std::fs::create_dir_all(dir.join("debug/deps")).unwrap();
        for i in 0..files {
            std::fs::write(dir.join(format!("debug/deps/f{i}")), vec![7u8; 16 * 1024]).unwrap();
        }
    }

    #[test]
    fn under_the_cap_stays() {
        let d = tempfile::tempdir().unwrap();
        let slot = take(d.path());
        fill(&d.path().join("target"), 2);
        assert_eq!(trim(&slot, d.path(), 1024 * KB), None);
        assert!(d.path().join("target/debug/deps/f0").exists());
    }

    #[test]
    fn over_it_goes() {
        let d = tempfile::tempdir().unwrap();
        let slot = take(d.path());
        fill(&d.path().join("target"), 8);
        let freed = trim(&slot, d.path(), 64 * KB).expect("cleared");
        assert!(freed >= 8 * 16 * KB, "{freed}");
        assert!(!d.path().join("target").exists());
        let names: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("clearing"))
            .collect();
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn another_slots_cache_is_left_alone() {
        let d = tempfile::tempdir().unwrap();
        let slot = take(d.path());
        fill(&d.path().join("target-2"), 8);
        assert_eq!(trim(&slot, d.path(), 64 * KB), None);
        assert!(d.path().join("target-2/debug/deps/f0").exists());
        // Slot 2 is the next turn's: it clears its own.
        let second = take(d.path());
        assert!(trim(&second, d.path(), 64 * KB).is_some());
        assert!(!d.path().join("target-2").exists());
    }

    #[test]
    fn a_nested_turn_never_clears() {
        let d = tempfile::tempdir().unwrap();
        let lock = d.path().join("lock");
        let _outer = full_run::try_take(&lock, 1, "outer", None)
            .unwrap()
            .unwrap();
        let parent = Inherited {
            pid: std::process::id().to_string(),
            slot: 1,
        };
        let nested = full_run::try_take(&lock, 1, "inner", Some(&parent))
            .unwrap()
            .unwrap();
        fill(&d.path().join("target"), 8);
        assert_eq!(trim(&nested, d.path(), 64 * KB), None);
        assert_eq!(trim(&Slot::unqueued(), d.path(), 64 * KB), None);
        assert!(d.path().join("target/debug/deps/f0").exists());
    }

    #[test]
    fn leftovers_go() {
        let d = tempfile::tempdir().unwrap();
        let slot = take(d.path());
        fill(&d.path().join("target.clearing-1"), 1);
        fill(&d.path().join("target-2.clearing-1"), 1);
        fill(&d.path().join("target"), 1);
        assert!(trim(&slot, d.path(), 1024 * KB).is_some());
        assert!(!d.path().join("target.clearing-1").exists());
        assert!(
            d.path().join("target-2.clearing-1").exists(),
            "slot 2's own"
        );
        assert!(
            d.path().join("target/debug/deps/f0").exists(),
            "under the cap"
        );
    }

    #[test]
    fn links_are_not_followed() {
        let d = tempfile::tempdir().unwrap();
        let slot = take(d.path());
        let outside = tempfile::tempdir().unwrap();
        fill(outside.path(), 8);
        // A link inside: neither counted nor emptied.
        fill(&d.path().join("target"), 1);
        std::os::unix::fs::symlink(outside.path(), d.path().join("target/debug/out")).unwrap();
        assert_eq!(trim(&slot, d.path(), 64 * KB), None);
        // Over the cap now: the folder goes, what the link points at stays.
        fill(&d.path().join("target"), 8);
        assert!(trim(&slot, d.path(), 64 * KB).is_some());
        assert!(outside.path().join("debug/deps/f7").exists());
        // The folder itself a link: never cleared.
        std::os::unix::fs::symlink(outside.path(), d.path().join("target")).unwrap();
        assert_eq!(trim(&slot, d.path(), 64 * KB), None);
        assert!(outside.path().join("debug/deps/f0").exists());
    }

    #[test]
    fn a_folder_being_built_in_stays() {
        let d = tempfile::tempdir().unwrap();
        let slot = take(d.path());
        fill(&d.path().join("target"), 8);
        let build = File::create(d.path().join("target/debug/.cargo-build-lock")).unwrap();
        build.lock().unwrap();
        assert_eq!(trim(&slot, d.path(), 64 * KB), None);
        assert!(d.path().join("target/debug/deps/f0").exists());
        drop(build);
        assert!(trim(&slot, d.path(), 64 * KB).is_some());
    }

    #[test]
    fn no_real_root_with_a_lock_of_its_own() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| OsString::from(v))
            }
        };
        assert_eq!(
            real_root_with(env(&[("HOME", "/Users/x")])),
            Some(PathBuf::from("/Users/x/Library/Caches/hmux-checks"))
        );
        assert_eq!(
            real_root_with(env(&[("HOME", "/Users/x"), (LOCK_ENV, "/tmp/l")])),
            None
        );
        assert_eq!(
            real_root_with(env(&[("HOME", "/Users/x"), (TARGET_ENV, "/tmp/t")])),
            None
        );
        assert_eq!(
            real_root_with(env(&[("HOME", "/Users/x"), (LOCK_ENV, "")])),
            Some(PathBuf::from("/Users/x/Library/Caches/hmux-checks"))
        );
    }
}
