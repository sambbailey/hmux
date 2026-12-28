//! Which build a binary on disk is: two builds of one version differ.

use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

/// `"<size>-<mtime in whole seconds>"`.
pub fn of(exe: &Path) -> io::Result<String> {
    let meta = std::fs::metadata(exe)?;
    let mtime = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    Ok(format!("{}-{}", meta.len(), mtime.as_secs()))
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_copy_keeps_the_id_and_other_content_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let at = UNIX_EPOCH + Duration::from_millis(1_700_000_000_700);
        let file = |name: &str, content: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, content).unwrap();
            let f = File::options().write(true).open(&path).unwrap();
            f.set_modified(at).unwrap();
            path
        };
        let one = file("one", "binary");
        assert_eq!(of(&one).unwrap(), "6-1700000000");
        assert_eq!(of(&file("copy", "binary")).unwrap(), of(&one).unwrap());
        assert_ne!(of(&file("other", "binary2")).unwrap(), of(&one).unwrap());
        assert!(of(&dir.path().join("gone")).is_err());
    }
}
