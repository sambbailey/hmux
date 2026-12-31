use hmux_core::tmux::{SessionSpec, Tmux};
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Guard {
    tmux: Tmux,
    dir: tempfile::TempDir,
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.tmux.kill_server();
    }
}

fn rand_hex() -> String {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).unwrap();
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn setup() -> Guard {
    let dir = tempfile::tempdir().unwrap();
    let conf = dir.path().join("hmux.tmux.conf");
    std::fs::write(&conf, include_str!("../assets/hmux.tmux.conf")).unwrap();
    hmux_core::tmux::sweep_dead_test_servers();
    let name = format!("hmux-test-it-{}-{}", std::process::id(), rand_hex());
    let tmux = Tmux::for_tests(&name, conf).unwrap();
    Guard { tmux, dir }
}

fn spec(name: &str, cmd: &[&str], env: Vec<(String, String)>) -> SessionSpec {
    SessionSpec {
        name: name.to_string(),
        cwd: PathBuf::from("/tmp"),
        env,
        command: cmd.iter().map(|s| s.to_string()).collect(),
    }
}

/// tmux did it, but its answer came too late.
#[test]
fn a_session_that_started_late_counts_as_started() {
    let g = setup();
    let bin = g.dir.path().join("tmux-late");
    let real = g.tmux.bin().display();
    let script = format!(
        "#!/bin/sh\nfor a in \"$@\"; do [ \"$a\" = new-session ] && {{ '{real}' \"$@\"; exec sleep 30; }}; done\nexec '{real}' \"$@\"\n"
    );
    hmux_test_util::write_executable(&bin, script);
    let conf = g.dir.path().join("hmux.tmux.conf");
    let mut late = Tmux::with_bin(g.tmux.socket_name(), conf, bin);
    late.set_timeout(Duration::from_secs(1));
    let pane = late
        .new_session(&spec("hmx-wtest-late", &["sleep", "30"], vec![]))
        .unwrap();
    assert_eq!(g.tmux.list_panes("hmx-wtest-late").unwrap()[0].id, pane);
}

#[test]
fn a_server_stays_up_empty_and_a_new_one_has_another_id() {
    let g = setup();
    assert_eq!(g.tmux.server_id().unwrap(), None);
    let s = spec("hmx-wtest-a1", &["sleep", "30"], vec![]);
    g.tmux.new_session(&s).unwrap();
    let first = g.tmux.server_id().unwrap().unwrap();
    assert!(hmux_core::tmux::is_tmux_process(first.pid));
    g.tmux.kill_session("hmx-wtest-a1").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(g.tmux.server_id().unwrap().as_ref(), Some(&first));
    g.tmux.kill_server().unwrap();
    assert_eq!(g.tmux.server_id().unwrap(), None);
    g.tmux.new_session(&s).unwrap();
    assert_ne!(g.tmux.server_id().unwrap().unwrap(), first);
}

#[test]
fn an_agent_cannot_kill_the_server_and_the_attempt_is_logged() {
    let dir = tempfile::tempdir().unwrap();
    // The real data dir has a space in it, and a home may have a quote.
    let data = dir.path().join("App Support o'x");
    let paths = hmux_core::paths::Paths::at(&data);
    paths.ensure().unwrap();
    // One server from hmux's config, one from before the guard existed.
    let old_conf = dir.path().join("old.conf");
    std::fs::write(&old_conf, "").unwrap();
    for (kind, conf) in [("new", paths.tmux_conf.clone()), ("old", old_conf)] {
        let _ = std::fs::remove_file(&paths.event_log);
        let name = format!("hmux-test-{kind}-{}-{}", std::process::id(), rand_hex());
        let g = Guard {
            tmux: Tmux::for_tests(&name, conf).unwrap(),
            dir: tempfile::tempdir().unwrap(),
        };
        let out = g.dir.path().join("out");
        g.tmux
            .new_session(&spec("hmx-keep", &["sleep", "60"], vec![]))
            .unwrap();
        g.tmux.guard(&paths.event_log).unwrap();
        let bin = g.tmux.bin().display().to_string();
        let cmd = format!(
            "{bin} kill-server >'{0}' 2>&1; echo rc=$? >>'{0}'; sleep 60",
            out.display()
        );
        g.tmux
            .new_session(&spec("hmx-w1-a1", &["/bin/sh", "-c", &cmd], vec![]))
            .unwrap();
        let read = || std::fs::read_to_string(&out).unwrap_or_default();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !read().contains("rc=") && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(
            read().contains("refused tmux kill-server"),
            "{kind}: {}",
            read()
        );
        assert!(read().contains("rc=1"), "{kind}: {}", read());
        assert!(g.tmux.has_session("hmx-keep").unwrap(), "{kind}");
        let log = std::fs::read_to_string(&paths.event_log).unwrap();
        assert!(
            log.contains("kill-server refused session=hmx-w1-a1"),
            "{kind}: {log}"
        );
    }
}

/// zsh clears from the top-left corner when it draws its prompt again after a
/// resize. tmux would keep each of those screens as history.
#[test]
fn a_redrawn_prompt_leaves_no_history() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let paths = hmux_core::paths::Paths::at(&data);
    paths.ensure().unwrap();
    // One server from hmux's config, one started by an older hmux.
    let old_conf = dir.path().join("old.conf");
    std::fs::write(&old_conf, "").unwrap();
    for (kind, conf) in [("new", paths.tmux_conf.clone()), ("old", old_conf)] {
        let name = format!(
            "hmux-test-clear-{kind}-{}-{}",
            std::process::id(),
            rand_hex()
        );
        let g = Guard {
            tmux: Tmux::for_tests(&name, conf).unwrap(),
            dir: tempfile::tempdir().unwrap(),
        };
        let script = "read x; printf 'prompt\\033[H\\033[JDONE'; sleep 60";
        g.tmux
            .new_session(&spec("hmx-w1-a1", &["/bin/sh", "-c", script], vec![]))
            .unwrap();
        if kind == "old" {
            g.tmux.guard(&paths.event_log).unwrap();
        }
        let raw = |args: &[&str]| g.tmux.raw(args).unwrap();
        raw(&["send-keys", "-t", "hmx-w1-a1", "Enter"]);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !raw(&["capture-pane", "-p", "-t", "hmx-w1-a1"]).contains("DONE")
            && std::time::Instant::now() < end
        {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(
            raw(&[
                "display-message",
                "-p",
                "-t",
                "hmx-w1-a1",
                "#{history_size}"
            ])
            .trim(),
            "0",
            "{kind}"
        );
    }
}

#[test]
fn a_session_key_is_that_of_one_session_only() {
    let g = setup();
    let new = |name| {
        let s = spec(name, &["sleep", "30"], vec![]);
        g.tmux.new_session(&s).unwrap();
        g.tmux.session_key(name).unwrap()
    };
    assert!(g.tmux.session_key("hmx-wtest-k").is_err(), "no server");
    let other = new("hmx-wtest-other");
    let first = new("hmx-wtest-k");
    assert_ne!(first, other);
    assert_eq!(g.tmux.session_key("hmx-wtest-k").unwrap(), first);
    g.tmux.kill_session("hmx-wtest-k").unwrap();
    assert!(g.tmux.session_key("hmx-wtest-k").is_err(), "no session");
    // Within the same second, most likely.
    assert_ne!(new("hmx-wtest-k"), first);
    // And in a new server, where the ids start again.
    g.tmux.kill_server().unwrap();
    assert_ne!(new("hmx-wtest-other"), other);
}

#[test]
fn create_list_kill() {
    let g = setup();
    g.tmux
        .new_session(&spec("hmx-wtest-a1", &["sleep", "30"], vec![]))
        .unwrap();
    assert!(g.tmux.has_session("hmx-wtest-a1").unwrap());
    assert!(g
        .tmux
        .list_sessions()
        .unwrap()
        .contains(&"hmx-wtest-a1".to_string()));
    g.tmux.kill_session("hmx-wtest-a1").unwrap();
    // The server is empty now, and every query answers as with no server.
    assert!(!g.tmux.has_session("hmx-wtest-a1").unwrap());
    assert!(!g.tmux.kill_session_if_exists("hmx-wtest-a1").unwrap());
    assert!(g.tmux.live_sessions().unwrap().is_empty());
    assert!(g.tmux.list_panes("hmx-wtest-a1").unwrap().is_empty());
}

#[test]
fn new_session_returns_the_first_pane_id() {
    let g = setup();
    let pane = g
        .tmux
        .new_session(&spec("hmx-wtest-pane", &["sleep", "30"], vec![]))
        .unwrap();
    assert!(
        pane.starts_with('%') && pane[1..].chars().all(|c| c.is_ascii_digit()),
        "{pane:?}"
    );
}

#[test]
fn list_panes_sees_split_panes_and_empty_for_missing() {
    let g = setup();
    let first = g
        .tmux
        .new_session(&spec("hmx-wtest-lp", &["sleep", "30"], vec![]))
        .unwrap();
    g.tmux
        .raw(&["split-window", "-d", "-t", "=hmx-wtest-lp:", "sleep", "30"])
        .unwrap();
    let panes = g.tmux.list_panes("hmx-wtest-lp").unwrap();
    assert_eq!(panes.len(), 2, "{panes:?}");
    assert!(
        panes
            .iter()
            .all(|p| p.id.starts_with('%') && !p.dead && !p.zoomed),
        "{panes:?}"
    );
    assert!(panes.iter().any(|p| p.id == first));
    assert!(panes.iter().all(|p| p.pid > 1), "pane pids: {panes:?}");
    assert!(g.tmux.list_panes("hmx-wtest-nope").unwrap().is_empty());
}

fn active_and_zoomed(g: &Guard, session: &str) -> (String, bool) {
    let out = g
        .tmux
        .raw(&[
            "display-message",
            "-p",
            "-t",
            &format!("={session}:"),
            "#{pane_id} #{window_zoomed_flag}",
        ])
        .unwrap();
    let (id, z) = out.split_once(' ').unwrap();
    (id.to_string(), z == "1")
}

#[test]
fn focus_pane_zooms_a_teammate_then_returns_to_the_lead_unzoomed() {
    let g = setup();
    let lead = g
        .tmux
        .new_session(&spec("hmx-wtest-fp", &["sleep", "30"], vec![]))
        .unwrap();
    g.tmux
        .raw(&["split-window", "-d", "-t", "=hmx-wtest-fp:", "sleep", "30"])
        .unwrap();
    let other = g
        .tmux
        .list_panes("hmx-wtest-fp")
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .find(|id| *id != lead)
        .unwrap();
    g.tmux.focus_pane("hmx-wtest-fp", &other, true).unwrap();
    assert_eq!(active_and_zoomed(&g, "hmx-wtest-fp"), (other.clone(), true));
    // Zoomed on one pane, jump to another zoomed pane, then back unzoomed.
    g.tmux.focus_pane("hmx-wtest-fp", &lead, true).unwrap();
    assert_eq!(active_and_zoomed(&g, "hmx-wtest-fp"), (lead.clone(), true));
    g.tmux.focus_pane("hmx-wtest-fp", &lead, false).unwrap();
    assert_eq!(active_and_zoomed(&g, "hmx-wtest-fp"), (lead, false));
    g.tmux.focus_pane("hmx-wtest-fp", &other, false).unwrap();
    assert_eq!(active_and_zoomed(&g, "hmx-wtest-fp"), (other, false));
}

#[test]
fn focus_pane_rejects_unknown_and_malformed_ids() {
    let g = setup();
    g.tmux
        .new_session(&spec("hmx-wtest-fq", &["sleep", "30"], vec![]))
        .unwrap();
    assert!(g.tmux.focus_pane("hmx-wtest-fq", "%999", true).is_err());
    assert!(g
        .tmux
        .focus_pane("hmx-wtest-fq", "%1;kill-server", true)
        .is_err());
    assert!(g.tmux.focus_pane("hmx-wtest-fq", "-t", true).is_err());
    assert!(
        g.tmux.has_session("hmx-wtest-fq").unwrap(),
        "server untouched"
    );
}

#[test]
fn send_literal_pane_types_into_that_pane_only_and_rejects_bad_ids() {
    let g = setup();
    let lead = g
        .tmux
        .new_session(&spec("hmx-wtest-sp", &["cat"], vec![]))
        .unwrap();
    g.tmux
        .raw(&["split-window", "-d", "-t", "=hmx-wtest-sp:", "cat"])
        .unwrap();
    let other = g
        .tmux
        .list_panes("hmx-wtest-sp")
        .unwrap()
        .into_iter()
        .map(|p| p.id)
        .find(|id| *id != lead)
        .unwrap();
    g.tmux.send_literal_pane(&lead, "typed-in-lead").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let lead_text = g.tmux.raw(&["capture-pane", "-p", "-t", &lead]).unwrap();
    let other_text = g.tmux.raw(&["capture-pane", "-p", "-t", &other]).unwrap();
    assert!(lead_text.contains("typed-in-lead"), "{lead_text}");
    assert!(!other_text.contains("typed-in-lead"));
    assert!(g.tmux.send_literal_pane("%1;kill-server", "x").is_err());
    assert!(g.tmux.send_literal_pane("-t", "x").is_err());
    assert!(g.tmux.has_session("hmx-wtest-sp").unwrap());
}

#[test]
fn kill_session_if_exists_ignores_missing() {
    let g = setup();
    // No server yet.
    assert!(!g.tmux.kill_session_if_exists("hmx-wtest-k1").unwrap());
    g.tmux
        .new_session(&spec("hmx-wtest-k1", &["sleep", "30"], vec![]))
        .unwrap();
    g.tmux
        .new_session(&spec("hmx-wtest-k2", &["sleep", "30"], vec![]))
        .unwrap();
    // Server up, wrong name.
    assert!(!g.tmux.kill_session_if_exists("hmx-wtest-nope").unwrap());
    assert!(g.tmux.kill_session_if_exists("hmx-wtest-k1").unwrap());
    assert!(!g.tmux.has_session("hmx-wtest-k1").unwrap());
    assert!(!g.tmux.kill_session_if_exists("hmx-wtest-k1").unwrap());
}

#[test]
fn env_is_injected() {
    let g = setup();
    let out = g.dir.path().join("out");
    let cmd = format!("echo $HMUX_AGENT_ID > {}; sleep 5", out.display());
    g.tmux
        .new_session(&spec(
            "hmx-wtest-env",
            &["sh", "-c", &cmd],
            vec![("HMUX_AGENT_ID".into(), "a123456".into())],
        ))
        .unwrap();
    let start = Instant::now();
    loop {
        if std::fs::read_to_string(&out)
            .map(|s| s.contains("a123456"))
            .unwrap_or(false)
        {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2), "env not injected");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn list_empty_without_server() {
    let g = setup();
    assert_eq!(g.tmux.list_sessions().unwrap(), Vec::<String>::new());
    assert!(!g.tmux.has_session("nope").unwrap());
}

#[test]
fn remain_on_exit_keeps_session() {
    let g = setup();
    g.tmux
        .new_session(&spec("hmx-wtest-roe", &["true"], vec![]))
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(g.tmux.has_session("hmx-wtest-roe").unwrap());
}

#[test]
fn agent_shell_sources_interactive_rc() {
    // claude often lives in a dir added only by ~/.zshrc (~/.local/bin).
    if !std::path::Path::new("/bin/zsh").is_file() {
        return;
    }
    let g = setup();
    let zdot = g.dir.path().join("zdot");
    let bin = g.dir.path().join("rcbin");
    quiet_zdotdir(&zdot);
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("qa-claude");
    hmux_test_util::write_executable(&fake, "#!/bin/sh\nexit 0\n");
    std::fs::write(
        zdot.join(".zshrc"),
        format!("export PATH=\"{}:$PATH\"\n", bin.display()),
    )
    .unwrap();
    let out = g.dir.path().join("probe");
    let mut cmd = hmux_core::tmux::agent_command("/bin/zsh");
    *cmd.last_mut().unwrap() = format!("command -v qa-claude > {}; sleep 5", out.display());
    let s = SessionSpec {
        name: "hmx-wtest-rc".into(),
        cwd: PathBuf::from("/tmp"),
        env: vec![
            ("ZDOTDIR".into(), zdot.to_string_lossy().into_owned()),
            ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
        ],
        command: cmd,
    };
    g.tmux.new_session(&s).unwrap();
    let start = Instant::now();
    loop {
        let got = std::fs::read_to_string(&out).unwrap_or_default();
        if got.contains("qa-claude") {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "qa-claude not found in agent shell: {got:?}\n{}",
            pane_dump(&g, "hmx-wtest-rc")
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Startup files for a throwaway `ZDOTDIR`. Debian/Ubuntu's zsh prompts on a
/// tty (blocking the test) when the dir has no startup files
/// (zsh-newuser-install) or when its global `compinit` finds an insecure
/// directory, so write a `.zshenv` that skips the latter and counts as the former.
fn quiet_zdotdir(zdot: &std::path::Path) {
    std::fs::create_dir_all(zdot).unwrap();
    std::fs::write(zdot.join(".zshenv"), "skip_global_compinit=1\n").unwrap();
}

/// What a session's pane shows and whether it is still alive, for failure messages.
fn pane_dump(g: &Guard, session: &str) -> String {
    let state = g
        .tmux
        .raw(&[
            "display-message",
            "-p",
            "-t",
            session,
            "dead=#{pane_dead} status=#{pane_dead_status} cmd=#{pane_current_command}",
        ])
        .unwrap_or_else(|e| format!("display-message failed: {e}"));
    let text = g
        .tmux
        .capture_pane(session, 50)
        .unwrap_or_else(|e| format!("capture failed: {e}"));
    format!("pane: {state}\n--- pane text ---\n{text}")
}

/// Run a raw tmux command against the guard's private socket.
fn raw_tmux(g: &Guard, args: &[&str]) -> std::process::Output {
    // attach_argv = [bin, -L, socket, -f, conf, attach-session, -t, name]
    let argv = g.tmux.attach_argv("unused");
    std::process::Command::new(&argv[0])
        .args(&argv[1..5])
        .args(args)
        .env_remove("TMUX")
        .output()
        .unwrap()
}

fn wait_file(path: &std::path::Path, needle: &str) -> String {
    let start = Instant::now();
    loop {
        let got = std::fs::read_to_string(path).unwrap_or_default();
        if got.contains(needle) {
            return got;
        }
        // Generous: a login+interactive zsh is slow to start on a loaded CI box.
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{needle:?} never written: {got:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The server's global env comes from whatever started it (e.g. a Ghostty
/// shell); sessions must still present hmux's terminal identity.
#[test]
fn sessions_get_hmux_terminal_identity() {
    let g = setup();
    // Start the server, then pollute its global env like a Ghostty-launched one.
    g.tmux
        .new_session(&spec("hmx-wtest-keep", &["sleep", "30"], vec![]))
        .unwrap();
    let pollute = || {
        for (k, v) in [
            ("TERM_PROGRAM", "ghostty"),
            ("TERM_PROGRAM_VERSION", "1.2.3"),
            ("TERMINFO", "/x"),
            ("GHOSTTY_RESOURCES_DIR", "/y"),
            ("ITERM_SESSION_ID", "w0"),
            ("LC_TERMINAL", "iTerm2"),
            ("COLORTERM", "nope"),
        ] {
            let out = raw_tmux(&g, &["set-environment", "-g", k, v]);
            assert!(out.status.success(), "{out:?}");
        }
    };
    // The scrub reports exactly the foreign names it removed.
    pollute();
    let mut leaked = g.tmux.scrub_global_env().unwrap();
    leaked.sort();
    assert_eq!(
        leaked,
        [
            "GHOSTTY_RESOURCES_DIR",
            "ITERM_SESSION_ID",
            "LC_TERMINAL",
            "TERMINFO"
        ]
    );
    pollute();
    let out = g.dir.path().join("env");
    let marker = "HMUX_ENV_DUMP_DONE";
    let cmd = format!("env > {0}; echo {marker} >> {0}; sleep 5", out.display());
    g.tmux
        .new_session(&spec("hmx-wtest-ident", &["sh", "-c", &cmd], vec![]))
        .unwrap();
    let env = wait_file(&out, marker);
    let lines: Vec<&str> = env.lines().collect();
    assert!(lines.contains(&"TERM_PROGRAM=hmux"), "{env}");
    assert!(lines.contains(&"COLORTERM=truecolor"), "{env}");
    // Claude Code caps itself at 256 colours when TMUX is set unless this is.
    assert!(lines.contains(&"CLAUDE_CODE_TMUX_TRUECOLOR=1"), "{env}");
    let version = format!("TERM_PROGRAM_VERSION={}", hmux_core::version());
    assert!(lines.contains(&version.as_str()), "{env}");
    assert!(lines.contains(&"TERM=tmux-256color"), "{env}");
    for bad in ["TERMINFO=", "GHOSTTY_", "ITERM_", "LC_TERMINAL="] {
        assert!(
            !lines.iter().any(|l| l.starts_with(bad)),
            "{bad} leaked: {env}"
        );
    }

    // The server's global env is scrubbed too (new windows, run-shell, ...).
    let global = String::from_utf8(raw_tmux(&g, &["show-environment", "-g"]).stdout).unwrap();
    for bad in [
        "TERMINFO=",
        "GHOSTTY_",
        "ITERM_",
        "LC_TERMINAL=",
        "TERM_PROGRAM=ghostty",
    ] {
        assert!(
            !global.lines().any(|l| l.starts_with(bad)),
            "{bad} in global env: {global}"
        );
    }
    assert!(global.lines().any(|l| l == "TERM_PROGRAM=hmux"), "{global}");
}

/// The agent's login shell still works through the identity wrapper.
#[test]
fn agent_command_runs_with_identity() {
    if !std::path::Path::new("/bin/zsh").is_file() {
        return;
    }
    let g = setup();
    let out = g.dir.path().join("probe");
    let zdot = g.dir.path().join("zdot");
    quiet_zdotdir(&zdot);
    let mut cmd = hmux_core::tmux::agent_command("/bin/zsh");
    *cmd.last_mut().unwrap() = format!(
        "echo \"tp=$TERM_PROGRAM ct=$COLORTERM id=$HMUX_AGENT_ID\" > {}; sleep 5",
        out.display()
    );
    let s = SessionSpec {
        name: "hmx-wtest-agid".into(),
        cwd: PathBuf::from("/tmp"),
        env: vec![
            ("ZDOTDIR".into(), zdot.to_string_lossy().into_owned()),
            ("HMUX_AGENT_ID".into(), "a42".into()),
        ],
        command: cmd,
    };
    g.tmux.new_session(&s).unwrap();
    let start = Instant::now();
    let got = loop {
        let got = std::fs::read_to_string(&out).unwrap_or_default();
        if got.contains("tp=") {
            break got;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "\"tp=\" never written: {got:?}\n{}",
            pane_dump(&g, "hmx-wtest-agid")
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(got.trim(), "tp=hmux ct=truecolor id=a42");
}

/// `-e PATH=...` reaches the session command through the env wrapper.
/// (Probed with plain sh: a zsh login shell rebuilds PATH via path_helper.)
#[test]
fn injected_path_survives_identity_wrapper() {
    let g = setup();
    let out = g.dir.path().join("path");
    let cmd = format!("echo \"path=$PATH\" > {}; sleep 5", out.display());
    let path = "/hmux/probe/bin:/usr/bin:/bin";
    g.tmux
        .new_session(&spec(
            "hmx-wtest-path",
            &["/bin/sh", "-c", &cmd],
            vec![("PATH".into(), path.into())],
        ))
        .unwrap();
    let got = wait_file(&out, "path=");
    assert_eq!(got.trim(), format!("path={path}"));
}

/// The env wrapper alone (no tmux, no global scrub) strips foreign vars,
/// including extra names passed in, and sets hmux's identity.
#[test]
fn identity_wrapper_alone_strips_foreign_env() {
    let cmd: Vec<String> = ["sh", "-c", "env"].iter().map(|s| s.to_string()).collect();
    let argv = hmux_core::tmux::with_identity(&cmd, &["GHOSTTY_X".to_string()]).unwrap();
    let out = std::process::Command::new(&argv[0])
        .args(&argv[1..])
        .env("GHOSTTY_X", "1")
        .env("TERMINFO", "/x")
        .env("LC_TERMINAL", "iTerm2")
        .env("TERM_PROGRAM", "ghostty")
        .env("COLORTERM", "nope")
        .env("KEEP_ME", "yes")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let env = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = env.lines().collect();
    for bad in ["GHOSTTY_X=", "TERMINFO=", "LC_TERMINAL="] {
        assert!(
            !lines.iter().any(|l| l.starts_with(bad)),
            "{bad} leaked: {env}"
        );
    }
    assert!(lines.contains(&"TERM_PROGRAM=hmux"), "{env}");
    assert!(lines.contains(&"COLORTERM=truecolor"), "{env}");
    assert!(lines.contains(&"KEEP_ME=yes"), "{env}");
}

#[test]
fn new_session_rejects_missing_cwd() {
    let g = setup();
    let mut s = spec("hmx-wtest-nocwd", &["pwd"], vec![]);
    s.cwd = g.dir.path().join("gone");
    let err = g.tmux.new_session(&s).unwrap_err();
    assert!(err.to_string().contains("does not exist"), "{err}");
    assert!(!g.tmux.has_session("hmx-wtest-nocwd").unwrap());
}

#[test]
fn live_sessions_excludes_dead_panes() {
    let g = setup();
    g.tmux
        .new_session(&spec("hmx-wtest-dead", &["sh", "-c", "exit 127"], vec![]))
        .unwrap();
    g.tmux
        .new_session(&spec("hmx-wtest-live", &["sleep", "30"], vec![]))
        .unwrap();
    std::thread::sleep(Duration::from_millis(800));
    // Still listed (remain-on-exit keeps the pane visible)...
    assert!(g.tmux.has_session("hmx-wtest-dead").unwrap());
    // ...but not live.
    let live = g.tmux.live_sessions().unwrap();
    assert!(live.contains(&"hmx-wtest-live".to_string()), "{live:?}");
    assert!(!live.contains(&"hmx-wtest-dead".to_string()), "{live:?}");
}

#[test]
fn live_sessions_empty_without_server() {
    let g = setup();
    assert_eq!(g.tmux.live_sessions().unwrap(), Vec::<String>::new());
}

#[test]
fn tmux_bin_resolves_without_path() {
    let old = std::env::var_os("PATH");
    std::env::set_var("PATH", "/usr/bin:/bin");
    let r = Tmux::new("hmux-test-path", PathBuf::from("/nonexistent.conf"));
    match old {
        Some(p) => std::env::set_var("PATH", p),
        None => std::env::remove_var("PATH"),
    }
    assert!(r.is_ok(), "{:?}", r.err());
}

#[test]
fn uses_private_socket() {
    let g = setup();
    let name = "hmx-wtest-private";
    g.tmux
        .new_session(&spec(name, &["sleep", "30"], vec![]))
        .unwrap();
    // Plain invocation = the user's default tmux server.
    let out = std::process::Command::new("tmux")
        .arg("list-sessions")
        .env_remove("TMUX")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        !text.contains(name),
        "session leaked to default socket: {text}"
    );
}

// ---- Task 8: PTY bridge ----

mod pty_bridge {
    use super::*;
    use hmux_core::pty;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    type Buf = Arc<Mutex<Vec<u8>>>;

    fn attach(
        g: &Guard,
        name: &str,
        cols: u16,
        rows: u16,
    ) -> (pty::PtySession, Buf, Arc<AtomicBool>) {
        let buf: Buf = Arc::new(Mutex::new(Vec::new()));
        let exited = Arc::new(AtomicBool::new(false));
        let (b, e) = (buf.clone(), exited.clone());
        let s = pty::spawn(
            &g.tmux.attach_argv(name),
            &[],
            cols,
            rows,
            move |d| b.lock().unwrap().extend_from_slice(d),
            move || e.store(true, Ordering::SeqCst),
        )
        .unwrap();
        (s, buf, exited)
    }

    fn wait_for(buf: &Buf, needle: &str, secs: u64) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            if String::from_utf8_lossy(&buf.lock().unwrap()).contains(needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    #[test]
    fn attach_streams_output() {
        let g = setup();
        g.tmux
            .new_session(&spec(
                "hmx-wpty-a1",
                &["sh", "-c", "echo HELLO_HMUX; sleep 30"],
                vec![],
            ))
            .unwrap();
        let (_s, buf, _) = attach(&g, "hmx-wpty-a1", 80, 24);
        assert!(wait_for(&buf, "HELLO_HMUX", 2));
    }

    #[test]
    fn write_reaches_session() {
        let g = setup();
        g.tmux
            .new_session(&spec("hmx-wpty-a2", &["cat"], vec![]))
            .unwrap();
        let (s, buf, _) = attach(&g, "hmx-wpty-a2", 80, 24);
        std::thread::sleep(Duration::from_millis(300));
        s.write(b"ping\r").unwrap();
        assert!(wait_for(&buf, "ping", 2));
    }

    #[test]
    fn close_keeps_session_alive() {
        let g = setup();
        g.tmux
            .new_session(&spec("hmx-wpty-a3", &["sleep", "30"], vec![]))
            .unwrap();
        let (s, _, _) = attach(&g, "hmx-wpty-a3", 80, 24);
        std::thread::sleep(Duration::from_millis(300));
        s.close();
        std::thread::sleep(Duration::from_millis(300));
        assert!(g.tmux.has_session("hmx-wpty-a3").unwrap());
    }

    /// Closing (or dropping) the attach must not type anything into the
    /// session: portable-pty's writer sends "\n" + EOF on drop, which tmux
    /// forwarded to the agent — a stray newline in Claude's prompt per
    /// reopen, and a Ctrl-D (two of them exit Claude).
    fn detach_writes_nothing(name: &str, drop_instead_of_close: bool) {
        let g = setup();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("in.bin");
        let cmd = format!("stty raw -echo; exec cat > '{}'", out.display());
        g.tmux
            .new_session(&spec(name, &["sh", "-c", &cmd], vec![]))
            .unwrap();
        let (s, _, _) = attach(&g, name, 80, 24);
        std::thread::sleep(Duration::from_millis(500));
        if drop_instead_of_close {
            drop(s);
        } else {
            s.close();
        }
        std::thread::sleep(Duration::from_millis(800));
        let got = std::fs::read(&out).unwrap_or_default();
        assert!(
            !got.contains(&b'\n') && !got.contains(&0x04),
            "detach typed into the session: {got:?}"
        );
    }

    #[test]
    fn close_types_nothing_into_session() {
        detach_writes_nothing("hmx-wpty-q1", false);
    }

    #[test]
    fn drop_types_nothing_into_session() {
        detach_writes_nothing("hmx-wpty-q2", true);
    }

    #[test]
    fn reattach_repaints() {
        let g = setup();
        g.tmux
            .new_session(&spec(
                "hmx-wpty-a4",
                &["sh", "-c", "echo HELLO_HMUX; sleep 30"],
                vec![],
            ))
            .unwrap();
        let (s, buf, _) = attach(&g, "hmx-wpty-a4", 80, 24);
        assert!(wait_for(&buf, "HELLO_HMUX", 2));
        s.close();
        let (_s2, buf2, _) = attach(&g, "hmx-wpty-a4", 80, 24);
        assert!(wait_for(&buf2, "HELLO_HMUX", 2));
    }

    #[test]
    fn pty_on_exit_fires_when_session_killed() {
        let g = setup();
        g.tmux
            .new_session(&spec("hmx-wpty-a5", &["sleep", "30"], vec![]))
            .unwrap();
        let (_s, _, exited) = attach(&g, "hmx-wpty-a5", 80, 24);
        std::thread::sleep(Duration::from_millis(300));
        g.tmux.kill_session("hmx-wpty-a5").unwrap();
        let start = Instant::now();
        while !exited.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(exited.load(Ordering::SeqCst));
    }

    #[test]
    fn resize_ok() {
        let g = setup();
        g.tmux
            .new_session(&spec("hmx-wpty-a6", &["sleep", "30"], vec![]))
            .unwrap();
        let (s, _, _) = attach(&g, "hmx-wpty-a6", 80, 24);
        std::thread::sleep(Duration::from_millis(300));
        s.resize(120, 40).unwrap();
        // attach argv prefix is [bin, -L, sock, -f, conf].
        let argv = g.tmux.attach_argv("hmx-wpty-a6");
        let start = Instant::now();
        loop {
            let out = std::process::Command::new(&argv[0])
                .args(&argv[1..5])
                .args(["display", "-p", "-t", "hmx-wpty-a6", "#{window_width}"])
                .output()
                .unwrap();
            if String::from_utf8_lossy(&out.stdout).trim() == "120" {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(1),
                "width never became 120"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn wait_capture(g: &Guard, session: &str, needle: &str) -> String {
    let start = Instant::now();
    loop {
        let got = g.tmux.capture_pane(session, 50).unwrap_or_default();
        if got.contains(needle) {
            return got;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "{needle:?} not in {got:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn capture_returns_recent_output() {
    let g = setup();
    g.tmux
        .new_session(&spec(
            "hmx-wtest-cap",
            &["sh", "-c", "echo hello; sleep 30"],
            vec![],
        ))
        .unwrap();
    let got = wait_capture(&g, "hmx-wtest-cap", "hello");
    assert!(
        !got.ends_with('\n'),
        "trailing blank lines trimmed: {got:?}"
    );
}

#[test]
fn send_literal_is_not_key_names() {
    let g = setup();
    g.tmux
        .new_session(&spec("hmx-wtest-lit", &["cat"], vec![]))
        .unwrap();
    g.tmux.send_literal("hmx-wtest-lit", "Enter").unwrap();
    g.tmux.send_enter("hmx-wtest-lit").unwrap();
    // Typed (tty echo) first, then echoed again by `cat` once Enter is read.
    let start = Instant::now();
    loop {
        let got = wait_capture(&g, "hmx-wtest-lit", "Enter");
        if got.matches("Enter").count() == 2 {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "never echoed by cat: {got:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn send_leading_dash_is_literal() {
    let g = setup();
    g.tmux
        .new_session(&spec("hmx-wtest-dash", &["cat"], vec![]))
        .unwrap();
    g.tmux.send_literal("hmx-wtest-dash", "-n").unwrap();
    wait_capture(&g, "hmx-wtest-dash", "-n");
}

#[test]
fn capture_unknown_session_errors() {
    let g = setup();
    assert!(g.tmux.capture_pane("nope", 10).is_err());
    assert!(g.tmux.send_literal("nope", "x").is_err());
}

#[test]
fn capture_returns_exactly_the_last_n_lines() {
    let g = setup();
    g.tmux
        .new_session(&spec(
            "hmx-wtest-tail",
            &["sh", "-c", "seq 1 300; sleep 30"],
            vec![],
        ))
        .unwrap();
    wait_capture(&g, "hmx-wtest-tail", "300");
    let one = g.tmux.capture_pane("hmx-wtest-tail", 1).unwrap();
    assert_eq!(one, "300", "the last line only, not the visible screen");
    let five = g.tmux.capture_pane("hmx-wtest-tail", 5).unwrap();
    assert_eq!(
        five.lines().collect::<Vec<_>>(),
        ["296", "297", "298", "299", "300"]
    );
    let many = g.tmux.capture_pane("hmx-wtest-tail", 250).unwrap();
    assert_eq!(many.lines().count(), 250, "more than one screen of history");
    assert_eq!(many.lines().next(), Some("51"));
    assert_eq!(
        g.tmux.capture_pane("hmx-wtest-tail", 0).unwrap(),
        "",
        "tail 0 is nothing"
    );
    let all = g.tmux.capture_pane("hmx-wtest-tail", 100_000).unwrap();
    assert_eq!(
        all.lines().count(),
        300,
        "asking for more than exists returns what exists"
    );
}

#[test]
fn send_literal_accepts_text_far_beyond_one_tmux_argument() {
    let g = setup();
    let out = g.dir.path().join("big.txt");
    // `head -c N` exits after exactly N bytes: no need to type Ctrl-D.
    let cmd = format!("head -c 200000 > {}; sleep 30", out.display());
    g.tmux
        .new_session(&spec("hmx-wtest-big", &["sh", "-c", &cmd], vec![]))
        .unwrap();
    // 200 000 bytes in 80-byte lines (stay under the tty's line limit).
    let line = format!("{}\n", "y".repeat(79));
    let text = line.repeat(2500);
    assert_eq!(text.len(), 200_000);
    g.tmux.send_literal("hmx-wtest-big", &text).unwrap();
    let start = Instant::now();
    loop {
        let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        if size == 200_000 {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "only {size} bytes arrived"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let got = std::fs::read_to_string(&out).unwrap();
    assert_eq!(got, text, "every byte, in order");
}

#[test]
fn kill_server_removes_its_socket_file() {
    let g = setup();
    assert_eq!(g.tmux.socket_path().unwrap(), None, "no server yet");
    g.tmux
        .new_session(&spec("hmx-wtest-sock", &["sleep", "30"], vec![]))
        .unwrap();
    let path = g.tmux.socket_path().unwrap().expect("server running");
    assert!(path.exists(), "{}", path.display());
    g.tmux.kill_server().unwrap();
    assert!(
        !path.exists(),
        "socket file left behind: {}",
        path.display()
    );
    g.tmux.kill_server().unwrap(); // idempotent
}

#[test]
fn kill_server_removes_the_stale_socket_left_when_the_server_exited_by_itself() {
    let g = setup();
    g.tmux
        .new_session(&spec("hmx-wtest-stale", &["sleep", "30"], vec![]))
        .unwrap();
    let path = g.tmux.socket_path().unwrap().expect("server running");
    // As a server from before hmux's config kept empty ones up.
    g.tmux
        .raw(&["set-option", "-s", "exit-empty", "on"])
        .unwrap();
    g.tmux.kill_session("hmx-wtest-stale").unwrap(); // last session: the server exits on its own
    let start = Instant::now();
    while g.tmux.socket_path().unwrap().is_some() {
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "server did not exit"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        path.exists(),
        "precondition: tmux leaves the socket file when it exits by itself"
    );
    g.tmux.kill_server().unwrap();
    assert!(!path.exists(), "stale socket file kept: {}", path.display());
}

/// The screen once `done` says so, or as it is after 30 s.
fn screen_when(
    g: &Guard,
    session: &str,
    done: impl Fn(&hmux_core::tmux::TermScreen) -> bool,
) -> hmux_core::tmux::TermScreen {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let s = g.tmux.screen(session, 0).unwrap();
        if done(&s) || Instant::now() > until {
            return s;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn text_arrives_exactly() {
    let g = setup();
    let s = "hmx-wtest-exact";
    g.tmux.new_session(&spec(s, &["cat"], vec![])).unwrap();
    let pane = g.tmux.list_panes(s).unwrap()[0].id.clone();
    for (i, text) in [
        r"find . -exec echo {} \;",
        "end;",
        "-n x",
        "é🙂",
        r#"$(x) "q" 'q'"#,
        ";",
    ]
    .iter()
    .enumerate()
    {
        if i % 2 == 0 {
            g.tmux.send_literal(s, text).unwrap();
        } else {
            g.tmux.send_literal_pane(&pane, text).unwrap();
        }
        g.tmux.send_enter(s).unwrap();
        // The terminal's echo, then what cat got.
        let got = screen_when(&g, s, |c| c.lines[2 * i + 1] == *text);
        assert_eq!(got.lines[2 * i..2 * i + 2], [*text, *text]);
    }
}

#[test]
fn what_was_typed_is_not_in_an_error() {
    let g = setup();
    let e = g
        .tmux
        .send_literal("hmx-wtest-none", "hunter2")
        .unwrap_err();
    assert!(!format!("{e:#}").contains("hunter2"), "{e:#}");
    let mut slow = Tmux::with_bin(
        "hmux-test-x",
        PathBuf::from("/dev/null"),
        "/bin/sleep".into(),
    );
    slow.set_timeout(Duration::ZERO);
    for e in [
        slow.send_literal("s", "hunter2").unwrap_err(),
        slow.send_literal_pane("%1", "hunter2").unwrap_err(),
    ] {
        let e = format!("{e:#}");
        assert!(!e.contains("hunter2") && !e.contains("68 75"), "{e}");
    }
}

#[test]
fn screen_reports_cursor_size_and_alternate() {
    let g = setup();
    let s = "hmx-wtest-scr";
    let sh = [
        "/bin/sh",
        "-c",
        "printf 'x '; read a; printf 'x ab'; read a; exec less /etc/services",
    ];
    g.tmux.new_session(&spec(s, &sh, vec![])).unwrap();
    let c = screen_when(&g, s, |c| c.cursor_x == 2);
    assert_eq!((c.cursor_x, c.cursor_y, c.cols, c.rows), (2, 0, 200, 50));
    assert_eq!(c.lines.len(), 50);
    assert!(c.tty.starts_with("/dev/") && !c.alternate && c.history.is_empty());
    g.tmux.send_enter(s).unwrap();
    let c = screen_when(&g, s, |c| c.cursor_x == 4);
    assert_eq!(
        (c.cursor_x, c.cursor_y, c.lines[1].as_str()),
        (4, 1, "x ab")
    );
    g.tmux.send_enter(s).unwrap();
    assert!(screen_when(&g, s, |c| c.alternate).alternate);
}

#[test]
fn screen_gives_history_apart_from_the_screen() {
    let g = setup();
    let s = "hmx-wtest-hist";
    let sh = ["/bin/sh", "-c", "seq 1 200; exec sleep 60"];
    g.tmux.new_session(&spec(s, &sh, vec![])).unwrap();
    screen_when(&g, s, |c| c.lines.iter().any(|l| l == "200"));
    let c = g.tmux.screen(s, 50).unwrap();
    assert_eq!((c.history.len(), c.lines.len()), (50, 50));
    let n = |l: &String| l.parse::<u32>().unwrap();
    assert_eq!(n(c.history.last().unwrap()) + 1, n(&c.lines[0]));
    assert!(g.tmux.screen("hmx-wtest-none", 0).is_err());
}

#[test]
fn keys_by_name() {
    let g = setup();
    let s = "hmx-wtest-keys";
    let sh = ["/bin/bash", "--norc", "--noprofile"];
    let env = vec![("PS1".to_string(), "> ".to_string())];
    g.tmux.new_session(&spec(s, &sh, env)).unwrap();
    let at_prompt = |n: u32| {
        move |c: &hmux_core::tmux::TermScreen| {
            c.cursor_y >= n
                && c.lines[c.cursor_y as usize]
                    .trim_end()
                    .ends_with(['>', '$'])
        }
    };
    screen_when(&g, s, at_prompt(0));
    g.tmux.send_literal(s, "sleep 60").unwrap();
    g.tmux.send_enter(s).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let asked = Instant::now();
    g.tmux.send_key(s, "C-c").unwrap();
    let c = screen_when(&g, s, at_prompt(1));
    assert!(at_prompt(1)(&c), "{:?}", c.lines);
    assert!(
        asked.elapsed() < Duration::from_secs(50),
        "the sleep ran out"
    );
    g.tmux.send_key(s, "Up").unwrap();
    let c = screen_when(&g, s, |c| {
        c.lines[c.cursor_y as usize].ends_with("sleep 60")
    });
    assert!(
        c.lines[c.cursor_y as usize].ends_with("sleep 60"),
        "{:?}",
        c.lines
    );
}
