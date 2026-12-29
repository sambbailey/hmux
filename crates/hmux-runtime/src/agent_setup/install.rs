//! Runs the vendors' own installers. The script is downloaded in full first and
//! runs only if that worked, so half a script never runs. It gets no input and
//! a process group of its own, so Cancel ends everything it started.

use std::collections::HashMap;
use std::fs::File;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::AgentState;
use crate::acp_runtime::launch::scrub_env;
use crate::app_state::lock;

/// Where an agent's vendor keeps its installer, and the shell it is written for.
#[derive(Debug, Clone, Copy)]
pub struct Installer {
    pub url: &'static str,
    pub shell: &'static str,
}

/// The only commands hmux installs with. They never come from the UI.
pub fn installer(id: &str) -> Option<Installer> {
    let (url, shell) = match id {
        "claude" => ("https://claude.ai/install.sh", "bash"),
        "codex" => ("https://chatgpt.com/codex/install.sh", "sh"),
        "grok" => ("https://x.ai/cli/unified/install.sh", "bash"),
        "local" => ("https://opencode.ai/v2/install", "bash"),
        _ => return None,
    };
    Some(Installer { url, shell })
}

/// How long an installer may run. It downloads hundreds of megabytes.
pub const TIMEOUT: Duration = Duration::from_secs(600);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(70);
/// How many of the installer's last lines a failure shows.
const OUTPUT_LINES: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed { message: String, output: String },
}

fn failed(message: impl Into<String>, output: impl Into<String>) -> Outcome {
    Outcome::Failed {
        message: message.into(),
        output: output.into(),
    }
}

enum Ended {
    Exit(ExitStatus),
    Cancelled,
    TimedOut,
}

/// Run `cmd` without input in its own process group, its output going to the
/// file `log`. Whatever it leaves running is ended with it.
fn run_group(
    cmd: &mut Command,
    log: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> std::io::Result<Ended> {
    let out = File::create(log)?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out)
        .process_group(0)
        .spawn()?;
    let start = Instant::now();
    let ended = loop {
        if cancel.load(Ordering::Relaxed) {
            break Ok(Ended::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(Ended::Exit(s)),
            Ok(None) if start.elapsed() >= timeout => break Ok(Ended::TimedOut),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => break Err(e),
        }
    };
    end_group(&mut child);
    ended
}

fn end_group(child: &mut Child) {
    // SAFETY: plain signal to the process group created for this child.
    unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
    let _ = child.wait();
}

/// The last lines of `log`, without colours and progress redraws.
fn last_lines(log: &Path) -> String {
    let bytes = std::fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(64 * 1024)..]);
    let lines: Vec<String> = text
        .lines()
        .map(|l| plain(l.trim_end().rsplit('\r').next().unwrap_or_default()))
        .filter(|l| !l.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(OUTPUT_LINES)..].join("\n")
}

/// `line` without terminal escape sequences and control characters.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // `ESC [ … letter`; any other escape is one character long.
            if chars.next() == Some('[') {
                let _ = chars.find(|c| ('@'..='~').contains(c));
            }
        } else if c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

/// Download an installer to `to`.
pub fn download(url: &str, to: &Path, cancel: &AtomicBool) -> Result<(), String> {
    let log = to.with_extension("log");
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.args(["-fsSL", "--proto", "=https", "--max-time", "60", "-o"])
        .arg(to)
        .arg(url);
    match run_group(&mut cmd, &log, DOWNLOAD_TIMEOUT, cancel) {
        Ok(Ended::Exit(s)) if s.success() => Ok(()),
        Ok(_) => Err(last_lines(&log)),
        Err(e) => Err(e.to_string()),
    }
}

/// `fetch` a script into the folder `dir` (made for it, removed afterwards),
/// run it with `shell`, then ask `found` whether the agent is there; its `Err`
/// is what the user reads.
pub fn run(
    dir: &Path,
    fetch: impl FnOnce(&Path) -> Result<(), String>,
    shell: &str,
    timeout: Duration,
    cancel: &AtomicBool,
    found: impl FnOnce() -> Result<(), String>,
) -> Outcome {
    let _ = std::fs::remove_dir_all(dir);
    if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(dir) {
        return failed("Couldn't start the installer.", e.to_string());
    }
    let out = run_in(dir, fetch, shell, timeout, cancel, found);
    let _ = std::fs::remove_dir_all(dir);
    out
}

fn run_in(
    dir: &Path,
    fetch: impl FnOnce(&Path) -> Result<(), String>,
    shell: &str,
    timeout: Duration,
    cancel: &AtomicBool,
    found: impl FnOnce() -> Result<(), String>,
) -> Outcome {
    let script = dir.join("install.sh");
    let fetched = fetch(&script);
    if cancel.load(Ordering::Relaxed) {
        return Outcome::Cancelled;
    }
    if let Err(e) = fetched {
        return failed("Couldn't download the installer. Check your connection.", e);
    }
    let mut env = scrub_env(std::env::vars_os());
    env.retain(|(k, _)| k != "PATH");
    env.push(("PATH".into(), hmux_core::paths::login_path().into()));
    // Codex's script would ask whether to remove another copy and to start.
    env.push(("CODEX_NON_INTERACTIVE".into(), "1".into()));
    let mut cmd = Command::new(shell);
    cmd.arg(&script).current_dir(dir).env_clear().envs(env);
    let log = dir.join("output");
    match run_group(&mut cmd, &log, timeout, cancel) {
        Ok(Ended::Exit(s)) if s.success() => match found() {
            Ok(()) => Outcome::Done,
            Err(message) => failed(message, last_lines(&log)),
        },
        Ok(Ended::Exit(_)) => failed("The installer stopped with an error.", last_lines(&log)),
        Ok(Ended::Cancelled) => Outcome::Cancelled,
        Ok(Ended::TimedOut) => failed(
            "The installer took too long, so hmux stopped it.",
            last_lines(&log),
        ),
        Err(e) => failed("Couldn't start the installer.", e.to_string()),
    }
}

/// The folder an agent's installer works in.
pub fn work_dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join(format!("install-{id}"))
}

enum Step {
    Running(Arc<AtomicBool>),
    Failed {
        message: String,
        output: String,
    },
    /// Asked for, not signed in yet.
    Pending,
}

/// What the user asked for in Settings › Agents and is not finished. Kept in
/// memory only.
#[derive(Default)]
pub struct Installs(Mutex<HashMap<String, Step>>);

impl Installs {
    /// Start an install; `None` when one is running already. The flag stops it.
    pub fn begin(&self, id: &str) -> Option<Arc<AtomicBool>> {
        let mut steps = lock(&self.0);
        if matches!(steps.get(id), Some(Step::Running(_))) {
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        steps.insert(id.into(), Step::Running(cancel.clone()));
        Some(cancel)
    }

    pub fn cancel(&self, id: &str) {
        if let Some(Step::Running(flag)) = lock(&self.0).get(id) {
            flag.store(true, Ordering::Relaxed);
        }
    }

    /// Record how the install of `id` ended. One that finished just as it was
    /// cancelled counts as cancelled.
    pub fn finish(&self, id: &str, outcome: Outcome) {
        let mut steps = lock(&self.0);
        let cancelled =
            matches!(steps.get(id), Some(Step::Running(f)) if f.load(Ordering::Relaxed));
        match outcome {
            Outcome::Done if !cancelled => steps.insert(id.into(), Step::Pending),
            Outcome::Failed { message, output } if !cancelled => {
                steps.insert(id.into(), Step::Failed { message, output })
            }
            _ => steps.remove(id),
        };
    }

    /// The user wants an agent that is already on this Mac.
    pub fn want(&self, id: &str) {
        let mut steps = lock(&self.0);
        if !matches!(steps.get(id), Some(Step::Running(_))) {
            steps.insert(id.into(), Step::Pending);
        }
    }

    /// Whether `id` is wanted and joins the list once it is signed in.
    pub fn pending(&self, id: &str) -> bool {
        matches!(lock(&self.0).get(id), Some(Step::Pending))
    }

    /// Forget `id`; a running install is stopped.
    pub fn clear(&self, id: &str) {
        self.cancel(id);
        let mut steps = lock(&self.0);
        if !matches!(steps.get(id), Some(Step::Running(_))) {
            steps.remove(id);
        }
    }

    /// `Installing` or `Failed`; `None` when only the Mac can tell.
    pub fn state(&self, id: &str) -> Option<AgentState> {
        match lock(&self.0).get(id)? {
            Step::Running(_) => Some(AgentState::Installing),
            Step::Failed { message, output } => Some(AgentState::Failed {
                message: message.clone(),
                output: output.clone(),
            }),
            Step::Pending => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        d: tempfile::TempDir,
        cancel: Arc<AtomicBool>,
    }

    impl Fixture {
        fn new() -> Self {
            Fixture {
                d: tempfile::tempdir().unwrap(),
                cancel: Default::default(),
            }
        }
        fn path(&self, name: &str) -> PathBuf {
            self.d.path().join(name)
        }
        /// Run `script`, which finds its own folder in `$D`.
        fn run(&self, script: &str, timeout: Duration, found: Result<(), String>) -> Outcome {
            let text = format!("D='{}'\n{script}\n", self.d.path().display());
            let fetch = |to: &Path| std::fs::write(to, text).map_err(|e| e.to_string());
            let dir = self.path("work");
            let out = run(&dir, fetch, "sh", timeout, &self.cancel, || found);
            assert!(!dir.exists(), "the folder is gone afterwards");
            out
        }
    }

    const LONG: Duration = Duration::from_secs(20);

    fn failed(o: Outcome) -> (String, String) {
        match o {
            Outcome::Failed { message, output } => (message, output),
            other => panic!("{other:?}"),
        }
    }

    fn alive(pid_file: &Path) -> bool {
        let pid: i32 = std::fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // SAFETY: signal 0 only asks whether the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn gone_soon(pid_file: &Path) -> bool {
        (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(20));
            !alive(pid_file)
        })
    }

    #[test]
    fn runs_the_script_and_finds_the_agent() {
        let f = Fixture::new();
        assert_eq!(f.run("touch $D/ran", LONG, Ok(())), Outcome::Done);
        assert!(f.path("ran").exists());
    }

    #[test]
    fn a_failed_download_runs_nothing() {
        let f = Fixture::new();
        let half = format!("touch '{}'\n", f.path("ran").display());
        let fetch = |to: &Path| {
            std::fs::write(to, half).unwrap();
            Err("curl: (18) transfer closed".to_string())
        };
        let out = run(&f.path("work"), fetch, "sh", LONG, &f.cancel, || Ok(()));
        let (message, output) = failed(out);
        assert_eq!(
            message,
            "Couldn't download the installer. Check your connection."
        );
        assert_eq!(output, "curl: (18) transfer closed");
        assert!(!f.path("ran").exists());
    }

    #[test]
    fn a_failing_script_shows_its_last_lines() {
        let f = Fixture::new();
        let script = r#"i=0; while [ $i -lt 100 ]; do i=$((i+1)); echo "line $i"; done
printf '\033[31mno space left\033[0m\n' >&2; exit 3"#;
        let (message, output) = failed(f.run(script, LONG, Ok(())));
        assert_eq!(message, "The installer stopped with an error.");
        let lines: Vec<_> = output.lines().collect();
        assert_eq!(lines.len(), 20);
        assert_eq!(lines[0], "line 82");
        assert_eq!(lines[19], "no space left", "colours are taken out");
    }

    #[test]
    fn installed_where_hmux_does_not_look() {
        let f = Fixture::new();
        let (message, _) = failed(f.run("exit 0", LONG, Err("can't find it".into())));
        assert_eq!(message, "can't find it");
    }

    #[test]
    fn cancel_ends_the_whole_group() {
        let f = Fixture::new();
        let (cancel, started) = (f.cancel.clone(), f.path("child"));
        let canceller = std::thread::spawn(move || {
            while !std::fs::read_to_string(&started).is_ok_and(|t| t.ends_with('\n')) {
                std::thread::sleep(Duration::from_millis(10));
            }
            cancel.store(true, Ordering::Relaxed);
            Instant::now()
        });
        let script = "echo $$ > $D/parent; sleep 300 & echo $! > $D/child; wait";
        assert_eq!(f.run(script, LONG, Ok(())), Outcome::Cancelled);
        let cancelled = canceller.join().unwrap();
        assert!(cancelled.elapsed() < Duration::from_secs(2));
        assert!(gone_soon(&f.path("parent")) && gone_soon(&f.path("child")));
    }

    #[test]
    fn a_script_that_hangs_times_out() {
        let f = Fixture::new();
        let script = "echo $$ > $D/parent; echo working; sleep 300";
        let (message, output) = failed(f.run(script, Duration::from_millis(500), Ok(())));
        assert_eq!(message, "The installer took too long, so hmux stopped it.");
        assert_eq!(output, "working");
        assert!(gone_soon(&f.path("parent")));
    }

    #[test]
    fn a_script_that_reads_input_gets_none() {
        let f = Fixture::new();
        let script = r#"if read answer; then exit 1; fi; [ "$CODEX_NON_INTERACTIVE" = 1 ]"#;
        assert_eq!(f.run(script, LONG, Ok(())), Outcome::Done);
    }

    #[test]
    fn a_second_install_of_the_same_agent_is_refused() {
        let i = Installs::default();
        let cancel = i.begin("codex").unwrap();
        assert!(i.begin("codex").is_none());
        assert!(i.begin("grok").is_some());
        i.cancel("codex");
        assert!(cancel.load(Ordering::Relaxed));
        i.finish("codex", Outcome::Cancelled);
        assert_eq!(i.state("codex"), None);
        assert!(i.begin("codex").is_some(), "free again");
    }

    #[test]
    fn a_finished_install_waits_for_the_sign_in() {
        let i = Installs::default();
        i.begin("grok").unwrap();
        assert_eq!(i.state("grok"), Some(AgentState::Installing));
        i.finish("grok", Outcome::Done);
        assert!(i.pending("grok"));
        assert_eq!(i.state("grok"), None);
        i.clear("grok");
        assert!(!i.pending("grok"));
    }

    #[test]
    fn an_agent_removed_during_its_install_stays_removed() {
        let i = Installs::default();
        i.begin("codex").unwrap();
        i.clear("codex");
        assert_eq!(i.state("codex"), Some(AgentState::Installing), "stopping");
        i.finish("codex", Outcome::Done);
        assert!(!i.pending("codex"));
    }

    #[test]
    fn every_agent_has_an_installer() {
        for id in hmux_core::settings::AGENT_IDS {
            assert!(installer(id).unwrap().url.starts_with("https://"), "{id}");
        }
        assert!(installer("cursor").is_none());
        let local = installer("local").unwrap();
        assert_eq!(
            (local.url, local.shell),
            ("https://opencode.ai/v2/install", "bash")
        );
    }
}
