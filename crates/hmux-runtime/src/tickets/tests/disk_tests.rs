//! The disk guard: free space is faked, never filled.

use super::*;
use crate::tickets::disk_guard::FULL_HOLD_MS;

fn alerts(e: &Env) -> Vec<(String, String)> {
    e.host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::AlertOwner { title, body } => Some((title, body)),
            _ => None,
        })
        .collect()
}

fn board_changes(e: &Env) -> usize {
    e.host
        .calls()
        .iter()
        .filter(|c| matches!(c, HostCall::BoardChanged))
        .count()
}

/// A second project, its worktrees on another folder.
fn second_project(e: &Env) -> tempfile::TempDir {
    let wt = tempfile::tempdir().unwrap();
    e.eng
        .with_db(|db| config::save_override(db, Some("q"), &json!({"worktree_root": wt.path()})))
        .unwrap();
    e.eng.create("q", nt("parked", true)).unwrap();
    wt
}

#[test]
fn one_alert_for_two_projects_and_none_again_until_recovered() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.eng.create(P, nt("parked", true)).unwrap();
    let _q = second_project(&e);
    e.eng.idle();
    e.host.set_free_gb(12);
    e.eng.disk_tick();
    e.eng.disk_tick();
    let a = alerts(&e);
    assert_eq!(a.len(), 1, "{a:?}");
    assert_eq!(a[0].0, "Disk almost full: tickets wait");
    assert!(a[0].1.starts_with("12 GB free."), "{}", a[0].1);
    assert!(a[0].1.contains("at 25 GB"), "{}", a[0].1);
    assert!(e.eng.disk_low_now(P) && e.eng.disk_low_now("q"));

    // Between stop and go: still low, still one alert.
    e.host.set_free_gb(22);
    e.eng.disk_tick();
    assert!(e.eng.disk_low_now(P));
    assert_eq!(alerts(&e).len(), 1);

    e.host.set_free_gb(30);
    e.eng.disk_tick();
    assert!(!e.eng.disk_low_now(P) && !e.eng.disk_low_now("q"));
    e.host.set_free_gb(10);
    e.eng.disk_tick();
    assert_eq!(alerts(&e).len(), 2);
}

#[test]
fn a_full_disk_mark_holds_five_minutes_with_plenty_free() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.eng.create(P, nt("parked", true)).unwrap();
    e.eng.idle();
    e.host.set_now(10_000);
    e.eng.disk_was_full(P);
    assert_eq!(alerts(&e).len(), 1);
    e.eng.disk_tick();
    assert!(e.eng.disk_low(P), "1 TB free, but a write just failed");
    e.host.set_now(10_000 + FULL_HOLD_MS - 10);
    assert!(e.eng.disk_low(P));
    e.host.set_now(10_000 + FULL_HOLD_MS + 1);
    assert!(!e.eng.disk_low(P));
    assert_eq!(alerts(&e).len(), 1);
}

#[test]
fn space_back_schedules_the_project() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.eng.create(P, nt("parked", true)).unwrap();
    e.eng.idle();
    e.host.set_free_gb(5);
    let before = board_changes(&e);
    e.eng.disk_tick();
    assert_eq!(board_changes(&e), before + 1, "the board hears it got low");
    e.eng.disk_tick();
    assert_eq!(board_changes(&e), before + 1, "and only once");
    e.host.set_free_gb(26);
    e.eng.disk_tick();
    assert_eq!(board_changes(&e), before + 2, "space back runs `after`");
}

fn count(e: &Env, f: impl Fn(&HostCall) -> bool) -> usize {
    e.host.calls().iter().filter(|c| f(c)).count()
}

fn planners(e: &Env) -> usize {
    count(e, |c| matches!(c, HostCall::CreatePlannerTab { .. }))
}

fn proof_tabs(e: &Env) -> usize {
    count(e, |c| matches!(c, HostCall::CreateProofTab { .. }))
}

fn chat_ticket(e: &Env) -> u32 {
    let mut n = nt("from a chat", false);
    n.created_by = CreatedBy::Chat;
    e.eng.create(P, n).unwrap().id
}

#[test]
fn low_disk_starts_no_ticket_reviewer_planner_or_proof() {
    // A ticket.
    let Some(e) = env(json!({})) else {
        return;
    };
    e.host.set_free_gb(5);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);

    // A planner.
    chat_ticket(&e);
    e.eng.after(P);
    e.eng.idle();
    assert_eq!(planners(&e), 0);

    // A reviewer.
    let Some(e) = started(reviewer_cfg()) else {
        return;
    };
    e.host.set_free_gb(5);
    to_review(&e, 1, "b.txt", "b\n");
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("reviewing"));
    assert_eq!(reviewer_tabs(&e), 0);

    // Proof.
    let Some(e) = started(json!({"proof_enabled": true, "max_concurrent": 2})) else {
        return;
    };
    e.host.set_free_gb(5);
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.idle();
    assert_eq!(proof_tabs(&e), 0);
}

#[test]
fn they_start_when_space_is_back() {
    let Some(e) = env(json!({"reviewer_enabled": true, "max_concurrent": 2})) else {
        return;
    };
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.idle();
    e.host.set_free_gb(5);
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.create(P, nt("two", false)).unwrap();
    chat_ticket(&e);
    e.eng.disk_tick();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    assert_eq!(reviewer_tabs(&e), 0);
    assert_eq!(planners(&e), 0);

    // Between the levels: still waiting.
    e.host.set_free_gb(23);
    e.eng.disk_tick();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::Backlog);

    e.host.set_free_gb(25);
    e.eng.disk_tick();
    e.eng.idle();
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    assert_eq!(reviewer_tabs(&e), 1);
    assert_eq!(planners(&e), 1);
}

#[test]
fn a_sent_back_ticket_still_resumes() {
    let Some((e, _)) = full_board_with_a_review(json!({})) else {
        return;
    };
    reviewer_says_no(&e, 1);
    assert!(waits_for_slot(&e, 1));
    e.host.set_free_gb(5);
    to_review(&e, 2, "two.txt", "two\n");
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(state(&e, 4).state, TicketState::Backlog);
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(
        state(&e, 4).state,
        TicketState::Backlog,
        "nothing new starts"
    );
}

#[test]
fn the_owner_can_start_one_by_hand() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.host.set_free_gb(5);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    e.eng.start_if_free(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
}

#[test]
fn the_board_marks_held_tickets() {
    let Some(e) = env(json!({"max_concurrent": 1})) else {
        return;
    };
    e.eng.create(P, nt("parked", true)).unwrap();
    e.host.set_free_gb(5);
    e.eng.create(P, nt("held", false)).unwrap();
    e.eng.disk_tick();
    e.eng.idle();
    let board = crate::tickets::commands::board_state(&e.eng, P).unwrap();
    let by_id = |id: u32| board.tickets.iter().find(|t| t.id == id).unwrap();
    assert!(by_id(2).waiting_for_disk);
    assert!(
        !by_id(1).waiting_for_disk,
        "a parked ticket would not start"
    );
    let json = serde_json::to_value(by_id(2)).unwrap();
    assert_eq!(json["waitingForDisk"], json!(true));

    e.host.set_free_gb(100);
    e.eng.disk_tick();
    e.eng.idle();
    let board = crate::tickets::commands::board_state(&e.eng, P).unwrap();
    assert!(board.tickets.iter().all(|t| !t.waiting_for_disk));
}

// ---- Checks wait for disk space ----

fn checks_state(e: &Env) -> Option<ChecksState> {
    e.eng.checks_of(P, 1).map(|c| c.state)
}

/// T-1 running with `cmd` as its checks, then submitted.
fn submitted(cmd: &str, low: bool) -> Option<Env> {
    let e = env(json!({ "check_command": cmd }))?;
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    if low {
        e.host.set_free_gb(5);
    }
    e.eng.input(P, 1, submit()).unwrap();
    Some(e)
}

fn counters(e: &Env) -> (u32, u32) {
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    (run.check_failures, run.review_rounds)
}

#[test]
fn checks_wait_on_a_low_disk_and_then_pass() {
    let Some(e) = submitted("true", true) else {
        return;
    };
    wait_until("checks wait for disk", || {
        checks_state(&e) == Some(ChecksState::Disk)
    });
    let c = e.eng.checks_of(P, 1).unwrap();
    assert_eq!(c.words(0), "waiting for disk space");
    assert!(!e.eng.at_work(), "a wait for disk lets the Mac sleep");
    assert!(e.eng.detail(P, 1).unwrap().checks.is_empty());
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    e.host.set_free_gb(30);
    wait_until("review", || state(&e, 1).state == TicketState::Review);
    e.eng.idle();
    assert_eq!(e.eng.detail(P, 1).unwrap().checks.len(), 1);
}

#[test]
fn exit_75_with_the_line_is_a_wait() {
    let mark = tempfile::tempdir().unwrap();
    let mark = mark.path().join("ran");
    let cmd = format!(
        "if [ -f '{m}' ]; then exit 0; fi; touch '{m}'; \
         echo 'hmux: waiting for disk space: 12 GB free, full checks start at 25 GB'; exit 75",
        m = mark.display()
    );
    let Some(e) = submitted(&cmd, false) else {
        return;
    };
    wait_until("the first run", || mark.exists());
    wait_until("checks wait for disk", || {
        checks_state(&e) == Some(ChecksState::Disk)
    });
    assert!(e.eng.detail(P, 1).unwrap().checks.is_empty(), "no record");
    assert_eq!(counters(&e), (0, 0));
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    // The full-disk mark holds five minutes.
    e.host.set_now(e.eng.host().now_ms() + FULL_HOLD_MS + 1);
    wait_until("review", || state(&e, 1).state == TicketState::Review);
    e.eng.idle();
    let d = e.eng.detail(P, 1).unwrap();
    assert_eq!(d.checks.len(), 1);
    assert_eq!(d.checks[0].exit_code, Some(0));
    assert_eq!(counters(&e), (0, 0));
}

#[test]
fn exit_75_without_the_line_is_a_failure() {
    let Some(e) = submitted("echo something else; exit 75", false) else {
        return;
    };
    e.eng.idle();
    assert_eq!(counters(&e).0, 1);
    assert_eq!(e.eng.detail(P, 1).unwrap().checks.len(), 1);
}

#[test]
fn no_space_in_the_output_with_room_free_is_a_failure() {
    let Some(e) = submitted("echo 'write: No space left on device'; exit 1", false) else {
        return;
    };
    e.eng.idle();
    assert_eq!(counters(&e).0, 1);
    assert!(!e.eng.disk_low_now(P));
}

/// A ticket at its checks cannot be reset, stopped or deleted (`busy`): what
/// ends a wait for disk space is its checks being called off (a send-back's
/// `StopChecks`, a new submit), which takes a new check turn. The waiting
/// check gives up with nothing recorded.
#[test]
fn a_reset_ends_the_wait() {
    let Some(e) = submitted("true", true) else {
        return;
    };
    wait_until("checks wait for disk", || {
        checks_state(&e) == Some(ChecksState::Disk)
    });
    e.eng.next_check_turn(P, 1);
    wait_until("the wait ends", || e.eng.check_entries(None).is_empty());
    e.eng.idle();
    assert!(e.eng.detail(P, 1).unwrap().checks.is_empty());
    assert_eq!(counters(&e), (0, 0));
}
