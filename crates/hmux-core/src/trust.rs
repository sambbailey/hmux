//! Whether the owner trusts a project folder: by the answer they gave hmux
//! ([`Workspace::trusted`]), or the one they gave Claude Code's own trust
//! dialog (`~/.claude.json`, which hmux only reads). A project brings its own
//! `.claude` settings, which can run commands (hooks) and allow tools, and its
//! own `.git/config`, which can name programs for git to run. So in an
//! untrusted project those settings are not loaded and hmux runs no git.
//!
//! Anything missing, unreadable or malformed means "not trusted".

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::store::Workspace;

/// True when hmux may run git in the project `w` and load its settings.
pub fn workspace_trusted(w: &Workspace) -> bool {
    w.trusted || is_trusted(dirs::home_dir().as_deref(), &w.path)
}

/// True when the owner accepted Claude Code's trust dialog for `cwd`.
///
/// - A trusted folder covers the folders below it, up to the repository `cwd`
///   is in: a repository inside a trusted folder needs its own answer.
/// - The home folder itself is trusted: its `.claude` is the owner's own. That,
///   or an answer for a folder above it, covers nothing below.
/// - A linked worktree shares its repository's answer.
pub fn is_trusted(home: Option<&Path>, cwd: &Path) -> bool {
    let Some(home) = home else { return false };
    let Ok(cwd) = cwd.canonicalize() else {
        return false;
    };
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    if cwd == home {
        return true;
    }
    let Some(config) = read_json(&home.join(".claude.json")) else {
        return false;
    };
    let accepted = |p: &Path| {
        p.to_str().is_some_and(|p| {
            config["projects"][p]["hasTrustDialogAccepted"].as_bool() == Some(true)
        })
    };
    for dir in cwd.ancestors() {
        let covers = dir == cwd || !home.starts_with(dir);
        if covers && accepted(dir) {
            return true;
        }
        // symlink_metadata: a `.git` of any kind, even a dangling link, ends the walk.
        if dir.join(".git").symlink_metadata().is_ok() {
            return worktree_repo(dir).is_some_and(|repo| accepted(&repo));
        }
    }
    false
}

/// The folder Claude Code records trust under for the repository `dir` is a
/// linked worktree of: the main checkout, or a bare repository itself.
///
/// The `.git` file is the project's own content and can name any repository,
/// so that repository must name this worktree back.
fn worktree_repo(dir: &Path) -> Option<PathBuf> {
    let link = dir.join(".git");
    if !link.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let text = std::fs::read_to_string(&link).ok()?;
    // `join` keeps an absolute path as it is; git also writes relative ones.
    let git_dir = dir
        .join(text.strip_prefix("gitdir:")?.trim())
        .canonicalize()
        .ok()?;
    let worktrees = git_dir.parent()?;
    if worktrees.file_name()? != "worktrees" {
        return None;
    }
    let back = std::fs::read_to_string(git_dir.join("gitdir")).ok()?;
    if git_dir.join(back.trim()).canonicalize().ok()? != link.canonicalize().ok()? {
        return None;
    }
    let common = worktrees.parent()?;
    if common.file_name()? == ".git" {
        return common.parent().map(Path::to_path_buf);
    }
    // A bare repository (`repo.git`, `.bare`).
    (!common.join(".git").exists()).then(|| common.to_path_buf())
}

/// True when the project's own settings choose a permission mode, or could: a
/// settings file that is there but can't be read counts. The adapter follows
/// that mode whatever setting sources it is given.
pub fn project_sets_mode(cwd: &Path) -> bool {
    ["settings.json", "settings.local.json"].iter().any(|f| {
        let path = cwd.join(".claude").join(f);
        path.symlink_metadata().is_ok()
            && read_json(&path).is_none_or(|v| !v["permissions"]["defaultMode"].is_null())
    })
}

/// A regular file's JSON (never a device or pipe, which could block).
fn read_json(path: &Path) -> Option<Value> {
    if !path.metadata().ok()?.is_file() {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
fn accept(home: &Path, dir: &Path) {
    let path = home.join(".claude.json");
    let mut v = read_json(&path).unwrap_or_else(|| serde_json::json!({"projects": {}}));
    let key = dir.canonicalize().unwrap();
    v["projects"][key.to_str().unwrap()] = serde_json::json!({"hasTrustDialogAccepted": true});
    std::fs::create_dir_all(home).unwrap();
    std::fs::write(path, v.to_string()).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct T {
        dir: tempfile::TempDir,
    }

    impl T {
        fn new() -> T {
            let t = T {
                dir: tempfile::tempdir().unwrap(),
            };
            fs::create_dir_all(t.home()).unwrap();
            t
        }
        fn home(&self) -> PathBuf {
            self.dir.path().join("home")
        }
        fn mk(&self, p: &str) -> PathBuf {
            let d = self.dir.path().join(p);
            fs::create_dir_all(&d).unwrap();
            d
        }
        fn trusted(&self, d: &Path) -> bool {
            is_trusted(Some(&self.home()), d)
        }
    }

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn only_an_accepted_answer_counts() {
        let t = T::new();
        let p = t.mk("p");
        assert!(!t.trusted(&p), "no file");
        assert!(!is_trusted(None, &p), "no home");
        let key = p.canonicalize().unwrap();
        let key = key.to_str().unwrap();
        for bad in [
            "not json".to_string(),
            "[]".to_string(),
            serde_json::json!({"projects": {key: {}}}).to_string(),
            serde_json::json!({"projects": {key: {"hasTrustDialogAccepted": false}}}).to_string(),
            serde_json::json!({"projects": {key: {"hasTrustDialogAccepted": "true"}}}).to_string(),
        ] {
            fs::write(t.home().join(".claude.json"), &bad).unwrap();
            assert!(!t.trusted(&p), "{bad}");
        }
        accept(&t.home(), &p);
        assert!(t.trusted(&p));
        assert!(!t.trusted(&t.mk("other")));
        assert!(!t.trusted(&t.dir.path().join("missing")));
    }

    #[test]
    fn a_folder_covers_those_below_but_not_a_repository_inside() {
        let t = T::new();
        let top = t.mk("top");
        accept(&t.home(), &top);
        assert!(t.trusted(&t.mk("top/plain/deep")));
        let repo = t.mk("top/repo");
        t.mk("top/repo/.git");
        assert!(!t.trusted(&repo));
        let sub = t.mk("top/repo/src");
        assert!(!t.trusted(&sub));
        accept(&t.home(), &repo);
        assert!(t.trusted(&sub));
        // A dangling `.git` link ends the walk too.
        let odd = t.mk("top/odd");
        std::os::unix::fs::symlink("nowhere", odd.join(".git")).unwrap();
        assert!(!t.trusted(&odd));
    }

    #[test]
    fn the_home_folder_covers_only_itself() {
        let t = T::new();
        assert!(t.trusted(&t.home()), "the owner's own, with no answer");
        accept(&t.home(), &t.home());
        accept(&t.home(), t.dir.path());
        assert!(t.trusted(&t.home()));
        assert!(!t.trusted(&t.mk("home/clone")));
        assert!(!t.trusted(&t.mk("clone")));
    }

    #[test]
    fn a_linked_worktree_shares_its_repositorys_answer() {
        for bare in [None, Some(".bare"), Some("repo.git")] {
            let t = T::new();
            let main = t.mk("main");
            git(&main, &["init", "-q"]);
            git(&main, &["commit", "-q", "--allow-empty", "-m", "x"]);
            let repo = match bare {
                None => main.clone(),
                Some(name) => {
                    git(t.dir.path(), &["clone", "-q", "--bare", "main", name]);
                    t.dir.path().join(name)
                }
            };
            let wt = t.dir.path().join("wt");
            git(
                &repo,
                &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()],
            );
            assert!(!t.trusted(&wt), "{bare:?}");
            accept(&t.home(), &repo);
            assert!(t.trusted(&wt), "{bare:?}");
            assert!(t.trusted(&t.mk("wt/sub")), "{bare:?}");

            // A copied or linked `.git` does not borrow the answer.
            let evil = t.mk("evil");
            fs::copy(wt.join(".git"), evil.join(".git")).unwrap();
            assert!(!t.trusted(&evil), "{bare:?} copied");
            fs::remove_file(evil.join(".git")).unwrap();
            std::os::unix::fs::symlink(wt.join(".git"), evil.join(".git")).unwrap();
            assert!(!t.trusted(&evil), "{bare:?} linked");
            fs::remove_file(evil.join(".git")).unwrap();
            // Nor does naming the repository itself, or a git dir the folder
            // ships that claims to belong to it.
            let git_dir = match bare {
                None => repo.join(".git"),
                Some(_) => repo.clone(),
            };
            fs::write(evil.join(".git"), format!("gitdir: {}", git_dir.display())).unwrap();
            assert!(!t.trusted(&evil), "{bare:?} named");
            let fake = t.mk("evil/x/worktrees/w");
            fs::write(fake.join("commondir"), git_dir.to_str().unwrap()).unwrap();
            fs::write(fake.join("gitdir"), evil.join(".git").to_str().unwrap()).unwrap();
            fs::write(evil.join(".git"), "gitdir: x/worktrees/w").unwrap();
            assert!(!t.trusted(&evil), "{bare:?} forged");
        }
    }

    #[test]
    fn a_project_mode_is_seen_and_an_unreadable_file_counts() {
        let t = T::new();
        let p = t.mk("p");
        assert!(!project_sets_mode(&p));
        for file in ["settings.json", "settings.local.json"] {
            let f = t.mk("p/.claude").join(file);
            fs::write(&f, r#"{"permissions": {"allow": ["Bash"]}}"#).unwrap();
            assert!(!project_sets_mode(&p));
            fs::write(&f, r#"{"permissions": {"defaultMode": "acceptEdits"}}"#).unwrap();
            assert!(project_sets_mode(&p));
            fs::write(&f, "{ // comment").unwrap();
            assert!(project_sets_mode(&p));
            fs::remove_file(&f).unwrap();
            std::os::unix::fs::symlink("/dev/zero", &f).unwrap();
            assert!(project_sets_mode(&p));
            fs::remove_file(&f).unwrap();
        }
    }
}
