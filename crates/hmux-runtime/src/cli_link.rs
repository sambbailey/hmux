//! `hmux` on every session's PATH: `<data dir>/bin/hmux` is a symlink to the
//! bundled `hmux-cli` sidecar (the app's own executable is already called
//! `hmux`, so the sidecar cannot share the name).

use std::path::{Path, PathBuf};

/// Directory put at the front of every session's `PATH`.
pub fn bin_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("bin")
}

/// Make `<data dir>/bin/hmux` point at `exe_dir/hmux-cli`, replacing a link
/// left by another install location. Missing sidecar → error, nothing made.
pub fn ensure(data_dir: &Path, exe_dir: &Path) -> std::io::Result<()> {
    let sidecar = exe_dir.join("hmux-cli");
    if !sidecar.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{} not found", sidecar.display()),
        ));
    }
    let dir = bin_dir(data_dir);
    std::fs::create_dir_all(&dir)?;
    let link = dir.join("hmux");
    if std::fs::read_link(&link).is_ok_and(|t| t == sidecar) {
        return Ok(());
    }
    if std::fs::symlink_metadata(&link).is_ok() {
        std::fs::remove_file(&link)?;
    }
    std::os::unix::fs::symlink(&sidecar, &link)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_exe_dir(dir: &Path) -> PathBuf {
        let exe = dir.join("MacOS");
        std::fs::create_dir_all(&exe).unwrap();
        std::fs::write(exe.join("hmux-cli"), "#!/bin/sh\n").unwrap();
        exe
    }

    #[test]
    fn creates_link_to_the_sidecar() {
        let d = tempfile::tempdir().unwrap();
        let exe = fake_exe_dir(d.path());
        let data = d.path().join("data");
        ensure(&data, &exe).unwrap();
        let link = bin_dir(&data).join("hmux");
        assert_eq!(std::fs::read_link(&link).unwrap(), exe.join("hmux-cli"));
        assert!(link.exists(), "link resolves");
    }

    #[test]
    fn repoints_a_stale_link_and_is_idempotent() {
        let d = tempfile::tempdir().unwrap();
        let old = fake_exe_dir(&d.path().join("old"));
        let new = fake_exe_dir(&d.path().join("new"));
        let data = d.path().join("data");
        ensure(&data, &old).unwrap();
        ensure(&data, &new).unwrap();
        ensure(&data, &new).unwrap();
        assert_eq!(
            std::fs::read_link(bin_dir(&data).join("hmux")).unwrap(),
            new.join("hmux-cli")
        );
    }

    #[test]
    fn missing_sidecar_is_an_error_and_makes_no_link() {
        let d = tempfile::tempdir().unwrap();
        let data = d.path().join("data");
        assert!(ensure(&data, d.path()).is_err());
        assert!(!bin_dir(&data).join("hmux").exists());
    }

    #[test]
    fn replaces_a_regular_file_named_hmux() {
        let d = tempfile::tempdir().unwrap();
        let exe = fake_exe_dir(d.path());
        let data = d.path().join("data");
        std::fs::create_dir_all(bin_dir(&data)).unwrap();
        std::fs::write(bin_dir(&data).join("hmux"), "junk").unwrap();
        ensure(&data, &exe).unwrap();
        assert!(std::fs::symlink_metadata(bin_dir(&data).join("hmux"))
            .unwrap()
            .file_type()
            .is_symlink());
    }
}
