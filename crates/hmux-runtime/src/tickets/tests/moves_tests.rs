//! Moving a ticket between two engines, a "Mac" and a "devbox".

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::tickets::db::Db;
use crate::tickets::fake_host::FakeHost;
use crate::tickets::{config, ModelTier, PickedBy, StepStatus};

const P: &str = "p";

struct Box_ {
    _repo: tempfile::TempDir,
    _wt: tempfile::TempDir,
    host: Arc<FakeHost>,
    eng: TicketEngine,
}

fn run_git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

fn machine() -> Box_ {
    let repo = tempfile::tempdir().unwrap();
    let wt = tempfile::tempdir().unwrap();
    run_git(repo.path(), &["init", "-q", "-b", "master"]);
    std::fs::write(repo.path().join("a.txt"), "a\n").unwrap();
    run_git(repo.path(), &["add", "."]);
    run_git(repo.path(), &["commit", "-q", "-m", "init"]);
    let dir = repo.path().canonicalize().unwrap();
    let host = Arc::new(FakeHost::new(Some(dir), wt.path().to_path_buf()));
    let mut db = Db::open_in_memory().unwrap();
    let cfg = json!({"auto_start": false});
    config::save_override(&mut db, Some(P), &cfg).unwrap();
    let eng = TicketEngine::new(db, host.clone());
    Box_ {
        _repo: repo,
        _wt: wt,
        host,
        eng,
    }
}

impl Box_ {
    fn add(&self, title: &str, f: impl FnOnce(&mut NewTicket)) -> u32 {
        let mut n = NewTicket {
            title: title.into(),
            description: "what".into(),
            acceptance: "done when".into(),
            created_by: CreatedBy::User,
            proposed: false,
            screenshots: Vec::new(),
            starts_after: None,
            kind: TicketKind::Task,
            parent_id: None,
        };
        f(&mut n);
        let id = self.eng.create(P, n).unwrap().id;
        self.eng.idle();
        id
    }

    fn ticket(&self, id: u32) -> Ticket {
        self.eng.with_db(|db| db.ticket(P, id)).unwrap().unwrap()
    }

    fn tickets(&self) -> Vec<Ticket> {
        self.eng.tickets(P).unwrap()
    }

    fn set_phase(&self, id: u32, phase: Phase) {
        self.eng
            .with_db(|db| db.set_auto_plan(P, id, &crate::tickets::autoplan::AutoPlan::new(phase)))
            .unwrap();
    }

    fn shots(&self, names: &[&str]) -> Vec<String> {
        let dir = self.host.worktree_root.join("src-shots");
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<String> = names
            .iter()
            .map(|n| {
                let p = dir.join(n);
                std::fs::write(&p, format!("bytes of {n}")).unwrap();
                p.to_string_lossy().into_owned()
            })
            .collect();
        screenshots::store(&self.host.worktree_root.join(".screenshots"), P, 1, &paths).unwrap()
    }
}

fn step(n: u32, sub: Option<u32>) -> PlanStep {
    PlanStep {
        n,
        title: "s".into(),
        files: vec!["a.txt".into()],
        new_files: vec![],
        change: "c".into(),
        check: "k".into(),
        sub,
        status: StepStatus::Todo,
        note: String::new(),
    }
}

/// Everything the page does to carry `id` over: hold, files, create.
fn carry(from: &Box_, to: &Box_, id: u32) -> (MovePackage, u32) {
    let pkg = move_out(&from.eng, P, id, "devbox").unwrap();
    for shot in pkg.tickets.iter().flat_map(|t| &t.shots) {
        let file = move_file(&from.eng, P, &pkg.key, shot.n).unwrap();
        move_put(&to.eng, P, &pkg.key, shot.n, &file).unwrap();
    }
    // Over the wire and back.
    let pkg: MovePackage = serde_json::from_value(serde_json::to_value(&pkg).unwrap()).unwrap();
    let there = move_in(&to.eng, P, "This Mac", &pkg).unwrap();
    (pkg, there)
}

#[test]
fn everything_about_a_ticket_arrives() {
    let (mac, devbox) = (machine(), machine());
    let shots = mac.shots(&["one.png", "two.jpg"]);
    let id = mac.add("Ship it", |n| n.screenshots = shots.clone());
    let plan = vec![step(1, None), step(2, None)];
    let pick = ModelPick {
        tier: ModelTier::Stronger,
        reason: "hard".into(),
        by: PickedBy::Planner,
    };
    mac.eng
        .with_db(|db| {
            db.set_design(P, id, "the design")?;
            db.set_plan(P, id, &plan)?;
            db.set_model_pick(P, id, Some(&pick))?;
            db.transition(P, id, |t| {
                t.plan_approved_ms = Some(7);
                Ok(vec![])
            })
        })
        .unwrap();
    let mock = plan::mock_path(&mac.host.worktree_root.join(".mocks"), P, id);
    std::fs::create_dir_all(mock.parent().unwrap()).unwrap();
    std::fs::write(&mock, "<p>mock</p>").unwrap();
    devbox.add("already there", |_| {});

    let (_, there) = carry(&mac, &devbox, id);
    let t = devbox.ticket(there);
    assert_eq!(
        (
            t.title.as_str(),
            t.description.as_str(),
            t.acceptance.as_str()
        ),
        ("Ship it", "what", "done when")
    );
    assert_eq!((t.design.as_str(), &t.plan), ("the design", &plan));
    assert_eq!((t.plan_approved_ms, t.model_pick), (Some(7), Some(pick)));
    let read = |p: &String| std::fs::read(p).unwrap();
    assert_eq!(
        t.screenshots.iter().map(read).collect::<Vec<_>>(),
        shots.iter().map(read).collect::<Vec<_>>()
    );
    let mock = plan::mock_path(&devbox.host.worktree_root.join(".mocks"), P, there);
    assert_eq!(std::fs::read_to_string(mock).unwrap(), "<p>mock</p>");
    // Nothing left in the drop box, and a second delivery changes nothing.
    assert!(!devbox
        .host
        .worktree_root
        .join(".screenshots/incoming")
        .read_dir()
        .is_ok_and(|mut d| d.next().is_some()));
}

#[test]
fn an_epic_arrives_with_its_subtasks_and_their_ties() {
    let (mac, devbox) = (machine(), machine());
    devbox.add("already there", |_| {});
    let epic = mac.add("epic", |n| n.kind = TicketKind::Epic);
    let a = mac.add("a", |n| n.parent_id = Some(epic));
    let b = mac.add("b", |n| {
        n.parent_id = Some(epic);
        n.starts_after = Some(a);
    });
    mac.eng
        .with_db(|db| db.set_plan(P, epic, &[step(1, Some(a)), step(2, Some(b))]))
        .unwrap();
    let (pkg, there) = carry(&mac, &devbox, epic);
    assert_eq!(pkg.tickets.len(), 3);
    let kids = devbox.eng.with_db(|db| db.children(P, there)).unwrap();
    let titles: Vec<_> = kids.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["a", "b"]);
    assert_eq!(kids[1].starts_after, Some(kids[0].id));
    let subs: Vec<_> = devbox.ticket(there).plan.iter().map(|s| s.sub).collect();
    assert_eq!(subs, [Some(kids[0].id), Some(kids[1].id)]);
}

#[test]
fn only_a_ticket_that_has_not_started_and_is_not_being_planned_moves() {
    let mac = machine();
    let refused = |id: u32, why: &str| {
        let e = move_out(&mac.eng, P, id, "devbox").unwrap_err();
        assert!(e.to_string().contains(why), "{e}");
    };
    let epic = mac.add("epic", |n| n.kind = TicketKind::Epic);
    let sub = mac.add("sub", |n| n.parent_id = Some(epic));
    refused(sub, "runs where its epic runs");
    for phase in [Phase::Running, Phase::Checking, Phase::Asking] {
        let id = mac.add("planned", |_| {});
        mac.set_phase(id, phase);
        refused(id, "Claude is planning");
    }
    let started = mac.add("started", |_| {});
    mac.eng.start_if_free(P, started).unwrap();
    mac.eng.idle();
    refused(started, "has already started");
    mac.eng
        .with_db(|db| {
            db.transition(P, sub, |t| {
                t.state = TicketState::Done;
                Ok(vec![])
            })
        })
        .unwrap();
    refused(epic, "has already started");
    assert!(mac.eng.with_db(|db| db.moves(P)).unwrap().is_empty());
}

#[test]
fn a_ticket_that_loses_its_start_after_arrives_as_a_draft() {
    let (mac, devbox) = (machine(), machine());
    let first = mac.add("first", |_| {});
    let second = mac.add("second", |n| n.starts_after = Some(first));
    let (pkg, there) = carry(&mac, &devbox, second);
    assert!(pkg.tickets[0].park);
    let t = devbox.ticket(there);
    assert_eq!((t.starts_after, t.proposed), (None, true));
}

#[test]
fn moving_out_twice_is_one_move() {
    let mac = machine();
    let id = mac.add("one", |_| {});
    let a = move_out(&mac.eng, P, id, "devbox").unwrap();
    let b = move_out(&mac.eng, P, id, "devbox").unwrap();
    assert_eq!(a.key, b.key);
}
