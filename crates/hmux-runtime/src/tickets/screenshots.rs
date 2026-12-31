//! Screenshots the owner attaches to a ticket. The picked files are copied
//! into hmux's data dir (`<root>/<project>/<dir>/<n>.<ext>`) so the ticket
//! keeps them however the originals move, and the agent's first prompt
//! carries them as images.

use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};

/// Most screenshots one ticket may carry.
pub const MAX_SCREENSHOTS: usize = 5;
/// Largest screenshot accepted, in bytes.
pub const MAX_BYTES: u64 = 30_000_000;

/// The stored extension for an image path, `None` for anything else.
pub(super) fn image_ext(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "png",
        "jpg" | "jpeg" => "jpg",
        "gif" => "gif",
        "webp" => "webp",
        _ => return None,
    })
}

pub(super) fn safe_component(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        "_".into()
    } else {
        out
    }
}

/// Refuse more screenshots than one ticket may carry.
pub fn check_count(n: usize) -> Result<()> {
    ensure!(
        n <= MAX_SCREENSHOTS,
        "a ticket can have at most {MAX_SCREENSHOTS} screenshots"
    );
    Ok(())
}

/// Check `sources` (absolute image paths) and copy them under `root` in a new
/// directory of their own. Returns the stored paths, in order. Nothing is
/// left behind on error.
pub fn store(root: &Path, project: &str, stamp: u64, sources: &[String]) -> Result<Vec<String>> {
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    check_count(sources.len())?;
    let mut picked = Vec::with_capacity(sources.len());
    for s in sources {
        let p = Path::new(s);
        let name = p
            .file_name()
            .map_or(s.as_str().into(), |n| n.to_string_lossy());
        let Some(ext) = image_ext(p) else {
            bail!("{name} is not a PNG, JPEG, GIF or WebP image");
        };
        let meta = std::fs::metadata(p).with_context(|| format!("can't read {name}"))?;
        ensure!(meta.is_file(), "{name} is not a file");
        ensure!(meta.len() <= MAX_BYTES, "{name} is too large (30 MB max)");
        picked.push((p, ext));
    }
    let base = root.join(safe_component(project));
    std::fs::create_dir_all(&base)?;
    // A fresh directory per ticket: `create_dir` fails if it exists.
    let mut n = 0u32;
    let dir = loop {
        let d = base.join(if n == 0 {
            stamp.to_string()
        } else {
            format!("{stamp}-{n}")
        });
        match std::fs::create_dir(&d) {
            Ok(()) => break d,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e).context("create screenshot folder"),
        }
    };
    let copied: Result<Vec<String>> = picked
        .iter()
        .enumerate()
        .map(|(i, (src, ext))| {
            let dst = dir.join(format!("screenshot-{}.{ext}", i + 1));
            std::fs::copy(src, &dst).with_context(|| format!("copy {}", src.display()))?;
            Ok(dst.to_string_lossy().into_owned())
        })
        .collect();
    if copied.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    copied
}

/// Delete single stored screenshots, and a folder once it is empty.
pub fn remove_files(root: &Path, stored: &[String]) {
    for p in stored.iter().map(Path::new).filter(|p| p.starts_with(root)) {
        let _ = std::fs::remove_file(p);
        if let Some(dir) = p.parent().filter(|d| *d != root) {
            // Fails, as it should, while the folder still holds others.
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// Delete stored screenshots (their folder, when it lies under `root`).
pub fn remove(root: &Path, stored: &[String]) {
    let dirs: std::collections::BTreeSet<PathBuf> = stored
        .iter()
        .filter_map(|s| Path::new(s).parent().map(Path::to_path_buf))
        .filter(|d| d.starts_with(root) && d != root)
        .collect();
    for d in dirs {
        let _ = std::fs::remove_dir_all(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> String {
        let p = dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn store_copies_into_a_fresh_folder() {
        let src = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let a = write(src.path(), "Shot 1.PNG", b"png");
        let b = write(src.path(), "b.jpeg", b"jpg");
        let got = store(root.path(), "ws/1", 7, &[a.clone(), b]).unwrap();
        assert_eq!(got.len(), 2);
        assert!(got[0].ends_with("screenshot-1.png") && got[1].ends_with("screenshot-2.jpg"));
        assert!(got
            .iter()
            .all(|p| Path::new(p).starts_with(root.path().join("ws_1"))));
        assert_eq!(std::fs::read(&got[0]).unwrap(), b"png");
        // The original can go; the ticket keeps its copy.
        std::fs::remove_file(&a).unwrap();
        assert!(Path::new(&got[0]).is_file());
        // Same stamp again: a separate folder.
        let again = store(root.path(), "ws/1", 7, &[got[1].clone()]).unwrap();
        assert_ne!(Path::new(&again[0]).parent(), Path::new(&got[0]).parent());
    }

    #[test]
    fn store_rejects_too_many_non_images_and_missing_files() {
        let src = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let six: Vec<String> = (0..6)
            .map(|i| write(src.path(), &format!("{i}.png"), b"x"))
            .collect();
        let e = store(root.path(), "p", 1, &six).unwrap_err();
        assert!(e.to_string().contains("at most 5"), "{e}");
        let txt = write(src.path(), "notes.txt", b"x");
        let e = store(root.path(), "p", 1, &[txt]).unwrap_err();
        assert!(e.to_string().contains("notes.txt is not"), "{e}");
        let gone = src.path().join("gone.png").to_string_lossy().into_owned();
        assert!(store(root.path(), "p", 1, &[gone]).is_err());
        assert!(
            !root.path().join("p").exists()
                || std::fs::read_dir(root.path().join("p"))
                    .unwrap()
                    .next()
                    .is_none()
        );
        assert!(store(root.path(), "p", 1, &[]).unwrap().is_empty());
    }

    #[test]
    fn remove_deletes_only_folders_under_root() {
        let src = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let a = write(src.path(), "a.png", b"x");
        let got = store(root.path(), "p", 1, std::slice::from_ref(&a)).unwrap();
        remove(root.path(), &got);
        assert!(!Path::new(&got[0]).exists());
        assert!(!Path::new(&got[0]).parent().unwrap().exists());
        // Paths outside the root are never touched.
        remove(root.path(), std::slice::from_ref(&a));
        assert!(Path::new(&a).exists());
    }
}
