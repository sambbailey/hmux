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

/// Projects without a `worktree_root` share one volume entry. When another
/// caller sees the space come back first, the tick still schedules both.
#[test]
fn space_seen_back_by_someone_else_still_starts_both_projects() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.host.set_free_gb(5);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.create("q", nt("y", false)).unwrap();
    e.eng.idle();
    e.eng.disk_tick();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    assert_eq!(
        e.eng.detail("q", 1).unwrap().ticket.state,
        TicketState::Backlog
    );
    e.host.set_free_gb(30);
    assert!(!e.eng.disk_low(P), "seen back first, not by the tick");
    e.eng.disk_tick();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(
        e.eng.detail("q", 1).unwrap().ticket.state,
        TicketState::InProgress
    );
    assert_eq!(alerts(&e).len(), 1);
}

/// The board hears of a low disk even when a schedule saw it first.
#[test]
fn low_seen_first_by_a_schedule_still_tells_the_board() {
    let Some(e) = env(json!({})) else {
        return;
    };
    e.eng.create(P, nt("parked", true)).unwrap();
    e.eng.idle();
    e.host.set_free_gb(5);
    assert!(e.eng.disk_low(P));
    let before = board_changes(&e);
    e.eng.disk_tick();
    assert_eq!(board_changes(&e), before + 1);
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
fn npm_out_of_space_below_the_stop_level_is_a_wait() {
    let d = tempfile::tempdir().unwrap();
    let (ran, gate) = (d.path().join("ran"), d.path().join("gate"));
    // The first run waits for the gate, then fails as npm does on a full disk.
    let cmd = format!(
        "if [ -f '{r}' ]; then exit 0; fi; touch '{r}'; \
         while [ ! -f '{g}' ]; do sleep 0.05; done; \
         echo 'npm error code ENOSPC'; echo 'npm error nospc ENOSPC: no space left on device, write'; exit 1",
        r = ran.display(),
        g = gate.display()
    );
    let Some(e) = submitted(&cmd, false) else {
        return;
    };
    wait_until("the first run", || ran.exists());
    e.host.set_free_gb(12);
    std::fs::write(&gate, "").unwrap();
    wait_until("checks wait for disk", || {
        checks_state(&e) == Some(ChecksState::Disk)
    });
    assert!(e.eng.detail(P, 1).unwrap().checks.is_empty(), "no record");
    assert_eq!(counters(&e), (0, 0));
    e.host.set_free_gb(30);
    e.host.set_now(e.eng.host().now_ms() + FULL_HOLD_MS + 1);
    wait_until("review", || state(&e, 1).state == TicketState::Review);
    e.eng.idle();
    assert_eq!(counters(&e), (0, 0));
}

/// Writes the gate file when dropped.
struct OpenOnDrop<'a>(&'a Path);

impl Drop for OpenOnDrop<'_> {
    fn drop(&mut self) {
        let _ = std::fs::write(self.0, "");
    }
}

/// A check waiting for disk space sees the space back before the tick. A
/// ticket held in Backlog still starts at the tick, while those checks run.
#[test]
fn a_waiting_check_seeing_space_first_does_not_hold_the_backlog() {
    let d = tempfile::tempdir().unwrap();
    let gate = d.path().join("gate");
    let cmd = format!("while [ ! -f '{}' ]; do sleep 0.05; done", gate.display());
    let Some(e) = env(json!({ "check_command": cmd, "max_concurrent": 2 })) else {
        return;
    };
    // Dropped before `e`: a failing assert still lets the check end.
    let _open = OpenOnDrop(&gate);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    e.host.set_free_gb(5);
    e.eng.input(P, 1, submit()).unwrap();
    wait_until("checks wait for disk", || {
        checks_state(&e) == Some(ChecksState::Disk)
    });
    e.eng.create(P, nt("held", false)).unwrap();
    e.eng.disk_tick();
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    e.host.set_free_gb(30);
    wait_until("the check sees the space", || {
        checks_state(&e) == Some(ChecksState::Running)
    });
    e.eng.disk_tick();
    wait_until("the held ticket starts", || {
        state(&e, 2).state == TicketState::InProgress
    });
    assert_eq!(
        checks_state(&e),
        Some(ChecksState::Running),
        "checks still on"
    );
    std::fs::write(&gate, "").unwrap();
    wait_until("review", || state(&e, 1).state == TicketState::Review);
    e.eng.idle();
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

// ---- A failed start goes back to Backlog ----

const NO_SPACE: &str = "fatal: could not create work tree dir: No space left on device";

/// A setup command that logs each run to `log` and fails as `fails` says.
fn setup(log: &Path, fails: &str) -> String {
    format!("echo run >> '{}'; {fails}", log.display())
}

fn runs(log: &Path) -> usize {
    std::fs::read_to_string(log).map_or(0, |s| s.lines().count())
}

fn set_setup(e: &Env, cmd: &str) {
    e.eng
        .with_db(|db| config::save_override(db, Some(P), &json!({ "setup_command": cmd })))
        .unwrap();
}

/// T-1 and T-2 queued with one slot, on a disk that fails T-1's start.
fn full_disk_start() -> Option<(Env, tempfile::TempDir)> {
    full_disk_start_saying(NO_SPACE)
}

/// [`full_disk_start`], the setup printing `said` before it fails.
fn full_disk_start_saying(said: &str) -> Option<(Env, tempfile::TempDir)> {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("log");
    let cmd = setup(&log, &format!("echo '{said}'; exit 1"));
    let e = env(json!({"max_concurrent": 1, "setup_command": cmd}))?;
    e.eng.create(P, nt("one", false)).unwrap();
    e.eng.create(P, nt("two", false)).unwrap();
    e.eng.idle();
    Some((e, d))
}

#[test]
fn a_full_disk_start_returns_to_backlog_and_the_second_does_not_start() {
    let Some((e, d)) = full_disk_start() else {
        return;
    };
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Backlog);
    let r = t.blocked_reason.unwrap();
    assert!(
        r.starts_with("disk: setup failed") && r.contains(NO_SPACE),
        "{r}"
    );
    assert_eq!(state(&e, 2).state, TicketState::Backlog);
    assert_eq!(runs(&d.path().join("log")), 1, "one start, no chain");
    assert!(e.eng.disk_low_now(P));
    assert_eq!(alerts(&e).len(), 1);
    assert!(has_event(&e, 1, "start_failed"));
    // Not one alert per ticket either.
    assert!(!e
        .host
        .calls()
        .iter()
        .any(|c| matches!(c, HostCall::NotifyPlanning { .. })));
    e.eng.disk_tick();
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(
        runs(&d.path().join("log")),
        1,
        "no loop while the mark holds"
    );
}

/// What `npm ci` prints on a full disk: Node's lower-case words.
const NPM_NO_SPACE: &str = "npm error code ENOSPC npm error syscall write npm error errno -28 npm error nospc ENOSPC: no space left on device, write";

#[test]
fn a_full_disk_in_npm_words_is_a_full_disk_too() {
    let Some((e, d)) = full_disk_start_saying(NPM_NO_SPACE) else {
        return;
    };
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Backlog);
    let r = t.blocked_reason.unwrap();
    assert!(r.starts_with("disk: setup failed"), "{r}");
    assert_eq!(state(&e, 2).state, TicketState::Backlog, "the second waits");
    assert_eq!(runs(&d.path().join("log")), 1);
    assert!(e.eng.disk_low_now(P));
}

/// Linux says ENOSPC when it runs out of file watchers: that is a failed
/// start, not a full disk.
#[test]
fn out_of_file_watchers_is_not_a_full_disk() {
    let Some((e, _d)) = full_disk_start_saying(
        "Error: ENOSPC: System limit for number of file watchers reached, watch",
    ) else {
        return;
    };
    let r = state(&e, 1).blocked_reason.unwrap();
    assert!(r.starts_with("start:"), "{r}");
    assert!(!e.eng.disk_low_now(P));
    assert!(alerts(&e).is_empty());
}

#[test]
fn it_starts_again_once_there_is_room() {
    let Some((e, _d)) = full_disk_start() else {
        return;
    };
    set_setup(&e, "true");
    e.host.set_now(e.eng.host().now_ms() + FULL_HOLD_MS + 1);
    e.eng.disk_tick();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::InProgress);
    assert_eq!(t.blocked_reason, None);
    assert!(e.eng.detail(P, 1).unwrap().run.is_some());
    assert_eq!(state(&e, 2).state, TicketState::Backlog, "one slot");
}

#[test]
fn a_failed_setup_waits_for_the_owner_while_the_next_ticket_starts() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("log");
    let cmd = setup(
        &log,
        r#"case "$PWD" in *alpha*) echo npm ci failed; exit 3;; esac"#,
    );
    let Some(e) = env(json!({"max_concurrent": 2, "setup_command": cmd})) else {
        return;
    };
    e.eng.create(P, nt("alpha", false)).unwrap();
    e.eng.idle();
    e.eng.create(P, nt("beta", false)).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Backlog);
    let r = t.blocked_reason.unwrap();
    assert!(r.starts_with("start: setup failed: npm ci failed"), "{r}");
    assert_eq!(state(&e, 2).state, TicketState::InProgress);
    assert!(!e.eng.disk_low_now(P));
    let told: Vec<_> = e
        .host
        .calls()
        .into_iter()
        .filter_map(|c| match c {
            HostCall::NotifyPlanning {
                id, title, body, ..
            } => Some((id, title, body)),
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!((told[0].0, told[0].1.as_str()), (1, "T-1 couldn't start"));
    assert!(told[0].2.contains("npm ci failed"));

    // A free slot does not start it again: it waits for the owner.
    e.eng.schedule(P);
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    assert_eq!(runs(&log), 2, "alpha once, beta once");
    set_setup(&e, "true");
    e.eng.start_if_free(P, 1).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::InProgress, "the owner's Start works");
    assert_eq!(t.blocked_reason, None);
}

#[test]
fn a_failed_start_keeps_the_approved_plan() {
    let Some(e) = env(json!({"auto_start": false, "setup_command": "exit 3"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    let step = crate::tickets::PlanStep {
        n: 1,
        title: "s".into(),
        files: vec![],
        new_files: vec![],
        change: "c".into(),
        check: "k".into(),
        sub: None,
        status: crate::tickets::StepStatus::Todo,
        note: String::new(),
    };
    e.eng
        .with_db(|db| {
            db.set_design(P, 1, "the design")?;
            db.set_plan(P, 1, &[step])?;
            db.transition(P, 1, |t| {
                t.plan_approved_ms = Some(5);
                Ok(vec![])
            })
        })
        .unwrap();
    e.eng.start_if_free(P, 1).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Backlog);
    assert_eq!(t.plan.len(), 1);
    assert_eq!(t.plan_approved_ms, Some(5));
    assert_eq!(t.design, "the design");
}

fn hmux_branches(repo: &Path) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["branch", "--list", "hmux/*"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn it_leaves_no_worktree_branch_or_tab() {
    let Some(e) = env(json!({"setup_command": "exit 3"})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    let left: Vec<_> = std::fs::read_dir(e._wt.path()).unwrap().collect();
    assert!(left.is_empty(), "{left:?}");
    let branches = hmux_branches(&e.repo_path);
    assert!(branches.is_empty(), "{branches}");
    assert_eq!(count(&e, |c| matches!(c, HostCall::CreateTab { .. })), 0);

    // A worktree that git cannot make: nothing is left either.
    let Some(e) = env(json!({})) else {
        return;
    };
    let blocker = e._wt.path().join("file");
    std::fs::write(&blocker, "").unwrap();
    e.eng
        .with_db(|db| {
            config::save_override(db, Some(P), &json!({"worktree_root": blocker.join("wt")}))
        })
        .unwrap();
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Backlog);
    assert!(t.blocked_reason.unwrap().starts_with("start: "));
    assert!(hmux_branches(&e.repo_path).is_empty());
    assert_eq!(count(&e, |c| matches!(c, HostCall::CreateTab { .. })), 0);
}

#[test]
fn a_failed_database_write_is_tried_again() {
    let Some(e) = env(json!({"setup_command": "exit 3"})) else {
        return;
    };
    e.eng.with_db(|db| {
        db.exec(
            "CREATE TRIGGER t49 BEFORE UPDATE ON tickets \
             WHEN NEW.blocked_reason LIKE 'start:%' \
             BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END;",
        )
    });
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress);
    assert_eq!(lock(&e.eng.inner.start_retry).len(), 1);
    e.eng.disk_tick();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::InProgress, "still failing");
    e.eng.with_db(|db| db.exec("DROP TRIGGER t49;"));
    e.eng.disk_tick();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Backlog);
    assert!(t.blocked_reason.unwrap().starts_with("start: setup failed"));
    assert!(lock(&e.eng.inner.start_retry).is_empty());
}

#[test]
fn a_ticket_cut_off_before_its_run_goes_back_to_backlog_at_restart() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng
        .with_db(|db| {
            db.transition(P, 1, |t| {
                t.state = TicketState::InProgress;
                Ok(vec![])
            })
        })
        .unwrap();
    e.eng.reconcile_all();
    e.eng.idle();
    let t = state(&e, 1);
    assert_eq!(t.state, TicketState::Backlog);
    assert_eq!(
        t.blocked_reason.as_deref(),
        Some("start: hmux restarted before the ticket started")
    );
}

// ---- Finished and reset tickets leave no folder ----

/// `target/` ignored on main, so every worktree has it as an ignored folder.
fn ignore_target(e: &Env) {
    std::fs::write(e.repo_path.join(".gitignore"), "target/\n").unwrap();
    run_git(&e.repo_path, &["add", ".gitignore"]);
    run_git(&e.repo_path, &["commit", "-q", "-m", "ignore target"]);
}

/// A build folder in the ticket's worktree, as a check run leaves one.
fn built(run: &crate::tickets::Run) {
    let t = run.worktree_path.join("target/debug");
    std::fs::create_dir_all(&t).unwrap();
    std::fs::write(t.join("hmux"), vec![1u8; 4096]).unwrap();
}

#[test]
fn a_merged_ticket_leaves_no_worktree_or_target() {
    let Some(e) = env(json!({})) else { return };
    ignore_target(&e);
    e.eng.create(P, nt("Add widget", false)).unwrap();
    e.eng.idle();
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    built(&run);
    to_review(&e, 1, "b.txt", "b\n");
    e.eng.approve(P, 1).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Done);
    assert!(!run.worktree_path.exists(), "worktree and its target/ gone");
    assert!(!branch_exists(&e, &run.branch));
}

#[test]
fn a_reset_ticket_leaves_none() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    ignore_target(&e);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.input(P, 1, Input::Start).unwrap();
    e.eng.idle();
    let run = e.eng.detail(P, 1).unwrap().run.unwrap();
    built(&run);
    work(&e, 1, "w.txt", "w\n");
    e.eng.input(P, 1, Input::ResetToBacklog).unwrap();
    e.eng.idle();
    assert_eq!(state(&e, 1).state, TicketState::Backlog);
    assert!(!run.worktree_path.exists(), "worktree and its target/ gone");
    assert!(!branch_exists(&e, &run.branch));
}

#[test]
fn one_left_by_a_kill_goes_at_the_next_start() {
    let Some(e) = env(json!({"auto_start": false})) else {
        return;
    };
    ignore_target(&e);
    e.eng.create(P, nt("x", false)).unwrap();
    e.eng.input(P, 1, Input::Start).unwrap();
    e.eng.idle();
    let mut run = e.eng.detail(P, 1).unwrap().run.unwrap();
    built(&run);
    // hmux was killed after the reset ended the run, before the worktree went.
    run.ended_ms = Some(1);
    e.eng
        .with_db(|db| {
            db.update_run(&run)?;
            db.transition(P, 1, |t| {
                t.state = TicketState::Backlog;
                Ok(vec![])
            })
        })
        .unwrap();
    assert!(run.worktree_path.exists());
    e.eng.reconcile_all();
    e.eng.idle();
    assert!(!run.worktree_path.exists(), "worktree and its target/ gone");
    assert!(!branch_exists(&e, &run.branch));
}
