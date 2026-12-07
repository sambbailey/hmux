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
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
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
}
