//! hmux's own Playwright and headless Chromium for Proof, kept in the data
//! folder and downloaded only by [`install`], and the check that a run can
//! start at all.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::config::BoardConfig;

pub const PLAYWRIGHT_VERSION: &str = "1.66.1";
const NODE_MAJOR: u32 = 22;
const MIN_FREE_BYTES: u64 = 10_000_000_000;
const LAUNCH_LIMIT: Duration = Duration::from_secs(10);
const INSTALL_LIMIT: Duration = Duration::from_secs(600);
const KEEP_STATE: Duration = Duration::from_secs(24 * 60 * 60);
const LINUX_DEPS: &str = "sudo npx playwright@1.66.1 install-deps chromium";
const LAUNCH_JS: &str = "const { chromium } = require('playwright'); \
    (async () => { const b = await chromium.launch(); \
    await (await b.newPage()).goto('about:blank'); await b.close(); })() \
    .catch((e) => { console.error(e.message); process.exit(1); });";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum BrowserState {
    Missing,
    Installing,
    Ready,
    Failed {
        detail: String,
        command: Option<String>,
    },
}

/// What Proof asks of the machine; tests stand in for it.
pub trait Machine {
    fn linux(&self) -> bool;
    /// `node --version` on the login path.
    fn node_version(&self) -> Option<String>;
    /// Run `npm` or `npx` in the tools folder.
    fn tool(&self, tools: &Path, program: &str, args: &[&str]) -> Result<(), String>;
    /// Start the browser for real on `about:blank`.
    fn launch(&self, tools: &Path) -> Result<(), String>;
    fn free_bytes(&self, path: &Path) -> Option<u64>;
}

pub struct ThisMachine;

pub fn tools_dir(root: &Path) -> PathBuf {
    root.join("tools")
}

pub fn browsers_dir(root: &Path) -> PathBuf {
    tools_dir(root).join("browsers")
}

/// Write the runner and its rules to `<root>/js`, from the copies built in.
pub fn write_js(root: &Path) -> io::Result<PathBuf> {
    let dir = root.join("js");
    fs::create_dir_all(&dir)?;
    for (name, text) in [
        (
            "runner.mjs",
            include_str!("../../../../scripts/proof/runner.mjs"),
        ),
        (
            "layout.js",
            include_str!("../../../../scripts/proof/layout.js"),
        ),
        (
            "styles.js",
            include_str!("../../../../scripts/proof/styles.js"),
        ),
    ] {
        fs::write(dir.join(name), text)?;
    }
    Ok(dir)
}

/// Run `command` with the login PATH and hmux's browser folder, killing its
/// group at `limit`. The error is the end of what it printed.
fn run_tool(mut command: Command, tools: &Path, limit: Duration) -> Result<(), String> {
    let log = tools.join("tool.log");
    let file = fs::File::create(&log).map_err(|e| e.to_string())?;
    let mut child = command
        .current_dir(tools)
        .env("PATH", hmux_core::paths::login_path())
        .env("PLAYWRIGHT_BROWSERS_PATH", tools.join("browsers"))
        .stdin(Stdio::null())
        .stdout(file.try_clone().map_err(|e| e.to_string())?)
        .stderr(file)
        .process_group(0)
        .spawn()
        .map_err(|e| e.to_string())?;
    let began = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if began.elapsed() < limit => thread::sleep(Duration::from_millis(50)),
            _ => {
                // SAFETY: plain syscall on the group this function created.
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                let _ = child.wait();
                break None;
            }
        }
    };
    match status {
        Some(s) if s.success() => Ok(()),
        other => {
            let text = fs::read_to_string(&log).unwrap_or_default();
            let tail: String = {
                let lines: Vec<&str> = text.lines().collect();
                lines[lines.len().saturating_sub(12)..].join("\n")
            };
            Err(match other {
                Some(_) => tail,
                None => format!("no answer after {} s\n{tail}", limit.as_secs()),
            })
        }
    }
}

impl Machine for ThisMachine {
    fn linux(&self) -> bool {
        cfg!(target_os = "linux")
    }

    fn node_version(&self) -> Option<String> {
        let out = Command::new("node")
            .arg("--version")
            .env("PATH", hmux_core::paths::login_path())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn tool(&self, tools: &Path, program: &str, args: &[&str]) -> Result<(), String> {
        let mut c = Command::new("/bin/sh");
        // Through a shell, so `program` is found on the login path.
        c.args(["-c", "exec \"$0\" \"$@\"", program]).args(args);
        run_tool(c, tools, INSTALL_LIMIT)
    }

    fn launch(&self, tools: &Path) -> Result<(), String> {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "exec node -e \"$0\"", LAUNCH_JS]);
        run_tool(c, tools, LAUNCH_LIMIT)
    }

    fn free_bytes(&self, path: &Path) -> Option<u64> {
        let there = path.ancestors().find(|p| p.exists())?;
        let c = CString::new(there.as_os_str().as_bytes()).ok()?;
        let mut s = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: `c` is NUL-terminated and `s` is written on success only.
        if unsafe { libc::statvfs(c.as_ptr(), s.as_mut_ptr()) } != 0 {
            return None;
        }
        // SAFETY: statvfs returned 0, so `s` is filled in.
        let s = unsafe { s.assume_init() };
        #[allow(clippy::unnecessary_cast)]
        Some(s.f_bavail as u64 * s.f_frsize as u64)
    }
}

static KNOWN: LazyLock<Mutex<HashMap<PathBuf, (Instant, BrowserState)>>> =
    LazyLock::new(Default::default);
static INSTALLING: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Download hmux's Playwright and its headless Chromium. Nothing else in the
/// product downloads.
pub fn install(root: &Path) -> Result<(), String> {
    install_with(&ThisMachine, root)
}

fn install_with(machine: &dyn Machine, root: &Path) -> Result<(), String> {
    if !lock(&INSTALLING).insert(root.to_path_buf()) {
        return Ok(());
    }
    let tools = tools_dir(root);
    let done = fs::create_dir_all(&tools)
        .map_err(|e| e.to_string())
        .and_then(|()| {
            machine.tool(
                &tools,
                "npm",
                &[
                    "install",
                    "--prefix",
                    &tools.to_string_lossy(),
                    &format!("playwright@{PLAYWRIGHT_VERSION}"),
                    "--no-audit",
                    "--no-fund",
                ],
            )
        })
        .and_then(|()| {
            machine.tool(
                &tools,
                "npx",
                &["playwright", "install", "--only-shell", "chromium"],
            )
        });
    lock(&KNOWN).remove(root);
    if let Err(detail) = &done {
        let failed = BrowserState::Failed {
            detail: detail.clone(),
            command: None,
        };
        lock(&KNOWN).insert(root.to_path_buf(), (Instant::now(), failed));
    }
    lock(&INSTALLING).remove(root);
    done
}

/// Whether the browser starts. The answer is kept for a day, or until the next
/// install.
pub fn state(root: &Path) -> BrowserState {
    state_with(&ThisMachine, root)
}

fn state_with(machine: &dyn Machine, root: &Path) -> BrowserState {
    if lock(&INSTALLING).contains(root) {
        return BrowserState::Installing;
    }
    if let Some((at, state)) = lock(&KNOWN).get(root) {
        if at.elapsed() < KEEP_STATE {
            return state.clone();
        }
    }
    let tools = tools_dir(root);
    if !tools.join("node_modules/playwright").is_dir() {
        return BrowserState::Missing;
    }
    let state = match machine.launch(&tools) {
        Ok(()) => BrowserState::Ready,
        Err(detail) => BrowserState::Failed {
            detail,
            command: machine.linux().then(|| LINUX_DEPS.to_string()),
        },
    };
    lock(&KNOWN).insert(root.to_path_buf(), (Instant::now(), state.clone()));
    state
}

/// Whether a run can start: Node, the browser when there is an app to open,
/// and room on the disk. The message says what is missing and what to do.
pub fn preflight(root: &Path, cfg: &BoardConfig) -> Result<(), String> {
    preflight_with(&ThisMachine, root, cfg)
}

fn preflight_with(machine: &dyn Machine, root: &Path, cfg: &BoardConfig) -> Result<(), String> {
    let needs = format!("Proof needs Node {NODE_MAJOR} or newer");
    let Some(version) = machine.node_version() else {
        return Err(format!("{needs}, and `node` was not found. Install it."));
    };
    let major = version
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok());
    if major.is_none_or(|m| m < NODE_MAJOR) {
        return Err(format!("{needs}; this machine has {version}. Update it."));
    }
    if !cfg.proof_start_command.trim().is_empty() {
        match state_with(machine, root) {
            BrowserState::Ready => {}
            BrowserState::Missing => {
                return Err("Proof's browser isn't downloaded. Turn Proof off and on in board settings and choose Download.".into())
            }
            BrowserState::Installing => {
                return Err("Proof's browser is still downloading. Try again when it's done.".into())
            }
            BrowserState::Failed { detail, command } => {
                let fix = command.map_or_else(String::new, |c| format!("\nRun: {c}"));
                return Err(format!("Proof's browser doesn't start: {detail}{fix}"));
            }
        }
    }
    match machine.free_bytes(root) {
        Some(free) if free >= MIN_FREE_BYTES => Ok(()),
        Some(free) => Err(format!(
            "Proof needs 10 GB free where hmux keeps its data; {:.1} GB is free. Make room.",
            free as f64 / 1e9
        )),
        None => Err(format!(
            "cannot tell how much space is free at {}",
            root.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        linux: bool,
        node: Option<&'static str>,
        launches: bool,
        free: u64,
        calls: Mutex<Vec<String>>,
    }

    impl Default for Fake {
        fn default() -> Self {
            Fake {
                linux: false,
                node: Some("v22.3.0"),
                launches: true,
                free: 50_000_000_000,
                calls: Mutex::default(),
            }
        }
    }

    impl Machine for Fake {
        fn linux(&self) -> bool {
            self.linux
        }
        fn node_version(&self) -> Option<String> {
            self.node.map(String::from)
        }
        fn tool(&self, tools: &Path, program: &str, args: &[&str]) -> Result<(), String> {
            lock(&self.calls).push(format!("{program} {}", args.join(" ")));
            fs::create_dir_all(tools.join("node_modules/playwright")).unwrap();
            Ok(())
        }
        fn launch(&self, _tools: &Path) -> Result<(), String> {
            lock(&self.calls).push("launch".into());
            self.launches.then_some(()).ok_or("missing libnss3".into())
        }
        fn free_bytes(&self, _path: &Path) -> Option<u64> {
            Some(self.free)
        }
    }

    fn installed() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tools_dir(tmp.path()).join("node_modules/playwright")).unwrap();
        tmp
    }

    fn with_app() -> BoardConfig {
        BoardConfig {
            proof_start_command: "./start.sh".into(),
            ..Default::default()
        }
    }

    #[test]
    fn no_node_and_old_node_are_named() {
        let tmp = installed();
        for (node, says) in [(None, "not found"), (Some("v20.11.0"), "has v20.11.0")] {
            let fake = Fake {
                node,
                ..Default::default()
            };
            let err = preflight_with(&fake, tmp.path(), &with_app()).unwrap_err();
            assert!(err.contains(says), "{err}");
        }
    }

    #[test]
    fn a_browser_that_does_not_start_gives_the_command_on_linux_only() {
        for linux in [true, false] {
            let tmp = installed();
            let fake = Fake {
                linux,
                launches: false,
                ..Default::default()
            };
            let BrowserState::Failed { command, .. } = state_with(&fake, tmp.path()) else {
                panic!("expected a failure");
            };
            assert_eq!(command.is_some(), linux);
            let err = preflight_with(&fake, tmp.path(), &with_app()).unwrap_err();
            assert_eq!(err.contains("sudo npx"), linux, "{err}");
        }
    }

    #[test]
    fn too_little_space_stops_the_run() {
        let tmp = installed();
        let fake = Fake {
            free: 9_000_000_000,
            ..Default::default()
        };
        let err = preflight_with(&fake, tmp.path(), &with_app()).unwrap_err();
        assert!(err.contains("9.0 GB is free"), "{err}");
    }

    #[test]
    fn without_a_start_command_no_browser_is_needed() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        preflight_with(&fake, tmp.path(), &BoardConfig::default()).unwrap();
        assert!(lock(&fake.calls).is_empty());
        assert_eq!(state_with(&fake, tmp.path()), BrowserState::Missing);
        assert!(preflight_with(&fake, tmp.path(), &with_app()).is_err());
    }

    #[test]
    fn install_pins_the_version_and_the_answer_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        install_with(&fake, tmp.path()).unwrap();
        assert_eq!(state_with(&fake, tmp.path()), BrowserState::Ready);
        assert_eq!(state_with(&fake, tmp.path()), BrowserState::Ready);
        let calls = lock(&fake.calls).clone();
        assert!(calls[0].starts_with("npm install --prefix"), "{calls:?}");
        assert!(calls[0].contains("playwright@1.66.1 --no-audit --no-fund"));
        assert_eq!(calls[1], "npx playwright install --only-shell chromium");
        assert_eq!(calls[2..], ["launch"]);
    }

    #[test]
    fn the_scripts_are_written_from_the_built_in_copies() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = write_js(tmp.path()).unwrap();
        for name in ["runner.mjs", "layout.js", "styles.js"] {
            assert!(dir.join(name).is_file(), "{name}");
        }
    }

    #[test]
    fn the_state_serialises_with_its_tag() {
        let v = serde_json::to_value(BrowserState::Missing).unwrap();
        assert_eq!(v, serde_json::json!({ "state": "missing" }));
    }
}
