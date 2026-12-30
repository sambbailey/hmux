//! `--board`: the whole board flow on a throwaway repo and data folder. The
//! real engine, runner and browser, with agents that do what a script says.

use std::collections::BTreeSet;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_runtime::acp_runtime::TicketTools;
use hmux_runtime::tickets::commands;
use hmux_runtime::tickets::config;
use hmux_runtime::tickets::db::Db;
use hmux_runtime::tickets::engine::TicketEngine;
use hmux_runtime::tickets::machine::Input;
use hmux_runtime::tickets::proof_replay::NodeRunner;
use hmux_runtime::tickets::{CreatedBy, NewTicket, TicketKind, TicketState};
use serde_json::{json, Value};

use crate::tickets::fake_host::{FakeHost, HostCall};

const P: &str = "trial";
const PATIENCE: Duration = Duration::from_secs(120);
const BROWSERS: &str = "HMUX_TRIAL_BROWSERS";

const PAGE: &str = "<!doctype html>\n<meta name=\"viewport\" content=\"width=device-width\">\n\
<title>Notes</title>\n<body>\n<h1>Notes</h1>\n<p><button>Refresh</button> <span></span></p>\n</body>\n";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn commit(dir: &Path, files: &[(&str, &str)], message: &str) {
    for (name, body) in files {
        std::fs::write(dir.join(name), body).expect("write");
    }
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", message]);
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + PATIENCE;
    while !f() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

struct Board {
    repo: PathBuf,
    host: Arc<FakeHost>,
    eng: TicketEngine,
}

impl Board {
    /// The board kept in `root`; its repo and database are made the first time.
    fn open(root: &Path, scripts: &Path) -> Board {
        let repo = root.join("repo");
        let fresh = !repo.exists();
        if fresh {
            std::fs::create_dir_all(&repo).expect("repo folder");
            git(&repo, &["init", "-q", "-b", "master"]);
            for (k, v) in [
                ("user.name", "t"),
                ("user.email", "t@t"),
                ("commit.gpgsign", "false"),
                ("core.hooksPath", "/dev/null"),
            ] {
                git(&repo, &["config", k, v]);
            }
            commit(
                &repo,
                &[("index.html", PAGE), ("README.md", "Notes\n")],
                "init",
            );
        }
        let trees = root.join("trees");
        std::fs::create_dir_all(&trees).expect("worktrees folder");
        let host = Arc::new(FakeHost::new(Some(repo.clone()), trees));
        *host.proof_runner.lock().unwrap() = Some(Arc::new(NodeRunner {
            js: scripts.to_path_buf(),
            playwright: scripts.to_path_buf(),
            browsers: std::env::var_os(BROWSERS).map(PathBuf::from),
        }));
        let mut db = Db::open(&root.join("tickets.db")).expect("database");
        if fresh {
            let cfg = json!({
                "proof_enabled": true, "reviewer_enabled": true, "reviewer_auto_merge": true,
                "merger_for": "off", "max_concurrent": 1, "proof_sizes": [700, 1000],
                "proof_build_command": "cp index.html \"$HMUX_PROOF_OUT\"/",
                "proof_start_command": "printf '{\"url\":\"http://127.0.0.1:%s/\"}' \"$HMUX_PROOF_PORT\" > \"$HMUX_PROOF_READY\"\nexec python3 -m http.server \"$HMUX_PROOF_PORT\" --bind 127.0.0.1 --directory \"$(pwd)\"",
            });
            config::save_override(&mut db, Some(P), &cfg).expect("config");
        }
        let eng = TicketEngine::new(db, host.clone());
        Board { repo, host, eng }
    }

    fn create(&self, title: &str, acceptance: &str) -> u32 {
        let t = NewTicket {
            title: title.into(),
            description: title.into(),
            acceptance: acceptance.into(),
            created_by: CreatedBy::User,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: None,
            kind: TicketKind::Task,
            parent_id: None,
        };
        let id = self.eng.create(P, t).expect("create").id;
        self.eng.idle();
        wait_until("the ticket to start", || {
            self.state(id) == TicketState::InProgress
        });
        id
    }

    fn state(&self, id: u32) -> TicketState {
        self.eng.detail(P, id).expect("detail").ticket.state
    }

    fn worktree(&self, id: u32) -> PathBuf {
        self.eng
            .detail(P, id)
            .expect("detail")
            .run
            .expect("a run")
            .worktree_path
    }

    /// The ticket agent commits, submits, and the reviewer passes it.
    fn work(&self, id: u32, files: &[(&str, &str)]) {
        commit(&self.worktree(id), files, "work");
        let submit = Input::Submit {
            summary: "done".into(),
            has_commits: true,
            dirty: false,
        };
        self.eng.input(P, id, submit).expect("submit");
        self.eng.idle();
        self.eng
            .input(
                P,
                id,
                Input::ReviewPass {
                    summary: "good".into(),
                },
            )
            .expect("review");
        self.eng.idle();
    }

    /// The ticket's Proof tab, once it has been told what to do.
    fn prover(&self, id: u32) -> String {
        let mut found = String::new();
        wait_until("the Proof agent", || {
            let agent = self
                .eng
                .detail(P, id)
                .expect("detail")
                .run
                .and_then(|r| r.proof_agent_id);
            let Some(agent) = agent else { return false };
            let told = self
                .host
                .calls()
                .iter()
                .any(|c| matches!(c, HostCall::Prompt { agent: a, .. } if *a == agent));
            found = agent;
            told
        });
        found
    }

    fn call(&self, agent: &str, tool: &str, args: Value) -> String {
        let said = self
            .eng
            .proof_call(agent, tool, &args)
            .unwrap_or_else(|e| panic!("{tool}: {e}"));
        self.eng.idle();
        said
    }

    fn done(&self, id: u32) {
        let end = Instant::now() + PATIENCE;
        while self.state(id) != TicketState::Done {
            if Instant::now() > end {
                let d = self.eng.detail(P, id).expect("detail");
                let events: Vec<String> = d
                    .events
                    .iter()
                    .map(|e| format!("{} {}", e.kind, e.payload))
                    .collect();
                panic!(
                    "T-{id} did not merge: {:?} {:?}\n{}",
                    d.ticket.state,
                    d.ticket.sub_status,
                    events.join("\n")
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        self.eng.idle();
    }

    fn outcome(&self, id: u32) -> String {
        let view = commands::ticket_proof_get(&self.eng, P, id)
            .expect("proof")
            .expect("a proof");
        view.outcome.as_str().to_string()
    }
}

/// A Save button that says "Saved"; broken, it says nothing.
fn feature(name: &str, broken: bool) -> [(String, String); 2] {
    let action = if broken {
        ""
    } else {
        "this.nextElementSibling.textContent='Saved'"
    };
    let page = PAGE.replace(
        "</body>",
        &format!("<p><button onclick=\"{action}\">{name}</button> <span></span></p>\n</body>"),
    );
    [
        ("index.html".into(), page),
        (
            format!("{}.test.js", name.to_lowercase().replace(' ', "-")),
            format!("// {name} says Saved\n"),
        ),
    ]
}

/// `feature` added to what the branch already has.
fn add_feature(board: &Board, id: u32, name: &str, broken: bool) {
    let dir = board.worktree(id);
    let had = std::fs::read_to_string(dir.join("index.html")).expect("page");
    let [(_, page), (test, body)] = feature(name, broken);
    let line = page.lines().find(|l| l.contains(name)).expect("its line");
    let kept: Vec<&str> = had
        .lines()
        .filter(|l| !l.contains(name) && *l != "</body>")
        .collect();
    let next = format!("{}\n{line}\n</body>\n", kept.join("\n"));
    board.work(id, &[("index.html", &next), (&test, &body)]);
}

fn proves(name: &str, extra: &[Value]) -> Value {
    // A picture before anything can fail, so the base has a screen to compare.
    let script = format!(
        "await screen('Notes');\n\
         const b = page.getByRole('button', {{ name: '{name}' }});\n\
         expect(await b.count() === 1, '{name} is there');\n\
         await b.click();\n\
         expect(await b.locator('xpath=following-sibling::span[1]').textContent() === 'Saved', 'it says Saved');\n\
         await screen('{name}');"
    );
    let mut criteria = vec![
        json!({"text": format!("{name} says Saved"), "result": "proved", "script": "a", "saw": "it said Saved"}),
    ];
    criteria.extend_from_slice(extra);
    json!({
        "criteria": criteria,
        "scripts": [{"id": "a", "kind": "browser", "body": script}],
        "screens": [{"file": "index.html", "screen": "Notes"}],
    })
}

/// Processes whose command names the trial folder.
fn left_running(root: &Path) -> Vec<String> {
    let out = Command::new("ps")
        .args(["-axww", "-o", "pid=,command="])
        .output()
        .expect("ps");
    let me = std::process::id().to_string();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| {
            l.contains(&*root.to_string_lossy()) && l.split_whitespace().next() != Some(&me)
        })
        .map(str::to_string)
        .collect()
}

/// What the trial must not touch: settings, hmux's data folders, tmux sockets.
fn owners_things(home: &Path) -> (Vec<u8>, BTreeSet<PathBuf>) {
    let settings = std::fs::read(home.join(".claude/settings.json")).unwrap_or_default();
    let data = if cfg!(target_os = "macos") {
        "Library/Application Support"
    } else {
        ".local/share"
    };
    let uid = unsafe { libc::getuid() };
    let mut names = BTreeSet::new();
    let mut folders = vec![PathBuf::from(format!("/tmp/tmux-{uid}"))];
    folders.extend(["hmux", "hmux-dev", "hmux-qa"].map(|n| home.join(data).join(n)));
    for folder in folders {
        for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            names.insert(e.path());
        }
    }
    (settings, names)
}

/// The child that is killed mid-run: gets a ticket proving with its app up.
pub fn crash_child(root: &Path, scripts: &Path) {
    let board = Board::open(root, scripts);
    let id = board.create("Add Keep", "Keep says Saved");
    add_feature(&board, id, "Keep", false);
    let agent = board.prover(id);
    board.call(&agent, "proof_start", json!({}));
    std::fs::write(root.join("up"), id.to_string()).expect("marker");
    std::thread::sleep(PATIENCE);
}

fn crash_and_restart(root: &Path, scripts: &Path) {
    let mut child = Command::new(std::env::current_exe().expect("exe"))
        .arg("--board-crash")
        .arg(root)
        .process_group(0)
        .spawn()
        .expect("child");
    wait_until("the app to be up", || {
        assert!(
            child.try_wait().expect("child").is_none(),
            "the child ended early"
        );
        std::fs::read_to_string(root.join("up")).is_ok_and(|s| !s.is_empty())
    });
    let id: u32 = std::fs::read_to_string(root.join("up"))
        .expect("marker")
        .parse()
        .expect("id");
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    child.wait().expect("child");
    let left: Vec<String> = left_running(root);
    assert!(
        left.iter().any(|l| l.contains("http.server")),
        "the app should outlive the kill: {left:?}"
    );

    let board = Board::open(root, scripts);
    board.eng.reconcile_all();
    board.eng.idle();
    wait_until("the old app to stop", || {
        !left_running(root).iter().any(|l| l.contains("http.server"))
    });
    let agent = board.prover(id);
    board.call(&agent, "proof_submit", proves("Keep", &[]));
    board.done(id);
    println!("pass  killed mid-run: the left app stopped, the ticket was proved again and merged");
}

pub fn run(scripts: &Path) {
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME"));
    let cache = if cfg!(target_os = "macos") {
        "Library/Caches/ms-playwright"
    } else {
        ".cache/ms-playwright"
    };
    let tmp = tempfile::tempdir().expect("temp folder");
    let root = tmp.path().canonicalize().expect("temp folder");
    let before = owners_things(&home);
    // The login shell's PATH, read while HOME is still the owner's.
    hmux_core::paths::login_path();
    if std::env::var_os(BROWSERS).is_none() {
        std::env::set_var(
            BROWSERS,
            std::env::var_os("PLAYWRIGHT_BROWSERS_PATH").unwrap_or_else(|| home.join(cache).into()),
        );
    }
    std::fs::create_dir_all(root.join("home")).expect("home");
    std::env::set_var("HOME", root.join("home"));
    let began = Instant::now();

    let board = Board::open(&root.join("a"), scripts);

    let good = board.create("Add Save", "Save says Saved");
    add_feature(&board, good, "Save", false);
    let agent = board.prover(good);
    println!(
        "{}",
        board.call(&agent, "proof_submit", proves("Save", &[]))
    );
    board.done(good);
    assert_eq!(board.outcome(good), "proved");
    println!("pass  a good ticket: proved and merged");

    let broken = board.create("Add Pin", "Pin says Saved");
    add_feature(&board, broken, "Pin", true);
    let agent = board.prover(broken);
    board.call(&agent, "proof_submit", proves("Pin", &[]));
    wait_until("the send-back", || {
        board.state(broken) == TicketState::InProgress
    });
    assert_eq!(board.outcome(broken), "failed");
    add_feature(&board, broken, "Pin", false);
    let agent = board.prover(broken);
    board.call(&agent, "proof_submit", proves("Pin", &[]));
    board.done(broken);
    println!("pass  a broken ticket: sent back, then proved and merged");

    let judged = board.create("Add Star", "- Star says Saved\n- Star feels right");
    add_feature(&board, judged, "Star", false);
    let agent = board.prover(judged);
    let feels = json!({"text": "Star feels right", "result": "needs_you", "saw": "a judgement"});
    board.call(&agent, "proof_submit", proves("Star", &[feels]));
    board.done(judged);
    let checks = commands::ticket_proof_checks(&board.eng, P).expect("checks");
    assert!(
        checks.iter().any(|c| c.ticket_id == judged),
        "not listed to check"
    );
    println!("pass  needs you: merged, and listed under To check");

    let docs = board.create("Say what Notes is", "");
    board.work(docs, &[("README.md", "Notes, kept short.\n")]);
    let agent = board.prover(docs);
    board.call(
        &agent,
        "proof_submit",
        json!({"nothingToRun": "Only the README changed.", "criteria": [], "scripts": []}),
    );
    board.done(docs);
    assert_eq!(board.outcome(docs), "nothing_to_run");
    println!("pass  documents only: merged with the reason");

    let moved = board.create("Add Flag", "Flag says Saved");
    add_feature(&board, moved, "Flag", false);
    let agent = board.prover(moved);
    commit(
        &board.repo,
        &[("other.txt", "meanwhile\n")],
        "the base moved",
    );
    board.call(&agent, "proof_submit", proves("Flag", &[]));
    board.done(moved);
    let log = git(&board.repo, &["log", "--format=%s", "master"]);
    assert!(
        log.contains("the base moved") && board.repo.join("flag.test.js").exists(),
        "{log}"
    );
    println!("pass  the base moved while it waited: replayed and merged");
    drop(board);

    crash_and_restart(&root.join("b"), scripts);

    std::thread::sleep(Duration::from_secs(1));
    let running = left_running(&root);
    assert!(
        running.is_empty(),
        "left running (processes and their ports):\n{}",
        running.join("\n")
    );
    println!("pass  no process or port left");
    for repo in [root.join("a/repo"), root.join("b/repo")] {
        let trees = git(&repo, &["worktree", "list", "--porcelain"]);
        let left: Vec<&str> = trees
            .lines()
            .filter_map(|l| l.strip_prefix("worktree "))
            .filter(|p| Path::new(p) != repo && !p.contains("/.proofs/"))
            .collect();
        assert!(left.is_empty(), "worktrees left: {left:?}");
    }
    println!("pass  no ticket worktree left");
    let after = owners_things(&home);
    assert!(before.0 == after.0, "~/.claude/settings.json changed");
    assert!(
        before.1 == after.1,
        "data folders or tmux sockets changed: {:?}",
        before.1.symmetric_difference(&after.1).collect::<Vec<_>>()
    );
    println!("pass  settings, hmux data folders and tmux sockets unchanged");
    println!("all passed in {} s", began.elapsed().as_secs());
}
