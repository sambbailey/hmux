//! `ask_agent` across a linked workspace: two runtimes, one's calls answered
//! by the other's `linked_tool`.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::link::board::Fail;
use hmux_core::store::{AskGrant, WorkspaceLink};

fn add(f: &Fx, name: &str) -> String {
    let mut store = lock(&f.core.store);
    let ws = store.workspaces[0].id.clone();
    store.add_acp_agent(&ws, Some(name), "claude").unwrap().0
}

fn ws(f: &Fx) -> String {
    lock(&f.core.store).workspaces[0].id.0.clone()
}

fn grants(f: &Fx) -> Vec<AskGrant> {
    let store = lock(&f.core.store);
    let me = store.agent(&AgentId(f.id.clone())).unwrap();
    me.acp.as_ref().unwrap().asks.clone()
}

/// A Mac linked to `Box`, whose agent "Fix board" builds T-12.
fn pair(box_script: Script) -> (Fx, Fx, String) {
    let mac = fx(Script::default());
    let there = fx(box_script);
    let to = add(&there, "Fix board");
    lock(&mac.core.store).workspaces[0].link = Some(WorkspaceLink {
        remote_id: "r1".into(),
        remote_name: "Box".into(),
        remote_workspace_id: ws(&there),
        remote_path: "/p".into(),
        auto_bring_in: false,
        push_after: false,
        undo: None,
        skip_tip: None,
        new_on_remote: false,
        share_settings: false,
        numbered: false,
    });
    connect(&mac, &there, |_, _| None);
    (mac, there, to)
}

/// `cut` may break a call: by the tool and how many calls came before.
fn connect(
    mac: &Fx,
    there: &Fx,
    cut: impl Fn(&str, usize) -> Option<Fail> + Send + Sync + 'static,
) {
    let (rt, ws) = (there.rt.clone(), ws(there));
    let calls = AtomicUsize::new(0);
    *lock(&mac.rt.0.linked.call) = Some(Arc::new(move |_, _, tool, args| {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        let not_sent = cut(tool, n);
        if let Some(f @ Fail::NotSent(_)) = not_sent {
            return Err(f);
        }
        let res = rt.linked_tool(&ws, tool, args).expect("a linked tool");
        match not_sent {
            Some(f) => Err(f),
            None => res.map_err(Fail::Refused),
        }
    }));
}

fn mention(mac: &Fx, to: &str) {
    let named = [(to.to_string(), "Fix board".to_string())];
    mac.rt.grant_linked_asks(&mac.id, &named);
}

fn told(f: &Fx) -> String {
    lock(&f.fake.seen).prompt_texts.join("\n")
}

fn answered(mac: &Fx) -> String {
    wait_for("the answer", || {
        mac.rt.resume_linked_waits();
        told(mac).contains("Agent \"Fix board · Box\"")
    });
    assert!(grants(mac).iter().all(|g| g.waiting.is_none()));
    told(mac)
}

#[test]
fn a_mentioned_agent_of_the_other_machine_is_asked_and_its_answer_wakes_the_chat() {
    let (mac, there, to) = pair(Script::default());
    mention(&mac, &to);
    let sent = mac.rt.ask_agent(&mac.id, &to, "how far?").unwrap();
    assert!(sent.starts_with("Sent to \"Fix board · Box\"."), "{sent}");
    assert!(sent.contains("2 messages left for this mention"), "{sent}");
    let got = answered(&mac);
    assert!(got.contains("Agent \"Fix board · Box\" replied"), "{got}");
    let asked = told(&there);
    assert!(
        asked.contains("· Mac\" asks, not the user: how far?"),
        "{asked}"
    );
}

#[test]
fn it_can_be_named_as_the_chat_shows_it_or_with_the_machine() {
    let (mac, _there, to) = pair(Script::default());
    mention(&mac, &to);
    mac.rt.ask_agent(&mac.id, "Fix board · Box", "one").unwrap();
    answered(&mac);
    let on = |m: &str| mac.rt.ask_linked(&mac.id, "Fix board", Some(m), "two");
    let e = on("Other").unwrap_err();
    assert!(e.contains("linked to Box"), "{e}");
    on("box").unwrap();
}

#[test]
fn without_a_mention_the_other_boards_setting_decides() {
    let (mac, there, to) = pair(Script::default());
    ticket_tools_for(&mac, &[]);
    let tools = ticket_tools_for(&there, &[&to]);
    lock(&tools.tickets).push((ws(&there), "T-12".into(), Some(to.clone())));
    let ask = || mac.rt.ask_linked(&mac.id, "T-12", Some("Box"), "how far?");
    let e = ask().unwrap_err();
    assert!(e.contains("Chats can message ticket agents"), "{e}");
    assert!(grants(&mac).is_empty());
    lock(&tools.chats_message).push(ws(&there));
    for _ in 0..3 {
        let sent = ask().unwrap();
        assert!(sent.starts_with("Sent to \"Fix board · Box\"."), "{sent}");
        wait_for("answered", || {
            grants(&mac).iter().all(|g| g.waiting.is_none())
        });
    }
    let e = ask().unwrap_err();
    assert!(e.contains("since the user last wrote"), "{e}");
    // Not one of its ticket agents.
    let other = add(&there, "Mine");
    let e = mac
        .rt
        .ask_linked(&mac.id, &other, Some("Box"), "hi")
        .unwrap_err();
    assert!(e.contains("not an agent working on a ticket"), "{e}");
}

#[test]
fn a_message_that_did_not_leave_is_given_back() {
    let (mac, there, to) = pair(Script::default());
    connect(&mac, &there, |_, _| Some(Fail::NotSent("offline".into())));
    mention(&mac, &to);
    let e = mac.rt.ask_agent(&mac.id, &to, "hi").unwrap_err();
    assert_eq!(e, "offline");
    let g = &grants(&mac)[0];
    assert_eq!((g.left, g.waiting), (3, None));
    assert_eq!(told(&there), "");
}

#[test]
fn a_lost_connection_neither_loses_nor_repeats_the_message() {
    let (mac, there, to) = pair(Script::default());
    // The question arrives but its receipt is lost, and so are two looks.
    connect(&mac, &there, |_, n| {
        (n < 3).then(|| Fail::Lost("cut".into()))
    });
    mention(&mac, &to);
    let sent = mac.rt.ask_agent(&mac.id, &to, "once").unwrap();
    assert!(sent.contains("don't send it again"), "{sent}");
    let got = answered(&mac);
    assert!(got.contains("replied"), "{got}");
    assert_eq!(told(&there).matches("once").count(), 1);
    // The same question again is not asked again.
    let q = lock(&there.core.store).linked_asks[0].clone();
    let args = json!({"key": q.key, "agent": to, "mentioned": true, "from": "x", "text": "once"});
    let ws = ws(&there);
    there
        .rt
        .linked_tool(&ws, "agent_tell", &args)
        .unwrap()
        .unwrap();
    assert_eq!(lock(&there.core.store).linked_asks.len(), 1);
}

#[test]
fn a_message_that_never_arrived_is_reported() {
    let (mac, there, to) = pair(Script::default());
    mention(&mac, &to);
    // Saved as asked, then hmux was closed before it was sent.
    {
        let mut store = lock(&mac.core.store);
        let me = store.agent_mut(&AgentId(mac.id.clone())).unwrap();
        me.acp.as_mut().unwrap().asks[0].waiting = Some(5);
    }
    let got = answered(&mac);
    assert!(
        got.contains("did not finish: your message did not arrive"),
        "{got}"
    );
    assert_eq!(told(&there), "");
}

#[test]
fn an_agent_closed_there_or_a_removed_link_ends_the_wait() {
    let hang = || Script {
        hang: true,
        ..Script::default()
    };
    let (mac, there, to) = pair(hang());
    mention(&mac, &to);
    mac.rt.ask_agent(&mac.id, &to, "hi").unwrap();
    lock(&there.core.store).remove_agent(&AgentId(to)).unwrap();
    there.rt.sweep_asks(0);
    let got = answered(&mac);
    assert!(got.contains("its tab was closed"), "{got}");

    let (mac, there, to) = pair(hang());
    mention(&mac, &to);
    mac.rt.ask_agent(&mac.id, &to, "hi").unwrap();
    connect(&mac, &there, |_, _| Some(Fail::NotSent("offline".into())));
    std::thread::sleep(Duration::from_millis(50));
    assert!(grants(&mac)[0].waiting.is_some(), "offline is no answer");
    // A local sweep leaves it to the other machine.
    mac.rt.sweep_asks(0);
    assert!(grants(&mac)[0].waiting.is_some());
    *lock(&mac.rt.0.linked.call) = Some(Arc::new(|_, _, _, _| {
        Err(Fail::Unlinked("no longer linked".into()))
    }));
    assert!(answered(&mac).contains("no longer linked"));
}

#[test]
fn the_other_machine_refuses_what_is_not_to_be_messaged() {
    let (_mac, there, to) = pair(Script::default());
    let ws = ws(&there);
    let tell = |workspace: &str, agent: &str, mentioned: bool| {
        let args =
            json!({"key": "k", "agent": agent, "mentioned": mentioned, "from": "x", "text": "hi"});
        there
            .rt
            .linked_tool(workspace, "agent_tell", &args)
            .unwrap()
            .unwrap_err()
    };
    assert!(tell(&ws, "gone", true).contains("closed"));
    assert!(tell("other", &to, true).contains("can't be messaged"));
    assert!(tell(&ws, &to, false).contains("without the user mentioning it"));
    let local = {
        let mut store = lock(&there.core.store);
        let id = store.workspaces[0].id.clone();
        store.add_acp_agent(&id, None, "local").unwrap().0
    };
    assert!(tell(&ws, &local, true).contains("can't be messaged"));
    assert!(lock(&there.core.store).linked_asks.is_empty());
    assert!(there
        .rt
        .linked_tool(&ws, "agent_nope", &json!({}))
        .is_none());
}
