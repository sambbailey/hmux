//! Engine tests for schedules. A child of `engine_tests`, for its helpers.

use jiff::{civil::date, tz::TimeZone};

use super::*;
use crate::tickets::commands::trigger_list;
use crate::tickets::trigger::{Schedule, Trigger, TriggerInput};

const HOUR: u64 = 60 * 60 * 1000;

fn utc(day: i8, hour: i8) -> u64 {
    let z = TimeZone::UTC
        .to_zoned_datetime(date(2026, 12, day).at(hour, 0, 0, 0))
        .unwrap();
    u64::try_from(z.timestamp().as_millisecond()).unwrap()
}

/// A board at 27 Dec 10:00 UTC.
fn board(cfg: Value) -> Option<Env> {
    let e = env(cfg)?;
    e.host.set_now(utc(27, 10));
    Some(e)
}

fn input(schedule: Schedule) -> TriggerInput {
    TriggerInput {
        name: "Nightly QA".into(),
        schedule,
        description: "run the checks".into(),
        acceptance: "all green".into(),
        enabled: true,
    }
}

fn hours(n: u32) -> TriggerInput {
    input(Schedule::Hours { n })
}

fn daily(at: &str) -> TriggerInput {
    input(Schedule::Days {
        days: (1..=7).collect(),
        at: at.into(),
    })
}

fn add(e: &Env, i: TriggerInput) -> Trigger {
    e.eng.trigger_create(P, i).unwrap()
}

fn get(e: &Env, id: u32) -> Trigger {
    e.eng.with_db(|db| db.trigger(P, id)).unwrap().unwrap()
}

fn tickets(e: &Env) -> Vec<Ticket> {
    e.eng.with_db(|db| db.tickets(P)).unwrap()
}

fn tick_at(e: &Env, ms: u64) {
    e.host.set_now(ms);
    e.eng.trigger_tick();
    e.eng.idle();
}

#[test]
fn due_schedule_creates_and_starts_a_ticket() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    assert!(e.host.calls().contains(&HostCall::BoardChanged));
    tick_at(&e, utc(27, 15));
    assert!(tickets(&e).is_empty(), "not due yet");
    tick_at(&e, utc(27, 16));
    let t = state(&e, 1);
    assert_eq!(t.title, "Nightly QA · 27 Dec");
    assert_eq!(t.created_by, CreatedBy::Trigger(tr.id));
    assert_eq!(t.state, TicketState::InProgress);
    let after = get(&e, tr.id);
    assert_eq!(after.last_ticket_id, Some(1));
    // Anchored on the old due time, not on when the tick ran.
    assert_eq!(after.next_run_ms, Some(utc(27, 22)));
}

#[test]
fn long_downtime_creates_one() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    let late = utc(30, 17);
    tick_at(&e, late);
    tick_at(&e, late + 2_000);
    assert_eq!(tickets(&e).len(), 1);
    assert_eq!(get(&e, tr.id).next_run_ms, Some(utc(30, 22)));
}

#[test]
fn blocked_last_ticket_skips() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    tick_at(&e, utc(27, 16));
    e.eng.input(P, 1, Input::OwnerStopped).unwrap();
    assert_eq!(state(&e, 1).state, TicketState::Blocked);
    tick_at(&e, utc(27, 22));
    assert_eq!(tickets(&e).len(), 1);
    let after = get(&e, tr.id);
    assert!(after.skipped_ms.is_some_and(|ms| ms >= utc(27, 22)));
    assert_eq!(after.next_run_ms, Some(utc(28, 4)));
}

#[test]
fn off_does_nothing() {
    let Some(e) = board(json!({})) else { return };
    let mut i = hours(6);
    i.enabled = false;
    let tr = add(&e, i);
    assert_eq!(tr.next_run_ms, None);
    tick_at(&e, utc(29, 10));
    assert!(tickets(&e).is_empty());
    assert_eq!(get(&e, tr.id), tr);
}

#[test]
fn switching_on_does_not_catch_up() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    let mut i = hours(6);
    i.enabled = false;
    let off = e.eng.trigger_update(P, tr.id, i).unwrap();
    assert_eq!(off.next_run_ms, None);
    e.host.set_now(utc(29, 10));
    let on = e.eng.trigger_update(P, tr.id, hours(6)).unwrap();
    assert!(on.next_run_ms.is_some_and(|n| n >= utc(29, 16)));
    tick_at(&e, utc(29, 11));
    assert!(tickets(&e).is_empty());
}

#[test]
fn usage_limit_leaves_it_in_backlog() {
    let Some(e) = board(json!({})) else { return };
    add(&e, hours(6));
    *e.host.limited_until.lock().unwrap() = Some(u64::MAX);
    tick_at(&e, utc(27, 16));
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
}

#[test]
fn auto_start_off_leaves_it_in_backlog() {
    let Some(e) = board(json!({"auto_start": false})) else {
        return;
    };
    add(&e, hours(6));
    tick_at(&e, utc(27, 16));
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
}

#[test]
fn text_edit_keeps_the_due_time() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    tick_at(&e, utc(27, 16));
    e.host.set_now(utc(27, 18));
    let mut i = hours(6);
    i.name = "  Weekly  ".into();
    i.description = "new".into();
    let after = e.eng.trigger_update(P, tr.id, i).unwrap();
    assert_eq!(
        (after.name.as_str(), after.description.as_str()),
        ("Weekly", "new")
    );
    assert_eq!(after.next_run_ms, Some(utc(27, 22)));
    assert_eq!(after.last_ticket_id, Some(1));
    assert_eq!(get(&e, tr.id), after);
}

#[test]
fn new_schedule_moves_it() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    let after = e.eng.trigger_update(P, tr.id, hours(2)).unwrap();
    let next = after.next_run_ms.unwrap();
    assert!((utc(27, 12)..utc(27, 12) + 60_000).contains(&next));
}

#[test]
fn zone_change_moves_future_day_schedules() {
    let Some(e) = board(json!({})) else { return };
    let days = add(&e, daily("02:00"));
    let every = add(&e, hours(48));
    tick_at(&e, utc(27, 11));
    assert_eq!(get(&e, days.id).next_run_ms, Some(utc(28, 2)));
    *e.host.zone.lock().unwrap() = TimeZone::get("America/New_York").unwrap();
    tick_at(&e, utc(27, 12));
    assert_eq!(get(&e, days.id).next_run_ms, Some(utc(28, 7)));
    assert_eq!(get(&e, every.id), every);
    // Overdue when the zone changes back: it still fires, once.
    *e.host.zone.lock().unwrap() = TimeZone::UTC;
    tick_at(&e, utc(28, 8));
    tick_at(&e, utc(28, 8) + 2_000);
    assert_eq!(tickets(&e).len(), 1);
    assert_eq!(get(&e, days.id).next_run_ms, Some(utc(29, 2)));
}

#[test]
fn removed_workspace_creates_nothing() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    *e.host.project_dir.lock().unwrap() = None;
    let calls = e.host.calls();
    tick_at(&e, utc(27, 16) + HOUR);
    assert!(tickets(&e).is_empty());
    assert_eq!(get(&e, tr.id), tr);
    assert_eq!(e.host.calls(), calls);
}

#[test]
fn zone_change_leaves_a_removed_workspace_alone() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, daily("02:00"));
    tick_at(&e, utc(27, 11));
    *e.host.project_dir.lock().unwrap() = None;
    *e.host.zone.lock().unwrap() = TimeZone::get("America/New_York").unwrap();
    let calls = e.host.calls();
    tick_at(&e, utc(27, 12));
    assert_eq!(get(&e, tr.id), tr);
    assert_eq!(e.host.calls(), calls);
}

#[test]
fn one_failing_schedule_does_not_stop_the_others() {
    let Some(e) = board(json!({})) else { return };
    let mut i = hours(6);
    i.name = "Broken".into();
    let broken = add(&e, i);
    let fine = add(&e, hours(6));
    e.eng.with_db(|db| {
        db.exec(
            "CREATE TRIGGER no_broken BEFORE INSERT ON tickets WHEN NEW.title LIKE 'Broken%' \
             BEGIN SELECT RAISE(ABORT, 'broken'); END",
        )
    });
    tick_at(&e, utc(27, 17));
    assert_eq!(tickets(&e).len(), 1);
    assert_eq!(tickets(&e)[0].created_by, CreatedBy::Trigger(fine.id));
    assert_eq!(get(&e, broken.id), broken);
}

#[test]
fn run_now_refuses_while_open() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    let t = e.eng.trigger_run_now(P, tr.id).unwrap();
    assert_eq!(t.title, "Nightly QA · 27 Dec");
    assert_eq!(state(&e, t.id).state, TicketState::InProgress);
    let err = e.eng.trigger_run_now(P, tr.id).unwrap_err();
    assert_eq!(err.to_string(), "T-1 is not done yet");
    assert_eq!(get(&e, tr.id).next_run_ms, tr.next_run_ms);
}

#[test]
fn run_now_works_while_off() {
    let Some(e) = board(json!({})) else { return };
    let mut i = hours(6);
    i.enabled = false;
    let tr = add(&e, i);
    e.eng.trigger_run_now(P, tr.id).unwrap();
    assert_eq!(tickets(&e).len(), 1);
    assert_eq!(get(&e, tr.id).next_run_ms, None);
}

#[test]
fn empty_name_is_refused() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    let mut i = hours(6);
    i.name = "  ".into();
    for err in [
        e.eng.trigger_create(P, i.clone()).unwrap_err(),
        e.eng.trigger_update(P, tr.id, i).unwrap_err(),
    ] {
        assert_eq!(err.to_string(), "Give the schedule a name");
    }
    assert_eq!(e.eng.with_db(|db| db.triggers(P)).unwrap(), vec![tr]);
}

#[test]
fn bad_schedule_is_refused_even_while_off() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    let mut i = hours(0);
    i.enabled = false;
    assert!(e.eng.trigger_create(P, i.clone()).is_err());
    assert!(e.eng.trigger_update(P, tr.id, i).is_err());
    assert_eq!(e.eng.with_db(|db| db.triggers(P)).unwrap(), vec![tr]);
}

#[test]
fn delete_keeps_the_tickets() {
    let Some(e) = board(json!({})) else { return };
    let tr = add(&e, hours(6));
    e.eng.trigger_run_now(P, tr.id).unwrap();
    e.eng.trigger_delete(P, tr.id).unwrap();
    assert!(e.eng.with_db(|db| db.triggers(P)).unwrap().is_empty());
    assert_eq!(tickets(&e).len(), 1);
    assert!(e.eng.trigger_delete(P, tr.id).is_err());
}

#[test]
fn failed_auto_merge_alerts_once_and_shows_why_the_next_run_waits() {
    let Some(e) = board(json!({"reviewer_enabled": true, "reviewer_auto_merge": true})) else {
        return;
    };
    let tr = add(&e, hours(6));
    tick_at(&e, utc(27, 16));
    to_review(&e, 1, "b.txt", "b\n");
    assert_eq!(state(&e, 1).sub_status.as_deref(), Some("reviewing"));
    // The base branch can't be written: the merge fails there. (A lock
    // file would only make it wait.)
    use std::os::unix::fs::PermissionsExt;
    let heads = e.repo_path.join(".git/refs/heads");
    let mode = |m| std::fs::set_permissions(&heads, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o555);
    let pass = Input::ReviewPass {
        summary: "good".into(),
    };
    e.eng.input(P, 1, pass).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!((t.state, t.sub_status), (TicketState::Review, None));
    mode(0o755);
    assert!(has_event(&e, 1, "merge_error"));
    tick_at(&e, utc(27, 22));
    assert_eq!(tickets(&e).len(), 1);
    assert!(get(&e, tr.id).skipped_ms.is_some());
    let list = trigger_list(&e.eng, P).unwrap();
    assert_eq!(
        list.triggers[0].last.as_ref().unwrap().result,
        "merge_failed"
    );
    let alerts: Vec<HostCall> = e
        .host
        .calls()
        .into_iter()
        .filter(|c| matches!(c, HostCall::Notify { .. } | HostCall::Alert { .. }))
        .collect();
    assert!(
        matches!(
            alerts[..],
            [HostCall::Notify {
                id: 1,
                state: TicketState::Review,
                ..
            }]
        ),
        "{alerts:?}"
    );
}

#[test]
fn zone_without_a_name_is_utc_only_when_it_is() {
    let Some(e) = board(json!({})) else { return };
    let sent = |zone: TimeZone| {
        *e.host.zone.lock().unwrap() = zone;
        trigger_list(&e.eng, P).unwrap().time_zone
    };
    // jiff's stand-in when the host's zone cannot be read; it behaves as UTC.
    assert_eq!(sent(TimeZone::unknown()).as_deref(), Some("UTC"));
    assert_eq!(sent(TimeZone::fixed(jiff::tz::offset(2))), None);
    let london = TimeZone::get("Europe/London").unwrap();
    assert_eq!(sent(london).as_deref(), Some("Europe/London"));
}
