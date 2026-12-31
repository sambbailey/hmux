//! `ask_agent`: a Claude tab messages an agent the owner mentioned with @.

use super::*;
use hmux_core::store::AskGrant;
use hmux_core::usage::{Usage, UsageWindow};

fn add(f: &Fx, agent: &str, name: Option<&str>) -> String {
    let mut store = lock(&f.core.store);
    let ws = store.workspaces[0].id.clone();
    store.add_acp_agent(&ws, name, agent).unwrap().0
}

fn grants(f: &Fx) -> Vec<AskGrant> {
    lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .asks
        .clone()
}

fn left(f: &Fx) -> u8 {
    grants(f)[0].left
}

fn idle_grant(f: &Fx) -> bool {
    grants(f).iter().all(|g| g.waiting.is_none())
}

/// A Claude tab that mentioned one other tab.
fn mentioned(script: Script, agent: &str) -> (Fx, String) {
    let f = fx(script);
    let to = add(&f, agent, None);
    f.rt.grant_asks(&f.id, std::slice::from_ref(&to));
    (f, to)
}

/// Every prompt that reached an adapter, notes included.
fn sent_prompts(f: &Fx) -> Vec<String> {
    lock(&f.fake.seen).prompt_texts.clone()
}

fn told(f: &Fx) -> String {
    sent_prompts(f).join("\n")
}

fn blocks_text(f: &Fx, id: &str) -> String {
    serde_json::to_string(&f.rt.blocks(id, 0)).unwrap()
}

fn claude_usage(f: &Fx, pct: f64) {
    let now = crate::app_state::now_ms();
    *lock(&f.core.usage) = Some(Usage {
        five_hour: Some(UsageWindow {
            poll_only: false,
            pct,
            resets_at: Some(now / 1000 + 3600),
        }),
        seven_day: None,
        observed_ms: now,
        source: Default::default(),
        no_session: false,
    });
}

#[test]
fn ask_without_a_mention_is_refused() {
    let f = fx(Script::default());
    let to = add(&f, "codex", None);
    let e = f.rt.ask_agent(&f.id, &to, "hi").unwrap_err();
    assert!(e.contains("has not mentioned"), "{e}");
    assert_eq!(f.rt.state(&to), AcpTabState::NotStarted);
}

#[test]
fn a_mention_allows_three_asks_and_a_new_one_resets_to_three() {
    let (f, to) = mentioned(Script::default(), "codex");
    for n in (0..3).rev() {
        f.rt.ask_agent(&f.id, &to, "check it").unwrap();
        assert_eq!(left(&f), n);
        wait_for("answered", || idle_grant(&f));
    }
    let e = f.rt.ask_agent(&f.id, &to, "again").unwrap_err();
    assert!(e.contains("3 messages"), "{e}");
    f.rt.grant_asks(&f.id, std::slice::from_ref(&to));
    f.rt.grant_asks(&f.id, &[to]);
    assert_eq!(left(&f), 3, "never more than three");
    assert_eq!(grants(&f).len(), 1);
}

#[test]
fn a_mention_tells_claude_once_that_it_may_ask() {
    let (f, to) = mentioned(Script::default(), "codex");
    f.rt.grant_asks(&f.id, std::slice::from_ref(&to));
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("sent", || !sent_prompts(&f).is_empty());
    let sent = sent_prompts(&f).remove(0);
    assert_eq!(sent.matches("ask_agent").count(), 1, "{sent}");
    assert!(sent.contains(&to), "{sent}");
}

#[test]
fn only_other_chats_of_the_workspace_can_be_asked() {
    let f = fx(Script::default());
    let (elsewhere, term, sub, planner, reviewer) = {
        let mut s = lock(&f.core.store);
        let ws = s.workspaces[0].id.clone();
        let dir = f._dir.path().join("other");
        std::fs::create_dir_all(&dir).unwrap();
        let ws2 = s.add_workspace("other", &dir).unwrap().0;
        let lead = AgentId(f.id.clone());
        (
            s.add_acp_agent(&ws2, None, "codex").unwrap().0,
            s.add_agent(&ws, None, hmux_core::store::AgentKind::Shell)
                .unwrap()
                .0,
            s.add_acp_subagent(&ws, &lead, "tests").unwrap().0,
            s.add_acp_agent(&ws, None, "claude").unwrap().0,
            s.add_acp_agent(&ws, None, "claude").unwrap().0,
        )
    };
    let tools = ticket_tools_for(&f, &[]);
    lock(&tools.planners).push(planner.clone());
    lock(&tools.reviewers).push(reviewer.clone());
    let all = [f.id.clone(), elsewhere, term, sub, reviewer, "gone".into()];
    f.rt.grant_asks(&f.id, &all);
    assert!(grants(&f).is_empty(), "{:?}", grants(&f));
    // A ticket's planning chat is one the owner talks in.
    f.rt.grant_asks(&f.id, std::slice::from_ref(&planner));
    assert_eq!(grants(&f)[0].agent, planner);
    f.rt.ask_agent(&f.id, &planner, "what is left?").unwrap();
    wait_for("answered", || idle_grant(&f));
    // Nor may a planner, or a Codex tab, ask anyone.
    let codex = add(&f, "codex", None);
    for asker in [&planner, &codex] {
        f.rt.grant_asks(asker, std::slice::from_ref(&f.id));
        assert!(f.rt.ask_agent(asker, &f.id, "hi").is_err());
    }
}

#[test]
fn ask_reaches_a_codex_tab_as_an_agents_message() {
    let (f, to) = mentioned(
        Script {
            sub_hang: true,
            ..Script::default()
        },
        "codex",
    );
    let said = f.rt.ask_agent(&f.id, "codex", "is a.rs right?").unwrap();
    assert!(said.contains("usage is unknown"), "{said}");
    assert!(said.contains("2 messages left"), "{said}");
    wait_for("sent", || !sent_prompts(&f).is_empty());
    let sent = sent_prompts(&f).remove(0);
    assert!(
        sent.contains("asks, not the user: is a.rs right?"),
        "{sent}"
    );
    assert!(sent.contains("not the user's approval"), "{sent}");
    let g = grants(&f).remove(0);
    assert_eq!((g.agent, g.left, g.waiting.is_some()), (to, 2, true));
}

#[test]
fn ask_near_the_limit_is_refused_and_keeps_the_message() {
    let (f, to) = mentioned(Script::default(), "claude");
    claude_usage(&f, 90.0);
    let e = f.rt.ask_agent(&f.id, &to, "hi").unwrap_err();
    assert!(e.contains("90%"), "{e}");
    assert_eq!(left(&f), 3);
    assert_eq!(f.rt.state(&to), AcpTabState::NotStarted);
    claude_usage(&f, 41.0);
    let said = f.rt.ask_agent(&f.id, &to, "hi").unwrap();
    assert!(said.contains("session 41% used"), "{said}");
}

/// Its Claude runs on another Mac, on that Mac's account.
#[test]
fn an_ask_to_a_run_on_tab_ignores_this_machines_limit() {
    let (f, to) = mentioned(Script::default(), "claude");
    super::run_on::set_run_on(
        &f,
        &to,
        hmux_core::store::RunOn {
            app_id: "app-1".into(),
            name: "Studio".into(),
        },
    );
    claude_usage(&f, 100.0);
    assert!(f.core.limited_until(crate::app_state::now_ms()).is_some());
    let said = f.rt.ask_agent(&f.id, &to, "hi").unwrap();
    assert!(said.contains("Its usage is unknown."), "{said}");
    assert_eq!(left(&f), 2);
}

#[test]
fn a_second_ask_waits_for_the_first() {
    let (f, to) = mentioned(
        Script {
            sub_hang: true,
            ..Script::default()
        },
        "codex",
    );
    f.rt.ask_agent(&f.id, &to, "one").unwrap();
    let e = f.rt.ask_agent(&f.id, &to, "two").unwrap_err();
    assert!(e.contains("not answered"), "{e}");
    assert_eq!(left(&f), 2);
}

#[test]
fn ask_to_a_busy_target_is_queued() {
    let (f, to) = mentioned(
        Script {
            sub_hang: true,
            ..Script::default()
        },
        "codex",
    );
    f.rt.prompt(&to, "the owner's work").unwrap();
    wait_for("busy", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.ask_agent(&f.id, &to, "a question").unwrap();
    assert_eq!(f.rt.queue(&to).len(), 1);
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f), "queued: still open");
}

#[test]
fn a_stopped_target_is_not_started() {
    let (f, to) = mentioned(Script::default(), "codex");
    f.rt.prompt(&to, "hi").unwrap();
    wait_for("ready", || f.rt.state(&to) == AcpTabState::Ready);
    f.rt.stop(&to);
    let e = f.rt.ask_agent(&f.id, &to, "hi").unwrap_err();
    assert!(e.contains("stopped"), "{e}");
    assert_eq!(left(&f), 3);
}

#[test]
fn two_tabs_with_one_name_need_the_id() {
    let f = fx(Script::default());
    let (a, b) = (add(&f, "codex", Some("Fix")), add(&f, "codex", Some("Fix")));
    f.rt.grant_asks(&f.id, &[a, b.clone()]);
    let e = f.rt.ask_agent(&f.id, "Fix", "hi").unwrap_err();
    assert!(e.contains("id"), "{e}");
    f.rt.ask_agent(&f.id, &b, "hi").unwrap();
}

#[test]
fn the_reply_wakes_the_asker_once() {
    let (f, to) = mentioned(
        Script {
            reply: Some("looks right".into()),
            ..Script::default()
        },
        "codex",
    );
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    wait_for("told", || told(&f).contains("looks right"));
    wait_for("asker done", || {
        f.rt.state(&f.id) == AcpTabState::Ready && idle_grant(&f)
    });
    f.rt.sweep_asks(0);
    f.rt.deliver_due();
    settle();
    let wakes = sent_prompts(&f)
        .iter()
        .filter(|t| t.contains("replied: looks right"))
        .count();
    assert_eq!(wakes, 1);
}

#[test]
fn a_reply_to_a_busy_asker_waits_for_its_turn_to_end() {
    let (f, to) = mentioned(
        Script {
            lead_hang: true,
            ..Script::default()
        },
        "codex",
    );
    f.rt.prompt(&f.id, "work").unwrap();
    wait_for("busy", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    wait_for("answered", || idle_grant(&f));
    settle();
    let woken = |f: &Fx| sent_prompts(f).iter().any(|t| t.contains("replied"));
    assert!(!woken(&f));
    f.rt.cancel(&f.id);
    wait_for("woken", || woken(&f));
}

#[test]
fn the_owners_own_turn_in_the_target_is_not_reported() {
    let (f, to) = mentioned(Script::default(), "codex");
    f.rt.prompt(&to, "just me").unwrap();
    wait_for("ready", || f.rt.state(&to) == AcpTabState::Ready);
    settle();
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
}

#[test]
fn a_cancelled_question_is_reported_as_not_finished() {
    let (f, to) = mentioned(
        Script {
            sub_hang: true,
            ..Script::default()
        },
        "codex",
    );
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    wait_for("running", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.cancel(&to);
    wait_for("told", || told(&f).contains("did not finish"));
}

/// Every way a question can vanish ends in one report.
fn lost(how: impl Fn(&Fx, &str), busy: bool) {
    let (f, to) = mentioned(
        Script {
            sub_hang: true,
            ..Script::default()
        },
        "codex",
    );
    if busy {
        f.rt.prompt(&to, "the owner's work").unwrap();
        wait_for("busy", || f.rt.state(&to) == AcpTabState::Running);
    }
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    wait_for("running", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f), "still open");
    how(&f, &to);
    f.rt.sweep_asks(0);
    f.rt.sweep_asks(0);
    wait_for("told", || told(&f).contains("did not finish"));
    settle();
    let n = sent_prompts(&f)
        .iter()
        .filter(|t| t.contains("did not finish"))
        .count();
    assert_eq!(n, 1);
}

#[test]
fn a_stopped_question_is_reported() {
    lost(|f, to| f.rt.stop(to), false);
}

#[test]
fn a_question_removed_from_the_queue_is_reported() {
    lost(
        |f, to| {
            let id = f.rt.queue(to)[0].id;
            f.rt.unqueue(to, id).unwrap();
        },
        true,
    );
}

#[test]
fn a_question_queued_in_a_stopped_tab_is_reported_and_leaves_the_queue() {
    lost(|f, to| f.rt.stop(to), true);
    let (f, to) = mentioned(
        Script {
            sub_hang: true,
            ..Script::default()
        },
        "codex",
    );
    f.rt.prompt(&to, "work").unwrap();
    wait_for("busy", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    f.rt.stop(&to);
    f.rt.sweep_asks(0);
    assert!(
        f.rt.queue(&to).is_empty(),
        "it must not run later for nobody"
    );
}

#[test]
fn a_closed_target_is_reported() {
    lost(
        |f, to| {
            f.rt.stop(to);
            lock(&f.core.store).remove_agent(&AgentId(to.into()));
        },
        false,
    );
}

#[test]
fn a_crashed_target_is_reported() {
    let (f, to) = mentioned(
        Script {
            crash_with: Some("boom".into()),
            ..Script::default()
        },
        "codex",
    );
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    wait_for("crashed", || {
        matches!(f.rt.state(&to), AcpTabState::Crashed { .. })
    });
    f.rt.sweep_asks(0);
    assert!(idle_grant(&f));
}

#[test]
fn sending_a_queued_question_now_still_reports_back() {
    let (f, to) = mentioned(
        Script {
            sub_delay_ms: 300,
            ..Script::default()
        },
        "codex",
    );
    f.rt.prompt(&to, "work").unwrap();
    wait_for("busy", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    f.rt.stop(&to);
    // Stopped with the question still queued: the owner sends it by hand.
    let id = f.rt.queue(&to)[0].id;
    f.rt.send_now(&to, id).unwrap();
    wait_for("told", || told(&f).contains("replied: hello"));
}

#[test]
fn a_reply_to_a_closed_asker_is_dropped() {
    let (f, to) = mentioned(
        Script {
            sub_delay_ms: 200,
            ..Script::default()
        },
        "codex",
    );
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    lock(&f.core.store).remove_agent(&AgentId(f.id.clone()));
    wait_for("answered", || blocks_text(&f, &to).contains("hello"));
    wait_for("ready", || f.rt.state(&to) == AcpTabState::Ready);
}

/// As the store looks after hmux quit while `to` worked on question 7.
fn asked_before_restart(f: &Fx, to: &str, saved_turn: bool) {
    let mut s = lock(&f.core.store);
    let g = s.agent_mut(&AgentId(f.id.clone())).unwrap();
    g.acp.as_mut().unwrap().asks[0].waiting = Some(7);
    if saved_turn {
        let t = s.agent_mut(&AgentId(to.into())).unwrap();
        t.acp.as_mut().unwrap().turn = Some(hmux_core::store::PersistedTurn {
            origin: "agent:7".into(),
            prompt_id: 3,
        });
    }
}

#[test]
fn a_running_question_survives_a_restart_and_is_answered_once() {
    let (f, to) = mentioned(Script::default(), "codex");
    asked_before_restart(&f, &to, true);
    let mut h = attach(
        &f,
        vec![(to.clone(), vec![sent(prompt_req(3, "check")), LIVE.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f), "still open");
    let t = h.get_mut(&to).unwrap();
    t.send(&chunk("fine").to_string());
    t.send(&end_turn(3).to_string());
    wait_for("told", || told(&f).contains("replied: fine"));
    assert!(idle_grant(&f));
}

#[test]
fn a_question_answered_while_hmux_was_closed_is_reported() {
    let (f, to) = mentioned(Script::default(), "codex");
    asked_before_restart(&f, &to, true);
    let _h = attach(
        &f,
        vec![(
            to.clone(),
            vec![
                sent(prompt_req(3, "check")),
                out(chunk("fine")),
                out(end_turn(3)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("answered", || idle_grant(&f));
    f.rt.deliver_pending_all();
    wait_for("told", || told(&f).contains("replied: fine"));
}

#[test]
fn a_queued_question_lost_in_a_restart_is_reported() {
    let (f, to) = mentioned(Script::default(), "codex");
    asked_before_restart(&f, &to, false);
    f.rt.sweep_asks(0);
    wait_for("told", || told(&f).contains("did not finish"));
}

#[test]
fn ask_agent_over_the_socket_returns_the_usage_line() {
    let (f, to) = mentioned(Script::default(), "claude");
    claude_usage(&f, 12.0);
    let tok = f.rt.issue_token(&f.id);
    let call = |args| super::super::mcp::handle(&f.rt, &mcp_req(&f.id, "ask_agent", &tok, args));
    let empty = call(json!({"agent": to, "text": " "})).unwrap();
    assert!(!empty.ok);
    let r = call(json!({"agent": to, "text": "hi"})).unwrap();
    assert!(mcp_text(&r).contains("session 12% used"));
}

/// The app around a fixture's chat tabs, for calls that go through the API.
#[derive(Clone)]
struct ApiHost {
    state: Arc<crate::app_state::AppState>,
    poller: Arc<crate::usage_poller::Poller>,
}

impl crate::host::Host for ApiHost {
    fn emit(&self, _: &str, _: Value) {}
    fn state(&self) -> &crate::app_state::AppState {
        &self.state
    }
    fn ticket_engine(&self) -> Option<&crate::tickets::engine::TicketEngine> {
        None
    }
    fn poller(&self) -> &Arc<crate::usage_poller::Poller> {
        &self.poller
    }
    fn window_active(&self) -> Option<bool> {
        None
    }
}

fn api_host(f: &Fx) -> ApiHost {
    // Only named here: nothing in these tests starts a tmux server.
    let conf = f.core.paths.tmux_conf.clone();
    let tmux = hmux_core::tmux::Tmux::for_tests("hmux-test-asks", conf).unwrap();
    let state = crate::app_state::AppState::new(f.core.clone(), tmux);
    assert!(state.acp.set(f.rt.clone()).is_ok());
    ApiHost {
        state: Arc::new(state),
        poller: Arc::new(crate::usage_poller::Poller::new(f.core.clone())),
    }
}

#[test]
fn a_prompt_with_mentions_grants_before_it_is_sent() {
    let f = fx(Script::default());
    let to = add(&f, "codex", None);
    let args = json!({"agentId": f.id, "text": "ask it", "mentions": [to]});
    crate::api::dispatch(&api_host(&f), "acp_prompt", args).unwrap();
    assert_eq!(left(&f), 3);
    wait_for("sent", || !sent_prompts(&f).is_empty());
    let sent = sent_prompts(&f).remove(0);
    assert!(
        sent.contains("ask_agent") && sent.contains("ask it"),
        "{sent}"
    );
}

#[test]
fn a_prompt_that_is_refused_grants_nothing() {
    let f = fx(Script::default());
    let to = add(&f, "codex", None);
    let args = json!({"agentId": f.id, "text": " ", "mentions": [to]});
    assert!(crate::api::dispatch(&api_host(&f), "acp_prompt", args).is_err());
    assert!(grants(&f).is_empty());
}

#[test]
fn only_the_owner_writing_restarts_the_count() {
    let (f, to) = mentioned(Script::default(), "codex");
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    wait_for("woken", || {
        !reports(&f).is_empty() || told(&f).contains("replied")
    });
    wait_for("asker done", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert_eq!(grants(&f)[0].asked, 1, "a reply is not the owner");
    let args = json!({"agentId": f.id, "text": "and now?"});
    crate::api::dispatch(&api_host(&f), "acp_prompt", args).unwrap();
    assert_eq!(grants(&f)[0].asked, 0);
    assert_eq!(left(&f), 2);
}

// ---- Ticket agents without an @ ----

const SWITCH: &str = "Chats can message ticket agents";

fn workspace(f: &Fx) -> String {
    lock(&f.core.store).workspaces[0].id.0.clone()
}

/// A Claude tab and the agent building T-44, named "Builder"; the setting on
/// unless `on` is false.
fn ticket_setup(on: bool) -> (Fx, String, Arc<FakeTicketTools>) {
    let f = fx(Script::default());
    let to = add(&f, "claude", Some("Builder"));
    let tools = ticket_tools_for(&f, &[&to]);
    let ws = workspace(&f);
    lock(&tools.tickets).push((ws.clone(), "T-44".into(), Some(to.clone())));
    if on {
        lock(&tools.chats_message).push(ws);
    }
    (f, to, tools)
}

fn owner_writes(f: &Fx, args: Value) {
    wait_for("asker idle", || {
        matches!(
            f.rt.state(&f.id),
            AcpTabState::Ready | AcpTabState::NotStarted
        )
    });
    crate::api::dispatch(&api_host(f), "acp_prompt", args).unwrap();
}

/// Ask, and wait for the answer to have woken the asker.
fn ask_answered(f: &Fx, who: &str) -> String {
    let before = reports(f).len();
    let sent = f.rt.ask_agent(&f.id, who, "check").unwrap();
    wait_for("woken", || {
        reports(f).len() > before && idle_grant(f) && f.rt.state(&f.id) == AcpTabState::Ready
    });
    sent
}

#[test]
fn setting_off_refuses_a_ticket_agent_and_names_the_setting() {
    let (f, to, _tools) = ticket_setup(false);
    for who in [to.as_str(), "Builder", "T-44"] {
        let e = f.rt.ask_agent(&f.id, who, "hi").unwrap_err();
        assert!(e.contains("has not mentioned"), "{e}");
        assert!(e.contains(SWITCH), "{e}");
    }
    assert_eq!(f.rt.state(&to), AcpTabState::NotStarted);
    assert!(grants(&f).is_empty());
}

#[test]
fn setting_on_reaches_a_ticket_agent_by_number_id_and_name() {
    let (f, to, _tools) = ticket_setup(true);
    for (n, who) in ["T-44", to.as_str(), "builder"].into_iter().enumerate() {
        let sent = ask_answered(&f, who);
        assert!(sent.starts_with("Sent to \"Builder\"."), "{sent}");
        let left = ["2 messages", "1 message", "0 messages"][n];
        assert!(
            sent.ends_with(&format!("{left} left until the user writes again.")),
            "{sent}"
        );
    }
    assert_eq!(grants(&f).len(), 1);
    assert_eq!(reports(&f).len(), 3);
}

#[test]
fn the_fourth_message_is_refused_until_the_owner_writes() {
    let (f, _to, _tools) = ticket_setup(true);
    for _ in 0..3 {
        ask_answered(&f, "T-44");
    }
    let e = f.rt.ask_agent(&f.id, "T-44", "again").unwrap_err();
    assert!(e.contains("since the user last wrote here"), "{e}");
    owner_writes(&f, json!({"agentId": f.id, "text": "go on"}));
    assert!(grants(&f).is_empty(), "nothing open: the entry goes");
    f.rt.ask_agent(&f.id, "T-44", "again").unwrap();
}

#[test]
fn a_mention_with_the_setting_on_still_gives_three() {
    for on in [true, false] {
        let (f, to, _tools) = ticket_setup(on);
        owner_writes(
            &f,
            json!({"agentId": f.id, "text": "ask it", "mentions": [to]}),
        );
        for _ in 0..3 {
            ask_answered(&f, &to);
        }
        let e = f.rt.ask_agent(&f.id, &to, "again").unwrap_err();
        assert_eq!(left(&f), 0, "{on}");
        let want = if on {
            "since the user last wrote here"
        } else {
            "this mention allowed"
        };
        assert!(e.contains(want), "{on}: {e}");
    }
}

#[test]
fn a_tab_that_builds_no_ticket_still_needs_a_mention() {
    let (f, _to, _tools) = ticket_setup(true);
    let other = add(&f, "claude", Some("Other"));
    for who in [other.as_str(), "Other"] {
        let e = f.rt.ask_agent(&f.id, who, "hi").unwrap_err();
        assert!(e.contains("has not mentioned"), "{e}");
        assert!(e.contains("not an agent working on a ticket"), "{e}");
    }
    assert_eq!(f.rt.state(&other), AcpTabState::NotStarted);
}

#[test]
fn a_ticket_without_a_running_agent_says_so() {
    let (f, _to, tools) = ticket_setup(true);
    lock(&tools.tickets).push((workspace(&f), "T-7".into(), None));
    let e = f.rt.ask_agent(&f.id, "T-7", "hi").unwrap_err();
    assert_eq!(
        e,
        "T-7 has no running agent, so nothing was sent. Tell the user."
    );
    let e = f.rt.ask_agent(&f.id, "T-99", "hi").unwrap_err();
    assert_eq!(e, "There is no T-99 on this board.");
}

#[test]
fn a_ticket_agent_of_another_workspace_is_refused() {
    let f = fx(Script::default());
    let (elsewhere, ws2) = {
        let mut s = lock(&f.core.store);
        let dir = f._dir.path().join("other");
        std::fs::create_dir_all(&dir).unwrap();
        let ws2 = s.add_workspace("other", &dir).unwrap().0;
        let id = s.add_acp_agent(&ws2, Some("Builder"), "claude").unwrap().0;
        (id, ws2.0)
    };
    let tools = ticket_tools_for(&f, &[&elsewhere]);
    lock(&tools.chats_message).extend([workspace(&f), ws2]);
    for who in [elsewhere.as_str(), "Builder"] {
        let e = f.rt.ask_agent(&f.id, who, "hi").unwrap_err();
        assert!(e.contains("has not mentioned"), "{e}");
    }
    assert_eq!(f.rt.state(&elsewhere), AcpTabState::NotStarted);
}

#[test]
fn no_other_role_may_use_the_setting() {
    let f = fx(Script::default());
    let to = add(&f, "claude", Some("Builder"));
    let [ticket, history, reviewer, planner, checker, merger] =
        [(); 6].map(|()| add(&f, "claude", None));
    let codex = add(&f, "codex", None);
    let (subagent, teammate) = {
        let mut s = lock(&f.core.store);
        let ws = s.workspaces[0].id.clone();
        let lead = AgentId(f.id.clone());
        let sub = s.add_acp_subagent(&ws, &lead, "sub").unwrap();
        let mate = s.add_acp_subagent(&ws, &lead, "mate").unwrap();
        s.agent_mut(&mate).unwrap().acp.as_mut().unwrap().teammate = true;
        (sub.0, mate.0)
    };
    let tools = ticket_tools_for(&f, &[&to, &ticket]);
    lock(&tools.chats_message).push(workspace(&f));
    lock(&tools.tickets).push((workspace(&f), "T-44".into(), Some(to.clone())));
    lock(&tools.history).push(history.clone());
    lock(&tools.reviewers).push(reviewer.clone());
    lock(&tools.planners).push(planner.clone());
    lock(&tools.checkers).push(checker.clone());
    lock(&tools.mergers).push(merger.clone());
    for asker in [
        ticket, history, reviewer, planner, checker, merger, codex, subagent, teammate,
    ] {
        for who in ["T-44", to.as_str(), "Builder"] {
            let e = f.rt.ask_agent(&asker, who, "hi").unwrap_err();
            assert!(e.contains("has not mentioned"), "{asker} {who}: {e}");
            assert!(!e.contains(SWITCH), "{asker}: {e}");
        }
    }
    assert_eq!(f.rt.state(&to), AcpTabState::NotStarted);
}

#[test]
fn the_setting_keeps_the_usage_stop() {
    let (f, to, _tools) = ticket_setup(true);
    claude_usage(&f, 90.0);
    let e = f.rt.ask_agent(&f.id, "T-44", "hi").unwrap_err();
    assert!(e.contains("Not sent"), "{e}");
    assert!(grants(&f).iter().all(|g| g.asked == 0), "{:?}", grants(&f));
    assert_eq!(f.rt.state(&to), AcpTabState::NotStarted);
}

#[test]
fn turning_the_setting_off_stops_messages_at_once() {
    let (f, to, tools) = ticket_setup(true);
    ask_answered(&f, "T-44");
    lock(&tools.chats_message).clear();
    for who in ["T-44", to.as_str(), "Builder"] {
        let e = f.rt.ask_agent(&f.id, who, "more").unwrap_err();
        assert!(e.contains("has not mentioned"), "{e}");
    }
}

#[test]
fn a_question_sent_by_the_setting_survives_a_restart() {
    let (f, to, _tools) = ticket_setup(true);
    lock(&f.core.store)
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .asks
        .push(AskGrant {
            agent: to.clone(),
            name: "Builder".into(),
            left: 0,
            untold: false,
            asked: 1,
            by_setting: true,
            waiting: None,
            linked: None,
        });
    asked_before_restart(&f, &to, true);
    let mut h = attach(
        &f,
        vec![(to.clone(), vec![sent(prompt_req(3, "check")), LIVE.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f), "still open");
    let t = h.get_mut(&to).unwrap();
    t.send(&chunk("fine").to_string());
    t.send(&end_turn(3).to_string());
    wait_for("told", || told(&f).contains("replied: fine"));
    settle();
    assert_eq!(reports(&f).len(), 1);
    assert_eq!(grants(&f)[0].asked, 1);
}

// ---- What the review found ----

/// The prompts that told the asker how a question ended.
fn reports(f: &Fx) -> Vec<String> {
    sent_prompts(f)
        .into_iter()
        .filter(|t| t.contains("replied:") || t.contains("did not finish:"))
        .collect()
}

const QUESTION: &str = "<hmux-note>[Agent \"Claude\" asks, not the user: check]</hmux-note>";

#[test]
fn only_the_questions_own_answer_is_sent_back() {
    let (f, to) = mentioned(Script::default(), "codex");
    f.rt.prompt(&to, "the owner's question").unwrap();
    wait_for("ready", || f.rt.state(&to) == AcpTabState::Ready);
    for n in 1..=2 {
        f.rt.ask_agent(&f.id, &to, "check").unwrap();
        wait_for("told", || reports(&f).len() == n);
        wait_for("asker done", || f.rt.state(&f.id) == AcpTabState::Ready);
        assert!(reports(&f)[n - 1].contains("replied: hello]"), "{n}");
    }
}

#[test]
fn after_a_restart_only_the_questions_own_answer_is_sent_back() {
    let (f, to) = mentioned(Script::default(), "codex");
    asked_before_restart(&f, &to, true);
    let history = vec![
        sent(prompt_req(2, "the owner's question")),
        out(chunk("OLD ANSWER")),
        out(end_turn(2)),
        sent(prompt_req(3, QUESTION)),
        LIVE.into(),
    ];
    let mut h = attach(&f, vec![(to.clone(), history)]);
    f.rt.reconnect_all();
    wait_for("running", || f.rt.state(&to) == AcpTabState::Running);
    let t = h.get_mut(&to).unwrap();
    t.send(&chunk("fine").to_string());
    t.send(&end_turn(3).to_string());
    wait_for("told", || !reports(&f).is_empty());
    assert!(reports(&f)[0].contains("replied: fine]"));
}

#[test]
fn an_answer_is_the_final_message_not_the_talk_before_it() {
    let (f, to) = mentioned(Script::default(), "codex");
    asked_before_restart(&f, &to, true);
    let call = update(
        "sess-1",
        json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "ls", "status": "completed"}),
    );
    let history = vec![
        sent(prompt_req(3, QUESTION)),
        out(chunk("Looking around first.")),
        out(call),
        out(chunk("The verdict.")),
        out(end_turn(3)),
        LIVE.into(),
    ];
    let _h = attach(&f, vec![(to.clone(), history)]);
    f.rt.reconnect_all();
    f.rt.deliver_pending_all();
    wait_for("told", || !reports(&f).is_empty());
    assert!(
        reports(&f)[0].contains("replied: The verdict.]"),
        "{}",
        reports(&f)[0]
    );
}

#[test]
fn a_target_lost_with_the_tmux_server_still_owes_its_answer() {
    let (f, to) = mentioned(
        Script {
            crash_with: Some("hangup".into()),
            ..Script::default()
        },
        "codex",
    );
    f.rt.set_server_died(Arc::new(|| true));
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    wait_for("gone", || {
        !sent_prompts(&f).is_empty() && f.rt.state(&to) == AcpTabState::NotStarted
    });
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f), "it is brought back and answers then");
}

#[test]
fn a_reply_waits_until_every_tab_is_reconnected() {
    let f = fx(Script::default());
    let to = add(&f, "codex", None);
    f.rt.grant_asks(&f.id, std::slice::from_ref(&to));
    asked_before_restart(&f, &to, true);
    // The target stands before the asker, as an older tab does.
    {
        let mut s = lock(&f.core.store);
        s.workspaces[0].agents.reverse();
        assert_eq!(s.workspaces[0].agents[0].id.0, to);
    }
    let answered = vec![
        sent(prompt_req(3, QUESTION)),
        out(chunk("fine")),
        out(end_turn(3)),
        LIVE.into(),
    ];
    let working = vec![sent(prompt_req(5, "work")), LIVE.into()];
    let _h = attach_slow(
        &f,
        vec![(to.clone(), answered), (f.id.clone(), working)],
        &f.id,
        400,
    );
    f.rt.reconnect_all();
    settle();
    assert_eq!(
        lock(&f.fake.seen).launch_agents.len(),
        0,
        "a second adapter"
    );
    wait_for("still at work", || {
        f.rt.state(&f.id) == AcpTabState::Running
    });
}

#[test]
fn a_mention_sent_while_claude_works_tells_it_whom_it_may_ask() {
    let f = fx(Script {
        hang: true,
        queueing: true,
        fold_after_ms: Some(200),
        ..Script::default()
    });
    let to = add(&f, "codex", None);
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.grant_asks(&f.id, std::slice::from_ref(&to));
    f.rt.prompt(&f.id, "ask it").unwrap();
    wait_for("sent", || sent_prompts(&f).len() == 2);
    let sent = sent_prompts(&f).remove(1);
    assert!(sent.contains(&to) && sent.ends_with("ask it"), "{sent}");
    assert_eq!(f.rt.queue(&f.id)[0].text, "ask it", "shown as typed");
    wait_for("taken in", || f.rt.queue(&f.id).is_empty());
    assert!(!blocks_text(&f, &f.id).contains("hmux-note"));
    f.rt.prompt(&f.id, "again").unwrap();
    wait_for("sent", || sent_prompts(&f).len() == 3);
    assert_eq!(sent_prompts(&f)[2], "again", "told once");
}

#[test]
fn two_tabs_with_one_name_are_listed_with_their_ids() {
    let f = fx(Script::default());
    let (a, b) = (add(&f, "codex", Some("Fix")), add(&f, "codex", Some("Fix")));
    f.rt.grant_asks(&f.id, &[a.clone(), b.clone()]);
    let e = f.rt.ask_agent(&f.id, "Fix", "hi").unwrap_err();
    assert!(e.contains(&a) && e.contains(&b), "{e}");
}

#[test]
fn what_the_owner_types_during_a_question_waits_for_its_end() {
    let (f, to) = mentioned(
        Script {
            sub_hang: true,
            queueing: true,
            steering: true,
            ..Script::default()
        },
        "claude",
    );
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    wait_for("running", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.prompt(&to, "something else").unwrap();
    let q = f.rt.queue(&to);
    assert_eq!((q.len(), q[0].sent), (1, false));
    f.rt.send_now(&to, q[0].id).unwrap();
    wait_for("told", || !reports(&f).is_empty());
    assert!(reports(&f)[0].contains("stopped before it finished"));
}

#[test]
fn an_untold_mention_does_not_keep_an_older_hmux_from_reading_the_store() {
    let (f, _) = mentioned(Script::default(), "codex");
    let store = lock(&f.core.store);
    let i = store.agent(&AgentId(f.id.clone())).unwrap();
    // An older hmux fails on a note kind it doesn't know, and skips fields it doesn't.
    assert!(i.acp.as_ref().unwrap().pending_notes.is_empty());
}

#[test]
fn a_question_too_long_to_send_whole_is_refused_and_costs_nothing() {
    let (f, to) = mentioned(Script::default(), "codex");
    let e = f.rt.ask_agent(&f.id, &to, &"x".repeat(4001)).unwrap_err();
    assert!(e.contains("4000"), "{e}");
    assert_eq!(left(&f), 3);
    f.rt.ask_agent(&f.id, &to, &"x".repeat(4000)).unwrap();
}

#[test]
fn a_sweep_that_waited_while_hmux_quit_reports_nothing() {
    let (f, to) = mentioned(Script::default(), "codex");
    asked_before_restart(&f, &to, false);
    f.rt.detach_all();
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f));
}

#[test]
fn a_local_tab_cannot_be_asked() {
    let (f, to) = mentioned(Script::default(), "local");
    assert!(grants(&f).is_empty(), "a mention grants nothing");
    let e = f.rt.ask_agent(&f.id, &to, "hi").unwrap_err();
    assert!(e.contains("has not mentioned"), "{e}");
    // One granted before (or by hand) is refused too.
    lock(&f.core.store)
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .asks
        .push(AskGrant {
            agent: to.clone(),
            name: "Local".into(),
            left: 3,
            untold: false,
            asked: 0,
            by_setting: false,
            waiting: None,
            linked: None,
        });
    let e = f.rt.ask_agent(&f.id, &to, "hi").unwrap_err();
    assert!(e.contains("can't be messaged"), "{e}");
    assert_eq!(f.rt.state(&to), AcpTabState::NotStarted);
}

#[test]
fn local_has_no_hmux_tools() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    let local = add(&f, "local", None);
    assert_eq!(f.rt.mcp_servers(&local), serde_json::json!([]));
}

// ---- A question that joins a running turn ----

/// What a host's log holds of a Claude tab in a long turn: it can queue prompts.
fn long_turn() -> Vec<String> {
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}});
    let init_reply = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1,
        "agentCapabilities": {"loadSession": true, "_meta": {"claudeCode": {"promptQueueing": true}}}}});
    vec![
        sent(init),
        out(init_reply),
        sent(prompt_req(3, "long work")),
    ]
}

fn set_up_for_replies(f: &Fx, id: &str) {
    let mut store = lock(&f.core.store);
    let i = store
        .agent_mut(&AgentId(id.into()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap();
    i.session_id = Some("sess-1".into());
    i.replies = true;
}

/// The state is Running from the first replayed prompt, before the rest of the log is in.
fn wait_live_and_running(f: &Fx, to: &str) {
    wait_for("live and running", || {
        f.rt.state(to) == AcpTabState::Running && !lock(&f.rt.0.tabs)[to].quiet
    });
}

fn busy_with(f: &Fx, to: &str, log: Vec<String>) -> Attached {
    set_up_for_replies(f, to);
    let mut lines = log;
    lines.push(LIVE.into());
    let mut h = attach(f, vec![(to.to_string(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_live_and_running(f, to);
    h.remove(to).unwrap()
}

/// A Claude tab that mentioned another, which is in a long turn.
fn asking_a_busy_tab() -> (Fx, String, Attached) {
    let (f, to) = mentioned(Script::default(), "claude");
    let h = busy_with(&f, &to, long_turn());
    (f, to, h)
}

fn question(f: &Fx, asker: &str) -> u64 {
    lock(&f.core.store)
        .agent(&AgentId(asker.into()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .asks[0]
        .waiting
        .expect("a question is open")
}

/// Claude takes the waiting prompt in: the prompt before it is answered.
fn folds_in(f: &Fx, to: &str, h: &mut Attached, previous: u64) {
    h.send(&end_turn(previous).to_string());
    wait_for("taken in", || f.rt.queue(to).is_empty());
}

#[test]
fn an_ask_joins_a_long_turn_and_only_the_explicit_reply_goes_back() {
    let (f, to, mut h) = asking_a_busy_tab();
    f.rt.ask_agent(&f.id, &to, "is a.rs right?").unwrap();
    let n = question(&f, &f.id);
    let written = h.written();
    assert!(written.contains("session/prompt"), "{written}");
    assert!(written.contains("is a.rs right?"), "{written}");
    assert!(written.contains("not the user"), "{written}");
    assert!(written.contains("not the user's approval"), "{written}");
    assert!(written.contains("reply_agent"), "{written}");
    assert!(written.contains(&n.to_string()), "{written}");
    assert!(f.rt.queue(&to)[0].sent);
    folds_in(&f, &to, &mut h, 3);
    assert_eq!(f.rt.state(&to), AcpTabState::Running, "the turn carries on");
    f.rt.reply_agent(&to, n, "yes, it is").unwrap();
    wait_for("told", || !reports(&f).is_empty());
    h.send(&chunk("my own work is done").to_string());
    h.send(&end_turn(4).to_string());
    wait_for("ready", || f.rt.state(&to) == AcpTabState::Ready);
    f.rt.sweep_asks(0);
    settle();
    let r = reports(&f);
    assert_eq!(r.len(), 1, "{r:?}");
    assert!(r[0].contains("replied: yes, it is"), "{r:?}");
    assert!(!told(&f).contains("my own work is done"));
    assert!(f.rt.reply_agent(&to, n, "again").is_err(), "once only");
}

#[test]
fn two_askers_each_get_their_own_answer() {
    let (f, to, mut h) = asking_a_busy_tab();
    let other = add(&f, "claude", Some("Other"));
    f.rt.grant_asks(&other, std::slice::from_ref(&to));
    f.rt.ask_agent(&f.id, &to, "first question").unwrap();
    let a = question(&f, &f.id);
    f.rt.ask_agent(&other, &to, "second question").unwrap();
    let b = question(&f, &other);
    folds_in_one(&f, &to, &mut h, 3, 1);
    folds_in(&f, &to, &mut h, 4);
    f.rt.reply_agent(&to, b, "answer for the other").unwrap();
    f.rt.reply_agent(&to, a, "answer for the first").unwrap();
    wait_for("both told", || reports(&f).len() == 2);
    wait_for("both shown", || {
        blocks_text(&f, &f.id).contains("answer for the first")
            && blocks_text(&f, &other).contains("answer for the other")
    });
    assert!(!blocks_text(&f, &f.id).contains("answer for the other"));
    assert!(!blocks_text(&f, &other).contains("answer for the first"));
}

fn folds_in_one(f: &Fx, to: &str, h: &mut Attached, previous: u64, left: usize) {
    h.send(&end_turn(previous).to_string());
    wait_for("taken in", || f.rt.queue(to).len() == left);
}

#[test]
fn a_turn_that_ends_with_no_reply_asks_once_more_then_says_so() {
    let (f, to, mut h) = asking_a_busy_tab();
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    let n = question(&f, &f.id);
    folds_in(&f, &to, &mut h, 3);
    h.send(&chunk("work done").to_string());
    h.send(&end_turn(4).to_string());
    wait_for("asked again", || h.written().contains("have not replied"));
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f), "still open");
    h.send(&chunk("still no").to_string());
    h.send(&end_turn(5).to_string());
    wait_for("told", || !reports(&f).is_empty());
    assert!(reports(&f)[0].contains("did not finish: it was not answered"));
    assert!(!told(&f).contains("work done"));
    assert_eq!(h.written().matches("have not replied").count(), 1);
    assert!(f.rt.reply_agent(&to, n, "late").is_err());
}

#[test]
fn a_reply_after_being_asked_again_goes_back() {
    let (f, to, mut h) = asking_a_busy_tab();
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    let n = question(&f, &f.id);
    folds_in(&f, &to, &mut h, 3);
    h.send(&end_turn(4).to_string());
    wait_for("asked again", || h.written().contains("have not replied"));
    f.rt.reply_agent(&to, n, "sorry: fine").unwrap();
    h.send(&end_turn(5).to_string());
    wait_for("told", || !reports(&f).is_empty());
    assert!(reports(&f)[0].contains("replied: sorry: fine"));
    assert_eq!(reports(&f).len(), 1);
}

#[test]
fn a_stop_after_the_question_went_in_tells_the_asker() {
    let (f, to, mut h) = asking_a_busy_tab();
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    folds_in(&f, &to, &mut h, 3);
    f.rt.cancel(&to);
    h.send(&json!({"jsonrpc": "2.0", "id": 4, "result": {"stopReason": "cancelled"}}).to_string());
    wait_for("told", || !reports(&f).is_empty());
    assert!(reports(&f)[0].contains("stopped before it finished"));
}

#[test]
fn a_stop_before_the_question_went_in_keeps_it_for_later() {
    let (f, to, mut h) = asking_a_busy_tab();
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    f.rt.cancel(&to);
    for id in [3, 4] {
        h.send(
            &json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "cancelled"}}).to_string(),
        );
    }
    wait_for("ready", || f.rt.state(&to) == AcpTabState::Ready);
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f), "not lost");
    let q = f.rt.queue(&to);
    assert_eq!((q.len(), q[0].sent), (1, false));
    assert!(q[0].why.is_some(), "a waiting message says why");
    assert_eq!(h.written().matches("reply_agent").count(), 1);
}

#[test]
fn a_question_that_cannot_join_says_why_it_waits() {
    let (f, to) = mentioned(
        Script {
            sub_hang: true,
            ..Script::default()
        },
        "codex",
    );
    f.rt.prompt(&to, "the owner's work").unwrap();
    wait_for("busy", || f.rt.state(&to) == AcpTabState::Running);
    f.rt.prompt(&to, "mine").unwrap();
    f.rt.ask_agent(&f.id, &to, "a question").unwrap();
    let why: Vec<Option<String>> = f.rt.queue(&to).into_iter().map(|q| q.why).collect();
    assert_eq!(
        why,
        [
            None,
            Some("Sends when Codex finishes this turn".to_string())
        ]
    );
}

/// Its tool list is from before the reply tool.
#[test]
fn a_session_without_the_reply_tool_gets_the_question_after_its_turn() {
    let (f, to) = mentioned(Script::default(), "claude");
    set_up_for_replies(&f, &to);
    lock(&f.core.store)
        .agent_mut(&AgentId(to.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .replies = false;
    let mut lines = long_turn();
    lines.push(LIVE.into());
    let h = attach(&f, vec![(to.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_live_and_running(&f, &to);
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    assert_eq!(h[&to].written(), "");
    assert!(f.rt.queue(&to)[0].why.is_some());
}

/// A planner has no `reply_agent`.
#[test]
fn a_busy_planning_chat_gets_the_question_after_its_turn() {
    let (f, to) = mentioned(Script::default(), "claude");
    set_up_for_replies(&f, &to);
    lock(&f.core.store)
        .agent_mut(&AgentId(to.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .plan_of = Some("T-9".into());
    let h = busy_with(&f, &to, long_turn());
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    assert_eq!(h.written(), "");
    assert!(f.rt.queue(&to)[0].why.is_some());
}

/// The store as hmux leaves it with `n` written to Claude Code's queue as request 4.
fn asked_mid_turn(f: &Fx, to: &str, n: u64, queued: bool) {
    let mut s = lock(&f.core.store);
    let g = s.agent_mut(&AgentId(f.id.clone())).unwrap();
    g.acp.as_mut().unwrap().asks[0].waiting = Some(n);
    let i = s
        .agent_mut(&AgentId(to.into()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap();
    i.asked = vec![hmux_core::store::AskedMidTurn {
        question: n,
        request: 4,
        again: false,
    }];
    if queued {
        i.queue = vec![hmux_core::store::SavedMessage {
            text: QUESTION.into(),
            files: Vec::new(),
            origin: format!("agent:{n}"),
            held: false,
            sent: true,
            request: Some(4),
        }];
    }
}

#[test]
fn a_question_waiting_in_claude_across_a_restart_goes_in_once() {
    let (f, to) = mentioned(Script::default(), "claude");
    asked_mid_turn(&f, &to, 7, true);
    let mut log = long_turn();
    log.push(sent(prompt_req(4, QUESTION)));
    let mut h = busy_with(&f, &to, log);
    f.rt.sweep_asks(0);
    let q = f.rt.queue(&to);
    assert_eq!((q.len(), q[0].sent), (1, true), "not restored twice");
    folds_in(&f, &to, &mut h, 3);
    f.rt.reply_agent(&to, 7, "after the restart").unwrap();
    wait_for("told", || !reports(&f).is_empty());
    assert_eq!(h.written(), "", "nothing sent again");
}

#[test]
fn a_question_taken_in_before_a_restart_can_still_be_answered() {
    let (f, to) = mentioned(Script::default(), "claude");
    asked_mid_turn(&f, &to, 7, false);
    let mut log = long_turn();
    log.push(sent(prompt_req(4, QUESTION)));
    log.push(out(end_turn(3)));
    let _h = busy_with(&f, &to, log);
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f), "not lost");
    f.rt.reply_agent(&to, 7, "after the restart").unwrap();
    wait_for("told", || !reports(&f).is_empty());
    assert_eq!(reports(&f).len(), 1);
}

#[test]
fn a_turn_that_ended_unanswered_while_hmux_was_closed_is_asked_once_more() {
    let (f, to) = mentioned(Script::default(), "claude");
    asked_mid_turn(&f, &to, 7, false);
    set_up_for_replies(&f, &to);
    let mut log = long_turn();
    log.push(sent(prompt_req(4, QUESTION)));
    log.push(out(end_turn(3)));
    log.push(out(end_turn(4)));
    log.push(LIVE.into());
    let h = attach(&f, vec![(to.clone(), log)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("asked again", || {
        h[&to].written().contains("have not replied")
    });
    f.rt.sweep_asks(0);
    assert!(!idle_grant(&f));
}

#[test]
fn reply_agent_over_the_socket_answers() {
    let (f, to, mut h) = asking_a_busy_tab();
    f.rt.ask_agent(&f.id, &to, "check").unwrap();
    let n = question(&f, &f.id);
    folds_in(&f, &to, &mut h, 3);
    let tok = f.rt.issue_token(&to);
    let call = |args| super::super::mcp::handle(&f.rt, &mcp_req(&to, "reply_agent", &tok, args));
    let empty = call(json!({"question": n, "text": " "})).unwrap();
    assert!(!empty.ok);
    let r = call(json!({"question": n, "text": "done"})).unwrap();
    assert!(r.ok);
    wait_for("told", || !reports(&f).is_empty());
}

#[test]
fn an_answered_question_replayed_after_a_restart_never_becomes_the_owners() {
    let (f, to) = mentioned(Script::default(), "claude");
    asked_mid_turn(&f, &to, 7, false);
    lock(&f.core.store)
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .asks[0]
        .waiting = None;
    let mut log = long_turn();
    log.push(sent(prompt_req(4, QUESTION)));
    log.push(sent(
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "sess-1"}}),
    ));
    for id in [3, 4] {
        log.push(out(
            json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "cancelled"}}),
        ));
    }
    set_up_for_replies(&f, &to);
    log.push(LIVE.into());
    let h = attach(&f, vec![(to.clone(), log)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("ready", || f.rt.state(&to) == AcpTabState::Ready);
    settle();
    assert!(f.rt.queue(&to).is_empty(), "{:?}", f.rt.queue(&to));
    assert_eq!(h[&to].written(), "");
}
