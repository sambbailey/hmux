//! Two clones of one project, a "Mac" and a "devbox", in temp folders.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use hmux_core::paths::Paths;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use serde_json::{json, Value};

use super::*;
use crate::app_state::{AppState, CoreState};
use crate::notify::{Banner, Notifier};
use crate::tickets::db::Db;
use crate::tickets::engine::TicketEngine;
use crate::tickets::fake_host::FakeHost;

struct NoNotify;
impl Notifier for NoNotify {
    fn request_permission(&self) {}
    fn notify(&self, _b: Banner) {}
}

#[derive(Clone)]
pub(super) struct TestHost {
    state: Arc<AppState>,
    engine: TicketEngine,
    pub events: Arc<Mutex<Vec<(String, Value)>>>,
    poller: Arc<crate::usage_poller::Poller>,
    pub ws: String,
    _dir: Arc<tempfile::TempDir>,
}

impl Host for TestHost {
    fn emit(&self, event: &str, payload: Value) {
        self.events.lock().unwrap().push((event.into(), payload));
    }
    fn state(&self) -> &AppState {
        &self.state
    }
    fn ticket_engine(&self) -> Option<&TicketEngine> {
        Some(&self.engine)
    }
    fn poller(&self) -> &Arc<crate::usage_poller::Poller> {
        &self.poller
    }
    fn window_active(&self) -> Option<bool> {
        None
    }
}

/// A server whose one workspace is `project`, trusted or not.
pub(super) fn host_for(project: &Path, trusted: bool) -> TestHost {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let socket = format!(
        "hmux-test-link-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    );
    let tmux = Tmux::new(&socket, paths.tmux_conf.clone()).unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let (id, _) = store.add_workspace("tallycsv", project).unwrap();
    if trusted {
        store.trust_workspace(&id).unwrap();
    }
    let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
    let fake = Arc::new(FakeHost::new(
        Some(project.to_path_buf()),
        dir.path().join("worktrees"),
    ));
    TestHost {
        engine: TicketEngine::new(Db::open_in_memory().unwrap(), fake),
        poller: Arc::new(crate::usage_poller::Poller::new(core.clone())),
        state: Arc::new(AppState::new(core, tmux)),
        events: Arc::default(),
        ws: id.0,
        _dir: Arc::new(dir),
    }
}

pub(super) fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

pub(super) fn commit(dir: &Path, file: &str, text: &str) -> String {
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", &format!("{file}: {text}")]);
    git(dir, &["rev-parse", "HEAD"])
}

/// An `origin` and two clones of it, all on `master`.
pub(super) struct Twin {
    pub root: tempfile::TempDir,
    pub origin: PathBuf,
    pub mac: PathBuf,
    pub boxed: PathBuf,
}

pub(super) fn twin() -> Twin {
    let root = tempfile::tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let origin = base.join("origin.git");
    let seed = base.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(
        &base,
        &["init", "-q", "--bare", "-b", "master", "origin.git"],
    );
    git(&seed, &["init", "-q", "-b", "master"]);
    commit(&seed, "shared.txt", "one\n");
    git(&seed, &["push", "-q", origin.to_str().unwrap(), "master"]);
    for name in ["mac", "box"] {
        git(&base, &["clone", "-q", "origin.git", name]);
        let c = base.join(name);
        git(&c, &["config", "user.name", "t"]);
        git(&c, &["config", "user.email", "t@t"]);
    }
    Twin {
        mac: base.join("mac"),
        boxed: base.join("box"),
        origin,
        root,
    }
}

fn end(host: &str, user: Option<&str>, path: &str) -> RemoteEnd {
    RemoteEnd {
        remote_id: "devbox".into(),
        name: "devbox".into(),
        ssh_host: host.into(),
        ssh_user: user.map(Into::into),
        path: path.into(),
        base: "master".into(),
    }
}

#[test]
fn url_refuses_options_and_relative_paths() {
    assert!(end("-oProxyCommand=x", None, "/a").url().is_err());
    assert!(end("devbox", Some("a b"), "/a").url().is_err());
    assert!(end("devbox", None, "code/x").url().is_err());
    assert_eq!(
        end("devbox", Some("sam"), "/home/sam/my app")
            .url()
            .unwrap(),
        "sam@devbox:/home/sam/my app"
    );
}

#[test]
fn link_info_reads_base_from_config_then_head() {
    let t = twin();
    let h = host_for(&t.boxed, true);
    let info = |h: &TestHost| remote_side::info(h, &h.ws).unwrap();
    assert_eq!(info(&h).base.as_deref(), Some("master"));
    h.engine
        .with_db(|db| config::save_override(db, Some(&h.ws), &json!({"base_branch": "release"})))
        .unwrap();
    assert_eq!(info(&h).base.as_deref(), Some("release"));
    assert!(info(&h).is_repo && info(&h).trusted);
}

#[test]
fn link_info_of_a_plain_folder() {
    let dir = tempfile::tempdir().unwrap();
    let h = host_for(dir.path(), true);
    let info = remote_side::info(&h, &h.ws).unwrap();
    assert!(!info.is_repo);
    assert_eq!(info.base, None);
}
