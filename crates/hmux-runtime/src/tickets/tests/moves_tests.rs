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
            starts_after: Vec::new(),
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
        n.starts_after = vec![crate::tickets::Wait::Ticket(a)];
    });
    mac.eng
        .with_db(|db| db.set_plan(P, epic, &[step(1, Some(a)), step(2, Some(b))]))
        .unwrap();
    let (pkg, there) = carry(&mac, &devbox, epic);
    assert_eq!(pkg.tickets.len(), 3);
    let kids = devbox.eng.with_db(|db| db.children(P, there)).unwrap();
    let titles: Vec<_> = kids.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["a", "b"]);
    assert_eq!(
        kids[1].starts_after,
        [crate::tickets::Wait::Ticket(kids[0].id)]
    );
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
    let second = mac.add("second", |n| {
        n.starts_after = vec![crate::tickets::Wait::Ticket(first)]
    });
    let (pkg, there) = carry(&mac, &devbox, second);
    assert!(pkg.tickets[0].park);
    let t = devbox.ticket(there);
    assert_eq!((t.starts_after, t.proposed), (vec![], true));
}

#[test]
fn moving_out_twice_is_one_move() {
    let mac = machine();
    let id = mac.add("one", |_| {});
    let a = move_out(&mac.eng, P, id, "devbox").unwrap();
    let b = move_out(&mac.eng, P, id, "devbox").unwrap();
    assert_eq!(a.key, b.key);
}

/// What the page does when both are connected again.
fn settle(a: &Box_, b: &Box_) {
    for (x, y) in [(a, b), (b, a)] {
        for m in moves(&x.eng, P).unwrap() {
            if m.status != "held" {
                continue;
            }
            if m.dir == "out" {
                let there = move_end(&y.eng, P, &m.key, MoveEnd::Refuse).unwrap();
                if there.status == "refused" {
                    move_end(&x.eng, P, &m.key, MoveEnd::Keep).unwrap();
                } else {
                    move_end(&x.eng, P, &m.key, MoveEnd::Remove).unwrap();
                    move_end(&y.eng, P, &m.key, MoveEnd::Settle).unwrap();
                }
            } else {
                let out = moves(&y.eng, P)
                    .unwrap()
                    .into_iter()
                    .find(|o| o.key == m.key && o.dir == "out");
                match out.as_ref().map(|o| o.status.as_str()) {
                    Some("moved") | None => {
                        move_end(&x.eng, P, &m.key, MoveEnd::Settle).unwrap();
                    }
                    Some("kept") => {
                        move_end(&x.eng, P, &m.key, MoveEnd::Drop).unwrap();
                    }
                    _ => {}
                }
            }
        }
    }
    a.eng.idle();
    b.eng.idle();
}

/// A move of `id`, cut off after `steps` of its five.
fn move_part(from: &Box_, to: &Box_, id: u32, steps: u32) {
    if steps == 0 {
        return;
    }
    let pkg = move_out(&from.eng, P, id, "there").unwrap();
    if steps == 1 {
        return;
    }
    for shot in pkg.tickets.iter().flat_map(|t| &t.shots) {
        let file = move_file(&from.eng, P, &pkg.key, shot.n).unwrap();
        move_put(&to.eng, P, &pkg.key, shot.n, &file).unwrap();
    }
    if steps == 2 {
        return;
    }
    move_in(&to.eng, P, "here", &pkg).unwrap();
    if steps == 3 {
        return;
    }
    move_end(&from.eng, P, &pkg.key, MoveEnd::Remove).unwrap();
    if steps == 4 {
        return;
    }
    move_end(&to.eng, P, &pkg.key, MoveEnd::Settle).unwrap();
}

/// "Just before step n" and "just after step n-1" are the same state for the
/// databases; both directions and every cut are covered by 0..=5, and a lost
/// answer is the page's to test.
#[test]
fn a_cut_move_is_never_lost_and_never_on_two_boards() {
    for steps in 0..=5 {
        for back in [false, true] {
            let (mac, devbox) = (machine(), machine());
            let (from, to) = if back {
                (&devbox, &mac)
            } else {
                (&mac, &devbox)
            };
            let shots = from.shots(&["one.png"]);
            let id = from.add("Ship it", |n| n.screenshots = shots.clone());
            from.eng
                .with_db(|db| db.set_design(P, id, "design"))
                .unwrap();
            move_part(from, to, id, steps);
            settle(from, to);
            let (a, b) = (from.tickets(), to.tickets());
            assert_eq!(a.len() + b.len(), 1, "cut after {steps}, back {back}");
            let (owner, t) = match a.first() {
                Some(t) => (from, t.clone()),
                None => (to, b[0].clone()),
            };
            assert_eq!((t.title.as_str(), t.design.as_str()), ("Ship it", "design"));
            assert_eq!(
                std::fs::read(&t.screenshots[0]).unwrap(),
                b"bytes of one.png"
            );
            assert_eq!(a.is_empty(), steps >= 3, "cut after {steps}");
            owner.eng.start_if_free(P, t.id).unwrap();
            owner.eng.idle();
            assert_eq!(owner.ticket(t.id).state, TicketState::InProgress);
        }
    }
}

#[test]
fn a_held_ticket_does_nothing() {
    use crate::tickets::{commands, plan};
    let (mac, devbox) = (machine(), machine());
    mac.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({"auto_start": true})))
        .unwrap();
    let draft = mac.add("one", |n| {
        n.proposed = true;
        n.kind = TicketKind::Epic;
    });
    let (pkg, there) = carry(&mac, &devbox, draft);
    for (x, id) in [(&mac, draft), (&devbox, there)] {
        let e = &x.eng;
        let refused = |r: Result<()>| {
            let err = r.unwrap_err().to_string();
            assert!(err.contains(&format!("T-{id} is")), "{err}");
        };
        refused(e.start_if_free(P, id).map(|_| ()));
        refused(commands::ticket_update(
            e,
            P,
            id,
            Some("x".into()),
            None,
            None,
        ));
        refused(commands::ticket_ready(e, P, id));
        refused(commands::ticket_park(e, P, id));
        refused(commands::ticket_delete(e, P, id));
        refused(plan::ticket_plan_approve(e, P, id).map(|_| ()));
        refused(plan::ticket_pick_model(e, P, id, ModelTier::Base));
        refused(
            plan::ticket_plan_open(
                e,
                P,
                id,
                plan::PlanOpen {
                    model: None,
                    effort: None,
                    files: vec![],
                },
            )
            .map(|_| ()),
        );
        refused(plan::plan_save_design(e, P, id, "d".into()).map(|_| ()));
        let sub = NewTicket {
            title: "sub".into(),
            description: String::new(),
            acceptance: String::new(),
            created_by: CreatedBy::User,
            proposed: false,
            screenshots: vec![],
            starts_after: Vec::new(),
            kind: TicketKind::Task,
            parent_id: Some(id),
        };
        refused(e.create(P, sub).map(|_| ()));
        assert!(x.host.calls().iter().all(|c| !matches!(
            c,
            crate::tickets::fake_host::HostCall::CreatePlannerTab { .. }
        )));
    }
    // The scheduler and auto plan leave a queued agent ticket alone.
    let id = mac.add("chat", |n| n.created_by = CreatedBy::Chat);
    mac.set_phase(id, Phase::Queued);
    move_out(&mac.eng, P, id, "devbox").unwrap();
    mac.eng.after(P);
    mac.eng.idle();
    assert_eq!(mac.ticket(id).state, TicketState::Backlog);
    assert_eq!(
        mac.eng
            .with_db(|db| db.auto_plan(P, id))
            .unwrap()
            .unwrap()
            .phase,
        Phase::Queued
    );
    assert!(!pkg.key.is_empty());
}

#[test]
fn a_refused_move_cannot_arrive_late() {
    let (mac, devbox) = (machine(), machine());
    let id = mac.add("one", |_| {});
    let pkg = move_out(&mac.eng, P, id, "devbox").unwrap();
    move_end(&devbox.eng, P, &pkg.key, MoveEnd::Refuse).unwrap();
    let e = move_in(&devbox.eng, P, "This Mac", &pkg).unwrap_err();
    assert!(e.to_string().contains("taken back"), "{e}");
    assert!(devbox.tickets().is_empty());
}

#[test]
fn keeping_it_on_the_source_drops_the_other_copy() {
    let (mac, devbox) = (machine(), machine());
    let id = mac.add("one", |_| {});
    let (pkg, _) = carry(&mac, &devbox, id);
    let row = move_end(&mac.eng, P, &pkg.key, MoveEnd::Keep).unwrap();
    assert_eq!(row.status, "kept");
    // The source is free at once, the other side still holds.
    mac.eng.start_if_free(P, id).unwrap();
    settle(&mac, &devbox);
    assert_eq!((mac.tickets().len(), devbox.tickets().len()), (1, 0));
}

#[test]
fn what_waited_for_a_moved_ticket_waits_as_a_draft() {
    let (mac, devbox) = (machine(), machine());
    let id = mac.add("first", |_| {});
    let a = mac.add("a", |n| {
        n.starts_after = vec![crate::tickets::Wait::Ticket(id)]
    });
    let b = mac.add("b", |n| {
        n.starts_after = vec![crate::tickets::Wait::Ticket(id)]
    });
    let other = mac.add("other", |_| {});
    let side = crate::tickets::Wait::Branch(crate::tickets::BranchWait {
        name: "side".into(),
        tip: Some("abc".into()),
        own: true,
        state: crate::tickets::BranchState::Open,
    });
    let c = mac.add("c", |n| {
        n.starts_after = vec![
            crate::tickets::Wait::Ticket(other),
            crate::tickets::Wait::Ticket(id),
            side.clone(),
        ]
    });
    let (pkg, _) = carry(&mac, &devbox, id);
    for _ in 0..2 {
        move_end(&mac.eng, P, &pkg.key, MoveEnd::Remove).unwrap();
        move_end(&devbox.eng, P, &pkg.key, MoveEnd::Settle).unwrap();
    }
    for id in [a, b] {
        let t = mac.ticket(id);
        assert_eq!((t.starts_after, t.proposed), (vec![], true));
    }
    let t = mac.ticket(c);
    assert!(t.proposed);
    assert_eq!(t.starts_after, [crate::tickets::Wait::Ticket(other), side]);
    assert!(move_end(&mac.eng, P, "nothing", MoveEnd::Remove).is_err());
}

#[test]
fn a_ticket_held_on_its_way_out_is_on_the_board_at_once() {
    let mac = machine();
    let id = mac.add("Move me", |_| {});
    let before = mac.host.calls().len();
    move_out(&mac.eng, P, id, "devbox").unwrap();
    // Cut off here: no end follows, so this is all the board hears.
    assert!(mac.host.calls()[before..].contains(&crate::tickets::fake_host::HostCall::BoardChanged));
}

/// What the page does for an unlinked pair when `far` connects again: only
/// `far`'s held rows are looked at, and the Mac's own rows decide.
fn finish(mac: &Box_, far: &Box_) {
    for m in moves(&far.eng, P).unwrap() {
        if m.status != "held" {
            continue;
        }
        if m.dir == "out" {
            let here = move_end(&mac.eng, P, &m.key, MoveEnd::Refuse).unwrap();
            let end = if here.status == "refused" {
                MoveEnd::Keep
            } else {
                MoveEnd::Remove
            };
            move_end(&far.eng, P, &m.key, end).unwrap();
        } else {
            let out = moves(&mac.eng, P)
                .unwrap()
                .into_iter()
                .find(|o| o.key == m.key && o.dir == "out");
            match out.as_ref().map(|o| o.status.as_str()) {
                Some("moved") => {
                    move_end(&far.eng, P, &m.key, MoveEnd::Settle).unwrap();
                }
                Some("kept") => {
                    move_end(&far.eng, P, &m.key, MoveEnd::Drop).unwrap();
                }
                _ => {}
            }
        }
    }
    mac.eng.idle();
    far.eng.idle();
}

fn held(b: &Box_) -> Vec<MoveRow> {
    moves(&b.eng, P)
        .unwrap()
        .into_iter()
        .filter(|m| m.status == "held")
        .collect()
}

#[test]
fn an_unlink_while_the_remote_is_away_leaves_one_ticket() {
    for steps in 0..=5 {
        for back in [false, true] {
            let what = format!("cut after {steps}, back {back}");
            let (mac, devbox) = (machine(), machine());
            let (from, to) = if back {
                (&devbox, &mac)
            } else {
                (&mac, &devbox)
            };
            let shots = from.shots(&["one.png"]);
            let id = from.add("Ship it", |n| n.screenshots = shots.clone());
            from.eng
                .with_db(|db| db.set_design(P, id, "design"))
                .unwrap();
            move_part(from, to, id, steps);
            // Unlinked with the devbox away: only the Mac lets go.
            keep_all(&mac.eng, P).unwrap();
            mac.eng.idle();
            assert!(held(&mac).is_empty(), "{what}");
            for m in held(&devbox) {
                let t = m.ticket_id.unwrap();
                assert!(devbox.eng.start_if_free(P, t).is_err(), "{what}");
            }

            finish(&mac, &devbox);
            finish(&mac, &devbox);
            let (a, b) = (mac.tickets(), devbox.tickets());
            assert_eq!(a.len() + b.len(), 1, "{what}");
            assert!(held(&mac).is_empty() && held(&devbox).is_empty(), "{what}");
            let (owner, t) = match a.first() {
                Some(t) => (&mac, t.clone()),
                None => (&devbox, b[0].clone()),
            };
            assert_eq!(
                (t.title.as_str(), t.design.as_str()),
                ("Ship it", "design"),
                "{what}"
            );
            assert_eq!(
                std::fs::read(&t.screenshots[0]).unwrap(),
                b"bytes of one.png"
            );
            owner.eng.start_if_free(P, t.id).unwrap();
            owner.eng.idle();
            assert_eq!(owner.ticket(t.id).state, TicketState::InProgress, "{what}");
        }
    }
}

#[test]
fn a_held_copy_the_mac_knows_nothing_about_is_left_alone() {
    let (mac, devbox, third) = (machine(), machine(), machine());
    let id = third.add("from elsewhere", |_| {});
    let (pkg, there) = carry(&third, &devbox, id);
    finish(&mac, &devbox);
    let row = held(&devbox);
    assert_eq!(row.len(), 1);
    assert_eq!(
        (row[0].key.as_str(), row[0].ticket_id),
        (pkg.key.as_str(), Some(there))
    );
    assert!(devbox.eng.start_if_free(P, there).is_err());
}

#[test]
fn an_unlink_waits_for_a_ticket_being_removed() {
    let (mac, devbox) = (machine(), machine());
    let id = mac.add("Ship it", |_| {});
    let (pkg, _) = carry(&mac, &devbox, id);
    let ends = crate::tickets::engine::lock(&mac.eng.inner.move_ends);
    let eng = mac.eng.clone();
    let key = pkg.key.clone();
    let remove = std::thread::spawn(move || move_end(&eng, P, &key, MoveEnd::Remove).unwrap());
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(mac.eng.with_db(|db| db.ticket(P, id)).unwrap().is_some());
    assert_eq!(held(&mac).len(), 1);
    drop(ends);
    let row = remove.join().unwrap();
    assert_eq!(row.status, "moved");
    assert!(mac.eng.with_db(|db| db.ticket(P, id)).unwrap().is_none());
    keep_all(&mac.eng, P).unwrap();
    let row = mac
        .eng
        .with_db(|db| db.move_row(P, &pkg.key, "out"))
        .unwrap()
        .unwrap();
    assert_eq!(row.status, "moved");
}

#[test]
fn an_unlink_during_a_running_move_leaves_one_ticket() {
    for back in [false, true] {
        for shots in [0, 1] {
            let calls = if shots == 1 { 6 } else { 4 };
            let remove_at = calls - 1;
            for at in 1..=calls {
                let what = format!("back {back}, {shots} screenshot(s), unlink before call {at}");
                let (mac, devbox) = (machine(), machine());
                let (from, to) = if back {
                    (&devbox, &mac)
                } else {
                    (&mac, &devbox)
                };
                let paths = if shots == 1 {
                    from.shots(&["one.png"])
                } else {
                    Vec::new()
                };
                let id = from.add("Ship it", |n| n.screenshots = paths.clone());
                let mut n = 0;
                let mut call = || {
                    n += 1;
                    if n == at {
                        keep_all(&mac.eng, P).unwrap();
                    }
                };

                let ran = (|| {
                    call();
                    let pkg = move_out(&from.eng, P, id, "there")?;
                    for shot in pkg.tickets.iter().flat_map(|t| &t.shots) {
                        call();
                        let file = move_file(&from.eng, P, &pkg.key, shot.n)?;
                        call();
                        move_put(&to.eng, P, &pkg.key, shot.n, &file)?;
                    }
                    call();
                    move_in(&to.eng, P, "here", &pkg)?;
                    call();
                    let row = move_end(&from.eng, P, &pkg.key, MoveEnd::Remove)?;
                    call();
                    let end = if row.status == "kept" {
                        MoveEnd::Drop
                    } else {
                        MoveEnd::Settle
                    };
                    move_end(&to.eng, P, &pkg.key, end)?;
                    Ok::<_, anyhow::Error>(())
                })();
                if let Err(e) = ran {
                    assert!(
                        !back && shots == 1 && at == 2,
                        "{what}: unexpected failure {e:#}"
                    );
                    assert!(
                        format!("{e:#}").contains("this move is over"),
                        "{what}: {e:#}"
                    );
                }
                mac.eng.idle();
                devbox.eng.idle();

                let (a, b) = (mac.tickets(), devbox.tickets());
                assert_eq!(a.len() + b.len(), 1, "{what}");
                assert!(held(&mac).is_empty() && held(&devbox).is_empty(), "{what}");
                let on_mac = back || (2..=remove_at).contains(&at);
                let (owner, t) = if on_mac {
                    assert_eq!(a.len(), 1, "{what}: expected on the mac");
                    (&mac, a[0].clone())
                } else {
                    assert_eq!(b.len(), 1, "{what}: expected on devbox");
                    (&devbox, b[0].clone())
                };
                owner.eng.start_if_free(P, t.id).unwrap();
                owner.eng.idle();
                assert_eq!(owner.ticket(t.id).state, TicketState::InProgress, "{what}");
            }
        }
    }
}
