use std::collections::VecDeque;

use super::store::NewPhone;
use super::*;

/// Answers with `next`, then with success; keeps what was sent.
#[derive(Default)]
struct Rec {
    sent: Mutex<Vec<(String, Message)>>,
    next: Mutex<VecDeque<PushError>>,
}

impl Push for Rec {
    fn send(&self, to: &Target, msg: Message) -> Result<(), PushError> {
        lock(&self.sent).push((to.token.clone(), msg));
        lock(&self.next).pop_front().map_or(Ok(()), Err)
    }
}

struct World {
    dir: tempfile::TempDir,
    a: PhoneAlerts,
    push: Rec,
    t0: Instant,
}

fn new_phone(id: &str) -> NewPhone {
    NewPhone {
        phone_id: id.into(),
        name: "iPhone".into(),
        token: "0a".into(),
        sandbox: true,
    }
}

impl World {
    /// One phone, registered with nothing open; the owner is here at 0 s.
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let t0 = Instant::now();
        let a = PhoneAlerts::load_at(dir.path().join("phones.json"), t0);
        a.register(new_phone("p"), &BTreeSet::new()).unwrap();
        World {
            dir,
            a,
            push: Rec::default(),
            t0,
        }
    }

    fn at(&self, s: u64) -> Instant {
        self.t0 + Duration::from_secs(s)
    }

    fn here(&self, s: u64) {
        self.a.owner_here_at(self.at(s));
    }

    fn left(&self) {
        self.a.owner_left();
    }

    fn tick(&self, s: u64, open: &[&str]) -> bool {
        let open = open.iter().map(|k| k.to_string()).collect();
        self.a.tick(self.at(s), &open, false, &self.push)
    }

    /// Every second from `from` to `to`; the seconds something was sent.
    fn run(&self, from: u64, to: u64, open: &[&str]) -> Vec<(u64, Message)> {
        let mut out = vec![];
        for s in from..=to {
            self.tick(s, open);
            out.extend(self.sent().into_iter().map(|m| (s, m)));
        }
        out
    }

    fn sent(&self) -> Vec<Message> {
        std::mem::take(&mut *lock(&self.push.sent))
            .into_iter()
            .map(|(_, m)| m)
            .collect()
    }

    fn fails(&self, e: &[PushError]) {
        lock(&self.push.next).extend(e.iter().cloned());
    }

    fn error(&self) -> Option<String> {
        self.a.view().phones[0].error.clone()
    }

    fn restart(&mut self, s: u64) {
        self.a = PhoneAlerts::load_at(self.dir.path().join("phones.json"), self.at(s));
    }
}

use Message::Waiting;

#[test]
fn at_the_mac_nothing_is_sent() {
    let w = World::new();
    for s in (0..600).step_by(15) {
        w.here(s);
        w.tick(s, &["k"]);
    }
    assert_eq!(w.sent(), []);
}

#[test]
fn a_held_question_is_sent_once_the_owner_is_away() {
    let w = World::new();
    w.here(60);
    assert_eq!(w.run(0, 600, &["k"]), [(180, Waiting(1))]);
}

/// Locking the Mac says so; only a Mac that went silent takes two minutes.
#[test]
fn a_locked_mac_is_away_at_once() {
    let w = World::new();
    w.here(60);
    assert_eq!(w.run(60, 70, &["k"]), []);
    w.left();
    assert_eq!(w.run(71, 300, &["k"]), [(71, Waiting(1))]);
    w.here(300);
    assert_eq!(w.run(301, 400, &["k", "k2"]), []);
}

#[test]
fn a_phone_can_answer_only_when_there_is_one_and_alerts_are_on() {
    let w = World::new();
    assert!(w.a.alerting());
    w.a.sync(false, vec![]);
    assert!(!w.a.alerting());
    w.a.sync(true, vec!["p".into()]);
    assert!(!w.a.alerting());
}

#[test]
fn back_before_two_minutes_starts_the_wait_again() {
    let w = World::new();
    assert_eq!(w.run(0, 119, &["k"]), []);
    w.here(119);
    assert_eq!(w.run(120, 300, &["k"]), [(239, Waiting(1))]);
}

#[test]
fn answered_while_held_sends_nothing() {
    let w = World::new();
    assert_eq!(w.run(0, 100, &["k"]), []);
    assert_eq!(w.run(101, 400, &[]), []);
}

#[test]
fn two_questions_give_one_alert() {
    let w = World::new();
    assert_eq!(w.run(0, 300, &["k1", "k2"]), [(120, Waiting(2))]);
}

#[test]
fn a_new_question_while_away_alerts_again() {
    let w = World::new();
    assert_eq!(w.run(0, 200, &["k1"]), [(120, Waiting(1))]);
    assert_eq!(w.run(201, 300, &["k1", "k2"]), [(201, Waiting(2))]);
}

#[test]
fn coming_back_and_leaving_does_not_repeat_a_told_question() {
    let w = World::new();
    assert_eq!(w.run(0, 200, &["k"]).len(), 1);
    w.here(200);
    assert_eq!(w.run(201, 600, &["k"]), []);
}

#[test]
fn a_restart_does_not_repeat() {
    let mut w = World::new();
    assert_eq!(w.run(0, 200, &["k"]).len(), 1);
    w.restart(200);
    assert_eq!(w.run(200, 600, &["k"]), []);
}

/// Its tabs are not back yet at the first looks.
#[test]
fn a_restart_that_finds_its_questions_late_does_not_repeat() {
    let mut w = World::new();
    assert_eq!(w.run(0, 200, &["k"]).len(), 1);
    w.restart(200);
    assert_eq!(w.run(200, 290, &[]), []);
    assert_eq!(w.run(291, 900, &["k"]), []);
}

/// Only a question that stayed away is a new one when it comes.
#[test]
fn a_question_gone_for_two_minutes_is_forgotten() {
    let w = World::new();
    assert_eq!(w.run(0, 200, &["k"]).len(), 1);
    assert_eq!(w.run(201, 321, &[]), []);
    assert_eq!(w.run(322, 400, &["k"]), [(322, Waiting(1))]);
}

/// The phone registers, and has seen "new", while a test is on its way.
#[test]
fn what_is_seen_during_a_slow_test_stays_seen() {
    struct Slow<'a>(&'a PhoneAlerts);
    impl Push for Slow<'_> {
        fn send(&self, _: &Target, _: Message) -> Result<(), PushError> {
            let open = BTreeSet::from(["new".to_string()]);
            self.0.register(new_phone("p"), &open).unwrap();
            Ok(())
        }
    }
    let w = World::new();
    w.a.ask_test("p").unwrap();
    w.a.tick(w.at(120), &BTreeSet::new(), false, &Slow(&w.a));
    assert_eq!(w.run(121, 200, &["new"]), []);
}

/// The Mac app needs a moment to connect again and say "here".
#[test]
fn a_restart_counts_as_here_for_two_minutes() {
    let mut w = World::new();
    w.restart(1000);
    assert_eq!(w.run(1000, 1200, &["k"]), [(1120, Waiting(1))]);
}

#[test]
fn a_failed_send_is_tried_again_and_sent_once() {
    let w = World::new();
    let no = PushError::Retry("Could not reach Apple.".into());
    w.fails(&[no.clone(), no]);
    let sent = w.run(120, 125, &["k"]);
    assert_eq!(sent, [(120, Waiting(1))]);
    assert_eq!(w.error().as_deref(), Some("Could not reach Apple."));
    let sent = w.run(126, 900, &["k"]);
    assert_eq!(sent, [(150, Waiting(1)), (210, Waiting(1))]);
    assert_eq!(w.error(), None);
}

#[test]
fn retries_are_never_more_than_five_minutes_apart() {
    let w = World::new();
    let no = PushError::Retry("no".into());
    w.fails(&vec![no; 8]);
    let at: Vec<u64> = w.run(120, 2000, &["k"]).into_iter().map(|x| x.0).collect();
    let gaps: Vec<u64> = at.windows(2).map(|p| p[1] - p[0]).collect();
    assert_eq!(gaps, [30, 60, 120, 240, 300, 300, 300, 300]);
}

#[test]
fn answered_before_the_retry_sends_nothing() {
    let w = World::new();
    w.fails(&[PushError::Retry("no".into())]);
    assert_eq!(w.run(120, 125, &["k"]).len(), 1);
    assert_eq!(w.run(126, 600, &[]), []);
}

#[test]
fn back_at_the_mac_before_the_retry_waits_again() {
    let w = World::new();
    w.fails(&[PushError::Retry("no".into())]);
    assert_eq!(w.run(120, 125, &["k"]).len(), 1);
    w.here(130);
    assert_eq!(w.run(130, 400, &["k"]), [(250, Waiting(1))]);
}

#[test]
fn a_refused_send_waits_for_the_next_question() {
    let w = World::new();
    w.fails(&[PushError::Refused("revoked".into())]);
    assert_eq!(w.run(0, 600, &["k1"]), [(120, Waiting(1))]);
    assert_eq!(w.error().as_deref(), Some("revoked"));
    assert_eq!(w.run(601, 900, &["k1", "k2"]), [(601, Waiting(2))]);
    assert_eq!(w.error(), None);
}

#[test]
fn gone_forgets_the_phone_without_marking_it_removed() {
    let w = World::new();
    w.fails(&[PushError::Gone]);
    assert!(w.tick(120, &["k"]));
    let v = w.a.view();
    assert!(v.phones.is_empty() && v.removed.is_empty());
}

#[test]
fn off_sends_nothing_and_switching_on_does_not_flood() {
    let w = World::new();
    w.a.sync(false, vec![]);
    assert_eq!(w.run(0, 300, &["k1"]), []);
    w.a.sync(true, vec![]);
    assert_eq!(w.run(301, 400, &["k1"]), []);
    assert_eq!(w.run(401, 500, &["k1", "k2"]), [(401, Waiting(2))]);
}

#[test]
fn everything_stopped_sends_nothing() {
    let w = World::new();
    let open = BTreeSet::from(["k".to_string()]);
    w.a.tick(w.at(500), &open, true, &w.push);
    assert_eq!(w.sent(), []);
}

#[test]
fn a_test_goes_out_at_the_mac_and_once() {
    let w = World::new();
    w.here(0);
    w.a.ask_test("p").unwrap();
    assert!(w.tick(1, &["k"]));
    assert_eq!(w.sent(), [Message::Test]);
    assert!(w.a.view().phones[0].last_alert_ms.is_some());
    w.fails(&[PushError::Retry("no".into())]);
    w.a.ask_test("p").unwrap();
    w.tick(2, &["k"]);
    assert_eq!(w.sent(), [Message::Test]);
    assert_eq!(w.error().as_deref(), Some("no"));
    assert_eq!(w.run(3, 100, &["k"]), []);
}

#[test]
fn a_look_that_changes_nothing_says_so() {
    let w = World::new();
    assert!(!w.tick(1, &["k"]));
    assert!(w.tick(120, &["k"]));
    assert!(!w.tick(121, &["k"]));
}

/// Its owner removes the phone, or it registers, while Apple is slow.
#[test]
fn a_slow_send_does_not_block_registering() {
    struct Slow<'a>(&'a PhoneAlerts);
    impl Push for Slow<'_> {
        fn send(&self, _: &Target, _: Message) -> Result<(), PushError> {
            self.0.sync(true, vec!["p".into()]);
            self.0
                .register(new_phone("q"), &BTreeSet::from(["k".to_string()]))
                .unwrap();
            Ok(())
        }
    }
    let w = World::new();
    let open = BTreeSet::from(["k".to_string()]);
    w.a.tick(w.at(120), &open, false, &Slow(&w.a));
    let v = w.a.view();
    assert_eq!(v.phones.len(), 1);
    assert_eq!(
        (v.phones[0].id.as_str(), v.phones[0].last_alert_ms),
        ("q", None)
    );
}
