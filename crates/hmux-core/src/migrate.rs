//! One-shot, idempotent startup migration from the pre-rename names
//! ("Mavvy", and "Agmen" before it).
//!
//! Two things move: the data dir (`<data_dir>/Mavvy` or `<data_dir>/Agmen`
//! → `<data_dir>/hmux`) and the tmux socket file (`<socket dir>/mavvy` or
//! `<socket dir>/agmen` → `<socket dir>/hmux`). Every step reports what it
//! did as a log line and never fails startup: on any error the app carries
//! on with whatever is on disk.
//!
//! Agent sessions started by Mavvy or Agmen keep `MAVVY_SOCKET` /
//! `AGMEN_SOCKET` (and `_SPOOL`) pointing into their old data dir, so after
//! the rename the old dir names are left as symlinks to the new one and the
//! old hook socket names (`mavvy.sock`, `agmen.sock`) as symlinks to
//! `hmux.sock`: their hooks keep reaching the app until those agents are
//! restarted.

use std::path::{Path, PathBuf};

pub const DATA_DIR: &str = "hmux";
/// Pre-rename data dir names, newest first.
pub const LEGACY_DATA_DIRS: [&str; 2] = ["Mavvy", "Agmen"];
pub const TMUX_SOCKET: &str = "hmux";
/// Pre-rename tmux socket names, newest first.
pub const LEGACY_TMUX_SOCKETS: [&str; 2] = ["mavvy", "agmen"];
const HOOK_SOCKET: &str = "hmux.sock";
/// Pre-rename hook socket names inside the data dir, newest first.
const LEGACY_HOOK_SOCKETS: [&str; 2] = ["mavvy.sock", "agmen.sock"];

fn is_symlink(p: &Path) -> bool {
    p.symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
}

/// A real directory (not a symlink to one).
fn is_real_dir(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// True when the symlink at `link` points at one of `names`, either by bare
/// name (`Mavvy`) or by an absolute path to that name in `dir`.
fn links_to_one_of(link: &Path, dir: &Path, names: &[&str]) -> bool {
    let Ok(target) = std::fs::read_link(link) else {
        return false;
    };
    names
        .iter()
        .any(|n| target == Path::new(n) || target == dir.join(n))
}

/// Move the newest pre-rename data dir (`<base>/Mavvy`, else `<base>/Agmen`)
/// to `<base>/hmux` when `hmux` doesn't exist yet. Only a real dir is moved;
/// a legacy name that is a symlink is skipped. Returns log lines (empty
/// when there was nothing to do).
pub fn migrate_data_dir(base: &Path) -> Vec<String> {
    let new = base.join(DATA_DIR);
    let mut log = Vec::new();
    if new.symlink_metadata().is_ok() {
        // Already migrated, or a legacy dir also exists: use hmux, leave
        // the legacy one alone.
        for name in LEGACY_DATA_DIRS {
            let legacy = base.join(name);
            if is_real_dir(&legacy) {
                log.push(format!(
                    "migrate data dir: both {} and {} exist; using {DATA_DIR}, {name} left untouched",
                    legacy.display(),
                    new.display()
                ));
            }
        }
        return log;
    }
    let Some(source) = LEGACY_DATA_DIRS
        .iter()
        .copied()
        .find(|n| is_real_dir(&base.join(n)))
    else {
        return log;
    };
    let legacy = base.join(source);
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
    for other in LEGACY_DATA_DIRS.iter().filter(|n| **n != source) {
        if is_real_dir(&base.join(other)) {
            log.push(format!(
                "migrate data dir: {} also exists; left untouched",
                base.join(other).display()
            ));
        }
    }
    log.extend(link_legacy_paths(base, source));
    log
}

/// (Re)point `link` at `target`: create it when missing, or replace it when
/// `replace` says the thing there is ours to replace.
fn ensure_link(link: &Path, target: &str, replace: bool, log: &mut Vec<String>) {
    if link.symlink_metadata().is_ok() {
        if !replace {
            return;
        }
        if let Err(e) = std::fs::remove_file(link) {
            log.push(format!(
                "migrate data dir: replace {} failed: {e}",
                link.display()
            ));
            return;
        }
    }
    match symlink(Path::new(target), link) {
        Ok(()) => log.push(format!(
            "migrate data dir: linked {} -> {target}",
            link.display()
        )),
        Err(e) => log.push(format!(
            "migrate data dir: link {} failed: {e}",
            link.display()
        )),
    }
}

/// Symlinks so hooks of sessions started before the rename still reach
/// hmux, after `<base>/<source>` was moved to `<base>/hmux`:
///
/// - `<base>/<source> -> hmux`;
/// - any other legacy data dir name that was a symlink into the rename
///   chain (e.g. `Agmen -> Mavvy`) is repointed at `hmux` so it never
///   dangles; anything else there is left alone;
/// - inside `hmux`, each legacy hook socket name that is a dead socket
///   (moved with the dir) or a symlink to one of our socket names (e.g.
///   `agmen.sock -> mavvy.sock`) is replaced by a symlink to `hmux.sock`,
///   and the source's own (`mavvy.sock` for Mavvy) is created if missing.
///   Regular files are never touched.
fn link_legacy_paths(base: &Path, source: &str) -> Vec<String> {
    let mut log = Vec::new();
    let new = base.join(DATA_DIR);

    let all_socks: Vec<&str> = std::iter::once(HOOK_SOCKET)
        .chain(LEGACY_HOOK_SOCKETS)
        .collect();
    let source_idx = LEGACY_DATA_DIRS.iter().position(|n| *n == source);
    for (i, sock) in LEGACY_HOOK_SOCKETS.iter().enumerate() {
        let path = new.join(sock);
        let replace = match path.symlink_metadata() {
            Err(_) => Some(i) == source_idx,
            Ok(m) if is_socket(&m) => true,
            Ok(m) if m.file_type().is_symlink() => links_to_one_of(&path, &new, &all_socks),
            Ok(_) => false,
        };
        if replace {
            ensure_link(&path, HOOK_SOCKET, true, &mut log);
        }
    }

    let all_dirs: Vec<&str> = std::iter::once(DATA_DIR).chain(LEGACY_DATA_DIRS).collect();
    for name in LEGACY_DATA_DIRS {
        let path = base.join(name);
        if name == source {
            ensure_link(&path, DATA_DIR, false, &mut log);
        } else if is_symlink(&path) && links_to_one_of(&path, base, &all_dirs) {
            ensure_link(&path, DATA_DIR, true, &mut log);
        }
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

/// Carry a live pre-rename tmux server over to the `hmux` socket name by
/// renaming its socket file in `dir`. `answers(path)` reports whether a tmux
/// server answers on the socket at `path` (see [`tmux_answers`]).
///
/// - `hmux` exists and either answers or no legacy socket exists: nothing
///   to do, use `hmux`. A dead `hmux` socket file next to a live legacy
///   server is removed so it doesn't shadow it (if it can't be removed,
///   the live legacy name is used this run).
/// - otherwise take the legacy names newest first (`mavvy`, then `agmen`);
///   a missing one is skipped, one where no server answers is stale (left
///   as is, logged) and skipped;
/// - the first live one is renamed to `hmux` and checked to answer there; if
///   it doesn't, it is renamed back and its legacy name is used this run.
/// - no live legacy server: use `hmux`.
pub fn migrate_tmux_socket(dir: &Path, answers: impl Fn(&Path) -> bool) -> SocketMigration {
    let new = dir.join(TMUX_SOCKET);
    let mut log = Vec::new();
    let any_legacy = LEGACY_TMUX_SOCKETS
        .iter()
        .any(|n| dir.join(n).symlink_metadata().is_ok());
    let mut stale_new = false;
    if new.symlink_metadata().is_ok() {
        if !any_legacy || answers(&new) {
            return SocketMigration {
                name: TMUX_SOCKET.into(),
                log,
            };
        }
        // A dead `hmux` socket must not shadow a live legacy server.
        stale_new = true;
    }
    for name in LEGACY_TMUX_SOCKETS {
        let legacy = dir.join(name);
        if legacy.symlink_metadata().is_err() {
            continue;
        }
        if !answers(&legacy) {
            log.push(format!(
                "migrate tmux socket: {} has no live server; left as is",
                legacy.display()
            ));
            continue;
        }
        if stale_new {
            let is_sock = new.symlink_metadata().is_ok_and(|m| is_socket(&m));
            let removed = is_sock && std::fs::remove_file(&new).is_ok();
            if !removed {
                log.push(format!(
                    "migrate tmux socket: {} is not a live server and could not be cleared; using {name}",
                    new.display()
                ));
                return SocketMigration {
                    name: name.into(),
                    log,
                };
            }
            log.push(format!(
                "migrate tmux socket: removed stale {}",
                new.display()
            ));
        }
        if let Err(e) = std::fs::rename(&legacy, &new) {
            log.push(format!(
                "migrate tmux socket: rename {} -> {} failed: {e}; using {name}",
                legacy.display(),
                new.display()
            ));
            return SocketMigration {
                name: name.into(),
                log,
            };
        }
        if answers(&new) {
            log.push(format!(
                "migrate tmux socket: renamed {} -> {}",
                legacy.display(),
                new.display()
            ));
            return SocketMigration {
                name: TMUX_SOCKET.into(),
                log,
            };
        }
        let back = match std::fs::rename(&new, &legacy) {
            Ok(()) => "renamed back".to_string(),
            Err(e) => format!("rename back failed: {e}"),
        };
        log.push(format!(
            "migrate tmux socket: server did not answer on {}; {back}; using {name}",
            new.display()
        ));
        return SocketMigration {
            name: name.into(),
            log,
        };
    }
    SocketMigration {
        name: TMUX_SOCKET.into(),
        log,
    }
}

/// False only when tmux says that nobody answers on `socket`: a server that is
/// slow to answer (bounded to a few seconds) must not have its socket removed.
pub fn tmux_answers(bin: &Path, socket: &Path) -> bool {
    let mut c = std::process::Command::new(bin);
    c.arg("-S").arg(socket).arg("ls").env_remove("TMUX");
    crate::tmux::output_with_timeout(c, std::time::Duration::from_secs(3), "tmux ls")
        .map_or(true, |o| o.status.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::process::Command;

    fn link_of(p: &Path) -> PathBuf {
        assert!(is_symlink(p), "{} is not a symlink", p.display());
        std::fs::read_link(p).unwrap()
    }

    #[test]
    fn only_a_tmux_that_says_nobody_is_there_does_not_answer() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let answers = |script: &str| {
            let bin = d.path().join("tmux");
            std::fs::write(&bin, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            tmux_answers(&bin, &d.path().join("s"))
        };
        assert!(answers("exit 0"));
        assert!(!answers("exit 1"));
        assert!(answers("exec sleep 30"), "slow is not dead");
    }

    /// A dead socket file at `p` (bound, then the listener dropped).
    fn dead_socket(p: &Path) {
        drop(UnixListener::bind(p).unwrap());
        assert!(p.symlink_metadata().is_ok_and(|m| is_socket(&m)));
    }

    /// The real state after the Agmen → Mavvy migration: `Mavvy` is a real
    /// dir holding a (dead) `mavvy.sock` and `agmen.sock -> mavvy.sock`, and
    /// `Agmen -> Mavvy`. Afterwards every old path resolves into `hmux`.
    #[test]
    fn chained_agmen_mavvy_to_hmux() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let mavvy = base.join("Mavvy");
        std::fs::create_dir(&mavvy).unwrap();
        std::fs::write(mavvy.join("store.json"), "{}").unwrap();
        std::fs::write(mavvy.join("spool.jsonl"), "").unwrap();
        dead_socket(&mavvy.join("mavvy.sock"));
        symlink(Path::new("mavvy.sock"), &mavvy.join("agmen.sock")).unwrap();
        symlink(Path::new("Mavvy"), &base.join("Agmen")).unwrap();

        let log = migrate_data_dir(base);
        assert!(log[0].contains("renamed"), "{log:?}");
        assert!(is_real_dir(&base.join("hmux")));
        assert_eq!(
            std::fs::read_to_string(base.join("hmux/store.json")).unwrap(),
            "{}"
        );
        assert_eq!(link_of(&base.join("Mavvy")), Path::new("hmux"));
        assert_eq!(
            link_of(&base.join("Agmen")),
            Path::new("hmux"),
            "Agmen must not dangle"
        );
        assert_eq!(
            link_of(&base.join("hmux/mavvy.sock")),
            Path::new("hmux.sock")
        );
        assert_eq!(
            link_of(&base.join("hmux/agmen.sock")),
            Path::new("hmux.sock")
        );

        // Every legacy path reaches the new data and hook socket.
        let _srv = UnixListener::bind(base.join("hmux/hmux.sock")).unwrap();
        for p in [
            "Mavvy/mavvy.sock",
            "Agmen/agmen.sock",
            "Agmen/mavvy.sock",
            "Mavvy/agmen.sock",
            "hmux/hmux.sock",
        ] {
            UnixStream::connect(base.join(p)).unwrap_or_else(|e| panic!("{p}: {e}"));
        }
        for p in ["Agmen/store.json", "Mavvy/store.json"] {
            assert_eq!(std::fs::read_to_string(base.join(p)).unwrap(), "{}", "{p}");
        }
        assert!(base.join("Agmen/spool.jsonl").is_file());

        // Idempotent.
        assert!(migrate_data_dir(base).is_empty());
        assert_eq!(link_of(&base.join("Agmen")), Path::new("hmux"));
    }

    /// Straight from Agmen (Mavvy never ran): the Agmen dir moves, `Agmen`
    /// and `agmen.sock` link to the new names, and no Mavvy names appear.
    #[test]
    fn agmen_only_to_hmux() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        std::fs::create_dir(base.join("Agmen")).unwrap();
        std::fs::write(base.join("Agmen/store.json"), "a").unwrap();
        dead_socket(&base.join("Agmen/agmen.sock"));

        let log = migrate_data_dir(base);
        assert!(log[0].contains("renamed"), "{log:?}");
        assert_eq!(
            std::fs::read_to_string(base.join("hmux/store.json")).unwrap(),
            "a"
        );
        assert_eq!(link_of(&base.join("Agmen")), Path::new("hmux"));
        assert_eq!(
            link_of(&base.join("hmux/agmen.sock")),
            Path::new("hmux.sock")
        );
        assert!(base.join("Mavvy").symlink_metadata().is_err());
        assert!(base.join("hmux/mavvy.sock").symlink_metadata().is_err());
        let _srv = UnixListener::bind(base.join("hmux/hmux.sock")).unwrap();
        UnixStream::connect(base.join("Agmen/agmen.sock")).unwrap();
        assert!(migrate_data_dir(base).is_empty());
    }

    /// Mavvy alone (fresh Mavvy install, no Agmen history).
    #[test]
    fn mavvy_only_to_hmux() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        std::fs::create_dir(base.join("Mavvy")).unwrap();
        dead_socket(&base.join("Mavvy/mavvy.sock"));
        let log = migrate_data_dir(base);
        assert!(log[0].contains("renamed"), "{log:?}");
        assert_eq!(link_of(&base.join("Mavvy")), Path::new("hmux"));
        assert_eq!(
            link_of(&base.join("hmux/mavvy.sock")),
            Path::new("hmux.sock")
        );
        assert!(
            base.join("Agmen").symlink_metadata().is_err(),
            "no Agmen link invented"
        );
        assert!(base.join("hmux/agmen.sock").symlink_metadata().is_err());
    }

    /// Mavvy missing its hook socket entirely still gets `mavvy.sock`.
    #[test]
    fn missing_source_socket_is_linked() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("Mavvy")).unwrap();
        migrate_data_dir(tmp.path());
        assert_eq!(
            link_of(&tmp.path().join("hmux/mavvy.sock")),
            Path::new("hmux.sock")
        );
    }

    /// A legacy name that is a symlink is never the source; the real dir
    /// behind the chain is moved and the symlink repointed.
    #[test]
    fn reversed_chain_mavvy_symlink_to_agmen() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        std::fs::create_dir(base.join("Agmen")).unwrap();
        std::fs::write(base.join("Agmen/store.json"), "x").unwrap();
        symlink(&base.join("Agmen"), &base.join("Mavvy")).unwrap(); // absolute
        let log = migrate_data_dir(base);
        assert!(log[0].contains("Agmen"), "{log:?}");
        assert_eq!(link_of(&base.join("Agmen")), Path::new("hmux"));
        assert_eq!(link_of(&base.join("Mavvy")), Path::new("hmux"));
        assert_eq!(
            std::fs::read_to_string(base.join("Mavvy/store.json")).unwrap(),
            "x"
        );
    }

    /// Symlinks and files that aren't ours are left alone.
    #[test]
    fn foreign_links_and_files_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::create_dir(base.join("Mavvy")).unwrap();
        std::fs::write(base.join("Mavvy/agmen.sock"), "a regular file").unwrap();
        symlink(Path::new("other.sock"), &base.join("Mavvy/mavvy.sock")).unwrap();
        symlink(&elsewhere, &base.join("Agmen")).unwrap();

        migrate_data_dir(base);
        assert_eq!(link_of(&base.join("Agmen")), elsewhere);
        assert_eq!(
            std::fs::read_to_string(base.join("hmux/agmen.sock")).unwrap(),
            "a regular file"
        );
        assert_eq!(
            link_of(&base.join("hmux/mavvy.sock")),
            Path::new("other.sock")
        );
    }

    /// Both Mavvy and Agmen are real dirs: the newest (Mavvy) moves, Agmen
    /// is left exactly as it was.
    #[test]
    fn both_legacy_dirs_real_newest_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        std::fs::create_dir(base.join("Agmen")).unwrap();
        std::fs::create_dir(base.join("Mavvy")).unwrap();
        std::fs::write(base.join("Agmen/store.json"), "old").unwrap();
        std::fs::write(base.join("Mavvy/store.json"), "new").unwrap();
        let log = migrate_data_dir(base);
        assert!(log.iter().any(|l| l.contains("also exists")), "{log:?}");
        assert_eq!(
            std::fs::read_to_string(base.join("hmux/store.json")).unwrap(),
            "new"
        );
        assert!(is_real_dir(&base.join("Agmen")));
        assert_eq!(
            std::fs::read_to_string(base.join("Agmen/store.json")).unwrap(),
            "old"
        );
        assert_eq!(link_of(&base.join("Mavvy")), Path::new("hmux"));
    }

    #[test]
    fn data_dir_hmux_and_legacy_exist_leaves_legacy() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("Mavvy")).unwrap();
        std::fs::create_dir(tmp.path().join("hmux")).unwrap();
        std::fs::write(tmp.path().join("Mavvy/store.json"), "old").unwrap();
        let log = migrate_data_dir(tmp.path());
        assert!(log[0].contains("both"), "{log:?}");
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("Mavvy/store.json")).unwrap(),
            "old"
        );
        assert!(!tmp.path().join("hmux/store.json").exists());
    }

    #[test]
    fn data_dir_nothing_to_do() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(migrate_data_dir(tmp.path()).is_empty());
        assert!(!tmp.path().join("hmux").exists());
        // A dangling legacy symlink alone isn't a source either.
        symlink(Path::new("gone"), &tmp.path().join("Mavvy")).unwrap();
        assert!(migrate_data_dir(tmp.path()).is_empty());
        assert!(!tmp.path().join("hmux").exists());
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
        assert_eq!(
            migrate_tmux_socket(tmp.path(), |_| false),
            SocketMigration {
                name: "hmux".into(),
                log: vec![]
            }
        );
        std::fs::write(tmp.path().join("hmux"), "").unwrap();
        assert_eq!(migrate_tmux_socket(tmp.path(), never).name, "hmux");
        for n in ["agmen", "mavvy"] {
            std::fs::write(tmp.path().join(n), "").unwrap();
        }
        // A live hmux server wins; legacy files are not probed or touched.
        let m = migrate_tmux_socket(tmp.path(), |p| {
            assert!(p.ends_with("hmux"), "probed {}", p.display());
            true
        });
        assert_eq!(
            m,
            SocketMigration {
                name: "hmux".into(),
                log: vec![]
            }
        );
        assert!(tmp.path().join("agmen").exists());
        assert!(tmp.path().join("mavvy").exists());
    }

    #[test]
    fn stale_hmux_socket_does_not_shadow_live_mavvy() {
        let tmp = tempfile::tempdir().unwrap();
        dead_socket(&tmp.path().join("hmux"));
        std::fs::write(tmp.path().join("mavvy"), "m").unwrap();
        let m = migrate_tmux_socket(tmp.path(), |p| {
            p.ends_with("mavvy") || {
                // After the rename the moved file answers as hmux.
                std::fs::read_to_string(p).is_ok_and(|c| c == "m")
            }
        });
        assert_eq!(m.name, "hmux", "{:?}", m.log);
        assert!(m.log[0].contains("removed stale"), "{:?}", m.log);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("hmux")).unwrap(),
            "m"
        );
        assert!(!tmp.path().join("mavvy").exists());
    }

    #[test]
    fn stale_hmux_regular_file_is_never_removed() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("hmux"), "not a socket").unwrap();
        std::fs::write(tmp.path().join("mavvy"), "").unwrap();
        let m = migrate_tmux_socket(tmp.path(), |p| p.ends_with("mavvy"));
        assert_eq!(m.name, "mavvy", "{:?}", m.log);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("hmux")).unwrap(),
            "not a socket"
        );
        assert!(tmp.path().join("mavvy").exists());
    }

    #[test]
    fn live_mavvy_wins_over_live_agmen() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("agmen"), "a").unwrap();
        std::fs::write(tmp.path().join("mavvy"), "m").unwrap();
        let m = migrate_tmux_socket(tmp.path(), |_| true);
        assert_eq!(m.name, "hmux", "{:?}", m.log);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("hmux")).unwrap(),
            "m"
        );
        assert!(!tmp.path().join("mavvy").exists());
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("agmen")).unwrap(),
            "a"
        );
    }

    #[test]
    fn stale_mavvy_falls_through_to_live_agmen() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("agmen"), "a").unwrap();
        std::fs::write(tmp.path().join("mavvy"), "m").unwrap();
        let m = migrate_tmux_socket(tmp.path(), |p| !p.ends_with("mavvy"));
        assert_eq!(m.name, "hmux", "{:?}", m.log);
        assert_eq!(
            std::fs::read_to_string(tmp.path().join("hmux")).unwrap(),
            "a"
        );
        assert!(tmp.path().join("mavvy").exists(), "stale socket left as is");
        assert!(m.log[0].contains("no live server"), "{:?}", m.log);
    }

    #[test]
    fn stale_legacy_sockets_left_alone() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("agmen"), "").unwrap();
        std::fs::write(tmp.path().join("mavvy"), "").unwrap();
        let m = migrate_tmux_socket(tmp.path(), |_| false);
        assert_eq!(m.name, "hmux");
        assert_eq!(m.log.len(), 2, "{:?}", m.log);
        assert!(tmp.path().join("agmen").exists());
        assert!(tmp.path().join("mavvy").exists());
        assert!(!tmp.path().join("hmux").exists());
    }

    #[test]
    fn failed_verification_renames_back() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("mavvy"), "").unwrap();
        let m = migrate_tmux_socket(tmp.path(), |p| p.ends_with("mavvy"));
        assert_eq!(m.name, "mavvy");
        assert!(tmp.path().join("mavvy").exists());
        assert!(!tmp.path().join("hmux").exists());
        assert!(m.log[0].contains("renamed back"), "{:?}", m.log);
    }

    /// Runs tmux against a throwaway TMUX_TMPDIR (never the user's socket
    /// dir).
    fn tmux_in(bin: &Path, tmpdir: &Path, args: &[&str]) -> std::process::Output {
        Command::new(bin)
            .env("TMUX_TMPDIR", tmpdir)
            .env_remove("TMUX")
            .args(["-f", "/dev/null"])
            .args(args)
            .output()
            .unwrap()
    }

    /// Start a real server on `-L <socket>` in `tmpdir` with one session.
    fn start_server(bin: &Path, tmpdir: &Path, socket: &str, session: &str) {
        let started = tmux_in(
            bin,
            tmpdir,
            &["-L", socket, "new-session", "-d", "-s", session, "sleep 60"],
        );
        assert!(
            started.status.success(),
            "{}",
            String::from_utf8_lossy(&started.stderr)
        );
    }

    /// A real Mavvy tmux server on a throwaway TMUX_TMPDIR: its socket file
    /// is renamed and the server keeps its sessions under the new name.
    #[test]
    fn live_mavvy_tmux_server_carried_over() {
        let Some(bin) = crate::tmux::resolve_bin() else {
            eprintln!("tmux not installed; skipping");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmux_socket_dir(Some(tmp.path().into()));
        assert!(dir.starts_with(tmp.path()));
        start_server(&bin, tmp.path(), "mavvy", "mvy-x-y");
        assert!(dir.join("mavvy").exists());

        let m = migrate_tmux_socket(&dir, |p| tmux_answers(&bin, p));
        assert_eq!(m.name, "hmux", "{:?}", m.log);
        assert!(!dir.join("mavvy").exists());
        let ls = tmux_in(
            &bin,
            tmp.path(),
            &["-L", "hmux", "ls", "-F", "#{session_name}"],
        );
        assert!(ls.status.success());
        assert_eq!(String::from_utf8_lossy(&ls.stdout).trim(), "mvy-x-y");

        // Idempotent: second run is a no-op.
        let again = migrate_tmux_socket(&dir, |_| panic!("must not probe"));
        assert_eq!(
            again,
            SocketMigration {
                name: "hmux".into(),
                log: vec![]
            }
        );
        let _ = tmux_in(&bin, tmp.path(), &["-L", "hmux", "kill-server"]);
    }

    /// A dead `hmux` socket left next to a live Mavvy server: the dead one
    /// is cleared and the live server carried over.
    #[test]
    fn live_mavvy_tmux_server_behind_stale_hmux() {
        let Some(bin) = crate::tmux::resolve_bin() else {
            eprintln!("tmux not installed; skipping");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmux_socket_dir(Some(tmp.path().into()));
        start_server(&bin, tmp.path(), "mavvy", "mvy-x-y");
        dead_socket(&dir.join("hmux"));
        let m = migrate_tmux_socket(&dir, |p| tmux_answers(&bin, p));
        assert_eq!(m.name, "hmux", "{:?}", m.log);
        let ls = tmux_in(
            &bin,
            tmp.path(),
            &["-L", "hmux", "ls", "-F", "#{session_name}"],
        );
        assert!(ls.status.success());
        assert_eq!(String::from_utf8_lossy(&ls.stdout).trim(), "mvy-x-y");
        let _ = tmux_in(&bin, tmp.path(), &["-L", "hmux", "kill-server"]);
    }

    /// A stale `mavvy` socket (no server) next to a live Agmen server: the
    /// Agmen server is carried over, the stale file is left alone.
    #[test]
    fn live_agmen_tmux_server_behind_stale_mavvy() {
        let Some(bin) = crate::tmux::resolve_bin() else {
            eprintln!("tmux not installed; skipping");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmux_socket_dir(Some(tmp.path().into()));
        start_server(&bin, tmp.path(), "agmen", "agm-x-y");
        dead_socket(&dir.join("mavvy"));

        let m = migrate_tmux_socket(&dir, |p| tmux_answers(&bin, p));
        assert_eq!(m.name, "hmux", "{:?}", m.log);
        assert!(
            m.log.iter().any(|l| l.contains("no live server")),
            "{:?}",
            m.log
        );
        assert!(dir.join("mavvy").exists());
        assert!(!dir.join("agmen").exists());
        let ls = tmux_in(
            &bin,
            tmp.path(),
            &["-L", "hmux", "ls", "-F", "#{session_name}"],
        );
        assert!(ls.status.success());
        assert_eq!(String::from_utf8_lossy(&ls.stdout).trim(), "agm-x-y");
        let _ = tmux_in(&bin, tmp.path(), &["-L", "hmux", "kill-server"]);
    }

    /// Only a stale `mavvy` socket: nothing answers, use `hmux` and a fresh
    /// server can start there.
    #[test]
    fn stale_mavvy_tmux_socket_ignored() {
        let Some(bin) = crate::tmux::resolve_bin() else {
            eprintln!("tmux not installed; skipping");
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmux_socket_dir(Some(tmp.path().into()));
        {
            use std::os::unix::fs::DirBuilderExt;
            // tmux insists on a private socket dir.
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)
                .unwrap();
        }
        dead_socket(&dir.join("mavvy"));
        let m = migrate_tmux_socket(&dir, |p| tmux_answers(&bin, p));
        assert_eq!(m.name, "hmux", "{:?}", m.log);
        assert!(!dir.join("hmux").exists());
        start_server(&bin, tmp.path(), "hmux", "hmx-x-y");
        let _ = tmux_in(&bin, tmp.path(), &["-L", "hmux", "kill-server"]);
    }
}
