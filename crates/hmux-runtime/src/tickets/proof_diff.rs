//! What the ticket's diff says before anything runs: whether the app changed,
//! which files are UI, and whether tests got weaker.

use std::collections::HashMap;
use std::path::Path;

use super::git::{self, FileChange};

/// False only when every changed path is documentation.
pub fn app_changed(paths: &[String]) -> bool {
    paths
        .iter()
        .any(|p| !(p.ends_with(".md") || p.starts_with("docs/")))
}

fn extension(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(_, e)| e)
}

fn is_test_file(path: &str) -> bool {
    path.contains(".spec.") || path.contains(".test.")
}

/// The changed files that put something on screen.
pub fn ui_files(repo: &Path, sha: &str, paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|p| !is_test_file(p))
        .filter(|p| match extension(p) {
            "html" | "css" | "scss" | "less" | "vue" | "svelte" | "tsx" | "jsx" => true,
            "ts" | "js" => git::text_at(repo, sha, p)
                .is_some_and(|t| t.contains("template:") || t.contains("styles:")),
            _ => false,
        })
        .cloned()
        .collect()
}

#[derive(Default)]
struct Hunk<'a> {
    removed: Vec<usize>,
    added: Vec<&'a str>,
}

/// Equal lines that still keep two changes in one hunk.
const HUNK_GAP: usize = 3;
/// Past this many edits the two sides are compared as one hunk.
const MAX_EDITS: usize = 4000;

/// The lines of `old` (by index) and of `new` that the other side lacks, by
/// Myers' shortest edit script.
fn edits(old: &[&str], new: &[&str]) -> (Vec<usize>, Vec<usize>) {
    let (n, m) = (old.len() as isize, new.len() as isize);
    let max = (old.len() + new.len()).min(MAX_EDITS) as isize;
    let at = |k: isize| (k + max + 1) as usize;
    let mut v = vec![0isize; (2 * max + 3) as usize];
    // The reachable diagonals of each round, to walk the path back.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = false;
    'rounds: for d in 0..=max {
        trace.push(v[at(-d - 1)..=at(d + 1)].to_vec());
        for k in (-d..=d).step_by(2) {
            let down = k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]);
            let mut x = if down { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n && y < m && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n && y >= m {
                found = true;
                break 'rounds;
            }
        }
    }
    if !found {
        return ((0..old.len()).collect(), (0..new.len()).collect());
    }
    let (mut x, mut y) = (n, m);
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for d in (1..trace.len() as isize).rev() {
        let row = &trace[d as usize];
        let get = |k: isize| row[(k + d + 1) as usize];
        let k = x - y;
        let down = k == -d || (k != d && get(k - 1) < get(k + 1));
        let prev_k = if down { k + 1 } else { k - 1 };
        let (prev_x, prev_y) = (get(prev_k), get(prev_k) - prev_k);
        if down {
            added.push(prev_y as usize);
        } else {
            removed.push(prev_x as usize);
        }
        (x, y) = (prev_x, prev_y);
    }
    removed.reverse();
    added.reverse();
    (removed, added)
}

fn hunks<'a>(old: &[&str], new: &[&'a str]) -> Vec<Hunk<'a>> {
    let (removed, added) = edits(old, new);
    let mut out: Vec<Hunk<'a>> = Vec::new();
    let (mut i, mut j, mut r, mut a) = (0usize, 0usize, 0usize, 0usize);
    let mut gap = usize::MAX;
    while i < old.len() || j < new.len() {
        let gone = removed.get(r) == Some(&i);
        let came = added.get(a) == Some(&j);
        if !gone && !came {
            i += 1;
            j += 1;
            gap = gap.saturating_add(1);
            continue;
        }
        if gap > HUNK_GAP {
            out.push(Hunk::default());
        }
        gap = 0;
        let hunk = out.last_mut().expect("a hunk was just pushed");
        if gone {
            hunk.removed.push(i);
            i += 1;
            r += 1;
        } else {
            hunk.added.push(new[j]);
            j += 1;
            a += 1;
        }
    }
    out
}

const CODE: [&str; 14] = [
    "rs", "ts", "js", "tsx", "jsx", "mjs", "cjs", "py", "vue", "svelte", "swift", "go", "rb", "sh",
];

fn is_test_start(line: &str) -> bool {
    ["#[test]", "#[tokio::test", "it(", "test(", "def test_"]
        .iter()
        .any(|p| line.starts_with(p))
}

/// The removed test's own line; for an attribute, the function under it.
fn test_name<'a>(old: &[&'a str], at: usize) -> &'a str {
    let line = old[at].trim();
    if !line.starts_with("#[") {
        return line;
    }
    old[at + 1..]
        .iter()
        .map(|l| l.trim())
        .find(|l| !l.starts_with('#') && !l.is_empty())
        .unwrap_or(line)
}

fn is_assertion(line: &str) -> bool {
    line.contains("assert") || line.contains("expect(")
}

fn skips(line: &str, ext: &str) -> bool {
    let js = matches!(ext, "ts" | "js" | "tsx" | "jsx" | "mjs" | "cjs");
    let call = |name: &str| {
        line.match_indices(name).any(|(i, _)| {
            !line[..i]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
    };
    line.starts_with("#[ignore")
        || line.contains("@pytest.mark.skip")
        || (js && (line.contains(".skip(") || call("xit(") || call("it.only(")))
}

/// Whether the diff adds a test.
pub fn adds_tests(changes: &[FileChange]) -> bool {
    changes.iter().any(|c| {
        let old: Vec<&str> = c.old.as_deref().unwrap_or("").lines().collect();
        let new: Vec<&str> = c.new.as_deref().unwrap_or("").lines().collect();
        CODE.contains(&extension(&c.path))
            && hunks(&old, &new)
                .iter()
                .any(|h| h.added.iter().any(|l| is_test_start(l.trim())))
    })
}

/// Whether the diff changes code that runs, as docs and styling alone do not.
pub fn changes_behaviour(paths: &[String]) -> bool {
    paths
        .iter()
        .any(|p| CODE.contains(&extension(p)) && !is_test_file(p) && !p.starts_with("docs/"))
}

/// Removed tests, assertions that went without a replacement in the same
/// hunk, and new skip markers. Each reads `path: what`.
pub fn weakened(changes: &[FileChange]) -> Vec<String> {
    let mut out = Vec::new();
    for change in changes {
        let ext = extension(&change.path);
        if !CODE.contains(&ext) {
            continue;
        }
        let old: Vec<&str> = change.old.as_deref().unwrap_or("").lines().collect();
        let new: Vec<&str> = change.new.as_deref().unwrap_or("").lines().collect();
        // A file that could not be read is not a file with nothing in it.
        if change.status != 'D' && change.new.is_none() {
            continue;
        }
        let hunks = hunks(&old, &new);
        // Lines that only moved: each added copy excuses one removal.
        let mut moved: HashMap<&str, usize> = HashMap::new();
        for line in hunks.iter().flat_map(|h| &h.added) {
            *moved.entry(line.trim()).or_default() += 1;
        }
        let mut moved_away = |line: &str| match moved.get_mut(line) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        };
        let path = &change.path;
        for hunk in &hunks {
            let mut gone = Vec::new();
            for &i in &hunk.removed {
                let line = old[i].trim();
                if is_test_start(line) {
                    let name = test_name(&old, i);
                    let still = new.iter().any(|l| l.trim() == name);
                    if !still {
                        out.push(format!("{path}: removed test `{name}`"));
                    }
                } else if is_assertion(line) && !moved_away(line) {
                    gone.push(line);
                }
            }
            let added = hunk.added.iter().filter(|l| is_assertion(l)).count();
            for line in gone.iter().skip(added) {
                out.push(format!("{path}: removed assertion `{line}`"));
            }
            for line in hunk.added.iter().map(|l| l.trim()) {
                if skips(line, ext) {
                    out.push(format!("{path}: added skip `{line}`"));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| p.to_string()).collect()
    }

    fn change(path: &str, old: &str, new: &str) -> FileChange {
        FileChange {
            path: path.into(),
            status: 'M',
            old: Some(old.into()),
            new: Some(new.into()),
        }
    }

    #[test]
    fn diff_docs_only_is_not_an_app_change() {
        assert!(!app_changed(&paths(&["README.md", "docs/qa/mock.html"])));
        assert!(app_changed(&paths(&["README.md", "src/a.rs"])));
    }

    #[test]
    fn diff_ui_files_reads_components_and_leaves_tests_out() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        let run = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(repo)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {args:?}");
        };
        run(&["init", "-q"]);
        std::fs::write(repo.join("c.ts"), "@Component({ template: '' })").unwrap();
        std::fs::write(repo.join("s.ts"), "export const a = 1;").unwrap();
        run(&["add", "."]);
        run(&["commit", "-qm", "a"]);
        let got = ui_files(
            repo,
            "HEAD",
            &paths(&["c.ts", "s.ts", "a.css", "a.spec.tsx", "m.rs"]),
        );
        assert_eq!(got, paths(&["c.ts", "a.css"]));
    }

    #[test]
    fn diff_a_reworded_assertion_is_not_weakened() {
        let got = weakened(&[change(
            "a.rs",
            "fn t() {\n    assert_eq!(a, 1);\n}\n",
            "fn t() {\n    assert_eq!(a, 2);\n}\n",
        )]);
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn diff_a_removed_test_is_weakened() {
        let got = weakened(&[change(
            "a.rs",
            "fn a() {}\n\n#[test]\nfn gone() {\n}\n",
            "fn a() {}\n",
        )]);
        assert_eq!(got, paths(&["a.rs: removed test `fn gone() {`"]));
    }

    #[test]
    fn diff_a_removed_assertion_is_weakened() {
        let got = weakened(&[change(
            "a.spec.ts",
            "it('x', () => {\n  expect(a).toBe(1);\n  expect(b).toBe(2);\n});\n",
            "it('x', () => {\n  expect(a).toBe(1);\n});\n",
        )]);
        assert_eq!(
            got,
            paths(&["a.spec.ts: removed assertion `expect(b).toBe(2);`"])
        );
    }

    #[test]
    fn diff_an_added_skip_is_weakened() {
        let got = weakened(&[
            change(
                "a.rs",
                "#[test]\nfn t() {}\n",
                "#[test]\n#[ignore]\nfn t() {}\n",
            ),
            change(
                "b.rs",
                "",
                "let x = v.iter().skip(1);\nstd::process::exit(1);\n",
            ),
            change("c.spec.ts", "", "xit('later', () => {});\n"),
        ]);
        assert_eq!(
            got,
            paths(&[
                "a.rs: added skip `#[ignore]`",
                "c.spec.ts: added skip `xit('later', () => {});`",
            ])
        );
    }

    #[test]
    fn diff_a_moved_test_is_not_weakened() {
        let a = "#[test]\nfn one() {\n    assert!(true);\n}\n";
        let filler = "fn f() {}\n".repeat(10);
        let got = weakened(&[change(
            "a.rs",
            &format!("{a}{filler}"),
            &format!("{filler}{a}"),
        )]);
        assert!(got.is_empty(), "{got:?}");
    }
}
