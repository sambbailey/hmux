//! The `@` list of a chat tab: folders and files under the folder its agent
//! works in, by name. `~/` and `../` list folders outside it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use super::git::{git_allowed, workspace_dir};
use crate::app_state::lock;
use crate::host::Host;
use hmux_core::ids::AgentId;

/// Rows returned at most.
const MAX_ROWS: usize = 50;
/// Entries looked at, outside git, before the walk stops.
const MAX_WALK: usize = 20_000;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilesSearchArgs {
    /// Whose folder to look in; without one, the workspace's own.
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    /// What follows the `@`.
    #[serde(default)]
    pub query: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
    /// Absolute; a folder's ends in `/`.
    pub path: String,
    /// The last part; a folder's ends in `/`.
    pub name: String,
    pub dir: bool,
    /// The folder it is in, as typed after `@` (empty at the top).
    pub detail: String,
}

pub fn files_search<H: Host>(host: &H, a: FilesSearchArgs) -> Result<Vec<FoundFile>, String> {
    let (root, workspace) = place(host, &a)?;
    if let Some(found) = outside(&root, &a.query) {
        return Ok(found);
    }
    let git = workspace.is_some_and(|w| git_allowed(host.state(), &w));
    let entries = git
        .then(|| git_entries(&root))
        .flatten()
        .unwrap_or_else(|| walk(&root));
    Ok(rank(&root, &entries, &a.query))
}

/// The folder to look in, and the workspace it belongs to.
fn place<H: Host>(host: &H, a: &FilesSearchArgs) -> Result<(PathBuf, Option<String>), String> {
    let state = host.state();
    let Some(id) = &a.agent_id else {
        let ws = a.workspace_id.as_ref().ok_or("no agent or workspace")?;
        return Ok((workspace_dir(state, ws)?, Some(ws.clone())));
    };
    let root = super::acp::acp(state)?
        .agent_cwd(id)
        .ok_or_else(|| format!("unknown agent {id}"))?;
    let workspace = lock(&state.store)
        .agent(&AgentId(id.clone()))
        .map(|a| a.workspace_id.0.clone());
    Ok((root, workspace))
}

/// The folders one level inside a `~/…` or `../…` query; None for any other query.
fn outside(root: &Path, query: &str) -> Option<Vec<FoundFile>> {
    if !(query == "~" || query == ".." || query.starts_with("~/") || query.starts_with("../")) {
        return None;
    }
    let (typed, part) = query.rsplit_once('/').unwrap_or((query, ""));
    let dir = match typed.strip_prefix('~') {
        Some(rest) => dirs::home_dir()?.join(rest.trim_start_matches('/')),
        None => {
            // Taken apart by hand, so the chip's path has no `..` in it.
            let mut dir = root.to_path_buf();
            for c in typed.split('/') {
                match c {
                    "" | "." => {}
                    ".." => {
                        dir.pop();
                    }
                    c => dir.push(c),
                }
            }
            dir
        }
    };
    let part = part.to_lowercase();
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.') == part.starts_with('.') && n.to_lowercase().contains(&part))
        .collect();
    names.sort_by_key(|n| (!n.to_lowercase().starts_with(&part), n.to_lowercase()));
    names.truncate(MAX_ROWS);
    Some(
        names
            .into_iter()
            .map(|n| FoundFile {
                path: format!("{}/", dir.join(&n).display()),
                name: format!("{n}/"),
                dir: true,
                detail: typed.to_string(),
            })
            .collect(),
    )
}

/// Paths relative to a root, and whether each is a folder.
type Entries = BTreeSet<(String, bool)>;

/// Files git knows or would add under `root`, and the folders they are in;
/// None when it is not a repo.
fn git_entries(root: &Path) -> Option<Entries> {
    let out = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    let mut entries = Entries::new();
    for raw in out.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let rel = String::from_utf8_lossy(raw);
        // Another repo inside this one is listed as a folder (`sub/`).
        let (rel, dir) = match rel.strip_suffix('/') {
            Some(r) => (r, true),
            None => (&*rel, false),
        };
        for (i, _) in rel.match_indices('/') {
            entries.insert((rel[..i].to_string(), true));
        }
        entries.insert((rel.to_string(), dir));
    }
    Some(entries)
}

/// Every entry under `root`, nearest first, up to [`MAX_WALK`]. Links are not followed.
fn walk(root: &Path) -> Entries {
    let mut entries = Entries::new();
    let mut queue = std::collections::VecDeque::from([PathBuf::new()]);
    while let Some(rel) = queue.pop_front() {
        let Ok(rd) = std::fs::read_dir(root.join(&rel)) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name();
            if name == ".git" || name == ".DS_Store" || name == "node_modules" {
                continue;
            }
            if entries.len() >= MAX_WALK {
                return entries;
            }
            let path = rel.join(&name);
            let dir = e.file_type().is_ok_and(|t| t.is_dir());
            entries.insert((path.to_string_lossy().into_owned(), dir));
            if dir {
                queue.push_back(path);
            }
        }
    }
    entries
}

/// The best rows for `query`: `board` looks anywhere, `src/bo` only inside a
/// folder `src`, and a query ending in `/` (or none) lists that folder.
fn rank(root: &Path, entries: &Entries, query: &str) -> Vec<FoundFile> {
    let query = query.trim_start_matches("./").to_lowercase();
    let (inside, part) = query.rsplit_once('/').unwrap_or(("", &query));
    let mut rows: Vec<(u8, bool, usize, String, &str)> = Vec::new();
    for (rel, dir) in entries {
        let low = rel.to_lowercase();
        let (parent, name) = low.rsplit_once('/').unwrap_or(("", &low));
        let score = if part.is_empty() {
            (parent == inside).then_some(0)
        } else {
            let under = inside.is_empty()
                || parent == inside
                || parent
                    .strip_prefix(inside)
                    .is_some_and(|r| r.starts_with('/'));
            under.then(|| score(part, name)).flatten()
        };
        if let Some(s) = score {
            let depth = rel.matches('/').count();
            rows.push((s, !dir, depth, low, rel));
        }
    }
    rows.sort();
    rows.into_iter()
        // Git still lists a file that was deleted but not committed.
        .filter(|(.., rel)| root.join(rel).exists())
        .take(MAX_ROWS)
        .map(|(_, file, _, _, rel)| {
            let end = if file { "" } else { "/" };
            let (parent, name) = rel.rsplit_once('/').unwrap_or(("", rel));
            FoundFile {
                path: format!("{}{end}", root.join(rel).display()),
                name: format!("{name}{end}"),
                dir: !file,
                detail: parent.to_string(),
            }
        })
        .collect()
}

/// How well `name` answers `part` (both lower case), 0 best; None: not at all.
fn score(part: &str, name: &str) -> Option<u8> {
    let stem = name.split('.').next().unwrap_or(name);
    if name == part || stem == part {
        return Some(0);
    }
    if name.starts_with(part) {
        return Some(1);
    }
    let mut at_word = false;
    let mut found = false;
    for (i, _) in name.match_indices(part) {
        found = true;
        at_word |= name[..i].ends_with(|c: char| !c.is_alphanumeric());
    }
    match (at_word, found) {
        (true, _) => Some(2),
        (_, true) => Some(3),
        // Its letters in order, for `chpane` finding `chat-pane`.
        _ => {
            let mut rest = name.chars();
            (part.len() > 2 && part.chars().all(|c| rest.any(|n| n == c))).then_some(4)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(files: &[&str]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for f in files {
            let p = d.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        d
    }
    fn names(rows: &[FoundFile]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn folders_lead_a_tie_and_better_matches_lead_worse_ones() {
        let d = tree(&[
            "ui/board/a.ts",
            "board.ts",
            "docs/x-board.md",
            "keyboard.rs",
        ]);
        let rows = rank(d.path(), &walk(d.path()), "board");
        assert_eq!(
            names(&rows),
            ["board/", "board.ts", "x-board.md", "keyboard.rs"]
        );
        assert_eq!(rows[0].detail, "ui");
        assert_eq!(rows[0].path, format!("{}/ui/board/", d.path().display()));
    }

    #[test]
    fn no_text_lists_the_top_and_a_trailing_slash_looks_inside() {
        let d = tree(&["src/deep/a.rs", "src/main.rs", "a.txt"]);
        let all = walk(d.path());
        assert_eq!(names(&rank(d.path(), &all, "")), ["src/", "a.txt"]);
        assert_eq!(names(&rank(d.path(), &all, "src/")), ["deep/", "main.rs"]);
        assert_eq!(names(&rank(d.path(), &all, "src/a")), ["a.rs", "main.rs"]);
    }

    #[test]
    fn names_with_spaces_and_accents_are_found_whole() {
        let d = tree(&["My Notes é.md"]);
        let rows = rank(d.path(), &walk(d.path()), "notes");
        assert_eq!(names(&rows), ["My Notes é.md"]);
    }

    #[test]
    fn the_walk_skips_node_modules_and_git() {
        let d = tree(&["node_modules/x/board.js", ".git/board", "src/board.rs"]);
        assert_eq!(
            names(&rank(d.path(), &walk(d.path()), "board")),
            ["board.rs"]
        );
    }

    #[test]
    fn git_leaves_ignored_files_out_and_keeps_new_ones() {
        let d = tree(&["out/board.js", "src/board.rs", "Ünï/board é.rs"]);
        assert!(git_entries(d.path()).is_none(), "not a repo yet");
        std::fs::write(d.path().join(".gitignore"), "out/\n").unwrap();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .current_dir(d.path())
            .status()
            .unwrap();
        assert!(ok.success());
        let rows = rank(d.path(), &git_entries(d.path()).unwrap(), "board");
        assert_eq!(names(&rows), ["board.rs", "board é.rs"]);
        let all = git_entries(d.path()).unwrap();
        std::fs::remove_file(d.path().join("src/board.rs")).unwrap();
        assert_eq!(names(&rank(d.path(), &all, "board")), ["board é.rs"]);
    }

    #[test]
    fn outside_lists_folders_only_with_plain_paths() {
        let d = tree(&["work/a.txt", "other/a.txt", "file.txt"]);
        let root = d.path().join("work");
        let rows = outside(&root, "../").unwrap();
        assert_eq!(names(&rows), ["other/", "work/"]);
        assert_eq!(rows[0].path, format!("{}/other/", d.path().display()));
        assert_eq!(rows[0].detail, "..");
        assert_eq!(names(&outside(&root, "../ot").unwrap()), ["other/"]);
        assert!(outside(&root, "..foo").is_none());
        assert!(outside(&root, "src").is_none());
    }
}
