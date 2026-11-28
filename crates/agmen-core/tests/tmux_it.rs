use agmen_core::tmux::{SessionSpec, Tmux};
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
    let conf = dir.path().join("agmen.tmux.conf");
    std::fs::write(&conf, include_str!("../assets/agmen.tmux.conf")).unwrap();
    let tmux = Tmux::new(&format!("agmen-test-{}", rand_hex()), conf).unwrap();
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

#[test]
fn create_list_kill() {
    let g = setup();
    g.tmux.new_session(&spec("agm-wtest-a1", &["sleep", "30"], vec![])).unwrap();
    assert!(g.tmux.has_session("agm-wtest-a1").unwrap());
    assert!(g.tmux.list_sessions().unwrap().contains(&"agm-wtest-a1".to_string()));
    g.tmux.kill_session("agm-wtest-a1").unwrap();
    assert!(!g.tmux.has_session("agm-wtest-a1").unwrap());
}

#[test]
fn env_is_injected() {
    let g = setup();
    let out = g.dir.path().join("out");
    let cmd = format!("echo $AGMEN_AGENT_ID > {}; sleep 5", out.display());
    g.tmux
        .new_session(&spec(
            "agm-wtest-env",
            &["sh", "-c", &cmd],
            vec![("AGMEN_AGENT_ID".into(), "a123456".into())],
        ))
        .unwrap();
    let start = Instant::now();
    loop {
        if std::fs::read_to_string(&out).map(|s| s.contains("a123456")).unwrap_or(false) {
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
    g.tmux.new_session(&spec("agm-wtest-roe", &["true"], vec![])).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(g.tmux.has_session("agm-wtest-roe").unwrap());
}

#[test]
fn tmux_bin_resolves_without_path() {
    let old = std::env::var_os("PATH");
    std::env::set_var("PATH", "/usr/bin:/bin");
    let r = Tmux::new("agmen-test-path", PathBuf::from("/nonexistent.conf"));
    match old {
        Some(p) => std::env::set_var("PATH", p),
        None => std::env::remove_var("PATH"),
    }
    assert!(r.is_ok(), "{:?}", r.err());
}

#[test]
fn uses_private_socket() {
    let g = setup();
    let name = "agm-wtest-private";
    g.tmux.new_session(&spec(name, &["sleep", "30"], vec![])).unwrap();
    // Plain invocation = the user's default tmux server.
    let out = std::process::Command::new("tmux")
        .arg("list-sessions")
        .env_remove("TMUX")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains(name), "session leaked to default socket: {text}");
}
