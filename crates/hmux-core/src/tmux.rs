//! tmux manager on the private `hmux` socket.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context};

use crate::paths::login_path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSpec {
    pub name: String,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub command: Vec<String>,
}

/// Which tmux server answers on a socket. A different pid or start time on the
/// same socket is a different server: the sessions of the first are gone.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ServerId {
    /// The `-L` name it was seen on.
    pub socket: String,
    pub pid: u32,
    /// Unix seconds.
    pub start_time: u64,
}

/// The server's `kill-server`, replaced: agents run inside this server, and a bare
/// `tmux kill-server` in one of their shells (`$TMUX` points here) would end them all.
/// An alias in the server holds whatever `PATH` the caller has. It says no, notes the
/// calling session in events.log, and fails. [`Tmux::kill_server`] uses the
/// abbreviation `kill-serv`, which tmux resolves to the real command.
const KILL_SERVER_ALIAS: &str = r##"kill-server=run-shell "echo 'hmux: refused tmux kill-server: this server runs every hmux agent'; echo \"$(date -u +%Y-%m-%dT%H:%M:%SZ) tmux kill-server refused session=#{q:session_name} pane=#{pane_id}\" >> #{q:@hmux_log}; exit 1""##;
/// Past tmux's own aliases, so none of them is replaced.
const KILL_SERVER_ALIAS_OPTION: &str = "command-alias[90]";
/// The real `kill-server`, by a prefix the alias does not match.
const REAL_KILL_SERVER: &str = "kill-serv";

/// `s` as one single-quoted tmux config word.
fn conf_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Config lines that make a new server refuse `kill-server` (see
/// [`Tmux::guard`] for one already running), logging to `log`.
pub fn guard_conf(log: &Path) -> String {
    format!(
        "set -g @hmux_log {}\nset -s {KILL_SERVER_ALIAS_OPTION} {}\n",
        conf_quote(&log.to_string_lossy()),
        conf_quote(KILL_SERVER_ALIAS)
    )
}

#[derive(Debug, Clone)]
pub struct Tmux {
    socket_name: String,
    conf: PathBuf,
    bin: PathBuf,
    timeout: Duration,
    /// Cached answer of [`Tmux::supports_native`].
    native: std::sync::OnceLock<bool>,
}

/// How long one tmux client command may take. Callers can hold the store
/// lock across tmux calls (restart), so a hung tmux must not freeze the
/// hook thread forever.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the output may take to end after the command has, at the least.
const READ_AT_LEAST: Duration = Duration::from_secs(1);

/// Run `c` capturing stdout/stderr, killing it after `timeout`. Also an error
/// when it has ended but another process keeps its output open.
pub(crate) fn output_with_timeout(
    c: Command,
    timeout: Duration,
    what: &str,
) -> anyhow::Result<Output> {
    output_with_input(c, None, timeout, what)
}

/// As [`output_with_timeout`], with `input` on its stdin.
pub fn output_with_input(
    mut c: Command,
    input: Option<Vec<u8>>,
    timeout: Duration,
    what: &str,
) -> anyhow::Result<Output> {
    let mut child = c
        .stdin(match input {
            Some(_) => Stdio::piped(),
            None => Stdio::null(),
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("running {what}"))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || stdin.write_all(&input));
    }
    // Drain both pipes on threads so a chatty child cannot block on a full pipe.
    let drain = |r: Option<Box<dyn Read + Send>>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        rx
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(st) = child
            .try_wait()
            .with_context(|| format!("waiting for {what}"))?
        {
            break st;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            // Readers are left detached: a grandchild may still hold the pipes.
            bail!("{what} timed out after {}s", timeout.as_secs_f32());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let read_by = deadline.max(Instant::now() + READ_AT_LEAST);
    let read = |rx: mpsc::Receiver<Vec<u8>>| {
        match rx.recv_timeout(read_by.saturating_duration_since(Instant::now())) {
            Ok(buf) => Ok(buf),
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(Vec::new()),
            // The readers are left detached, as above.
            Err(mpsc::RecvTimeoutError::Timeout) => {
                bail!("{what} timed out after {}s", timeout.as_secs_f32())
            }
        }
    };
    Ok(Output {
        status,
        stdout: read(out)?,
        stderr: read(err)?,
    })
}

/// Most bytes of text given to one `tmux send-keys` call.
const SEND_CHUNK_BYTES: usize = 4096;

/// `text` in pieces of at most `max` bytes, never splitting a character
/// (a character longer than `max` is its own piece). Empty text → no pieces.
pub(crate) fn text_chunks(text: &str, max: usize) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut end = max.min(rest.len());
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        if end == 0 {
            // `max` is smaller than the first character: take it whole.
            end = rest.chars().next().map_or(rest.len(), char::len_utf8);
        }
        let (head, tail) = rest.split_at(end);
        rest = tail;
        Some(head)
    })
}

/// Terminal-identity vars set for every session process, whatever the
/// server's global env says: programs (Claude Code) style their output for
/// the terminal they think they run in, and hmux's xterm.js does truecolor.
/// Claude Code drops to 256 colours whenever `TMUX` is set unless
/// `CLAUDE_CODE_TMUX_TRUECOLOR` is; hmux's tmux passes RGB through.
pub fn identity_env() -> [(&'static str, &'static str); 4] {
    [
        ("COLORTERM", "truecolor"),
        ("CLAUDE_CODE_TMUX_TRUECOLOR", "1"),
        ("TERM_PROGRAM", "hmux"),
        ("TERM_PROGRAM_VERSION", crate::version()),
    ]
}

/// Vars naming another terminal that must not leak into sessions.
const FOREIGN_VARS: [&str; 6] = [
    "TERMINFO",
    "TERMINFO_DIRS",
    "LC_TERMINAL",
    "LC_TERMINAL_VERSION",
    "VTE_VERSION",
    "TERM_SESSION_ID",
];
/// Prefixes of other terminals' private vars.
const FOREIGN_PREFIXES: [&str; 5] = ["GHOSTTY_", "ITERM_", "KITTY_", "WEZTERM_", "ALACRITTY_"];

/// True for an env var that identifies another terminal emulator.
pub fn is_foreign_terminal_var(name: &str) -> bool {
    FOREIGN_VARS.contains(&name) || FOREIGN_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Wrap `command` so it runs without foreign terminal vars (the fixed ones
/// plus each foreign name in `extra_unset`) and with [`identity_env`]:
/// `/usr/bin/env -u TERMINFO ... COLORTERM=truecolor ... <command...>`.
///
/// Errors on an empty command or a `command[0]` containing `=`: `env` would
/// take it as one more assignment instead of the program to run.
pub fn with_identity(command: &[String], extra_unset: &[String]) -> anyhow::Result<Vec<String>> {
    match command.first() {
        None => bail!("session command is empty"),
        Some(c0) if c0.contains('=') => {
            bail!("session command {c0:?} contains '=' and cannot run through env")
        }
        Some(_) => {}
    }
    let mut unset: Vec<&str> = FOREIGN_VARS.to_vec();
    for n in extra_unset {
        if is_foreign_terminal_var(n) && !unset.contains(&n.as_str()) {
            unset.push(n);
        }
    }
    let mut argv = vec!["/usr/bin/env".to_string()];
    for n in unset {
        argv.push("-u".into());
        argv.push(n.into());
    }
    for (k, v) in identity_env() {
        argv.push(format!("{k}={v}"));
    }
    argv.extend(command.iter().cloned());
    Ok(argv)
}

/// One tmux pane as `list-panes` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneInfo {
    pub id: String,
    pub dead: bool,
    /// Its window is zoomed on one pane.
    pub zoomed: bool,
    /// The pane's process id (`#{pane_pid}`).
    pub pid: u32,
}

/// What a pane shows (see [`Tmux::screen`]). Trailing spaces are cut.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TermScreen {
    /// One per row.
    pub lines: Vec<String>,
    /// The lines right above the screen, oldest first.
    pub history: Vec<String>,
    /// From 0, in cells.
    pub cursor_x: u32,
    pub cursor_y: u32,
    pub cols: u32,
    pub rows: u32,
    /// A full-screen program is running.
    pub alternate: bool,
    /// Its program has ended; tmux still shows what it left.
    pub ended: bool,
    /// The terminal device (`/dev/ttys004`).
    pub tty: String,
}

const NOT_FOUND: &str = "tmux not found — install with: brew install tmux";

pub fn resolve_bin() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = login_path()
        .split(':')
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join("tmux"))
        .collect();
    for fixed in [
        "/opt/homebrew/bin/tmux",
        "/usr/local/bin/tmux",
        "/usr/bin/tmux",
    ] {
        candidates.push(PathBuf::from(fixed));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// What one look at a session's process finds (see [`Tmux::exit_status`]).
enum Exit {
    None,
    /// Dead, its status not collected yet.
    Uncollected,
    Ended(i32, u64),
}

impl Tmux {
    pub fn new(socket_name: &str, conf: PathBuf) -> anyhow::Result<Tmux> {
        let bin = resolve_bin().ok_or_else(|| anyhow!(NOT_FOUND))?;
        Ok(Tmux::with_bin(socket_name, conf, bin))
    }

    /// For tests that run a real server: a command may take 60 s, not the
    /// app's 10. The Mac may be busy with other test runs, and only a hang
    /// should run out.
    #[doc(hidden)]
    pub fn for_tests(socket_name: &str, conf: PathBuf) -> anyhow::Result<Tmux> {
        let mut t = Tmux::new(socket_name, conf)?;
        t.set_timeout(Duration::from_secs(60));
        Ok(t)
    }

    /// A manager using a specific tmux binary (tests use stand-ins).
    pub fn with_bin(socket_name: &str, conf: PathBuf, bin: PathBuf) -> Tmux {
        Tmux {
            socket_name: socket_name.to_string(),
            conf,
            bin,
            timeout: DEFAULT_TIMEOUT,
            native: std::sync::OnceLock::new(),
        }
    }

    /// Whether this tmux can feed a native terminal: pausing one pane's
    /// output (`refresh-client -A`) came with 3.2.
    pub fn supports_native(&self) -> bool {
        *self.native.get_or_init(|| {
            let mut c = Command::new(&self.bin);
            c.arg("-V");
            output_with_timeout(c, self.timeout, "tmux -V")
                .is_ok_and(|o| native_version(&String::from_utf8_lossy(&o.stdout)))
        })
    }

    /// The tmux binary this manager runs.
    pub fn bin(&self) -> &Path {
        &self.bin
    }

    /// Per-command timeout (default [`DEFAULT_TIMEOUT`]).
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(&self.bin);
        c.arg("-L").arg(&self.socket_name).arg("-f").arg(&self.conf);
        // Force UTF-8: an app launched from Finder has no LANG, and a client
        // tmux thinks is non-UTF-8 draws every non-ASCII char (❯ ⏺ ⏵) as `_`.
        c.arg("-u");
        // Never inherit an outer tmux client context.
        c.env_remove("TMUX");
        // A server started by this command takes its env as the global env:
        // don't seed it with the identity of the terminal hmux (or a dev
        // shell) was launched from.
        for (k, _) in std::env::vars_os() {
            if k.to_str().is_some_and(is_foreign_terminal_var) {
                c.env_remove(&k);
            }
        }
        for (k, v) in identity_env() {
            c.env(k, v);
        }
        c
    }

    fn run(&self, args: &[&str]) -> anyhow::Result<std::process::Output> {
        let mut c = self.cmd();
        c.args(args);
        output_with_timeout(c, self.timeout, &format!("tmux {}", args.join(" ")))
    }

    /// Create the detached session; returns its first pane's id (`%0`).
    pub fn new_session(&self, s: &SessionSpec) -> anyhow::Result<String> {
        // tmux silently falls back to $HOME for a missing -c directory.
        if !s.cwd.is_dir() {
            bail!("workspace directory {} does not exist", s.cwd.display());
        }
        // Foreign names present in the server's env (wildcard families such
        // as GHOSTTY_*) are also unset by this session's wrapper.
        let leaked = self.scrub_global_env().unwrap_or_default();
        let mut c = self.cmd();
        c.args([
            "new-session",
            "-d",
            "-P",
            "-F",
            "#{pane_id}",
            "-s",
            &s.name,
            "-c",
        ])
        .arg(&s.cwd)
        .args(["-x", "200", "-y", "50"]);
        for (k, v) in &s.env {
            c.arg("-e").arg(format!("{k}={v}"));
            // tmux gives a new pane the *client's* PATH, overriding `-e PATH`,
            // so the client must carry it too.
            if k == "PATH" {
                c.env("PATH", v);
            }
        }
        c.arg("--").args(with_identity(&s.command, &leaked)?);
        let out = match output_with_timeout(c, self.timeout, "tmux new-session") {
            Ok(out) => out,
            // It may have started all the same, and would run on unknown to us.
            // No older one had the name: tmux answers that at once.
            Err(e) => match self.list_panes(&s.name) {
                Ok(panes) if !panes.is_empty() => return Ok(panes[0].id.clone()),
                _ => return Err(e),
            },
        };
        if !out.status.success() {
            bail!(
                "tmux new-session failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// Run an arbitrary tmux command on this server; stdout on success.
    /// For tests and one-off queries; prefer the typed methods.
    pub fn raw(&self, args: &[&str]) -> anyhow::Result<String> {
        let out = self.run(args)?;
        if !out.status.success() {
            bail!(
                "tmux {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    }

    /// Every pane of `session` (all its windows). A missing session or server
    /// is an empty list.
    pub fn list_panes(&self, session: &str) -> anyhow::Result<Vec<PaneInfo>> {
        let target = format!("={session}:");
        let out = self.run(&[
            "list-panes",
            "-s",
            "-t",
            &target,
            "-F",
            "#{pane_id} #{pane_dead} #{window_zoomed_flag} #{pane_pid}",
        ])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_session(&err) || err.contains("can't find") {
                return Ok(vec![]);
            }
            bail!("tmux list-panes failed: {}", err.trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| {
                let mut it = l.split(' ');
                Some(PaneInfo {
                    id: it.next()?.to_string(),
                    dead: it.next()? == "1",
                    zoomed: it.next()? == "1",
                    pid: it.next()?.parse().ok()?,
                })
            })
            .collect())
    }

    /// The session and process id of every pane on this server; empty when
    /// none runs.
    pub fn pane_pids(&self) -> Vec<(String, u32)> {
        // The pid first: a session name may hold spaces.
        self.raw(&["list-panes", "-a", "-F", "#{pane_pid} #{session_name}"])
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let (pid, session) = l.split_once(' ')?;
                Some((session.to_string(), pid.parse().ok()?))
            })
            .collect()
    }

    /// Make `pane` (a `%N` id in `session`) the active pane, zoomed to fill
    /// the window when `zoom` (and the window has other panes), else unzoomed.
    /// Used to show an agent-team teammate in the lead's terminal view.
    pub fn focus_pane(&self, session: &str, pane: &str, zoom: bool) -> anyhow::Result<()> {
        let valid = pane
            .strip_prefix('%')
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        if !valid {
            bail!("not a tmux pane id: {pane:?}");
        }
        let panes = self.list_panes(session)?;
        if !panes.iter().any(|p| p.id == pane) {
            bail!("pane {pane} is not in session {session}");
        }
        // One call, and each toggle only when needed: the tab's own control
        // client zooms too, and a toggle after that would undo it.
        let toggle = format!("resize-pane -Z -t '{pane}'");
        let zoomed = "#{window_zoomed_flag}";
        let unzoom = ["if-shell", "-F", "-t", pane, zoomed, &toggle, ";"];
        let select = ["select-pane", "-t", pane];
        let mut args = [&unzoom[..], &select[..]].concat();
        if zoom && panes.len() > 1 {
            args.extend([";", "if-shell", "-F", "-t", pane, zoomed, "", &toggle]);
        }
        self.raw(&args)?;
        Ok(())
    }

    /// Remove foreign terminal vars from the running server's global env and
    /// set [`identity_env`] there. Returns the names removed. No server: Ok,
    /// nothing to do (a server started by [`Tmux`] inherits a clean env).
    pub fn scrub_global_env(&self) -> anyhow::Result<Vec<String>> {
        let out = self.run(&["show-environment", "-g"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_server(&err) {
                return Ok(vec![]);
            }
            bail!("tmux show-environment failed: {}", err.trim());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let current: Vec<&str> = text.lines().collect();
        // Lines are `NAME=value`, or `-NAME` for a var marked removed.
        let foreign: Vec<String> = current
            .iter()
            .filter_map(|l| l.split_once('=').map(|(k, _)| k))
            .filter(|k| is_foreign_terminal_var(k))
            .map(str::to_string)
            .collect();
        let mut args: Vec<String> = vec![];
        for k in &foreign {
            push_cmd(&mut args, &["set-environment", "-g", "-u", k]);
        }
        for (k, v) in identity_env() {
            if !current.contains(&format!("{k}={v}").as_str()) {
                push_cmd(&mut args, &["set-environment", "-g", k, v]);
            }
        }
        if !args.is_empty() {
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let out = self.run(&refs)?;
            if !out.status.success() {
                bail!(
                    "tmux set-environment failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
        }
        Ok(foreign)
    }

    pub fn has_session(&self, name: &str) -> anyhow::Result<bool> {
        // `=` forces an exact name match (no prefix matching).
        let out = self.run(&["has-session", "-t", &format!("={name}")])?;
        if out.status.success() {
            return Ok(true);
        }
        let err = String::from_utf8_lossy(&out.stderr);
        if out.status.code() == Some(1) && (err.trim().is_empty() || is_no_session(&err)) {
            return Ok(false);
        }
        bail!("tmux has-session failed: {}", err.trim())
    }

    pub fn list_sessions(&self) -> anyhow::Result<Vec<String>> {
        let out = self.run(&["list-sessions", "-F", "#{session_name}"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_server(&err) {
                return Ok(vec![]);
            }
            bail!("tmux list-sessions failed: {}", err.trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// Sessions with at least one pane whose process is still running.
    /// With `remain-on-exit on` a session whose process exited stays listed
    /// (so the dead pane remains visible) but is not live.
    pub fn live_sessions(&self) -> anyhow::Result<Vec<String>> {
        let out = self.run(&["list-panes", "-a", "-F", "#{pane_dead} #{session_name}"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_session(&err) {
                return Ok(vec![]);
            }
            bail!("tmux list-panes failed: {}", err.trim());
        }
        let mut live: Vec<String> = Vec::new();
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            if let Some((dead, name)) = line.split_once(' ') {
                if dead == "0" && !live.iter().any(|l| l == name) {
                    live.push(name.to_string());
                }
            }
        }
        Ok(live)
    }

    /// How the session's process ended: its exit code (128 + the number of the
    /// signal that ended it) and when (Unix seconds). None while it runs, or
    /// when the session is gone.
    pub fn exit_status(&self, session: &str) -> anyhow::Result<Option<(i32, u64)>> {
        // The output can close a moment before tmux collects the status.
        for _ in 0..5 {
            match self.look_exit_status(session)? {
                Exit::Uncollected => std::thread::sleep(Duration::from_millis(20)),
                Exit::Ended(code, at) => return Ok(Some((code, at))),
                Exit::None => break,
            }
        }
        Ok(None)
    }

    fn look_exit_status(&self, session: &str) -> anyhow::Result<Exit> {
        let target = format!("={session}:");
        let out = self.run(&[
            "list-panes",
            "-t",
            &target,
            "-F",
            "#{pane_dead}|#{pane_dead_status}|#{pane_dead_signal}|#{pane_dead_time}",
        ])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_session(&err) || err.contains("can't find") {
                return Ok(Exit::None);
            }
            bail!("tmux list-panes failed: {}", err.trim());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let f: Vec<&str> = text.lines().next().unwrap_or("").split('|').collect();
        let [dead, status, signal, at] = f[..] else {
            return Ok(Exit::None);
        };
        if dead != "1" {
            return Ok(Exit::None);
        }
        let code = match (status.parse(), signal.parse::<i32>()) {
            (Ok(c), _) => c,
            (_, Ok(s)) => 128 + s,
            _ => return Ok(Exit::Uncollected),
        };
        Ok(Exit::Ended(code, at.parse().unwrap_or(0)))
    }

    /// Leave out tmux's "Pane is dead" line when the session's process ends.
    pub fn hide_dead_line(&self, session: &str) -> anyhow::Result<()> {
        let target = format!("={session}:");
        self.raw(&[
            "set-option",
            "-w",
            "-t",
            &target,
            "remain-on-exit-format",
            "",
        ])?;
        Ok(())
    }

    /// Exactly the last `tail` lines of the session's pane (scrollback
    /// included), wrapped lines joined, trailing blank lines trimmed; fewer
    /// when the pane has fewer, nothing for `tail == 0`. tmux's `-S -N`
    /// starts N lines above the *visible* area, so the capture is trimmed to
    /// the last `tail` lines here.
    pub fn capture_pane(&self, session: &str, tail: usize) -> anyhow::Result<String> {
        let start = format!("-{tail}");
        let target = format!("={session}:");
        let out = self.run(&["capture-pane", "-p", "-J", "-t", &target, "-S", &start])?;
        if !out.status.success() {
            bail!(
                "tmux capture-pane failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let lines: Vec<&str> = text.trim_end().lines().collect();
        let from = lines.len().saturating_sub(tail);
        Ok(lines[from..].join("\n"))
    }

    /// Type `text` into the session's pane exactly: no key names, no options,
    /// and a `;` at the end stays (tmux takes it off a `-l` argument).
    pub fn send_literal(&self, session: &str, text: &str) -> anyhow::Result<()> {
        if text.is_empty() {
            // Nothing to type, but an unknown session is still an error.
            return self
                .has_session(session)?
                .then_some(())
                .ok_or_else(|| anyhow!("no session {session}"));
        }
        self.send_bytes(&format!("={session}:"), text)
    }

    /// Like [`Tmux::send_literal`] but into one pane (`%N`), e.g. an agent's
    /// lead pane while a teammate is zoomed. Nothing is interpreted.
    pub fn send_literal_pane(&self, pane: &str, text: &str) -> anyhow::Result<()> {
        let valid = pane
            .strip_prefix('%')
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        if !valid {
            bail!("not a tmux pane id: {pane:?}");
        }
        self.send_bytes(pane, text)
    }

    /// `text` as bytes in hex, [`SEND_CHUNK_BYTES`] a call, because tmux
    /// refuses a very long command.
    fn send_bytes(&self, target: &str, text: &str) -> anyhow::Result<()> {
        for part in text_chunks(text, SEND_CHUNK_BYTES) {
            let hex: Vec<String> = part.bytes().map(|b| format!("{b:x}")).collect();
            let args = ["-H"].into_iter().chain(hex.iter().map(String::as_str));
            self.send_keys(target, args)?;
        }
        Ok(())
    }

    /// `send-keys`, whose errors never say what was typed.
    fn send_keys<'a>(
        &self,
        target: &str,
        args: impl IntoIterator<Item = &'a str>,
    ) -> anyhow::Result<()> {
        let mut c = self.cmd();
        c.args(["send-keys", "-t", target]).args(args);
        let out = output_with_timeout(c, self.timeout, "tmux send-keys")?;
        if !out.status.success() {
            bail!(
                "tmux send-keys failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    /// Press Enter in the session's pane.
    pub fn send_enter(&self, session: &str) -> anyhow::Result<()> {
        self.send_key(session, "Enter")
    }

    /// Press one key by tmux's name for it (`C-c`, `Up`). The caller has
    /// checked the name: tmux types an unknown one as text.
    pub fn send_key(&self, session: &str, key: &str) -> anyhow::Result<()> {
        self.send_keys(&format!("={session}:"), [key])
    }

    /// What the session's pane shows now, with up to `history` earlier lines.
    pub fn screen(&self, session: &str, history: usize) -> anyhow::Result<TermScreen> {
        const META: &str = "#{cursor_x} #{cursor_y} #{pane_width} #{pane_height} \
#{alternate_on} #{pane_dead} #{history_size} #{pane_tty}";
        let target = format!("={session}:");
        let start = format!("-{history}");
        // One call, so nothing is shown between its parts. No `-J`: joined
        // lines would shift the cursor's row.
        let mut args = vec!["display-message", "-p", "-t", &target, META, ";"];
        args.extend(["capture-pane", "-p", "-t", &target, "-S", &start]);
        let out = self.run(&args)?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            bail!("reading the terminal failed: {}", err.trim());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let (meta, shown) = text.split_once('\n').unwrap_or((&text, ""));
        let mut words = meta.split(' ');
        let mut n = || words.next().and_then(|w| w.parse::<u32>().ok());
        let (Some(cursor_x), Some(cursor_y), Some(cols), Some(rows)) = (n(), n(), n(), n()) else {
            // tmux answers an unknown target with empty fields.
            bail!("no session {session}");
        };
        // `pane_dead` is empty for a live pane in some versions.
        let (Some(alt), dead, Some(held)) = (n(), n(), n()) else {
            // tmux answers an unknown target with empty fields.
            bail!("no session {session}");
        };
        let tty = words.next().unwrap_or("").to_string();
        let mut history_lines: Vec<String> = shown.lines().map(str::to_string).collect();
        let above = history.min(held as usize).min(history_lines.len());
        let mut lines = history_lines.split_off(above);
        lines.resize(rows as usize, String::new());
        Ok(TermScreen {
            lines,
            history: history_lines,
            cursor_x,
            cursor_y,
            cols,
            rows,
            alternate: alt == 1,
            ended: dead == Some(1),
            tty,
        })
    }

    pub fn kill_session(&self, name: &str) -> anyhow::Result<()> {
        let out = self.run(&["kill-session", "-t", &format!("={name}")])?;
        if !out.status.success() {
            bail!(
                "tmux kill-session failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    /// Kill a session if it exists. Ok(false) when there was no such
    /// session (or no server at all).
    pub fn kill_session_if_exists(&self, name: &str) -> anyhow::Result<bool> {
        let out = self.run(&["kill-session", "-t", &format!("={name}")])?;
        if out.status.success() {
            return Ok(true);
        }
        let err = String::from_utf8_lossy(&out.stderr);
        if is_no_session(&err) {
            return Ok(false);
        }
        bail!("tmux kill-session failed: {}", err.trim())
    }

    pub fn attach_argv(&self, name: &str) -> Vec<String> {
        vec![
            self.bin.to_string_lossy().into_owned(),
            "-L".into(),
            self.socket_name.clone(),
            "-f".into(),
            self.conf.to_string_lossy().into_owned(),
            // See `cmd`: without -u a LANG-less client renders non-ASCII as `_`.
            "-u".into(),
            "attach-session".into(),
            "-t".into(),
            name.into(),
        ]
    }

    /// The server answering on this socket, or `None` when none does.
    pub fn server_id(&self) -> anyhow::Result<Option<ServerId>> {
        let out = self.run(&["display-message", "-p", "#{pid} #{start_time}"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_server(&err) {
                return Ok(None);
            }
            bail!("tmux display-message failed: {}", err.trim());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let (pid, start) = text
            .trim()
            .split_once(' ')
            .with_context(|| format!("unexpected tmux server id {text:?}"))?;
        Ok(Some(ServerId {
            socket: self.socket_name.clone(),
            pid: pid.parse()?,
            start_time: start.parse()?,
        }))
    }

    /// Tells the session `name` from any other that ever had that name. The
    /// session's own id counts from 0 again in a new server, and its start is
    /// in whole seconds: so both, and the server's pid.
    pub fn session_key(&self, name: &str) -> anyhow::Result<String> {
        let target = format!("={name}:");
        let format = "#{session_id}-#{session_created}-#{pid}";
        let key = self.raw(&["display-message", "-p", "-t", &target, format])?;
        let key = key.trim();
        // Without the session tmux leaves its parts out, and succeeds.
        if !key.starts_with('$') {
            bail!("no tmux session {name}");
        }
        Ok(key.to_string())
    }

    /// The `-L` name this manager uses.
    pub fn socket_name(&self) -> &str {
        &self.socket_name
    }

    /// Bring a server started by an older hmux up to today's config: stay up when
    /// empty, refuse `kill-server`, keep cleared screens out of history. No server
    /// running is fine (its config does it).
    pub fn guard(&self, log: &Path) -> anyhow::Result<()> {
        let log = log.to_string_lossy();
        let out = self.run(&[
            "set-option",
            "-s",
            "exit-empty",
            "off",
            ";",
            "set-option",
            "-g",
            "@hmux_log",
            &log,
            ";",
            "set-option",
            "-s",
            KILL_SERVER_ALIAS_OPTION,
            KILL_SERVER_ALIAS,
            ";",
            "set-option",
            "-gwq",
            "scroll-on-clear",
            "off",
        ])?;
        let err = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() && !is_no_server(&err) {
            bail!("tmux set-option failed: {}", err.trim());
        }
        Ok(())
    }

    /// Path of this server's socket file, or `None` when no server runs.
    pub fn socket_path(&self) -> anyhow::Result<Option<PathBuf>> {
        let out = self.run(&["display-message", "-p", "#{socket_path}"])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_server(&err) {
                return Ok(None);
            }
            bail!("tmux display-message failed: {}", err.trim());
        }
        let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok((!p.is_empty()).then(|| PathBuf::from(p)))
    }

    /// Kills the server on this socket and removes its socket file (tmux
    /// leaves it behind, also when the server exits by itself). Succeeds if
    /// none is running.
    pub fn kill_server(&self) -> anyhow::Result<()> {
        let res = self.kill_server_inner();
        if res.is_ok() {
            // No server answers on it any more: the file is only debris.
            let _ = std::fs::remove_file(self.socket_file());
        }
        res
    }

    /// Where tmux keeps this socket: `<tmux dir>/<socket name>`.
    pub fn socket_file(&self) -> PathBuf {
        crate::migrate::tmux_socket_dir(std::env::var_os("TMUX_TMPDIR")).join(&self.socket_name)
    }

    fn kill_server_inner(&self) -> anyhow::Result<()> {
        let out = self.run(&[REAL_KILL_SERVER])?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if is_no_server(&err) {
                return Ok(());
            }
            bail!("tmux kill-server failed: {}", err.trim());
        }
        Ok(())
    }
}

/// `tmux 3.5a`, `tmux next-3.6`: at least 3.2?
fn native_version(v: &str) -> bool {
    let num = v.trim().rsplit([' ', '-']).next().unwrap_or("");
    let Some((major, minor)) = num.split_once('.') else {
        return false;
    };
    let digits = minor.trim_end_matches(|c: char| c.is_ascii_lowercase());
    match (major.parse::<u32>(), digits.parse::<u32>()) {
        (Ok(major), Ok(minor)) => (major, minor) >= (3, 2),
        _ => false,
    }
}

/// Append one tmux command to a `;`-separated command sequence.
fn push_cmd(args: &mut Vec<String>, cmd: &[&str]) {
    if !args.is_empty() {
        args.push(";".into());
    }
    args.extend(cmd.iter().map(|s| s.to_string()));
}

/// True when tmux failed only because the session is not there: no such session,
/// a server with none at all (it stays up empty), or no server.
fn is_no_session(stderr: &str) -> bool {
    stderr.contains("can't find session")
        || stderr.contains("no current target")
        || is_no_server(stderr)
}

/// True when tmux failed only because no server listens on the socket: the
/// socket is missing, or stale (refused), or the server was just exiting
/// (its last session was killed) as the client connected. Other socket
/// errors, such as a permission problem, are real failures.
fn is_no_server(stderr: &str) -> bool {
    stderr.contains("no server running")
        || stderr.contains("server exited unexpectedly")
        || (stderr.contains("error connecting")
            && (stderr.contains("No such file or directory")
                || stderr.contains("Connection refused")))
}

/// `[shell, "-l", "-i", "-c", "exec claude"]` — interactive login shell so
/// PATH entries from `~/.zshrc` (where `claude` often lives) apply.
pub fn agent_command(shell: &str) -> Vec<String> {
    agent_command_with(shell, "")
}

/// [`agent_command`] with the user's extra `claude` flags (Settings →
/// Agents) appended: `exec claude <args>`. `args` is the user's own config
/// and goes into the `-c` shell string as-is (validated single-line);
/// blank args give exactly [`agent_command`].
pub fn agent_command_with(shell: &str, args: &str) -> Vec<String> {
    vec![
        shell.into(),
        "-l".into(),
        "-i".into(),
        "-c".into(),
        claude_line(args, None),
    ]
}

/// `exec claude[ <args>][ --resume <id>]`.
fn claude_line(args: &str, resume: Option<&str>) -> String {
    let mut line = String::from("exec claude");
    let args = args.trim();
    if !args.is_empty() {
        line.push(' ');
        line.push_str(args);
    }
    if let Some(id) = resume {
        line.push_str(" --resume ");
        line.push_str(id);
    }
    line
}

/// The command that brings a tab running Claude Code back after its tmux server died:
/// `claude <args> --resume <id> ['<message>']`. A Terminal tab (`shell_after`) drops
/// to a login shell when Claude exits, as it had before. `None` for an unsafe `id`.
pub fn revive_command(
    shell: &str,
    id: &str,
    args: &str,
    message: Option<&str>,
    shell_after: bool,
) -> Option<Vec<String>> {
    if !valid_resume_id(id) {
        return None;
    }
    let mut line = claude_line(args, Some(id));
    if let Some(m) = message {
        line.push(' ');
        line.push_str(&conf_quote(m));
    }
    if shell_after {
        let rest = line.strip_prefix("exec ").unwrap_or(&line);
        line = format!("{rest}; exec {} -l", conf_quote(shell));
    }
    Some(vec![
        shell.into(),
        "-l".into(),
        "-i".into(),
        "-c".into(),
        line,
    ])
}

/// End tmux servers left by test runs that were killed before their cleanup:
/// `hmux-test-<kind>-<pid>[-<n>]` sockets whose `<pid>` is gone. Runs once per process;
/// every test fixture that starts a server calls it.
#[doc(hidden)]
pub fn sweep_dead_test_servers() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = crate::migrate::tmux_socket_dir(std::env::var_os("TMUX_TMPDIR"));
        let (Ok(entries), Some(bin)) = (std::fs::read_dir(dir), resolve_bin()) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if test_server_pid(&name).is_some_and(|p| !process_exists(p)) {
                let mut t = Tmux::with_bin(&name, PathBuf::from("/dev/null"), bin.clone());
                t.set_timeout(Duration::from_secs(2));
                let _ = t.kill_server();
            }
        }
    });
}

/// The test process that owns a `hmux-test-<kind>-<pid>[-<n>]` socket.
fn test_server_pid(name: &str) -> Option<u32> {
    let mut parts = name.strip_prefix("hmux-test-")?.split('-');
    parts.next()?;
    parts.next()?.parse().ok()
}

/// Whether `pid` runs, whoever owns it (`ps` answers for any user's process).
/// Unsure counts as running.
fn process_exists(pid: u32) -> bool {
    process_name(pid) != Some(String::new())
}

/// The command name of `pid`: empty when no such process, `None` when `ps` failed.
fn process_name(pid: u32) -> Option<String> {
    // Linux: a slim server image may have no `ps`.
    if Path::new("/proc/self/stat").exists() {
        return match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => proc_stat_name(&stat),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
            Err(_) => None,
        };
    }
    let mut c = Command::new("/bin/ps");
    c.args(["-o", "comm=", "-p", &pid.to_string()]);
    let out = output_with_timeout(c, Duration::from_secs(5), "ps").ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The name in a `/proc/<pid>/stat` line, `pid (name) state ...`: empty for a process
/// that ended and was not reaped (a container's first process may never do that).
fn proc_stat_name(stat: &str) -> Option<String> {
    let (head, rest) = stat.rsplit_once(')')?;
    let (_, name) = head.split_once('(')?;
    let ended = rest.trim_start().starts_with(['Z', 'X']);
    Some(if ended { String::new() } else { name.into() })
}

/// Whether `pid` is a running tmux: a server whose socket stopped answering may
/// still be alive with every session in it. (The pid alone may have been reused,
/// say after a reboot.) A failed `ps` counts as alive, the safe answer.
pub fn is_tmux_process(pid: u32) -> bool {
    process_name(pid).is_none_or(|n| {
        // macOS prints the whole path, Linux `tmux: server`.
        n.rsplit('/').next().is_some_and(|f| f.starts_with("tmux"))
    })
}

/// True for a Claude session id safe to put in a shell command line.
pub fn valid_resume_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// `[shell, "-l"]`: an interactive login shell, for [`AgentKind::Shell`].
///
/// [`AgentKind::Shell`]: crate::store::AgentKind::Shell
pub fn shell_command(shell: &str) -> Vec<String> {
    vec![shell.into(), "-l".into()]
}

/// The command a restarted agent runs: Claude agents resume their Claude
/// session ([`resume_command`]); shell agents get a fresh [`shell_command`].
pub fn restart_command(
    kind: crate::store::AgentKind,
    shell: &str,
    resume: Option<&str>,
) -> Vec<String> {
    restart_command_with(kind, shell, resume, "")
}

/// [`restart_command`] with extra `claude` flags (ignored for shell agents).
pub fn restart_command_with(
    kind: crate::store::AgentKind,
    shell: &str,
    resume: Option<&str>,
    args: &str,
) -> Vec<String> {
    match kind {
        crate::store::AgentKind::Claude => resume_command_with(shell, resume, args),
        crate::store::AgentKind::Shell => shell_command(shell),
        // ACP agents have no tmux session and are never restarted through
        // tmux; a login shell is the harmless answer if one ever asks.
        crate::store::AgentKind::Acp => shell_command(shell),
    }
}

/// [`agent_command`], resuming `resume` (`exec claude --resume <id>`) when it
/// is a [`valid_resume_id`]; anything else starts a fresh `claude`.
pub fn resume_command(shell: &str, resume: Option<&str>) -> Vec<String> {
    resume_command_with(shell, resume, "")
}

/// [`resume_command`] with extra `claude` flags, placed before `--resume`:
/// `exec claude <args> --resume <id>`.
pub fn resume_command_with(shell: &str, resume: Option<&str>, args: &str) -> Vec<String> {
    let mut cmd = agent_command_with(shell, args);
    if let Some(id) = resume.filter(|id| valid_resume_id(id)) {
        let last = cmd.last_mut().expect("agent_command is non-empty");
        *last = claude_line(args, Some(id));
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revive_command_resumes_with_the_message() {
        let c = revive_command("/bin/zsh", "abc-1", "--model opus", Some("it's cut"), false);
        assert_eq!(
            c.unwrap().last().unwrap(),
            r"exec claude --model opus --resume abc-1 'it'\''s cut'"
        );
        let c = revive_command("/bin/zsh", "abc-1", "", None, true).unwrap();
        assert_eq!(
            c.last().unwrap(),
            "claude --resume abc-1; exec '/bin/zsh' -l"
        );
        assert_eq!(revive_command("/bin/zsh", "a; rm", "", None, false), None);
    }

    #[test]
    fn test_server_names_carry_their_pid() {
        assert_eq!(test_server_pid("hmux-test-api-104-1"), Some(104));
        assert_eq!(test_server_pid("hmux-test-acprt-104"), Some(104));
        assert_eq!(test_server_pid("hmux-test-ab12cd34"), None);
        assert_eq!(test_server_pid("hmux"), None);
        assert_eq!(test_server_pid("hmux-dev"), None);
    }

    #[test]
    fn an_unreaped_process_is_gone() {
        let name = |s| proc_stat_name(s).unwrap();
        assert_eq!(name("7 (tmux: server) S 1 7"), "tmux: server");
        assert_eq!(name("7 (tmux: server) Z 1 7"), "");
        assert_eq!(name("7 (odd ) name) R 1"), "odd ) name");
    }

    #[test]
    fn only_a_tmux_process_counts_as_a_server() {
        assert!(!is_tmux_process(std::process::id()));
        assert!(process_exists(std::process::id()));
        assert!(!process_exists(4_000_000));
    }

    #[test]
    fn attach_forces_utf8_client() {
        let t = Tmux::with_bin(
            "hmux-test-utf8",
            "/tmp/x.conf".into(),
            "/usr/bin/tmux".into(),
        );
        let argv = t.attach_argv("s");
        assert_eq!(argv[5], "-u");
        assert_eq!(argv[6..], ["attach-session", "-t", "s"]);
    }

    #[test]
    fn restart_command_follows_agent_kind() {
        use crate::store::AgentKind;
        assert_eq!(
            restart_command(AgentKind::Claude, "/bin/zsh", Some("abc")),
            resume_command("/bin/zsh", Some("abc"))
        );
        let sh = restart_command(AgentKind::Shell, "/bin/zsh", Some("abc"));
        assert_eq!(sh, ["/bin/zsh", "-l"]);
        assert!(!sh.join(" ").contains("claude"));
    }

    #[test]
    fn hung_tmux_command_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("slow-tmux");
        hmux_test_util::write_executable(&bin, "#!/bin/sh\nexec sleep 5\n");
        let mut t = Tmux::with_bin("hmux-test-timeout", dir.path().join("conf"), bin);
        t.set_timeout(Duration::from_millis(200));
        let start = Instant::now();
        let e = t.kill_session_if_exists("x").unwrap_err();
        assert!(format!("{e:#}").contains("timed out"), "{e:#}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    fn sh(script: &str, timeout: Duration) -> anyhow::Result<Output> {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        output_with_timeout(c, timeout, "sh")
    }

    /// The command has ended, but what it started still has its pipes.
    #[test]
    fn output_held_open_by_a_grandchild_times_out() {
        // On a thread, so that waiting for ever fails here.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let start = Instant::now();
            let out = sh("sleep 30 & echo hi", Duration::from_secs(1));
            let _ = tx.send((out, start.elapsed()));
        });
        let (out, took) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("still waiting");
        let e = out.unwrap_err();
        assert!(format!("{e:#}").contains("timed out"), "{e:#}");
        assert!(took < Duration::from_millis(2500), "{took:?}");
    }

    /// The reads get a second of their own, however little time is left.
    #[test]
    fn output_that_ends_soon_after_the_command_is_whole() {
        let out = sh(
            "(sleep 0.5; echo late) & echo hi",
            Duration::from_millis(300),
        )
        .unwrap();
        assert_eq!(out.stdout, b"hi\nlate\n");
    }

    #[test]
    fn long_output_is_whole() {
        let script = "head -c 3000000 /dev/zero; head -c 1000000 /dev/zero >&2; exit 3";
        let out = sh(script, Duration::from_secs(10)).unwrap();
        assert_eq!((out.stdout.len(), out.stderr.len()), (3_000_000, 1_000_000));
        assert_eq!(out.status.code(), Some(3));
    }

    #[test]
    fn tmux_output_is_captured() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("fake-tmux");
        hmux_test_util::write_executable(&bin, "#!/bin/sh\necho 0 s1; echo 1 s2; echo 0 s3\n");
        let t = Tmux::with_bin("hmux-test-fake", dir.path().join("conf"), bin);
        assert_eq!(t.live_sessions().unwrap(), ["s1", "s3"]);
    }

    #[test]
    fn agent_command_appends_claude_args() {
        assert_eq!(
            agent_command_with("/bin/zsh", ""),
            agent_command("/bin/zsh")
        );
        assert_eq!(
            agent_command_with("/bin/zsh", "   "),
            agent_command("/bin/zsh")
        );
        let c = agent_command_with("/bin/zsh", "--dangerously-skip-permissions --model opus");
        assert_eq!(c[..4], agent_command("/bin/zsh")[..4]);
        assert_eq!(
            c.last().unwrap(),
            "exec claude --dangerously-skip-permissions --model opus"
        );
    }

    #[test]
    fn resume_command_puts_args_before_resume() {
        assert_eq!(
            resume_command_with("/bin/zsh", Some("abc-123"), "--verbose")
                .last()
                .unwrap(),
            "exec claude --verbose --resume abc-123"
        );
        assert_eq!(
            resume_command_with("/bin/zsh", None, "--verbose")
                .last()
                .unwrap(),
            "exec claude --verbose"
        );
        assert_eq!(
            resume_command_with("/bin/zsh", Some("x; rm"), "--verbose"),
            agent_command_with("/bin/zsh", "--verbose")
        );
        assert_eq!(
            resume_command_with("/bin/zsh", Some("abc"), ""),
            resume_command("/bin/zsh", Some("abc"))
        );
    }

    #[test]
    fn restart_command_with_ignores_args_for_shell_agents() {
        use crate::store::AgentKind;
        assert_eq!(
            restart_command_with(AgentKind::Claude, "/bin/zsh", Some("abc"), "--verbose"),
            resume_command_with("/bin/zsh", Some("abc"), "--verbose")
        );
        assert_eq!(
            restart_command_with(AgentKind::Shell, "/bin/zsh", None, "--verbose"),
            ["/bin/zsh", "-l"]
        );
    }

    #[test]
    fn resume_ids_are_validated() {
        assert!(valid_resume_id("4f1c2a9e-0b7d-4e5f-9a3b-1c2d3e4f5a6b"));
        assert!(valid_resume_id("abc123"));
        for bad in [
            "",
            "a b",
            "x;rm -rf ~",
            "$(id)",
            "a'b",
            "a\nb",
            "a_b",
            "../x",
        ] {
            assert!(!valid_resume_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn resume_command_resumes_valid_ids_only() {
        let plain = agent_command("/bin/zsh");
        assert_eq!(resume_command("/bin/zsh", None), plain);
        let r = resume_command("/bin/zsh", Some("abc-123"));
        assert_eq!(r[..4], plain[..4], "same login-shell semantics");
        assert_eq!(r.last().unwrap(), "exec claude --resume abc-123");
        assert_eq!(resume_command("/bin/zsh", Some("x; rm -rf ~")), plain);
    }

    #[test]
    fn foreign_terminal_vars() {
        for v in [
            "TERMINFO",
            "TERMINFO_DIRS",
            "GHOSTTY_RESOURCES_DIR",
            "GHOSTTY_BIN_DIR",
            "ITERM_SESSION_ID",
            "KITTY_WINDOW_ID",
            "WEZTERM_PANE",
            "ALACRITTY_SOCKET",
            "LC_TERMINAL",
            "LC_TERMINAL_VERSION",
            "VTE_VERSION",
            "TERM_SESSION_ID",
        ] {
            assert!(is_foreign_terminal_var(v), "{v}");
        }
        for v in [
            "TERM",
            "TERM_PROGRAM",
            "COLORTERM",
            "PATH",
            "LC_ALL",
            "HMUX_AGENT_ID",
            "GHOSTTY",
        ] {
            assert!(!is_foreign_terminal_var(v), "{v}");
        }
    }

    #[test]
    fn with_identity_wraps_command() {
        let cmd = agent_command("/bin/zsh");
        let extra = [
            "GHOSTTY_BIN_DIR".to_string(),
            "PATH".to_string(),
            "TERMINFO".to_string(),
        ];
        let argv = with_identity(&cmd, &extra).unwrap();
        assert_eq!(argv[0], "/usr/bin/env");
        // Original argv preserved verbatim at the end.
        assert_eq!(&argv[argv.len() - cmd.len()..], cmd.as_slice());
        let unset: Vec<&str> = argv
            .windows(2)
            .filter(|w| w[0] == "-u")
            .map(|w| w[1].as_str())
            .collect();
        for v in FOREIGN_VARS {
            assert_eq!(unset.iter().filter(|u| **u == v).count(), 1, "{v}");
        }
        assert!(unset.contains(&"GHOSTTY_BIN_DIR"));
        assert!(!unset.contains(&"PATH"), "only foreign names are unset");
        assert!(argv.contains(&"COLORTERM=truecolor".to_string()));
        assert!(argv.contains(&"TERM_PROGRAM=hmux".to_string()));
        assert!(argv.contains(&format!("TERM_PROGRAM_VERSION={}", crate::version())));
    }

    #[test]
    fn no_server_only_for_missing_or_stale_socket() {
        assert!(is_no_server(
            "no server running on /private/tmp/tmux-501/hmux"
        ));
        assert!(is_no_server(
            "error connecting to /private/tmp/tmux-501/hmux (No such file or directory)"
        ));
        assert!(is_no_server(
            "error connecting to /tmp/tmux-501/hmux (Connection refused)"
        ));
        assert!(!is_no_server(
            "error connecting to /tmp/tmux-501/hmux (Permission denied)"
        ));
        assert!(!is_no_server("can't find session: x"));
        // Linux tmux, connecting while the server shuts down after its last session.
        assert!(is_no_server("server exited unexpectedly"));
    }

    #[test]
    fn with_identity_rejects_assignment_like_command() {
        let argv = |c: &[&str]| c.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(with_identity(&argv(&["FOO=bar", "x"]), &[]).is_err());
        assert!(with_identity(&argv(&["/opt/a=b/sh"]), &[]).is_err());
        assert!(with_identity(&[], &[]).is_err());
        // '=' in later arguments is fine: env only parses leading assignments.
        assert!(with_identity(&argv(&["sh", "-c", "X=1 true"]), &[]).is_ok());
    }

    #[test]
    fn text_chunks_respect_size_and_char_boundaries() {
        assert_eq!(text_chunks("", 8).count(), 0);
        assert_eq!(text_chunks("abc", 8).collect::<Vec<_>>(), ["abc"]);
        let long = "x".repeat(20);
        let parts: Vec<&str> = text_chunks(&long, 8).collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), [8, 8, 4]);
        assert_eq!(parts.concat(), long);
        // 3-byte characters never split, whatever the limit.
        let uni = "€".repeat(10);
        for max in [1, 2, 3, 4, 5, 7] {
            let parts: Vec<&str> = text_chunks(&uni, max).collect();
            assert_eq!(parts.concat(), uni, "max {max}");
            assert!(
                parts.iter().all(|p| !p.is_empty() && p.len() <= max.max(3)),
                "max {max}: {parts:?}"
            );
        }
        let emoji = "a🚀b🚀🚀c";
        assert_eq!(text_chunks(emoji, 5).collect::<Vec<_>>().concat(), emoji);
    }

    #[test]
    fn parses_tmux_versions() {
        for v in [
            "tmux 3.5a\n",
            "tmux 3.2",
            "tmux next-3.6",
            "tmux 4.0",
            "tmux 3.10",
        ] {
            assert!(native_version(v), "{v}");
        }
        for v in ["tmux 3.1c", "tmux 2.9", "tmux master", "", "3"] {
            assert!(!native_version(v), "{v}");
        }
    }
}
