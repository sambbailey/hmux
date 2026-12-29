//! Queued messages and hmux restarts.

use super::*;

fn add_claude(f: &Fx) -> String {
    let mut store = lock(&f.core.store);
    let ws = store.workspaces[0].id.clone();
    store.add_acp_agent(&ws, None, "claude").unwrap().0
}

fn busy() -> Fx {
    fx(Script {
        hang: true,
        persistent: true,
        ..Script::default()
    })
}

fn running(f: &Fx, id: &str) {
    f.rt.prompt(id, "first").unwrap();
    wait_for("running", || {
        lock(&f.fake.seen).prompt_texts.len() == 1 && f.rt.state(id) == AcpTabState::Running
    });
}

/// A busy tab with the owner's message and then another agent's question queued.
fn two_waiting() -> (Fx, String) {
    let f = busy();
    let to = add_claude(&f);
    running(&f, &to);
    f.rt.prompt(&to, "mine").unwrap();
    f.rt.grant_asks(&f.id, std::slice::from_ref(&to));
    f.rt.ask_agent(&f.id, &to, "theirs").unwrap();
    assert_eq!(f.rt.queue(&to).len(), 2);
    (f, to)
}

fn restart(f: Fx) -> Fx {
    f.rt.detach_all();
    restarted(f)
}

fn start_up(f: &Fx) {
    f.rt.reconnect_all();
    f.rt.resume_queues();
    f.rt.deliver_pending_all();
    f.rt.sweep_asks(0);
}

fn waiting_question(f: &Fx) -> bool {
    lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .and_then(|a| a.acp.as_ref())
        .is_some_and(|i| i.asks.iter().any(|g| g.waiting.is_some()))
}

fn queued(f: &Fx, id: &str) -> Vec<String> {
    f.rt.queue(id).into_iter().map(|q| q.text).collect()
}

fn delivered(f: &Fx) -> Vec<String> {
    lock(&f.fake.seen).prompt_texts.clone()
}

fn times(all: &[String], what: &str) -> usize {
    all.iter().filter(|t| t.contains(what)).count()
}

/// The id of the prompt carrying `text` that hmux wrote to a reconnected adapter.
fn prompt_id(written: &str, text: &str) -> Option<u64> {
    written
        .lines()
        .filter(|l| l.contains("session/prompt") && l.contains(text))
        .find_map(|l| serde_json::from_str::<Value>(l).ok()?["id"].as_u64())
}

#[test]
fn both_queued_messages_arrive_once_in_order_on_the_host_that_outlived_hmux() {
    let (f, to) = two_waiting();
    lock(&f.core.store).set_acp_session_id(&AgentId(to.clone()), Some("sess-1"));
    let f = restart(f);
    let mut h = attach(
        &f,
        vec![(to.clone(), vec![sent(prompt_req(3, "first")), LIVE.into()])],
    );
    start_up(&f);
    wait_for("restored", || f.rt.queue(&to).len() == 2);
    f.rt.sweep_asks(0);
    assert!(waiting_question(&f), "the question stays open");
    assert_eq!(h[&to].written(), "", "the turn is still running");

    h.get_mut(&to).unwrap().send(&end_turn(3).to_string());
    wait_for("mine", || prompt_id(&h[&to].written(), "mine").is_some());
    assert_eq!(prompt_id(&h[&to].written(), "theirs"), None);
    let id = prompt_id(&h[&to].written(), "mine").unwrap();
    h.get_mut(&to).unwrap().send(&end_turn(id).to_string());
    wait_for("theirs", || {
        prompt_id(&h[&to].written(), "theirs").is_some()
    });
    let id = prompt_id(&h[&to].written(), "theirs").unwrap();
    h.get_mut(&to).unwrap().send(&chunk("yes").to_string());
    h.get_mut(&to).unwrap().send(&end_turn(id).to_string());
    wait_for("answered", || !waiting_question(&f));
    wait_for("asker told", || times(&delivered(&f), "yes") == 1);
    assert_eq!(
        times(
            &h[&to]
                .written()
                .lines()
                .map(String::from)
                .collect::<Vec<_>>(),
            "mine"
        ),
        1
    );
}

#[test]
fn both_queued_messages_arrive_once_in_order_when_the_host_is_gone() {
    let (f, to) = two_waiting();
    let f = restart(f);
    let _h = attach(&f, vec![]);
    start_up(&f);
    wait_for("both delivered", || {
        times(&delivered(&f), "theirs") >= 1 && !waiting_question(&f)
    });
    settle();
    let all = delivered(&f);
    let at = |what: &str| all.iter().position(|t| t.contains(what)).unwrap();
    assert!(at("mine") < at("theirs"), "{all:?}");
    assert_eq!(times(&all, "mine"), 1, "{all:?}");
    assert_eq!(times(&all, "theirs"), 1, "{all:?}");
    assert!(f.rt.queue(&to).is_empty());

    // And never again.
    let f = restart(f);
    start_up(&f);
    settle();
    assert!(delivered(&f).is_empty(), "{:?}", delivered(&f));
    assert!(f.rt.queue(&to).is_empty());
}

#[test]
fn stopped_and_removed_messages_are_not_sent_after_a_restart() {
    for stop_tab in [false, true] {
        let f = busy();
        running(&f, &f.id);
        f.rt.prompt(&f.id, "kept").unwrap();
        f.rt.prompt(&f.id, "removed").unwrap();
        let removed = f.rt.queue(&f.id)[1].id;
        f.rt.unqueue(&f.id, removed).unwrap();
        if stop_tab {
            f.rt.stop(&f.id);
        } else {
            f.rt.cancel(&f.id);
            wait_for("stopped", || f.rt.state(&f.id) == AcpTabState::Ready);
        }
        let f = restart(f);
        let _h = attach(&f, vec![]);
        start_up(&f);
        settle();
        assert!(delivered(&f).is_empty(), "{:?}", delivered(&f));
        assert_eq!(queued(&f, &f.id), ["kept"]);
    }
}

/// Into Claude Code's own queue: hmux cannot know whether Claude has it.
fn one_sent_ahead() -> (Fx, u64) {
    let f = fx(Script {
        hang: true,
        persistent: true,
        queueing: true,
        ..Script::default()
    });
    running(&f, &f.id);
    f.rt.prompt(&f.id, "ahead").unwrap();
    assert!(f.rt.queue(&f.id)[0].sent);
    let request = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .queue[0]
        .request
        .unwrap();
    (f, request)
}

#[test]
fn a_message_that_may_have_been_sent_stays_held() {
    let (f, _) = one_sent_ahead();
    let f = restart(f);
    let _h = attach(&f, vec![]);
    start_up(&f);
    settle();
    assert!(delivered(&f).is_empty(), "{:?}", delivered(&f));
    assert_eq!(queue_sent(&f), [("ahead".to_string(), false)]);
    // Still held a restart later.
    let f = restart(f);
    start_up(&f);
    settle();
    assert!(delivered(&f).is_empty());
    assert_eq!(queued(&f, &f.id), ["ahead"]);
}

#[test]
fn a_message_the_hosts_log_has_is_not_restored_twice() {
    let (f, n) = one_sent_ahead();
    store_sid(&f);
    let mut f = f;
    for end in [false, true, true] {
        f = restart(f);
        let mut log = vec![
            sent(prompt_req(n - 1, "first")),
            sent(prompt_req(n, "ahead")),
        ];
        if end {
            log.push(out(
                json!({"jsonrpc": "2.0", "id": n, "result": {"stopReason": "cancelled"}}),
            ));
        }
        log.push(LIVE.into());
        let h = attach(&f, vec![(f.id.clone(), log)]);
        start_up(&f);
        wait_for("live", || f.rt.state(&f.id) == AcpTabState::Running);
        settle();
        assert_eq!(queued(&f, &f.id), ["ahead"], "once, cancelled: {end}");
        assert_eq!(h[&f.id].written(), "");
    }
}

#[test]
fn a_message_typed_while_the_adapter_starts_goes_out_after_a_restart() {
    let f = fx(Script {
        persistent: true,
        ..Script::default()
    });
    // Saved as hmux would have left it: waiting for the adapter's session.
    lock(&f.core.store)
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .queue = vec![hmux_core::store::SavedMessage {
        text: "early".into(),
        files: vec!["/a/b.txt".into()],
        origin: "owner".into(),
        ..Default::default()
    }];
    let _h = attach(&f, vec![]);
    start_up(&f);
    wait_for("sent", || delivered(&f) == ["early"]);
    wait_for("forgotten", || {
        lock(&f.core.store)
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .acp
            .as_ref()
            .unwrap()
            .queue
            .is_empty()
    });
}

#[test]
fn a_turn_ending_while_hmux_quits_does_not_send_the_queue() {
    let f = fx(Script::default());
    store_sid(&f);
    let log = || vec![sent(prompt_req(3, "first"))];
    let mut first = log();
    first.push(LIVE.into());
    let mut h = attach(&f, vec![(f.id.clone(), first)]);
    start_up(&f);
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "later").unwrap();
    // `detach_all` sets this before it has the tabs lock.
    f.rt.0.subs.detached.store(true, Ordering::SeqCst);
    h.get_mut(&f.id).unwrap().send(&end_turn(3).to_string());
    wait_for("turn over", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(h[&f.id].written(), "");
    assert_eq!(queued(&f, &f.id), ["later"]);

    let f = restart(f);
    let mut ended = log();
    ended.extend([out(end_turn(3)), LIVE.into()]);
    let h = attach(&f, vec![(f.id.clone(), ended)]);
    start_up(&f);
    wait_for("sent", || prompt_id(&h[&f.id].written(), "later").is_some());
    settle();
    assert_eq!(prompt_lines(&h[&f.id].written(), "later"), 1);
}

#[test]
fn a_steer_the_adapter_turned_down_while_hmux_was_closed_is_kept() {
    for outcome in ["promptRequired", "error", "injected"] {
        let f = fx(Script::default());
        store_sid(&f);
        lock(&f.core.store)
            .agent_mut(&AgentId(f.id.clone()))
            .unwrap()
            .acp
            .as_mut()
            .unwrap()
            .queue = vec![hmux_core::store::SavedMessage {
            text: "now".into(),
            origin: "owner".into(),
            sent: true,
            request: Some(4),
            ..Default::default()
        }];
        let steer = json!({"jsonrpc": "2.0", "id": 4, "method": "_session/steering",
            "params": {"sessionId": "sess-1", "prompt": [{"type": "text", "text": "now"}]}});
        let answer = match outcome {
            "error" => json!({"jsonrpc": "2.0", "id": 4, "error": {"code": -1, "message": "no"}}),
            o => json!({"jsonrpc": "2.0", "id": 4, "result": {"outcome": o}}),
        };
        let log = vec![
            sent(prompt_req(3, "first")),
            sent(steer),
            out(answer),
            LIVE.into(),
        ];
        let h = attach(&f, vec![(f.id.clone(), log)]);
        start_up(&f);
        wait_for("live", || f.rt.state(&f.id) == AcpTabState::Running);
        settle();
        let joined = outcome == "injected";
        let kept: &[&str] = if joined { &[] } else { &["now"] };
        assert_eq!(queued(&f, &f.id), kept, "{outcome}");
        assert_eq!(
            times(&prompt_texts(&f), "now"),
            usize::from(joined),
            "{outcome}"
        );
        assert_eq!(h[&f.id].written(), "", "{outcome}");
    }
}
