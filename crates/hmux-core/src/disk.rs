//! Free disk space and the limits hmux keeps to: below the stop level the
//! board starts nothing new by itself and full checks wait; at the go level
//! they start again. The numbers stand here only.
//!
//! Measured on 2026-12-31: the shared check cache was 24 GB (slot 1) and 32 GB
//! (slot 2), a cold check build 4.9 GB, a ticket's worktree with its build 4.9
//! to 5.5 GB and 6.7 GB at most. 20 GB lets three running tickets grow by
//! 6.7 GB each; the 5 GB gap keeps the guard from flapping.

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// One gigabyte, as disks count it.
pub const GB: u64 = 1_000_000_000;
/// Below this many GB free nothing new starts by itself.
pub const STOP_GB: u64 = 20;
/// The go level is this many GB above the stop level.
pub const GAP_GB: u64 = 5;
/// The setting (environment or `machine.conf`) that overrides [`STOP_GB`];
/// 0 turns the guard off.
pub const STOP_ENV: &str = "HMUX_DISK_STOP_GB";
/// Exit code of a check that waits for disk space.
pub const WAIT_EXIT: i32 = 75;
/// The line such a check prints first.
pub const WAIT_LINE: &str = "hmux: waiting for disk space";

/// The stop and go levels, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub stop: u64,
    pub go: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self::from_gb(STOP_GB)
    }
}

impl Limits {
    /// Stop at `stop_gb`, go at 5 GB more.
    pub fn from_gb(stop_gb: u64) -> Self {
        Limits {
            stop: stop_gb * GB,
            go: (stop_gb + GAP_GB) * GB,
        }
    }

    /// Whether `free` bytes is low: under the stop level, or under the go
    /// level for a volume that `was_low`. Unknown space or a guard that is
    /// off is never low.
    pub fn low(&self, free: Option<u64>, was_low: bool) -> bool {
        let Some(free) = free else { return false };
        if self.stop == 0 {
            return false;
        }
        free < if was_low { self.go } else { self.stop }
    }
}

/// The limits of this machine: [`STOP_ENV`] when it is 0 to 500, else 20 GB.
pub fn limits() -> Limits {
    let raw = crate::machine_conf::value(STOP_ENV);
    match raw.as_deref().map(str::parse::<u64>) {
        None => Limits::default(),
        Some(Ok(gb)) if gb <= 500 => Limits::from_gb(gb),
        Some(_) => {
            eprintln!(
                "hmux: {STOP_ENV}={} is not 0 to 500, using {STOP_GB}",
                raw.unwrap_or_default()
            );
            Limits::default()
        }
    }
}

/// Bytes free to this user on the volume of `path`, or of its closest
/// ancestor that exists.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let there = path.ancestors().find(|p| p.exists())?;
    let c = CString::new(there.as_os_str().as_bytes()).ok()?;
    let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: `c` is NUL-terminated and `s` is written on success only.
    if unsafe { libc::statvfs(c.as_ptr(), s.as_mut_ptr()) } != 0 {
        return None;
    }
    // SAFETY: statvfs returned 0, so `s` is filled in.
    let s = unsafe { s.assume_init() };
    #[allow(clippy::unnecessary_cast)]
    Some(s.f_bavail as u64 * s.f_frsize as u64)
}

/// Whole GB, rounded down, for messages.
pub fn gb(bytes: u64) -> u64 {
    bytes / GB
}

/// Whether `e` says the disk is full: an io error of that kind anywhere in
/// its chain, or the words git and the shell use.
pub fn is_full(e: &anyhow::Error) -> bool {
    use std::io::ErrorKind;
    e.chain().any(|c| {
        c.downcast_ref::<std::io::Error>().is_some_and(|io| {
            matches!(io.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded)
        })
    }) || is_full_text(&format!("{e:#}"))
}

/// Whether `s` holds the words of a full disk, in any case: the C library
/// says "No space left on device", Node and npm "ENOSPC: no space left on
/// device". A bare code does not count: Linux also says ENOSPC when a
/// process runs out of file watchers.
pub fn is_full_text(s: &str) -> bool {
    let lower = s.to_lowercase();
    lower.contains("no space left on device") || lower.contains("disk quota exceeded")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_has_a_gap() {
        let l = Limits::default();
        assert!(l.low(Some(19 * GB), false));
        assert!(!l.low(Some(22 * GB), false));
        assert!(l.low(Some(22 * GB), true));
        assert!(!l.low(Some(25 * GB), true));
        assert!(!l.low(Some(25 * GB), false));
    }

    #[test]
    fn unknown_free_space_is_not_low() {
        assert!(!Limits::default().low(None, false));
        assert!(!Limits::default().low(None, true));
    }

    #[test]
    fn zero_turns_it_off() {
        let l = Limits::from_gb(0);
        assert!(!l.low(Some(0), false));
        assert!(!l.low(Some(0), true));
    }

    #[test]
    fn a_full_disk_is_known_by_kind_and_by_git_text() {
        let io = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert!(is_full(&anyhow::Error::from(io).context("saving")));
        let q = std::io::Error::from(std::io::ErrorKind::QuotaExceeded);
        assert!(is_full(&anyhow::Error::from(q)));
        let git = anyhow::anyhow!(
            "git worktree failed: fatal: could not create work tree dir: No space left on device"
        );
        assert!(is_full(&git));
        assert!(!is_full(&anyhow::anyhow!("permission denied")));
        // Node and npm, as `util.getSystemErrorMap()` words it.
        assert!(is_full_text(
            "npm error code ENOSPC\nnpm error syscall write\nError: ENOSPC: no space left on device, write"
        ));
        assert!(is_full_text("no space left on device"));
        assert!(is_full_text("Error: EDQUOT: disk quota exceeded, write"));
        assert!(is_full_text("DISK QUOTA EXCEEDED"));
        assert!(!is_full_text("plenty of space left on this device"));
        assert!(!is_full_text(
            "Error: ENOSPC: System limit for number of file watchers reached, watch '/app/src'"
        ));
        let other = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert!(!is_full(&anyhow::Error::from(other)));
    }

    #[test]
    fn free_bytes_of_a_missing_path_uses_its_parent() {
        let d = tempfile::tempdir().unwrap();
        assert!(free_bytes(&d.path().join("a/b/c")).is_some());
    }
}
