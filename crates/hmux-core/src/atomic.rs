//! Atomic file replacement: write beside the target, then rename over it, so
//! readers and concurrent writers never see a partial file.

use std::path::{Path, PathBuf};

use anyhow::Context;

/// Replace `path` with `bytes`, creating its parent directory if missing. The
/// temp file is per-process, so two processes writing at once don't collide.
pub fn write(path: &Path, bytes: impl AsRef<[u8]>) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    write_in(path, bytes)
}

/// [`write`] into a folder that must already exist: a folder that is gone
/// stays gone. A write or rename that fails leaves no temp file behind.
pub fn write_in(path: &Path, bytes: impl AsRef<[u8]>) -> anyhow::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let done = std::fs::write(&tmp, bytes)
        .with_context(|| format!("writing {}", tmp.display()))
        .and_then(|()| {
            std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
        });
    if done.is_err() {
        // The first error is the one that counts; this one would only hide it.
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_the_file_creates_the_dir_and_leaves_no_temp() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("sub").join("f.json");
        write(&path, "one").unwrap();
        write(&path, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn a_failed_write_leaves_no_temp() {
        let d = tempfile::tempdir().unwrap();
        // A folder in the way: the rename fails after the temp is written.
        let path = d.path().join("f.json");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("inside"), "x").unwrap();
        let err = write(&path, "data").unwrap_err();
        assert!(format!("{err:#}").contains("replacing"), "{err:#}");
        let names: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("f.json")]);
    }

    #[test]
    fn write_in_does_not_make_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("gone").join("f.json");
        assert!(write_in(&path, "x").is_err());
        assert!(!d.path().join("gone").exists());
    }
}
