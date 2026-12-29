use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

use hmux_runtime::notify::TicketRef;

use super::*;

struct FakeClock {
    start: Instant,
    past: Mutex<Duration>,
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.start + *self.past.lock().unwrap()
    }
}

#[derive(Clone, Default)]
struct Opens(Arc<AtomicUsize>);

impl Opener for Opens {
    fn open(&self) {
        self.0.fetch_add(1, SeqCst);
    }
}

#[derive(Default)]
struct FakeServer {
    quiet: AtomicBool,
    /// No longer in need of the owner.
    over: Mutex<Vec<About>>,
    /// (title, alert id) of what went to the clients.
    sent: Mutex<Vec<(String, Option<String>)>>,
}

impl Server for FakeServer {
    fn quiet(&self) -> bool {
        self.quiet.load(SeqCst)
    }
    fn still_needed(&self, about: &About) -> bool {
        !self.over.lock().unwrap().contains(about)
    }
    fn send(&self, banner: &Banner, alert_id: Option<&str>) {
        let sent = (banner.title.clone(), alert_id.map(str::to_string));
        self.sent.lock().unwrap().push(sent);
    }
}

struct Fx {
    clock: Arc<FakeClock>,
    opens: Opens,
    server: Arc<FakeServer>,
    a: Attention,
}

impl Fx {
    /// A server that has just started.
    fn new() -> Fx {
        let clock = Arc::new(FakeClock {
            start: Instant::now(),
            past: Mutex::default(),
        });
        let opens = Opens::default();
        let server = Arc::new(FakeServer::default());
        let a = Attention::new(Box::new(opens.clone()), clock.clone());
        a.attach(server.clone());
        Fx {
            clock,
            opens,
            server,
            a,
        }
    }

    /// One that has been up without an app for long.
    fn alone() -> Fx {
        let f = Fx::new();
        f.pass(60);
        f
    }

    /// `secs` go by, with two ticks in each.
    fn pass(&self, secs: u64) {
        for _ in 0..secs * 2 {
            *self.clock.past.lock().unwrap() += Duration::from_millis(500);
            self.a.tick();
        }
    }

    fn opens(&self) -> usize {
        self.opens.0.load(SeqCst)
    }

    fn sent(&self) -> Vec<(String, Option<String>)> {
        std::mem::take(&mut *self.server.sent.lock().unwrap())
    }

    /// The titles sent since the last look.
    fn titles(&self) -> Vec<String> {
        self.sent().into_iter().map(|(t, _)| t).collect()
    }
}

fn raised(title: &str, needs_owner: Option<About>) -> Banner {
    let ticket = match &needs_owner {
        Some(About::Ticket(t)) => Some(t.clone()),
        _ => None,
    };
    Banner {
        agent_id: "a1".into(),
        title: title.into(),
        body: "b".into(),
        sound: true,
        tone: Default::default(),
        ticket,
        needs_owner,
    }
}

fn agent(id: &str) -> About {
    About::Agent(id.into())
}

fn ticket(id: u32) -> About {
    About::Ticket(TicketRef {
        workspace_id: "w1".into(),
        ticket_id: id,
    })
}

#[test]
fn an_ask_with_no_app_opens_it_and_the_alert_follows() {
    for about in [agent("a1"), ticket(4), About::Everyone] {
        let f = Fx::alone();
        f.a.raised(raised("asks", Some(about.clone())));
        f.a.tick();
        assert_eq!(f.opens(), 1, "{about:?}");
        f.sent();
        f.a.link_up();
        f.a.tick();
        let sent = f.sent();
        assert_eq!(sent.len(), 1, "{about:?}");
        assert_eq!(sent[0].0, "asks");
        f.a.shown(sent[0].1.as_deref().unwrap());
        // Shown: nothing is left for the next link, nor to open hmux for.
        f.a.link_down();
        f.pass(60);
        f.a.link_up();
        f.a.tick();
        assert_eq!((f.opens(), f.sent()), (1, vec![]), "{about:?}");
    }
}

#[test]
fn a_finished_agent_a_review_and_a_usage_alert_open_nothing() {
    let f = Fx::alone();
    for title in ["Finished", "T-4 ready for review", "Usage"] {
        f.a.raised(raised(title, None));
        assert_eq!(f.sent(), [(title.to_string(), None)], "sent as ever");
    }
    f.pass(60);
    f.a.link_up();
    f.pass(1);
    assert_eq!((f.opens(), f.sent()), (0, vec![]));
}

#[test]
fn a_connected_app_is_never_opened() {
    let f = Fx::alone();
    f.a.link_up();
    f.a.raised(raised("asks", Some(agent("a1"))));
    assert_eq!(f.titles(), ["asks"]);
    f.pass(120);
    // Its next link can be up before the end of this one is noticed.
    f.a.link_up();
    f.a.link_down();
    f.pass(120);
    assert_eq!(f.opens(), 0);
}

#[test]
fn a_server_start_or_a_lost_link_waits_20_s() {
    let f = Fx::new();
    f.a.raised(raised("asks", Some(agent("a1"))));
    f.pass(19);
    assert_eq!(f.opens(), 0);
    f.pass(1);
    assert_eq!(f.opens(), 1);

    let f = Fx::alone();
    f.a.link_up();
    f.pass(60);
    f.a.link_down();
    f.a.raised(raised("asks", Some(agent("a1"))));
    f.pass(19);
    assert_eq!(f.opens(), 0);
    f.pass(1);
    assert_eq!(f.opens(), 1);
}

#[test]
fn the_wait_after_a_start_counts_from_when_an_app_can_connect() {
    let f = Fx::alone();
    let a = Attention::new(Box::new(f.opens.clone()), f.clock.clone());
    a.raised(raised("asks", Some(agent("a1"))));
    *f.clock.past.lock().unwrap() += GRACE;
    a.tick();
    a.attach(f.server.clone());
    a.tick();
    assert_eq!(f.opens(), 0);
    *f.clock.past.lock().unwrap() += GRACE;
    a.tick();
    assert_eq!(f.opens(), 1);
}

#[test]
fn opening_is_tried_6_times_then_waits_for_a_new_alert() {
    let f = Fx::alone();
    f.a.raised(raised("one", Some(agent("a1"))));
    f.a.tick();
    for tried in 1..=6 {
        assert_eq!(f.opens(), tried);
        f.pass(1);
        assert_eq!(f.opens(), tried, "2 s apart");
        f.pass(1);
    }
    f.pass(120);
    assert_eq!(f.opens(), 6);
    f.a.raised(raised("two", Some(agent("a2"))));
    f.a.tick();
    assert_eq!(f.opens(), 7);
    // The app has come up: no more tries, also when it goes again at once.
    f.a.link_up();
    f.a.link_down();
    f.pass(120);
    assert_eq!(f.opens(), 7);
}

#[test]
fn an_alert_that_is_no_longer_needed_is_dropped() {
    let f = Fx::new();
    let (one, two, four) = (agent("a1"), agent("a2"), ticket(4));
    f.a.raised(raised("one", Some(one.clone())));
    f.a.raised(raised("two", Some(two.clone())));
    f.a.raised(raised("four", Some(four.clone())));
    f.sent();
    f.server.over.lock().unwrap().extend([one, four]);
    f.a.link_up();
    f.a.tick();
    assert_eq!(f.titles(), ["two"]);

    // And hmux is not opened for it.
    let f = Fx::new();
    f.a.raised(raised("two", Some(two.clone())));
    f.server.over.lock().unwrap().push(two);
    f.pass(60);
    assert_eq!(f.opens(), 0);
}

#[test]
fn an_alert_not_confirmed_before_the_link_drops_is_sent_again_and_shown_once() {
    let f = Fx::alone();
    f.a.link_up();
    f.a.raised(raised("asks", Some(agent("a1"))));
    let first = f.sent();
    f.a.link_down();
    f.pass(20);
    assert_eq!(f.opens(), 1);
    f.a.link_up();
    f.a.tick();
    // The same id: an app that did show it shows nothing now.
    assert_eq!(f.sent(), first);
    f.pass(5);
    assert_eq!(f.sent(), [], "once per link");
    f.a.shown(first[0].1.as_deref().unwrap());
    f.a.link_down();
    f.a.link_up();
    f.a.tick();
    assert_eq!(f.sent(), []);
}

#[test]
fn every_alert_has_an_id_of_its_own_also_after_a_restart() {
    let ids: Vec<_> = (0..2)
        .flat_map(|_| {
            let f = Fx::new();
            f.a.raised(raised("one", Some(agent("a1"))));
            f.a.raised(raised("two", Some(agent("a1"))));
            f.sent()
        })
        .map(|(_, id)| id.unwrap())
        .collect();
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 4, "{ids:?}");
}

#[test]
fn nothing_opens_after_stop() {
    let f = Fx::alone();
    f.a.raised(raised("before", Some(agent("a1"))));
    f.server.quiet.store(true, SeqCst);
    f.a.raised(raised("after", Some(About::Everyone)));
    f.pass(60);
    assert_eq!(f.opens(), 0);
    f.sent();
    // Nor is any of it kept for when hmux is opened again.
    f.server.quiet.store(false, SeqCst);
    f.a.link_up();
    f.a.tick();
    assert_eq!((f.opens(), f.sent()), (0, vec![]));
}

#[test]
fn an_agent_that_asks_again_has_one_alert_the_newer() {
    for about in [agent("a1"), ticket(4)] {
        let f = Fx::alone();
        f.a.raised(raised("first", Some(about.clone())));
        f.a.raised(raised("other", Some(agent("a2"))));
        // Answered meanwhile, which by the next look does not show.
        f.a.raised(raised("second", Some(about.clone())));
        assert_eq!(left(&f), ["other", "second"], "{about:?}");
        f.a.link_down();
        f.a.in_app(raised("third", Some(about)));
        assert_eq!(left(&f), ["other", "third"]);
    }
}

#[test]
fn news_about_everyone_does_not_replace_other_news() {
    let f = Fx::alone();
    f.a.raised(raised("Agents unreachable", Some(About::Everyone)));
    f.a.raised(raised("Agents stopped", Some(About::Everyone)));
    assert_eq!(left(&f), ["Agents unreachable", "Agents stopped"]);
}

/// An app that was there for long, and an ask `ms` before its link went.
fn asked_before_the_drop(ms: u64, about: About) -> Fx {
    let f = Fx::alone();
    f.a.link_up();
    f.pass(60);
    f.a.in_app(raised("asks", Some(about)));
    *f.clock.past.lock().unwrap() += Duration::from_millis(ms);
    f.a.link_down();
    f
}

/// What the next link is sent.
fn left(f: &Fx) -> Vec<String> {
    f.sent();
    f.a.link_up();
    f.a.tick();
    f.titles()
}

#[test]
fn an_ask_that_came_as_the_app_was_closing_is_kept() {
    for about in [agent("a1"), ticket(4)] {
        let f = asked_before_the_drop(4_000, about);
        f.pass(19);
        assert_eq!(f.opens(), 0);
        f.pass(1);
        assert_eq!(f.opens(), 1);
        assert_eq!(left(&f), ["asks"]);
    }
}

#[test]
fn an_older_ask_was_seen() {
    let f = asked_before_the_drop(6_000, agent("a1"));
    f.pass(60);
    assert_eq!(f.opens(), 0);
    assert_eq!(left(&f), [""; 0]);
}

#[test]
fn an_ask_answered_before_hmux_opens_is_dropped() {
    let f = asked_before_the_drop(4_000, agent("a1"));
    f.pass(10);
    f.server.over.lock().unwrap().push(agent("a1"));
    f.pass(60);
    assert_eq!(f.opens(), 0);
    assert_eq!(left(&f), [""; 0]);
}

#[test]
fn an_ask_before_a_stop_is_not_kept() {
    let f = Fx::alone();
    f.a.link_up();
    f.a.in_app(raised("asks", Some(agent("a1"))));
    f.server.quiet.store(true, SeqCst);
    f.a.link_down();
    // Not even when hmux is opened again before the next tick.
    f.server.quiet.store(false, SeqCst);
    f.pass(60);
    assert_eq!(f.opens(), 0);
    assert_eq!(left(&f), [""; 0]);
}

#[test]
fn an_ask_that_was_a_banner_too_is_not_raised_again() {
    let f = Fx::alone();
    f.a.link_up();
    f.a.in_app(raised("toast", Some(agent("a1"))));
    f.a.raised(raised("banner", Some(agent("a1"))));
    let id = f.sent()[0].1.clone().unwrap();
    f.a.shown(&id);
    f.a.link_down();
    f.pass(60);
    assert_eq!(f.opens(), 0);
    assert_eq!(left(&f), [""; 0]);
}

#[test]
fn each_asker_gets_one_alert_when_the_last_link_goes() {
    let f = Fx::alone();
    f.a.link_up();
    f.a.link_up();
    f.a.in_app(raised("one", Some(agent("a1"))));
    f.a.in_app(raised("one again", Some(agent("a1"))));
    f.a.in_app(raised("two", Some(agent("a2"))));
    // Not confirmed: kept anyway.
    f.a.raised(raised("three", Some(agent("a3"))));
    f.a.in_app(raised("three again", Some(agent("a3"))));
    f.a.link_down();
    f.a.link_down();
    // Its alert was on its way as the link went.
    f.a.in_app(raised("four", Some(agent("a4"))));
    assert_eq!(left(&f), ["one again", "two", "three again", "four"]);
}
