//! Files view: list, read and save files inside a workspace's folder. Paths
//! are relative to the workspace folder; anything that would leave it (`..`,
//! an absolute path, a symlink pointing outside) is refused.

use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::git::{git_allowed, workspace_dir};
use crate::host::Host;

/// Larger text files open as "too large" (no text sent).
pub const MAX_TEXT: u64 = 10 * 1024 * 1024;

/// `rel` resolved under `root`, refused when it would land outside it.
pub(crate) fn resolve(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel);
    let plain = p
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !plain {
        return Err(format!("not a path inside the workspace: {rel}"));
    }
    let root = root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))?;
    let full = root.join(p);
    // A symlink can still point away: check the real path of the deepest part that exists.
    let mut probe = full.clone();
    let mut links = 0;
    loop {
        if let Ok(real) = probe.canonicalize() {
            if !real.starts_with(&root) {
                return Err(format!("{rel} is outside the workspace"));
            }
            break;
        }
        // A broken link is judged by where it points.
        if let Some(to) = link_target(&probe) {
            links += 1;
            if links > 40 {
                return Err(format!("{rel}: too many links"));
            }
            probe = to;
        } else if !probe.pop() {
            return Err("bad path".into());
        }
    }
    Ok(full)
}

/// Where the link at `p` points, `..` taken out; None when `p` is not a link.
fn link_target(p: &Path) -> Option<PathBuf> {
    let to = std::fs::read_link(p).ok()?;
    let mut out = p.parent()?.canonicalize().ok()?;
    for c in to.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    Some(out)
}

/// Changes whenever the file's bytes might have: mtime (ns) and size.
fn version_of(m: &std::fs::Metadata) -> String {
    let ns = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{ns}:{}", m.len())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesListArgs {
    pub workspace_id: String,
    /// Folder relative to the project; empty for its top.
    #[serde(default)]
    pub dir: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub dir: bool,
    /// Matched by `.gitignore` (shown dimmed).
    pub ignored: bool,
}

/// Names git ignores among `rels` (paths relative to `root`); empty when not a repo.
fn ignored_among(root: &Path, rels: &[String]) -> std::collections::HashSet<String> {
    use std::io::Write;
    let mut out = std::collections::HashSet::new();
    if rels.is_empty() {
        return out;
    }
    let child = Command::new("git")
        .args(["check-ignore", "-z", "--stdin"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return out };
    if let Some(mut stdin) = child.stdin.take() {
        let mut buf = Vec::new();
        for r in rels {
            buf.extend_from_slice(r.as_bytes());
            buf.push(0);
        }
        let _ = stdin.write_all(&buf);
    }
    if let Ok(o) = child.wait_with_output() {
        for s in o.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            out.insert(String::from_utf8_lossy(s).into_owned());
        }
    }
    out
}

fn hidden(name: &str) -> bool {
    name == ".git" || name == ".DS_Store"
}

/// A folder holding nothing but one folder is shown as one row (`.github/workflows`).
fn compact(dir: &Path, name: &mut String) {
    let mut cur = dir.join(&*name);
    for _ in 0..8 {
        let Ok(rd) = std::fs::read_dir(&cur) else {
            return;
        };
        let mut only = None;
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if hidden(&n) {
                continue;
            }
            if only.is_some() {
                return;
            }
            only = Some((n, e.path()));
        }
        match only {
            Some((n, p)) if p.is_dir() => {
                name.push('/');
                name.push_str(&n);
                cur = p;
            }
            _ => return,
        }
    }
}

/// One folder's entries, folders first, then by name. `.git` and `.DS_Store`
/// are left out; single-folder chains are folded into one entry.
pub fn files_list<H: Host>(host: &H, a: FilesListArgs) -> Result<Vec<FileEntry>, String> {
    let root = workspace_dir(host.state(), &a.workspace_id)?;
    let dir = resolve(&root, &a.dir)?;
    let rd = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", a.dir))?;
    let mut entries: Vec<FileEntry> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if hidden(&name) {
                return None;
            }
            let dir = std::fs::metadata(e.path())
                .map(|m| m.is_dir())
                .unwrap_or(false);
            Some(FileEntry {
                name,
                dir,
                ignored: false,
            })
        })
        .collect();
    let prefix = a.dir.trim_matches('/');
    let rel = |n: &str| {
        if prefix.is_empty() {
            n.to_string()
        } else {
            format!("{prefix}/{n}")
        }
    };
    let rels: Vec<String> = entries.iter().map(|e| rel(&e.name)).collect();
    // Untrusted: nothing is dimmed, as git is not run there.
    let ignored = if git_allowed(host.state(), &a.workspace_id) {
        ignored_among(&root, &rels)
    } else {
        Default::default()
    };
    for e in &mut entries {
        e.ignored = ignored.contains(&rel(&e.name));
        // Ignored folders (node_modules, target) stay as they are: no need to look inside.
        if e.dir && !e.ignored {
            compact(&dir, &mut e.name);
        }
    }
    entries.sort_by(|x, y| {
        y.dir
            .cmp(&x.dir)
            .then_with(|| x.name.to_lowercase().cmp(&y.name.to_lowercase()))
    });
    Ok(entries)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileArgs {
    pub workspace_id: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileText {
    /// None for a binary or too-large file.
    pub text: Option<String>,
    pub binary: bool,
    pub too_large: bool,
    /// Bytes on disk.
    pub size: u64,
    pub version: String,
}

/// A file's text and version.
pub fn file_read<H: Host>(host: &H, a: FileArgs) -> Result<FileText, String> {
    let root = workspace_dir(host.state(), &a.workspace_id)?;
    let p = resolve(&root, &a.path)?;
    let m = std::fs::metadata(&p).map_err(|e| format!("{}: {e}", a.path))?;
    if m.is_dir() {
        return Err(format!("{} is a folder", a.path));
    }
    let version = version_of(&m);
    let size = m.len();
    // Binary first (a NUL in the first 8 KB), whatever the size.
    let mut head = [0u8; 8192];
    let n = {
        use std::io::Read;
        let mut f = std::fs::File::open(&p).map_err(|e| format!("{}: {e}", a.path))?;
        f.read(&mut head).map_err(|e| format!("{}: {e}", a.path))?
    };
    let binary = head[..n].contains(&0);
    if binary || size > MAX_TEXT {
        return Ok(FileText {
            text: None,
            binary,
            too_large: !binary,
            size,
            version,
        });
    }
    let bytes = std::fs::read(&p).map_err(|e| format!("{}: {e}", a.path))?;
    let text = String::from_utf8(bytes).ok();
    Ok(FileText {
        binary: text.is_none(),
        text,
        too_large: false,
        size,
        version,
    })
}

/// The file's version now; None when it is gone.
pub fn file_version<H: Host>(host: &H, a: FileArgs) -> Result<Option<String>, String> {
    let root = workspace_dir(host.state(), &a.workspace_id)?;
    let p = resolve(&root, &a.path)?;
    Ok(std::fs::metadata(&p).ok().map(|m| version_of(&m)))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileWriteArgs {
    pub workspace_id: String,
    pub path: String,
    pub text: String,
    /// The version the edit started from; when the file has moved on since,
    /// nothing is written and `conflict` comes back true. None: write anyway.
    #[serde(default)]
    pub base_version: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileWriteResult {
    pub conflict: bool,
    /// The file's version after the call (the new one, or the one that conflicted).
    pub version: Option<String>,
}

/// Save a file in place (keeping its permissions). Refuses to overwrite a
/// change made on disk since `base_version`.
pub fn file_write<H: Host>(host: &H, a: FileWriteArgs) -> Result<FileWriteResult, String> {
    let root = workspace_dir(host.state(), &a.workspace_id)?;
    let p = resolve(&root, &a.path)?;
    let now = std::fs::metadata(&p).ok().map(|m| version_of(&m));
    if let Some(base) = &a.base_version {
        if now.as_ref() != Some(base) {
            return Ok(FileWriteResult {
                conflict: true,
                version: now,
            });
        }
    }
    std::fs::write(&p, a.text.as_bytes()).map_err(|e| format!("{}: {e}", a.path))?;
    let version = std::fs::metadata(&p).ok().map(|m| version_of(&m));
    Ok(FileWriteResult {
        conflict: false,
        version,
    })
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn resolve_refuses_paths_that_leave_the_root() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        assert!(resolve(d.path(), "sub").is_ok());
        assert!(resolve(d.path(), "sub/new.txt").is_ok());
        assert!(resolve(d.path(), "").is_ok());
        for bad in ["../x", "sub/../../x", "/etc/passwd"] {
            assert!(resolve(d.path(), bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            let out = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(out.path(), d.path().join("link")).unwrap();
            assert!(resolve(d.path(), "link").is_err());
            assert!(resolve(d.path(), "link/f.txt").is_err());
        }
    }
}
