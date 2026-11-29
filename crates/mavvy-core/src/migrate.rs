//! One-shot, idempotent startup migration from the pre-rename "Agmen" name.
//!
//! Two things move: the data dir (`<data_dir>/Agmen` → `<data_dir>/Mavvy`)
//! and the tmux socket file (`<socket dir>/agmen` → `<socket dir>/mavvy`).
//! Every step reports what it did as a log line and never fails startup: on
//! any error the app carries on with whatever is on disk.
//!
//! Agent sessions started by Agmen keep `AGMEN_SOCKET` / `AGMEN_SPOOL`
//! pointing into the old data dir, so after the rename the old dir is left as
//! a symlink to the new one and `agmen.sock` as a symlink to `mavvy.sock`:
//! their hooks keep reaching the app until those agents are restarted.

use std::path::{Path, PathBuf};

pub const LEGACY_DATA_DIR: &str = "Agmen";
pub const DATA_DIR: &str = "Mavvy";
pub const LEGACY_TMUX_SOCKET: &str = "agmen";
pub const TMUX_SOCKET: &str = "mavvy";
const LEGACY_HOOK_SOCKET: &str = "agmen.sock";
const HOOK_SOCKET: &str = "mavvy.sock";

/// Move `<base>/Agmen` to `<base>/Mavvy` when only the legacy dir exists.
/// Returns log lines (empty when there was nothing to do).
pub fn migrate_data_dir(base: &Path) -> Vec<String> {
    let legacy = base.join(LEGACY_DATA_DIR);
    let new = base.join(DATA_DIR);
    let mut log = Vec::new();
    if new.symlink_metadata().is_ok() {
        // Already migrated, or both exist: use Mavvy, leave Agmen alone.
        if legacy
            .symlink_metadata()
            .is_ok_and(|m| !m.file_type().is_symlink())
        {
            log.push(format!(
                "migrate data dir: both {} and {} exist; using {DATA_DIR}, {LEGACY_DATA_DIR} left untouched",
                legacy.display(),
                new.display()
            ));
        }
        return log;
    }
    if !legacy.is_dir()
        || legacy
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    {
        return log;
    }
    if let Err(e) = std::fs::rename(&legacy, &new) {
        log.push(format!(
            "migrate data dir: rename {} -> {} failed: {e}",
            legacy.display(),
            new.display()
        ));
        return log;
    }
    log.push(format!(
        "migrate data dir: renamed {} -> {}",
        legacy.display(),
        new.display()
    ));
    log.extend(link_legacy_paths(base));
    log
}

/// Symlinks so hooks of sessions started by Agmen still reach Mavvy:
/// `<base>/Agmen -> Mavvy` and `<base>/Mavvy/agmen.sock -> mavvy.sock`.
fn link_legacy_paths(base: &Path) -> Vec<String> {
    let mut log = Vec::new();
    let new = base.join(DATA_DIR);
    let old_sock = new.join(LEGACY_HOOK_SOCKET);
    // The dead Agmen hook socket moved with the dir; only a socket (never a
    // regular file) is replaced.
    if old_sock.symlink_metadata().is_ok_and(|m| is_socket(&m)) {
        let _ = std::fs::remove_file(&old_sock);
    }
    if old_sock.symlink_metadata().is_err() {
        match symlink(Path::new(HOOK_SOCKET), &old_sock) {
            Ok(()) => log.push(format!(
                "migrate data dir: linked {} -> {HOOK_SOCKET}",
                old_sock.display()
            )),
            Err(e) => log.push(format!(
                "migrate data dir: link {} failed: {e}",
                old_sock.display()
            )),
        }
    }
    let legacy = base.join(LEGACY_DATA_DIR);
    match symlink(Path::new(DATA_DIR), &legacy) {
        Ok(()) => log.push(format!(
            "migrate data dir: linked {} -> {DATA_DIR}",
            legacy.display()
        )),
        Err(e) => log.push(format!(
            "migrate data dir: link {} failed: {e}",
            legacy.display()
        )),
    }
    log
}

#[cfg(unix)]
fn is_socket(m: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::FileTypeExt;
    m.file_type().is_socket()
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// tmux's socket dir for this user: `$TMUX_TMPDIR` (or `/tmp`) + `tmux-<uid>`.
pub fn tmux_socket_dir(tmux_tmpdir: Option<std::ffi::OsString>) -> PathBuf {
    let base = tmux_tmpdir
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    // SAFETY: getuid has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };
    base.join(format!("tmux-{uid}"))
}

/// Result of [`migrate_tmux_socket`]: the socket name to use this run, and
/// log lines describing what happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketMigration {
    pub name: String,
    pub log: Vec<String>,
}

/// Carry a live Agmen tmux server over to the `mavvy` socket name by
/// renaming its socket file in `dir`. `answers(path)` reports whether a tmux
/// server answers on the socket at `path` (see [`tmux_answers`]).
///
/// - `mavvy` exists, or `agmen` doesn't: nothing to do, use `mavvy`.
/// - `agmen` exists but no server answers on it: stale, leave it, use `mavvy`.
/// - otherwise rename `agmen` → `mavvy` and check the server answers there;
///   if it doesn't, rename it back and use `agmen` for this run.
pub fn migrate_tmux_socket(dir: &Path, answers: impl Fn(&Path) -> bool) -> SocketMigration {
    let legacy = dir.join(LEGACY_TMUX_SOCKET);
    let new = dir.join(TMUX_SOCKET);
    let done = |name: &str, log: Vec<String>| SocketMigration {
        name: name.into(),
        log,
    };
    if new.symlink_metadata().is_ok() || legacy.symlink_metadata().is_err() {
        return done(TMUX_SOCKET, vec![]);
    }
    if !answers(&legacy) {
        let line = format!(
            "migrate tmux socket: {} has no live server; left as is",
            legacy.display()
        );
        return done(TMUX_SOCKET, vec![line]);
    }
    if let Err(e) = std::fs::rename(&legacy, &new) {
        let line = format!(
            "migrate tmux socket: rename {} -> {} failed: {e}; using {LEGACY_TMUX_SOCKET}",
            legacy.display(),
            new.display()
        );
        return done(LEGACY_TMUX_SOCKET, vec![line]);
    }
    if answers(&new) {
        let line = format!(
            "migrate tmux socket: renamed {} -> {}",
            legacy.display(),
            new.display()
        );
        return done(TMUX_SOCKET, vec![line]);
    }
    let back = match std::fs::rename(&new, &legacy) {
        Ok(()) => "renamed back".to_string(),
        Err(e) => format!("rename back failed: {e}"),
    };
    let line = format!(
        "migrate tmux socket: server did not answer on {}; {back}; using {LEGACY_TMUX_SOCKET}",
        new.display()
    );
    done(LEGACY_TMUX_SOCKET, vec![line])
}

/// True when `tmux -S <socket> ls` succeeds (bounded to a few seconds).
pub fn tmux_answers(bin: &Path, socket: &Path) -> bool {
    let mut c = std::process::Command::new(bin);
    c.arg("-S").arg(socket).arg("ls").env_remove("TMUX");
    crate::tmux::output_with_timeout(c, std::time::Duration::from_secs(3), "tmux ls")
        .is_ok_and(|o| o.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn data_dir_renamed_and_linked() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        std::fs::create_dir(base.join("Agmen")).unwrap();
        std::fs::write(base.join("Agmen/store.json"), "{}").unwrap();
        let _l = std::os::unix::net::UnixListener::bind(base.join("Agmen/agmen.sock")).unwrap();

        let log = migrate_data_dir(base);
        assert!(log[0].contains("renamed"), "{log:?}");
        assert_eq!(
            std::fs::read_to_string(base.join("Mavvy/store.json")).unwrap(),
            "{}"
        );
        assert!(base
            .join("Agmen")
            .symlink_metadata()
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            std::fs::read_link(base.join("Agmen")).unwrap(),
            Path::new("Mavvy")
        );
        assert_eq!(
            std::fs::read_link(base.join("Mavvy/agmen.sock")).unwrap(),
            Path::new("mavvy.sock")
        );
        // A legacy path through the symlinks reaches the new hook socket.
        let _srv = std::os::unix::net::UnixListener::bind(base.join("Mavvy/mavvy.sock")).unwrap();
        std::os::unix::net::UnixStream::connect(base.join("Agmen/agmen.sock")).unwrap();

        // Idempotent.
        assert!(migrate_data_dir(base).is_empty());
    }

    #[test]
    fn data_dir_both_exist_leaves_legacy() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("Agmen")).unwrap();
        std::fs::create_dir(tmp.path().join("Mavvy")).unwrap();
        std::fs::write(tmp.path().join("Agmen/store.json"), "old").unwrap();
        let log = migrate_data_dir(tmp.path());
        assert!(log[0].contains("both"), "{log:?}");
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("Agmen/store.json")).unwrap(),
            "old"
        );
        assert!(!tmp.path().join("Mavvy/store.json").exists());
    }

    #[test]
    fn data_dir_nothing_to_do() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(migrate_data_dir(tmp.path()).is_empty());
        assert!(!tmp.path().join("Mavvy").exists());
    }

    #[test]
    fn tmux_socket_dir_uses_tmpdir() {
        let uid = unsafe { libc::getuid() };
        assert_eq!(
            tmux_socket_dir(Some("/x".into())),
            PathBuf::from(format!("/x/tmux-{uid}"))
        );
        assert_eq!(
            tmux_socket_dir(None),
            PathBuf::from(format!("/tmp/tmux-{uid}"))
        );
        assert_eq!(
            tmux_socket_dir(Some("".into())),
            PathBuf::from(format!("/tmp/tmux-{uid}"))
        );
    }

    #[test]
    fn socket_absent_or_already_migrated() {
        let tmp = tempfile::tempdir().unwrap();
        let never = |_: &Path| panic!("must not probe");
        assert_eq!(migrate_tmux_socket(tmp.path(), never).name, "mavvy");
        std::fs::write(tmp.path().join("agmen"), "").unwrap();
        std::fs::write(tmp.path().join("mavvy"), "").unwrap();
        let m = migrate_tmux_socket(tmp.path(), never);
        assert_eq!(m.name, "mavvy");
        assert!(tmp.path().join("agmen").exists());
    }

    #[test]
    fn stale_legacy_socket_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("agmen"), "").unwrap();
        let m = migrate_tmux_socket(tmp.path(), |_| false);
        assert_eq!(m.name, "mavvy");
        assert!(tmp.path().join("agmen").exists());
        assert!(!tmp.path().join("mavvy").exists());
    }

    #[test]
    fn failed_verification_renames_back() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("agmen"), "").unwrap();
        let m = migrate_tmux_socket(tmp.path(), |p| p.ends_with("agmen"));
        assert_eq!(m.name, "agmen");
        assert!(tmp.path().join("agmen").exists());
        assert!(!tmp.path().join("mavvy").exists());
        assert!(m.log[0].contains("renamed back"), "{:?}", m.log);
    }

    /// A real tmux server on a throwaway TMUX_TMPDIR (never the user's
    /// socket dir): its socket file is renamed and the server keeps its
    /// sessions under the new name.
    #[test]
    fn live_tmux_server_carried_over() {
        let Some(bin) = crate::tmux::resolve_bin() else {
            eprintln!("tmux not installed; skipping");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmux_socket_dir(Some(tmp.path().into()));
        assert!(dir.starts_with(tmp.path()));
        let tmux = |args: &[&str]| {
            Command::new(&bin)
                .env("TMUX_TMPDIR", tmp.path())
                .env_remove("TMUX")
                .args(["-f", "/dev/null"])
                .args(args)
                .output()
                .unwrap()
        };
        let started = tmux(&[
            "-L",
            "agmen",
            "new-session",
            "-d",
            "-s",
            "agm-x-y",
            "sleep 60",
        ]);
        assert!(
            started.status.success(),
            "{}",
            String::from_utf8_lossy(&started.stderr)
        );
        assert!(dir.join("agmen").exists());

        let m = migrate_tmux_socket(&dir, |p| tmux_answers(&bin, p));
        assert_eq!(m.name, "mavvy", "{:?}", m.log);
        assert!(!dir.join("agmen").exists());
        let ls = tmux(&["-L", "mavvy", "ls", "-F", "#{session_name}"]);
        assert!(ls.status.success());
        assert_eq!(String::from_utf8_lossy(&ls.stdout).trim(), "agm-x-y");

        // Idempotent: second run is a no-op.
        let again = migrate_tmux_socket(&dir, |_| panic!("must not probe"));
        assert_eq!(
            again,
            SocketMigration {
                name: "mavvy".into(),
                log: vec![]
            }
        );
        let _ = tmux(&["-L", "mavvy", "kill-server"]);
    }
}
