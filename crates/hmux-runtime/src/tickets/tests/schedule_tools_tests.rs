use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::*;
use crate::tickets::config;
use crate::tickets::confirm::ConfirmRequest;
use crate::tickets::db::Db;
use crate::tickets::fake_host::FakeHost;

const P: &str = "p";
const CHAT: &str = "chat-1";

struct Env {
    _repo: tempfile::TempDir,
    _wt: tempfile::TempDir,
    eng: TicketEngine,
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// A board that never starts tickets; `mode` is `hold` or `auto`.
fn env(mode: &str) -> Env {
    let repo = tempfile::tempdir().unwrap();
    let wt = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q", "-b", "main"]);
    git(
        repo.path(),
        &["commit", "-q", "--allow-empty", "-m", "init"],
    );
    let host = Arc::new(FakeHost::new(
        Some(repo.path().canonicalize().unwrap()),
        wt.path().to_path_buf(),
    ));
    let mut db = Db::open_in_memory().unwrap();
    let cfg = json!({"auto_start": false, "agent_ticket_mode": mode});
    config::save_override(&mut db, Some(P), &cfg).unwrap();
    Env {
        _repo: repo,
        _wt: wt,
        eng: TicketEngine::new(db, host),
    }
}

fn call(e: &Env, tool: &str, args: Value) -> Result<String, String> {
    e.eng
        .board_call(CHAT, P, &format!("board_schedule_{tool}"), &args)
}

fn all(e: &Env) -> Vec<TriggerDto> {
    commands::trigger_list(&e.eng, P).unwrap().triggers
}

fn review(e: &Env) {
    let args = json!({"name": "Daily review", "task": "Look around", "done_when": "A report", "at": "08:00"});
    commands::trigger_create(
        &e.eng,
        P,
        TriggerInput {
            name: "Daily review".into(),
            schedule: schedule(&args, None).unwrap().unwrap(),
            description: "Look around".into(),
            acceptance: "A report".into(),
            enabled: true,
        },
    )
    .unwrap();
}

/// Run `tool` and answer its card, which is returned.
fn answered(
    e: &Env,
    tool: &str,
    args: Value,
    allow: bool,
) -> (Result<String, String>, ConfirmRequest) {
    let eng = e.eng.clone();
    let h = std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(r) = eng.pending_confirms().first().cloned() {
                eng.respond_confirm(r.id, allow).unwrap();
                return r;
            }
            assert!(Instant::now() < end, "no card showed");
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let res = call(e, tool, args);
    (res, h.join().unwrap())
}

#[test]
fn create_list_and_get() {
    let e = env("auto");
    assert_eq!(
        call(&e, "list", json!({})),
        Ok("No schedules on this board.".into())
    );
    let made = call(&e, "create", json!({"name": "Daily review", "task": "Look around", "done_when": "A report", "at": "8:00"})).unwrap();
    assert!(made.contains("Every day at 08:00, next run "), "{made}");
    let list = call(&e, "list", json!({})).unwrap();
    assert!(
        list.contains("Daily review [on] Every day at 08:00"),
        "{list}"
    );
    assert!(list.contains("no ticket yet"), "{list}");
    assert!(
        list.contains("waits in Backlog"),
        "auto start is off: {list}"
    );
    // By name in any case, and by number.
    let id = all(&e)[0].id;
    for s in [json!("daily REVIEW"), json!(id), json!(id.to_string())] {
        let got = call(&e, "get", json!({"schedule": s})).unwrap();
        assert!(
            got.contains("Task:\nLook around") && got.contains("Done when:\nA report"),
            "{got}"
        );
    }
}

#[test]
fn bad_arguments_change_nothing() {
    let e = env("auto");
    for args in [
        json!({"name": "x", "task": "t"}),
        json!({"name": " ", "task": "t", "at": "08:00"}),
        json!({"name": "x", "at": "08:00"}),
        json!({"name": "x", "task": "t", "at": "25:00"}),
        json!({"name": "x", "task": "t", "at": "08:00", "every_hours": 2}),
        json!({"name": "x", "task": "t", "every_hours": 0}),
        json!({"name": "x", "task": "t", "at": "08:00", "days": []}),
        json!({"name": "x", "task": "t", "at": "08:00", "days": ["someday"]}),
        json!({"name": "x", "task": "t", "days": ["mon"]}),
        json!({"name": "x", "task": "t", "at": "08:00", "enabled": "no"}),
    ] {
        assert!(call(&e, "create", args.clone()).is_err(), "{args}");
    }
    assert!(all(&e).is_empty());
    assert!(call(&e, "get", json!({"schedule": "nope"}))
        .unwrap_err()
        .contains("no schedule"));
    assert!(call(&e, "get", json!({})).is_err());
}

#[test]
fn update_changes_only_what_is_passed() {
    let e = env("auto");
    review(&e);
    call(
        &e,
        "update",
        json!({"schedule": "Daily review", "days": ["fri", "mon", "mon"]}),
    )
    .unwrap();
    let t = all(&e).remove(0);
    assert_eq!(
        t.schedule,
        Schedule::Days {
            days: vec![1, 5],
            at: "08:00".into()
        }
    );
    assert_eq!(
        (t.description.as_str(), t.acceptance.as_str(), t.enabled),
        ("Look around", "A report", true)
    );
    call(
        &e,
        "update",
        json!({"schedule": t.id, "at": "07:00", "name": "Morning"}),
    )
    .unwrap();
    let t = all(&e).remove(0);
    assert_eq!(
        t.schedule,
        Schedule::Days {
            days: vec![1, 5],
            at: "07:00".into()
        }
    );
    assert_eq!(t.name, "Morning");
    call(&e, "update", json!({"schedule": t.id, "every_hours": 6})).unwrap();
    // From hours, days alone do not say when.
    assert!(call(&e, "update", json!({"schedule": t.id, "days": ["mon"]})).is_err());
    assert!(call(&e, "update", json!({"schedule": t.id, "task": ""})).is_err());
    assert!(
        call(&e, "update", json!({"schedule": t.id, "every_hours": 6}))
            .unwrap_err()
            .contains("already")
    );
    assert_eq!(all(&e)[0].schedule, Schedule::Hours { n: 6 });
}

#[test]
fn turning_off_never_asks_and_on_does() {
    let e = env("hold");
    review(&e);
    let off = call(
        &e,
        "update",
        json!({"schedule": "Daily review", "enabled": false}),
    )
    .unwrap();
    assert!(off.ends_with("off."), "{off}");
    assert_eq!((all(&e)[0].enabled, all(&e)[0].next_run_ms), (false, None));
    let (res, card) = answered(
        &e,
        "update",
        json!({"schedule": "Daily review", "enabled": true}),
        true,
    );
    assert!(res.unwrap().contains("next run"));
    assert_eq!(
        card.action,
        ConfirmAction::Schedule {
            kind: "update",
            detail: "Turn on".into()
        }
    );
    assert!(all(&e)[0].enabled);
    // Off together with another change asks.
    let (res, _) = answered(
        &e,
        "update",
        json!({"schedule": "Daily review", "enabled": false, "task": "Other"}),
        false,
    );
    assert!(res.unwrap_err().contains("denied changing the schedule"));
    assert_eq!(
        (all(&e)[0].enabled, all(&e)[0].description.as_str()),
        (true, "Look around")
    );
}

#[test]
fn hold_mode_asks_before_create_run_and_delete() {
    let e = env("hold");
    let new = json!({"name": "Nightly", "task": "Run the tests", "every_hours": 6});
    let (res, card) = answered(&e, "create", new.clone(), false);
    assert_eq!(
        res,
        Err("The user denied adding the schedule \u{201c}Nightly\u{201d}. Do not retry; ask them in chat if you need to.".into())
    );
    assert!(all(&e).is_empty());
    let dto = commands::confirm_dto(&card);
    assert_eq!((dto.ticket_id, dto.action.as_str()), (0, "create"));
    assert_eq!(dto.ticket_label, "the schedule \u{201c}Nightly\u{201d}");
    assert_eq!(dto.notes.as_deref(), Some("Every 6 hours\n\nRun the tests"));
    answered(&e, "create", new, true).0.unwrap();
    for (tool, kind) in [("run_now", "run"), ("delete", "delete")] {
        let (res, card) = answered(&e, tool, json!({"schedule": "Nightly"}), false);
        assert!(res.is_err());
        assert_eq!(card.action.kind(), kind);
    }
    assert_eq!(all(&e).len(), 1);
    assert!(e.eng.with_db(|db| db.tickets(P)).unwrap().is_empty());
}

#[test]
fn a_linked_chat_can_only_read_and_turn_off_where_the_board_asks() {
    let e = env("hold");
    review(&e);
    let linked = |tool: &str, args: Value| {
        e.eng
            .board_call(hmux_core::link_board::LINKED_CHAT, P, tool, &args)
    };
    linked("board_schedule_list", json!({})).unwrap();
    let r = linked("board_schedule_delete", json!({"schedule": "Daily review"}));
    assert!(r.unwrap_err().contains("can't ask from here"));
    linked(
        "board_schedule_update",
        json!({"schedule": "Daily review", "enabled": false}),
    )
    .unwrap();
    assert_eq!(all(&e).len(), 1);
}

#[test]
fn run_now_creates_one_ticket_and_keeps_the_next_run() {
    let e = env("auto");
    review(&e);
    let before = all(&e)[0].next_run_ms;
    let r = call(&e, "run_now", json!({"schedule": "Daily review"})).unwrap();
    assert!(r.starts_with("Created T-1 from schedule"), "{r}");
    assert_eq!(all(&e)[0].next_run_ms, before);
    assert!(call(&e, "list", json!({}))
        .unwrap()
        .contains("T-1 waits in Backlog"));
    // Its ticket is still open.
    assert!(call(&e, "run_now", json!({"schedule": "Daily review"}))
        .unwrap_err()
        .contains("T-1"));
    call(&e, "delete", json!({"schedule": "Daily review"})).unwrap();
    assert!(all(&e).is_empty());
    assert_eq!(e.eng.with_db(|db| db.tickets(P)).unwrap().len(), 1);
}

#[test]
fn a_shared_name_needs_the_number() {
    let e = env("auto");
    review(&e);
    review(&e);
    let r = call(&e, "delete", json!({"schedule": "Daily review"})).unwrap_err();
    assert!(r.contains("use the number"), "{r}");
    assert_eq!(all(&e).len(), 2);
}

#[test]
fn a_linked_run_now_is_in_the_tickets_history() {
    let e = env("auto");
    review(&e);
    let args = json!({"schedule": "Daily review"});
    e.eng
        .board_call(
            hmux_core::link_board::LINKED_CHAT,
            P,
            "board_schedule_run_now",
            &args,
        )
        .unwrap();
    let lines: Vec<Value> = e
        .eng
        .with_db(|db| db.events(P, 1))
        .unwrap()
        .into_iter()
        .filter(|ev| ev.kind == "linked_chat")
        .map(|ev| ev.payload)
        .collect();
    assert_eq!(lines, [json!({"tool": "board_schedule_run_now"})]);
}
