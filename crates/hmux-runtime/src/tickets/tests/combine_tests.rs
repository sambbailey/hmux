use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use super::*;
use crate::tickets::config::MergeStyle;
use crate::tickets::git as tgit;

fn run(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

fn out(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Ten numbered lines, with `changes` (line number, text) applied.
fn lines(changes: &[(usize, &str)]) -> String {
    (1..=10)
        .map(|n| match changes.iter().find(|c| c.0 == n) {
            Some(c) => format!("{}\n", c.1),
            None => format!("line {n}\n"),
        })
        .collect()
}

/// `main` with `files`, then branch `topic` changing them as `theirs` says.
fn repo(files: &[(&str, &str)], theirs: &[(&str, &str)]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    run(p, &["init", "-q", "-b", "main"]);
    for (k, v) in [
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", "/dev/null"),
        ("core.autocrlf", "false"),
    ] {
        run(p, &["config", k, v]);
    }
    for (name, body) in files {
        fs::write(p.join(name), body).unwrap();
    }
    run(p, &["add", "-A"]);
    run(p, &["commit", "-q", "-m", "init"]);
    run(p, &["checkout", "-q", "-b", "topic"]);
    for (name, body) in theirs {
        fs::write(p.join(name), body).unwrap();
    }
    run(p, &["add", "-A"]);
    run(p, &["commit", "-q", "--allow-empty", "-m", "topic"]);
    run(p, &["checkout", "-q", "main"]);
    d
}

fn merge(p: &Path) -> Result<String, MergeError> {
    tgit::merge_combining(p, "main", "topic", MergeStyle::NoFf, "T-1: x")
}

fn read(p: &Path, name: &str) -> String {
    fs::read_to_string(p.join(name)).unwrap()
}

/// The merged commit holds the ticket's work only, and `name` is still an
/// uncommitted edit.
fn assert_uncommitted(p: &Path, name: &str, committed: &str) {
    assert_eq!(out(p, &["show", &format!("HEAD:{name}")]), committed);
    let unstaged = out(p, &["diff", "--name-only"]);
    assert!(unstaged.contains(name), "{unstaged}");
    assert_eq!(out(p, &["diff", "--cached", "--name-only"]), "");
}

fn clash(r: Result<String, MergeError>) -> Vec<Clash> {
    match r {
        Err(MergeError::Clash(_, c)) => c,
        other => panic!("expected a clash, got {other:?}"),
    }
}

fn one_clash(path: &str, why: ClashWhy) -> Vec<Clash> {
    vec![Clash {
        path: path.into(),
        why,
    }]
}

fn both_sides() -> tempfile::TempDir {
    let base = lines(&[]);
    let theirs = lines(&[(2, "theirs")]);
    let d = repo(
        &[("a.txt", &base), ("b.txt", &base)],
        &[("a.txt", &theirs), ("b.txt", &theirs)],
    );
    fs::write(d.path().join("a.txt"), lines(&[(9, "mine")])).unwrap();
    d
}

#[test]
fn edits_in_other_lines_combine() {
    let d = both_sides();
    let p = d.path();
    let before = out(p, &["rev-parse", "HEAD"]);
    merge(p).unwrap();
    assert_ne!(out(p, &["rev-parse", "HEAD"]), before);
    assert_eq!(read(p, "a.txt"), lines(&[(2, "theirs"), (9, "mine")]));
    assert_eq!(read(p, "b.txt"), lines(&[(2, "theirs")]));
    assert_uncommitted(p, "a.txt", &lines(&[(2, "theirs")]));
}

#[test]
fn the_same_change_on_both_sides_combines() {
    let d = both_sides();
    let p = d.path();
    fs::write(p.join("a.txt"), lines(&[(2, "theirs")])).unwrap();
    merge(p).unwrap();
    assert_eq!(read(p, "a.txt"), lines(&[(2, "theirs")]));
    assert_eq!(out(p, &["status", "--porcelain"]), "");
}

#[test]
fn overlapping_lines_clash_and_change_nothing() {
    let d = both_sides();
    let p = d.path();
    let mine = lines(&[(2, "mine")]);
    fs::write(p.join("a.txt"), &mine).unwrap();
    let head = out(p, &["rev-parse", "HEAD"]);
    assert_eq!(clash(merge(p)), one_clash("a.txt", ClashWhy::Overlap));
    assert_eq!(read(p, "a.txt"), mine);
    assert_eq!(read(p, "b.txt"), lines(&[]));
    assert_eq!(out(p, &["rev-parse", "HEAD"]), head);
}

#[test]
fn staged_edits_clash() {
    let d = both_sides();
    let p = d.path();
    run(p, &["add", "a.txt"]);
    assert_eq!(clash(merge(p)), one_clash("a.txt", ClashWhy::Staged));
    assert_eq!(read(p, "a.txt"), lines(&[(9, "mine")]));
}

#[test]
fn binary_files_clash() {
    let d = repo(&[("a.bin", "a\0b\n")], &[("a.bin", "a\0c\n")]);
    let p = d.path();
    fs::write(p.join("a.bin"), "a\0d\n").unwrap();
    assert_eq!(clash(merge(p)), one_clash("a.bin", ClashWhy::Binary));
    assert_eq!(read(p, "a.bin"), "a\0d\n");
}

#[test]
fn untracked_files_clash() {
    let d = repo(&[("a.txt", "a\n")], &[("new.txt", "theirs\n")]);
    let p = d.path();
    fs::write(p.join("new.txt"), "mine\n").unwrap();
    assert_eq!(clash(merge(p)), one_clash("new.txt", ClashWhy::Untracked));
    assert_eq!(read(p, "new.txt"), "mine\n");
}

#[test]
fn deleted_files_clash_either_way() {
    let base = lines(&[]);
    let theirs = lines(&[(2, "theirs")]);
    let d = repo(&[("a.txt", &base)], &[("a.txt", &theirs)]);
    fs::remove_file(d.path().join("a.txt")).unwrap();
    assert_eq!(
        clash(merge(d.path())),
        one_clash("a.txt", ClashWhy::DeletedOrRenamed)
    );
    assert!(!d.path().join("a.txt").exists());

    let d = repo(&[("a.txt", &base), ("k", "k\n")], &[]);
    let p = d.path();
    run(p, &["checkout", "-q", "topic"]);
    run(p, &["mv", "a.txt", "moved.txt"]);
    run(p, &["commit", "-q", "-m", "rename"]);
    run(p, &["checkout", "-q", "main"]);
    fs::write(p.join("a.txt"), lines(&[(9, "mine")])).unwrap();
    assert_eq!(
        clash(merge(p)),
        one_clash("a.txt", ClashWhy::DeletedOrRenamed)
    );
    assert_eq!(read(p, "a.txt"), lines(&[(9, "mine")]));
}

#[test]
fn symlinks_and_mode_changes_clash() {
    let d = both_sides();
    let p = d.path();
    fs::set_permissions(p.join("a.txt"), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(clash(merge(p)), one_clash("a.txt", ClashWhy::NotAPlainFile));

    let d = both_sides();
    let p = d.path();
    fs::remove_file(p.join("a.txt")).unwrap();
    std::os::unix::fs::symlink("b.txt", p.join("a.txt")).unwrap();
    assert_eq!(clash(merge(p)), one_clash("a.txt", ClashWhy::NotAPlainFile));
    assert!(fs::symlink_metadata(p.join("a.txt")).unwrap().is_symlink());
}

#[test]
fn one_clash_stops_all_files() {
    let d = both_sides();
    let p = d.path();
    fs::write(p.join("b.txt"), lines(&[(2, "mine")])).unwrap();
    assert_eq!(clash(merge(p)), one_clash("b.txt", ClashWhy::Overlap));
    assert_eq!(read(p, "a.txt"), lines(&[(9, "mine")]));
    assert_eq!(read(p, "b.txt"), lines(&[(2, "mine")]));
}

#[test]
fn other_staged_files_stay_staged() {
    let d = both_sides();
    let p = d.path();
    fs::write(p.join("other.txt"), "new\n").unwrap();
    run(p, &["add", "other.txt"]);
    merge(p).unwrap();
    assert_eq!(out(p, &["diff", "--cached", "--name-only"]), "other.txt\n");
    assert_eq!(read(p, "a.txt"), lines(&[(2, "theirs"), (9, "mine")]));
}

/// `(checkout, old, new, planned)` for `both_sides`.
fn planned() -> (tempfile::TempDir, String, String, Vec<Combined>) {
    let d = both_sides();
    let p = d.path();
    fs::write(p.join("b.txt"), lines(&[(9, "mine too")])).unwrap();
    let old = out(p, &["rev-parse", "main"]).trim().to_string();
    let new = out(p, &["rev-parse", "topic"]).trim().to_string();
    let files = plan(p, &old, &new, &["a.txt".into(), "b.txt".into()], &[]).unwrap();
    (d, old, new, files)
}

#[test]
fn a_save_during_the_merge_wins() {
    let (d, old, new, files) = planned();
    let p = d.path();
    fs::write(p.join("b.txt"), "saved\n").unwrap();
    assert_eq!(land(p, &old, &new, &files, "t"), Err(MergeError::Changed));
    assert_eq!(read(p, "b.txt"), "saved\n");
    assert_eq!(read(p, "a.txt"), lines(&[(9, "mine")]));
    assert_eq!(out(p, &["rev-parse", "HEAD"]).trim(), old);
    assert_eq!(out(p, &["diff", "--cached", "--name-only"]), "");
}

#[test]
fn a_crash_at_each_point_recovers() {
    let points = [
        Point::Saved,
        Point::Wrote(0),
        Point::Wrote(1),
        Point::Indexed,
        Point::Moved,
    ];
    for point in points {
        let (d, old, new, files) = planned();
        let p = d.path();
        assert!(land_until(p, &old, &new, &files, "t", &|at| at == point).is_err());
        recover(p).unwrap();
        let moved = point == Point::Moved;
        let head = out(p, &["rev-parse", "HEAD"]).trim().to_string();
        assert_eq!(head, if moved { &new } else { &old }.as_str(), "{point:?}");
        for f in &files {
            let want = if moved { &f.result } else { &f.local };
            assert_eq!(&fs::read(p.join(&f.path)).unwrap(), want, "{point:?}");
        }
        assert_eq!(
            out(p, &["diff", "--cached", "--name-only"]),
            "",
            "{point:?}"
        );
        // Recovering again changes nothing.
        recover(p).unwrap();
        assert_eq!(out(p, &["rev-parse", "HEAD"]).trim(), head);
    }
}

#[test]
fn recovery_keeps_what_the_owner_saved_after_the_crash() {
    let (d, old, new, files) = planned();
    let p = d.path();
    assert!(land_until(p, &old, &new, &files, "t", &|at| at == Point::Indexed).is_err());
    fs::write(p.join("a.txt"), "later\n").unwrap();
    recover(p).unwrap();
    assert_eq!(read(p, "a.txt"), "later\n");
    assert_eq!(read(p, "b.txt"), lines(&[(9, "mine too")]));
}

#[test]
fn file_mode_and_line_endings_are_kept() {
    let crlf = |changes: &[(usize, &str)]| lines(changes).replace('\n', "\r\n");
    let d = repo(&[("run.sh", &crlf(&[]))], &[]);
    let p = d.path();
    fs::set_permissions(p.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    run(p, &["commit", "-qam", "executable"]);
    run(p, &["branch", "-qf", "topic", "main"]);
    run(p, &["checkout", "-q", "topic"]);
    fs::write(p.join("run.sh"), crlf(&[(2, "theirs")])).unwrap();
    run(p, &["commit", "-qam", "theirs"]);
    run(p, &["checkout", "-q", "main"]);
    fs::write(p.join("run.sh"), crlf(&[(9, "mine")])).unwrap();
    merge(p).unwrap();
    assert_eq!(read(p, "run.sh"), crlf(&[(2, "theirs"), (9, "mine")]));
    let mode = fs::metadata(p.join("run.sh")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
}

#[test]
fn off_means_wait() {
    let d = both_sides();
    let p = d.path();
    let r = tgit::merge(p, "main", "topic", MergeStyle::NoFf, "T-1: x");
    assert_eq!(clash(r), one_clash("a.txt", ClashWhy::Overlap));
    assert_eq!(read(p, "a.txt"), lines(&[(9, "mine")]));
}

#[test]
fn undo_gives_back_the_versions_from_before_or_nothing() {
    let (d, old, new, files) = planned();
    let p = d.path();
    let id = land(p, &old, &new, &files, "t").unwrap();
    assert!(can_undo(p, &id));
    // One file saved over since: neither is written.
    let after_a = read(p, "a.txt");
    fs::write(p.join("b.txt"), "later\n").unwrap();
    let err = undo(p, &id).unwrap_err().to_string();
    assert!(err.contains("b.txt") && err.contains("1.local"), "{err}");
    assert_eq!(read(p, "a.txt"), after_a);
    fs::write(p.join("b.txt"), &files[1].result).unwrap();
    undo(p, &id).unwrap();
    assert_eq!(fs::read(p.join("a.txt")).unwrap(), files[0].local);
    assert_eq!(fs::read(p.join("b.txt")).unwrap(), files[1].local);
    assert_eq!(out(p, &["rev-parse", "HEAD"]).trim(), new);
    assert!(!can_undo(p, &id));
}

#[test]
fn old_done_journals_are_removed_and_unfinished_ones_kept() {
    let (d, old, new, files) = planned();
    let p = d.path();
    let cut = land_until(p, &old, &new, &files, "t", &|at| at == Point::Saved);
    assert!(cut.is_err());
    let unfinished = || fs::read_dir(p.join(".git/hmux-merges")).unwrap().count();
    assert_eq!(unfinished(), 1);
    let done = land(p, &old, &new, &files, "t").unwrap();
    let day = 24 * 60 * 60 * 1000;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    sweep(p, now + 6 * day, 7);
    assert!(can_undo(p, &done));
    sweep(p, now + 8 * day, 7);
    assert!(!can_undo(p, &done));
    assert_eq!(unfinished(), 1);
}

/// Another git process takes `index.lock` partway through `land`.
fn locked_at(point: Point) -> (tempfile::TempDir, String, Vec<Combined>, MergeError) {
    let (d, old, new, files) = planned();
    let p = d.path();
    let lock = p.join(".git/index.lock");
    let take = |at| {
        if at == point {
            fs::write(&lock, "").unwrap();
        }
        false
    };
    let err = land_until(p, &old, &new, &files, "t", &take).unwrap_err();
    (d, old, files, err)
}

#[test]
fn a_lock_taken_midway_keeps_the_journal_until_recovered() {
    for point in [Point::Wrote(1), Point::Index(0)] {
        let (d, old, files, err) = locked_at(point);
        let p = d.path();
        assert!(
            matches!(&err, MergeError::Locked(l) if l.ends_with("index.lock")),
            "{point:?}: {err:?}"
        );
        let kept = fs::read_dir(p.join(".git").join(DIR)).unwrap().count();
        assert_eq!(
            kept, 1,
            "{point:?}: the journal stays while undo was blocked"
        );
        fs::remove_file(p.join(".git/index.lock")).unwrap();
        recover(p).unwrap();
        assert_eq!(out(p, &["rev-parse", "HEAD"]).trim(), old, "{point:?}");
        for f in &files {
            assert_eq!(&fs::read(p.join(&f.path)).unwrap(), &f.local, "{point:?}");
        }
        let staged = out(p, &["diff", "--cached", "--name-only"]);
        assert_eq!(staged, "", "{point:?}");
    }
}

#[test]
fn the_next_merge_puts_a_blocked_combine_right_first() {
    let (d, _, _, _) = locked_at(Point::Index(0));
    let p = d.path();
    fs::remove_file(p.join(".git/index.lock")).unwrap();
    merge(p).unwrap();
    assert_eq!(read(p, "a.txt"), lines(&[(2, "theirs"), (9, "mine")]));
    assert_eq!(read(p, "b.txt"), lines(&[(2, "theirs"), (9, "mine too")]));
    assert_eq!(out(p, &["diff", "--cached", "--name-only"]), "");
    assert_uncommitted(p, "a.txt", &lines(&[(2, "theirs")]));
}

/// Nothing staged, and every combined file back to the owner's version.
fn put_right(p: &Path, old: &str, files: &[Combined], ctx: &str) {
    assert_eq!(out(p, &["rev-parse", "HEAD"]).trim(), old, "{ctx}");
    for f in files {
        assert_eq!(&fs::read(p.join(&f.path)).unwrap(), &f.local, "{ctx}");
    }
    assert_eq!(out(p, &["diff", "--cached", "--name-only"]), "", "{ctx}");
}

#[test]
fn recovery_from_a_subfolder_of_the_checkout_repairs_the_index() {
    let (d, old, new, files) = planned();
    let p = d.path();
    assert!(land_until(p, &old, &new, &files, "t", &|at| at == Point::Indexed).is_err());
    let sub = p.join("sub");
    fs::create_dir(&sub).unwrap();
    recover(&sub).unwrap();
    put_right(p, &old, &files, "recovered from sub");
}

#[test]
fn a_journal_kept_in_one_worktree_survives_recovery_of_another() {
    let (d, old, files, _) = locked_at(Point::Index(0));
    let p = d.path();
    fs::remove_file(p.join(".git/index.lock")).unwrap();
    let other = tempfile::tempdir().unwrap();
    let b = other.path().join("b");
    run(
        p,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "elsewhere",
            b.to_str().unwrap(),
        ],
    );
    recover(&b).unwrap();
    let staged = out(p, &["diff", "--cached", "--name-only"]);
    assert!(!staged.is_empty(), "A is left for A's own recovery");
    recover(p).unwrap();
    put_right(p, &old, &files, "recovered in A");
}
