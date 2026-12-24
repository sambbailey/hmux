//! `hmux-hook statusline`: hmux's own Claude Code statusline.
//!
//! Claude Code pipes a JSON object on stdin; we forward its plan usage to the
//! app exactly like `hmux-hook usage` (in parallel, bounded by that path's
//! 30 ms socket timeout) and print ONE line:
//!
//! `~/Developer/Remux (master*) · Opus 5.5 · ctx 7% · 5h 26% ↻21:50 · wk 71%`
//!
//! Missing fields are simply left out. The git branch comes from reading
//! `.git/HEAD` directly (worktrees and `gitdir:` files included; detached →
//! short sha); the dirty `*` from `git status --porcelain -uno`, given at
//! most [`DIRTY_TIMEOUT`] (no `*` on timeout). Never fails: always exits 0
//! and prints at least a minimal line.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;

pub const ARG: &str = "statusline";
/// Longest wait for `git status`.
pub const DIRTY_TIMEOUT: Duration = Duration::from_millis(150);

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const CYAN: &str = "\x1b[38;5;73m";
const MUTED: &str = "\x1b[38;5;245m";
const AMBER: &str = "\x1b[38;5;214m";
const RED: &str = "\x1b[38;5;203m";
/// Usage at or above this (rounded) percent is amber.
pub const WARN_PCT: i64 = 70;
/// Usage at or above this (rounded) percent is red.
pub const HOT_PCT: i64 = 90;

pub fn run() {
    let input = crate::read_stdin(crate::usage::STDIN_CAP);
    let fwd = input.clone().and_then(|bytes| {
        std::thread::Builder::new()
            .name("hmux-usage".into())
            .spawn(move || crate::usage::forward(&bytes))
            .ok()
    });
    let line =
        std::panic::catch_unwind(|| line_for(input.as_deref())).unwrap_or_else(|_| minimal_line());
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    drop(out);
    if let Some(h) = fwd {
        let _ = h.join();
    }
}

fn line_for(input: Option<&[u8]>) -> String {
    let v = input
        .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        .unwrap_or(Value::Null);
    let home = dirs::home_dir();
    let info = gather(
        &v,
        home.as_deref(),
        crate::now_ms() / 1000,
        &local_hhmm,
        &git_info,
    );
    let line = render(&info);
    if line.is_empty() {
        minimal_line()
    } else {
        line
    }
}

/// The working directory (with `~`), or `claude`.
fn minimal_line() -> String {
    let home = dirs::home_dir();
    std::env::current_dir()
        .ok()
        .map(|d| tilde(&d.to_string_lossy(), home.as_deref()))
        .unwrap_or_else(|| "claude".into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Git {
    /// Branch name, or the short sha when detached.
    pub head: String,
    /// `Some(true)` dirty, `Some(false)` clean, `None` unknown (timeout/error).
    pub dirty: Option<bool>,
}

/// What the line shows; every part optional.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub dir: Option<String>,
    pub git: Option<Git>,
    pub model: Option<String>,
    pub ctx_pct: Option<i64>,
    pub five_hour: Option<i64>,
    /// `HH:MM` the 5-hour window resets (only when in the future).
    pub five_hour_reset: Option<String>,
    pub seven_day: Option<i64>,
}

/// Pull the parts out of the payload. `clock` formats a future unix time as
/// local `HH:MM`; `git` inspects the directory.
pub fn gather(
    v: &Value,
    home: Option<&Path>,
    now_secs: u64,
    clock: &dyn Fn(u64) -> Option<String>,
    git: &dyn Fn(&Path) -> Option<Git>,
) -> Info {
    let raw_dir = str_at(v, &["workspace", "current_dir"]).or_else(|| str_at(v, &["cwd"]));
    let usage = hmux_core::usage::from_statusline_value(v, 0);
    let five = usage.as_ref().and_then(|u| u.five_hour.clone());
    let week = usage.as_ref().and_then(|u| u.seven_day.clone());
    Info {
        dir: raw_dir.map(|d| tilde(d, home)),
        git: raw_dir.and_then(|d| git(Path::new(d))),
        model: str_at(v, &["model", "display_name"]).map(str::to_string),
        ctx_pct: at(v, &["context_window", "used_percentage"])
            .and_then(number)
            .map(|n| n.clamp(0.0, 100.0).round() as i64),
        five_hour: five.as_ref().map(|w| w.pct.round() as i64),
        five_hour_reset: five
            .and_then(|w| w.resets_at)
            .filter(|t| *t > now_secs)
            .and_then(clock),
        seven_day: week.map(|w| w.pct.round() as i64),
    }
}

/// The line, with subtle ANSI colours. Empty when there is nothing to show.
pub fn render(i: &Info) -> String {
    let mut parts: Vec<String> = vec![];
    let mut head = String::new();
    if let Some(d) = &i.dir {
        head.push_str(&format!("{BOLD}{d}{RESET}"));
    }
    if let Some(g) = &i.git {
        if !head.is_empty() {
            head.push(' ');
        }
        let star = if g.dirty == Some(true) { "*" } else { "" };
        head.push_str(&format!("{CYAN}({}{star}){RESET}", g.head));
    }
    if !head.is_empty() {
        parts.push(head);
    }
    if let Some(m) = &i.model {
        parts.push(format!("{MUTED}{m}{RESET}"));
    }
    if let Some(c) = i.ctx_pct {
        parts.push(format!("ctx {c}%"));
    }
    if let Some(p) = i.five_hour {
        let mut s = level(&format!("5h {p}%"), p);
        if let Some(t) = &i.five_hour_reset {
            s.push_str(&format!(" {MUTED}↻{t}{RESET}"));
        }
        parts.push(s);
    }
    if let Some(p) = i.seven_day {
        parts.push(level(&format!("wk {p}%"), p));
    }
    parts.join(&format!("{MUTED} · {RESET}"))
}

/// Usage text, amber at [`WARN_PCT`] and red at [`HOT_PCT`].
fn level(text: &str, pct: i64) -> String {
    if pct >= HOT_PCT {
        format!("{RED}{text}{RESET}")
    } else if pct >= WARN_PCT {
        format!("{AMBER}{text}{RESET}")
    } else {
        text.to_string()
    }
}

fn at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, k| v.get(*k))
}

fn str_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    at(v, path)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn number(v: &Value) -> Option<f64> {
    let n = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

/// `home` → `~`, `home/x` → `~/x`; anything else unchanged.
pub fn tilde(dir: &str, home: Option<&Path>) -> String {
    let Some(home) = home.map(|h| h.to_string_lossy()) else {
        return dir.to_string();
    };
    let home = home.trim_end_matches('/');
    if home.is_empty() {
        return dir.to_string();
    }
    if dir == home {
        return "~".into();
    }
    match dir.strip_prefix(home).and_then(|r| r.strip_prefix('/')) {
        Some(rest) => format!("~/{rest}"),
        None => dir.to_string(),
    }
}

/// Local `HH:MM` for a unix time.
fn local_hhmm(secs: u64) -> Option<String> {
    let t = libc::time_t::try_from(secs).ok()?;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are valid for the call; localtime_r is re-entrant.
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    ok.then(|| format!("{:02}:{:02}", tm.tm_hour, tm.tm_min))
}

fn git_info(dir: &Path) -> Option<Git> {
    let head = git_head(dir)?;
    // A repository's own config can name programs for git to run.
    let trusted = hmux_core::trust::is_trusted(dirs::home_dir().as_deref(), dir);
    Some(Git {
        head,
        dirty: trusted.then(|| git_dirty(dir, DIRTY_TIMEOUT)).flatten(),
    })
}

/// The git dir for `dir` or its nearest ancestor: a `.git` directory, or the
/// target of a `.git` file's `gitdir:` line (worktrees, submodules).
pub fn find_git_dir(dir: &Path) -> Option<PathBuf> {
    for d in dir.ancestors() {
        let dot = d.join(".git");
        let Ok(meta) = std::fs::metadata(&dot) else {
            continue;
        };
        if meta.is_dir() {
            return Some(dot);
        }
        let text = std::fs::read_to_string(&dot).ok()?;
        let target = text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim();
        if target.is_empty() {
            return None;
        }
        let p = Path::new(target);
        return Some(if p.is_absolute() {
            p.to_path_buf()
        } else {
            d.join(p)
        });
    }
    None
}

/// Branch name (`refs/heads/` stripped) or the 7-char sha when detached,
/// read straight from `HEAD`.
pub fn git_head(dir: &Path) -> Option<String> {
    let gd = find_git_dir(dir)?;
    let head = std::fs::read_to_string(gd.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(r) = head.strip_prefix("ref:") {
        let r = r.trim();
        let name = r.strip_prefix("refs/heads/").unwrap_or(r);
        return (!name.is_empty()).then(|| name.to_string());
    }
    let sha_ok = head.len() >= 7 && head.bytes().all(|b| b.is_ascii_hexdigit());
    sha_ok.then(|| head[..7].to_string())
}

/// Whether tracked files have changes (`git status --porcelain -uno`).
/// `None` if git fails or takes longer than `timeout` (then it is killed).
pub fn git_dirty(dir: &Path, timeout: Duration) -> Option<bool> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["--no-optional-locks", "status", "--porcelain", "-uno"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    // Only the first byte matters: any output means dirty.
    std::thread::spawn(move || {
        let mut b = [0u8; 1];
        let r = loop {
            match stdout.read(&mut b) {
                Ok(n) => break Some(n > 0),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break None,
            }
        };
        let _ = tx.send(r);
    });
    let got = rx.recv_timeout(timeout).ok().flatten();
    match got {
        Some(true) => {
            let _ = child.kill();
            let _ = child.wait();
            Some(true)
        }
        Some(false) => {
            // EOF: clean if git succeeded.
            let ok = child.wait().ok()?.success();
            ok.then_some(false)
        }
        None => {
            let _ = child.kill();
            let _ = child.wait();
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn strip_ansi(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars().peekable();
        while let Some(c) = it.next() {
            if c == '\x1b' {
                for c in it.by_ref() {
                    if c == 'm' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    fn utc_hhmm(secs: u64) -> Option<String> {
        Some(format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60))
    }

    fn no_git(_: &Path) -> Option<Git> {
        None
    }

    fn dirty_master(_: &Path) -> Option<Git> {
        Some(Git {
            head: "master".into(),
            dirty: Some(true),
        })
    }

    const NOW: u64 = 1_764_440_000;
    // 21:50 UTC on that day.
    const RESET_AT: u64 = 1_764_453_000;

    fn full() -> Value {
        json!({
            "cwd": "/elsewhere",
            "workspace": {"current_dir": "/Users/sam/Developer/Remux"},
            "model": {"id": "claude-opus-5-5", "display_name": "Opus 5.5"},
            "context_window": {"used_percentage": 7.2},
            "rate_limits": {
                "five_hour": {"used_percentage": 26.4, "resets_at": RESET_AT},
                "seven_day": {"used_percentage": 71, "resets_at": RESET_AT + 86_400}
            }
        })
    }

    fn line(v: &Value, git: &dyn Fn(&Path) -> Option<Git>) -> String {
        let home = PathBuf::from("/Users/sam");
        render(&gather(v, Some(&home), NOW, &utc_hhmm, git))
    }

    #[test]
    fn all_fields() {
        assert_eq!(utc_hhmm(RESET_AT).unwrap(), "21:50");
        let l = line(&full(), &dirty_master);
        assert_eq!(
            strip_ansi(&l),
            "~/Developer/Remux (master*) · Opus 5.5 · ctx 7% · 5h 26% ↻21:50 · wk 71%"
        );
        assert!(
            l.contains(&format!("{BOLD}~/Developer/Remux{RESET}")),
            "{l:?}"
        );
        assert!(l.contains(&format!("{CYAN}(master*){RESET}")), "{l:?}");
        assert!(l.contains(&format!("{MUTED}Opus 5.5{RESET}")), "{l:?}");
        // 71% is past the 70% warn line; nothing is red.
        assert!(l.contains(&format!("{AMBER}wk 71%{RESET}")), "{l:?}");
        assert!(
            !l.contains("5h 26%{RESET}") || !l.contains(&format!("{AMBER}5h")),
            "{l:?}"
        );
        assert!(!l.contains(RED), "{l:?}");
        assert!(!l.contains('\n'));
    }

    #[test]
    fn missing_fields_are_omitted() {
        assert_eq!(line(&json!({}), &dirty_master), "");
        assert_eq!(line(&Value::Null, &no_git), "");
        let v = json!({"cwd": "/tmp/x", "model": {"display_name": "Sonnet"}});
        assert_eq!(strip_ansi(&line(&v, &no_git)), "/tmp/x · Sonnet");
        let v = json!({"rate_limits": {"seven_day": {"used_percentage": "12.5"}}});
        assert_eq!(strip_ansi(&line(&v, &no_git)), "wk 13%");
        let v = json!({"context_window": {"used_percentage": 50}, "rate_limits": {"five_hour": {"used_percentage": 3}}});
        assert_eq!(
            strip_ansi(&line(&v, &no_git)),
            "ctx 50% · 5h 3%",
            "no reset time → no ↻"
        );
        // Clean repo: no star; unknown dirty: no star.
        for dirty in [Some(false), None] {
            let g = move |_: &Path| {
                Some(Git {
                    head: "dev".into(),
                    dirty,
                })
            };
            assert_eq!(
                strip_ansi(&line(&json!({"cwd": "/Users/sam"}), &g)),
                "~ (dev)"
            );
        }
        // A reset in the past is not shown.
        let mut v = full();
        v["rate_limits"]["five_hour"]["resets_at"] = json!(NOW - 10);
        assert!(!strip_ansi(&line(&v, &no_git)).contains('↻'));
        // Wrong types are skipped, not fatal.
        let v = json!({"model": "opus", "cwd": 3, "context_window": {"used_percentage": "lots"}});
        assert_eq!(line(&v, &no_git), "");
    }

    #[test]
    fn usage_thresholds() {
        let at = |five: f64, week: f64| {
            let v = json!({"rate_limits": {"five_hour": {"used_percentage": five}, "seven_day": {"used_percentage": week}}});
            line(&v, &no_git)
        };
        let l = at(69.0, 69.4);
        assert!(!l.contains(AMBER) && !l.contains(RED), "{l:?}");
        let l = at(70.0, 69.6);
        assert!(l.contains(&format!("{AMBER}5h 70%{RESET}")), "{l:?}");
        assert!(
            l.contains(&format!("{AMBER}wk 70%{RESET}")),
            "rounded value decides: {l:?}"
        );
        let l = at(89.4, 90.0);
        assert!(l.contains(&format!("{AMBER}5h 89%{RESET}")), "{l:?}");
        assert!(l.contains(&format!("{RED}wk 90%{RESET}")), "{l:?}");
        let l = at(100.0, 150.0);
        assert!(l.contains(&format!("{RED}5h 100%{RESET}")), "{l:?}");
        assert!(
            l.contains(&format!("{RED}wk 100%{RESET}")),
            "clamped: {l:?}"
        );
        // ctx is never coloured.
        let l = line(&json!({"context_window": {"used_percentage": 99}}), &no_git);
        assert_eq!(l, "ctx 99%");
    }

    #[test]
    fn home_becomes_tilde() {
        let h = Path::new("/Users/sam");
        assert_eq!(tilde("/Users/sam", Some(h)), "~");
        assert_eq!(tilde("/Users/sam/a/b", Some(h)), "~/a/b");
        assert_eq!(tilde("/Users/samuel/x", Some(h)), "/Users/samuel/x");
        assert_eq!(tilde("/tmp", Some(h)), "/tmp");
        assert_eq!(tilde("/Users/sam/x", Some(Path::new("/Users/sam/"))), "~/x");
        assert_eq!(tilde("/Users/sam/x", None), "/Users/sam/x");
        assert_eq!(tilde("/x", Some(Path::new("/"))), "/x");
    }

    #[test]
    fn git_head_branch_and_subdir() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git")).unwrap();
        std::fs::write(d.path().join(".git/HEAD"), "ref: refs/heads/feature/x\n").unwrap();
        let sub = d.path().join("a/b");
        std::fs::create_dir_all(&sub).unwrap();
        assert_eq!(git_head(d.path()).as_deref(), Some("feature/x"));
        assert_eq!(
            git_head(&sub).as_deref(),
            Some("feature/x"),
            "found from a subdir"
        );
    }

    #[test]
    fn git_head_detached_is_short_sha() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git")).unwrap();
        std::fs::write(
            d.path().join(".git/HEAD"),
            "0123456789abcdef0123456789abcdef01234567\n",
        )
        .unwrap();
        assert_eq!(git_head(d.path()).as_deref(), Some("0123456"));
        std::fs::write(d.path().join(".git/HEAD"), "garbage\n").unwrap();
        assert_eq!(git_head(d.path()), None);
    }

    #[test]
    fn git_head_worktree_gitdir_file() {
        let d = tempfile::tempdir().unwrap();
        let main = d.path().join("main");
        let wt_meta = main.join(".git/worktrees/wt");
        std::fs::create_dir_all(&wt_meta).unwrap();
        std::fs::write(main.join(".git/HEAD"), "ref: refs/heads/master\n").unwrap();
        std::fs::write(wt_meta.join("HEAD"), "ref: refs/heads/topic\n").unwrap();
        // Relative gitdir (as `git worktree add --relative-paths` writes).
        let wt = d.path().join("wt");
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: ../main/.git/worktrees/wt\n").unwrap();
        assert_eq!(git_head(&wt.join("src")).as_deref(), Some("topic"));
        // Absolute gitdir.
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", wt_meta.display())).unwrap();
        assert_eq!(git_head(&wt).as_deref(), Some("topic"));
        assert_eq!(git_head(&main).as_deref(), Some("master"));
        // Broken .git file → no branch (not a parent repo's).
        std::fs::write(wt.join(".git"), "nonsense\n").unwrap();
        assert_eq!(git_head(&wt), None);
    }

    #[test]
    fn no_repo_no_branch() {
        let d = tempfile::tempdir().unwrap();
        // tempdirs live under /var/folders or /tmp, never inside a repo.
        assert_eq!(
            find_git_dir(d.path()).filter(|g| g.starts_with(d.path())),
            None
        );
    }

    fn git(dir: &Path, args: &[&str]) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[test]
    fn dirty_detection_with_real_git() {
        let d = tempfile::tempdir().unwrap();
        if !git(d.path(), &["init", "-q", "-b", "master"]) {
            eprintln!("git unavailable; skipping");
            return;
        }
        std::fs::write(d.path().join("f"), "1").unwrap();
        assert!(git(d.path(), &["add", "f"]));
        assert!(git(d.path(), &["commit", "-q", "-m", "x"]));
        let slow = Duration::from_secs(5);
        assert_eq!(git_dirty(d.path(), slow), Some(false));
        // Untracked files don't count (-uno).
        std::fs::write(d.path().join("new"), "n").unwrap();
        assert_eq!(git_dirty(d.path(), slow), Some(false));
        std::fs::write(d.path().join("f"), "2").unwrap();
        assert_eq!(git_dirty(d.path(), slow), Some(true));
        assert_eq!(
            git_info(d.path()).map(|g| g.head),
            Some("master".to_string())
        );
        // Zero timeout: unknown, never blocks.
        assert_eq!(git_dirty(d.path(), Duration::ZERO), None);
    }

    #[test]
    fn local_clock_formats_hhmm() {
        let s = local_hhmm(RESET_AT).unwrap();
        assert_eq!(s.len(), 5);
        assert_eq!(&s[2..3], ":");
    }
}
