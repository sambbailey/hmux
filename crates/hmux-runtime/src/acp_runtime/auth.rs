//! `claude auth status|login|logout`, run by hmux so the Claude tab can show
//! the account and switch it. hmux never handles credentials: it only runs
//! the user's own Claude Code and reads what it prints.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::launch::scrub_env;

/// Who Claude Code is logged in as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub logged_in: bool,
    pub email: Option<String>,
    pub org_name: Option<String>,
    /// Which organization: each has its own limits.
    #[serde(skip)]
    pub org_id: Option<String>,
    /// The subscription type (`pro`, `max`, `team`, ...).
    pub plan: Option<String>,
}

/// The fields of `claude auth status --json` hmux uses; the rest is ignored.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStatus {
    logged_in: bool,
    email: Option<String>,
    org_name: Option<String>,
    org_id: Option<String>,
    subscription_type: Option<String>,
}

/// Parse the output of `claude auth status --json`.
pub fn parse_status(json: &str) -> Result<AuthStatus, String> {
    let r: RawStatus =
        serde_json::from_str(json).map_err(|e| format!("couldn't read the login status: {e}"))?;
    Ok(AuthStatus {
        logged_in: r.logged_in,
        email: r.email,
        org_name: r.org_name,
        org_id: r.org_id,
        plan: r.subscription_type,
    })
}

/// The account identity hmux last saw: logged in, and as whom (email
/// and organization id).
pub type Who = (bool, Option<String>, Option<String>);

/// The identity of a status, as compared between observations.
pub fn who(s: &AuthStatus) -> Who {
    (s.logged_in, s.email.clone(), s.org_id.clone())
}

/// Whether the account differs from the last one seen. The first observation
/// (`None`) is never a change.
pub fn account_changed(prev: &Option<Who>, now: &AuthStatus) -> bool {
    prev.as_ref().is_some_and(|p| *p != who(now))
}

/// What differs from the last account seen, without naming anyone.
pub fn change(prev: &Option<Who>, now: &AuthStatus) -> &'static str {
    let Some((logged_in, email, _)) = prev else {
        return "a first login";
    };
    match (*logged_in, now.logged_in) {
        (true, false) => "a logout",
        (false, true) => "a login",
        _ if *email != now.email => "another account",
        _ => "another organization",
    }
}

/// What `claude auth login` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LoginOutcome {
    Done,
    /// Claude Code needs a real terminal to log in.
    NeedsTerminal,
}

/// How much of stderr an error keeps.
const STDERR_TAIL: usize = 500;

/// Read what a finished `claude auth login` means.
pub fn login_outcome(out: &Output) -> Result<LoginOutcome, String> {
    if out.status.success() {
        return Ok(LoginOutcome::Done);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let lower = stderr.to_lowercase();
    if ["tty", "raw mode", "interactive"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return Ok(LoginOutcome::NeedsTerminal);
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let text = [stderr.trim(), stdout.trim()]
        .into_iter()
        .find(|t| !t.is_empty());
    let Some(text) = text else {
        return Err(match out.status.code() {
            Some(c) => format!("login failed (exit {c})"),
            None => "login failed".into(),
        });
    };
    let chars: Vec<char> = text.chars().collect();
    Err(chars[chars.len().saturating_sub(STDERR_TAIL)..]
        .iter()
        .collect())
}

/// Holds a "login or logout is running" flag until dropped.
pub struct BusyGuard<'a>(&'a std::sync::atomic::AtomicBool);

impl<'a> BusyGuard<'a> {
    /// Take the flag, or fail if another login/logout holds it.
    pub fn acquire(flag: &'a std::sync::atomic::AtomicBool) -> Result<Self, String> {
        use std::sync::atomic::Ordering;
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| BusyGuard(flag))
            .map_err(|_| "A login is already in progress".to_string())
    }
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Run `claude` with `args`: no stdin, a scrubbed environment plus the login
/// `PATH`. Killed after `timeout` (error `"timed out"`).
pub fn run_auth(claude: &Path, args: &[&str], timeout: Duration) -> Result<Output, String> {
    let mut env = scrub_env(std::env::vars_os());
    env.retain(|(k, _)| k != "PATH");
    env.push(("PATH".into(), hmux_core::paths::login_path().into()));
    let mut child = Command::new(claude)
        .args(args)
        .env_clear()
        .envs(env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("couldn't run Claude Code: {e}"))?;
    let pgid = child.id() as libc::pid_t;
    let kill_group = |child: &mut std::process::Child| {
        // SAFETY: plain signal to the process group we created above.
        unsafe { libc::killpg(pgid, libc::SIGKILL) };
        let _ = child.kill();
        let _ = child.wait();
    };
    let drain = |mut r: Box<dyn Read + Send>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = r.read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
        rx
    };
    let out_rx = drain(Box::new(child.stdout.take().expect("piped")));
    let err_rx = drain(Box::new(child.stderr.take().expect("piped")));
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => {
                // The child is done; end anything it left running so the
                // pipes close.
                // SAFETY: plain signal to the process group we created.
                unsafe { libc::killpg(pgid, libc::SIGKILL) };
                break s;
            }
            None if start.elapsed() >= timeout => {
                kill_group(&mut child);
                return Err("timed out".into());
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    // Wait for the pipes only until the deadline.
    let left = |start: Instant| timeout.saturating_sub(start.elapsed());
    let stdout = out_rx.recv_timeout(left(start));
    let stderr = err_rx.recv_timeout(left(start));
    if stdout.is_err() || stderr.is_err() {
        kill_group(&mut child);
        return Err("timed out".into());
    }
    Ok(Output {
        status,
        stdout: stdout.unwrap_or_default(),
        stderr: stderr.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::path::PathBuf;

    fn st(logged_in: bool, email: Option<&str>) -> AuthStatus {
        AuthStatus {
            logged_in,
            email: email.map(String::from),
            org_name: None,
            org_id: None,
            plan: None,
        }
    }

    #[test]
    fn account_changed_cases() {
        let a = Some((true, Some("a@x.com".to_string()), None));
        assert_eq!(change(&a, &st(false, None)), "a logout");
        assert_eq!(change(&a, &st(true, Some("b@x.com"))), "another account");
        assert!(!account_changed(&None, &st(true, Some("a@x.com"))));
        assert!(!account_changed(&a, &st(true, Some("a@x.com"))));
        assert!(!account_changed(
            &a,
            &AuthStatus {
                org_name: Some("o".into()),
                org_id: None,
                plan: Some("max".into()),
                ..st(true, Some("a@x.com"))
            }
        ));
        assert!(account_changed(&a, &st(true, Some("b@x.com"))));
        assert!(account_changed(
            &a,
            &AuthStatus {
                org_id: Some("o2".into()),
                ..st(true, Some("a@x.com"))
            }
        ));
        assert!(account_changed(&a, &st(false, None)));
        assert!(account_changed(
            &Some((false, None, None)),
            &st(true, Some("a@x.com"))
        ));
    }

    fn fake_output(code: i32, stdout: &str, stderr: &str) -> Output {
        Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    fn script(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("claude");
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn parse_status_reads_account() {
        let s = parse_status(r#"{"loggedIn":true,"email":"a@b.c","orgName":"Acme","subscriptionType":"team","authMethod":"claude.ai"}"#).unwrap();
        assert_eq!(
            s,
            AuthStatus {
                logged_in: true,
                email: Some("a@b.c".into()),
                org_name: Some("Acme".into()),
                org_id: None,
                plan: Some("team".into())
            }
        );
    }
    #[test]
    fn parse_status_logged_out_has_no_account() {
        assert_eq!(
            parse_status(r#"{"loggedIn":false}"#).unwrap(),
            AuthStatus {
                logged_in: false,
                email: None,
                org_name: None,
                org_id: None,
                plan: None
            }
        );
    }
    #[test]
    fn parse_status_rejects_garbage() {
        assert!(parse_status("nope").is_err());
    }

    #[test]
    fn login_falls_back_when_no_tty() {
        let out = fake_output(
            1,
            "",
            "Error: Raw mode is not supported on the current process.stdin",
        );
        assert_eq!(login_outcome(&out).unwrap(), LoginOutcome::NeedsTerminal);
    }
    #[test]
    fn login_success_is_done() {
        assert_eq!(
            login_outcome(&fake_output(0, "Logged in", "")).unwrap(),
            LoginOutcome::Done
        );
    }
    #[test]
    fn login_failure_with_empty_stderr_uses_stdout_then_exit_code() {
        assert_eq!(
            login_outcome(&fake_output(1, "bad things\n", "  \n")).unwrap_err(),
            "bad things"
        );
        assert_eq!(
            login_outcome(&fake_output(3, "", "")).unwrap_err(),
            "login failed (exit 3)"
        );
    }
    #[test]
    fn busy_guard_allows_one_holder_and_releases_on_drop() {
        let flag = std::sync::atomic::AtomicBool::new(false);
        let g = BusyGuard::acquire(&flag).unwrap();
        assert_eq!(
            BusyGuard::acquire(&flag).err().unwrap(),
            "A login is already in progress"
        );
        drop(g);
        assert!(BusyGuard::acquire(&flag).is_ok());
    }
    #[test]
    fn login_other_failure_is_error() {
        assert!(login_outcome(&fake_output(1, "", "network down"))
            .unwrap_err()
            .contains("network down"));
    }

    #[test]
    fn auth_run_times_out() {
        let d = tempfile::tempdir().unwrap();
        let slow = script(d.path(), "#!/bin/sh\nsleep 5\n");
        let e = run_auth(&slow, &["auth", "login"], Duration::from_millis(200)).unwrap_err();
        assert_eq!(e, "timed out");
    }
    #[test]
    fn auth_run_does_not_leak_claude_env() {
        let d = tempfile::tempdir().unwrap();
        let env_dump = script(d.path(), "#!/bin/sh\nenv\n");
        std::env::set_var("CLAUDE_HMUX_LEAK_TEST", "leak");
        let out = run_auth(&env_dump, &[], Duration::from_secs(5)).unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("PATH="), "login PATH is set");
        assert!(!text.contains("CLAUDE_HMUX_LEAK_TEST"));
    }

    #[test]
    fn auth_run_returns_even_if_a_helper_holds_the_pipes() {
        let d = tempfile::tempdir().unwrap();
        let c = script(d.path(), "#!/bin/sh\nsleep 30 &\necho hello\nexit 0\n");
        let t = Instant::now();
        let out = run_auth(&c, &[], Duration::from_secs(10)).unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hello");
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "took {:?}",
            t.elapsed()
        );
    }
    #[test]
    fn auth_run_timeout_kills_grandchildren() {
        let d = tempfile::tempdir().unwrap();
        let pidfile = d.path().join("pid");
        let c = script(
            d.path(),
            &format!(
                "#!/bin/sh\nsleep 30 &\necho $! > {}\nsleep 30\n",
                pidfile.display()
            ),
        );
        assert_eq!(
            run_auth(&c, &[], Duration::from_millis(500)).unwrap_err(),
            "timed out"
        );
        let pid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        // SAFETY: signal 0 only checks the process exists.
        assert_ne!(
            unsafe { libc::kill(pid, 0) },
            0,
            "sleeper {pid} still alive"
        );
    }
}
