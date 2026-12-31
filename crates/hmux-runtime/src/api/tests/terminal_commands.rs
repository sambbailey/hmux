//! The UI's commands for linked terminals.

use hmux_core::ids::AgentId;
use hmux_core::store::{AgentKind, LayoutNode};

use super::terminal_control::{bash, Rig, PASSWORD};
use super::*;
use crate::app_state::lock;

fn call(r: &Rig, method: &str, args: Value) -> Result<Value, String> {
    dispatch(&r.h, method, args).map_err(|e| e.message)
}

fn on(r: &Rig, method: &str) -> Value {
    call(r, method, json!({"terminalId": r.term.0})).unwrap()
}

fn link(r: &Rig, term: &AgentId) {
    let args = json!({"terminalId": term.0, "agentId": r.boss.0});
    call(r, "link_terminal", args).unwrap();
}

/// The splits, each as its tabs from left to right.
fn splits(r: &Rig) -> Vec<Vec<AgentId>> {
    let s = lock(&r.h.state.store);
    let groups = &s.workspace(&r.ws).unwrap().groups;
    let leaves = |t: &LayoutNode| t.leaves().into_iter().cloned().collect();
    groups.iter().map(|g| leaves(&g.tree)).collect()
}

fn tab(r: &Rig, id: &AgentId) -> Value {
    let st = dispatch(&r.h, "get_state", json!({})).unwrap();
    let agents = st["workspaces"][0]["agents"].as_array().unwrap().clone();
    agents.into_iter().find(|a| a["id"] == id.0).unwrap()
}

/// The payloads of `terminals-changed` so far.
fn told(r: &Rig) -> Vec<Value> {
    let all = lock(&r.h.events);
    let mine = all.iter().filter(|(e, _)| e == "terminals-changed");
    mine.map(|(_, p)| p.clone()).collect()
}

#[test]
fn linking_moves_it_beside_the_agent() {
    let r = Rig::new();
    link(&r, &r.term);
    assert_eq!(splits(&r), [vec![r.boss.clone(), r.term.clone()]]);

    // One that is in a split already stays there.
    let (two, other) = (bash(&r.h, &r.ws, "two"), bash(&r.h, &r.ws, "other"));
    let apart = |two: &AgentId, other: &AgentId| {
        let mut s = lock(&r.h.state.store);
        assert!(s.move_terminal_beside(&r.ws, two, other));
    };
    apart(&two, &other);
    let before = splits(&r);
    link(&r, &two);
    assert_eq!(splits(&r), before);

    // Nor does one whose agent's split is full.
    for n in ["x", "y"] {
        let id = lock(&r.h.state.store)
            .add_agent(&r.ws, Some(n), AgentKind::Shell)
            .unwrap();
        apart(&id, &r.boss);
    }
    let three = bash(&r.h, &r.ws, "three");
    let before = splits(&r);
    link(&r, &three);
    assert_eq!(splits(&r), before);
    assert_eq!(tab(&r, &three)["link"]["agentId"], r.boss.0);
}

#[test]
fn link_shows_in_the_tab_data() {
    let r = Rig::new();
    assert_eq!(tab(&r, &r.term)["link"], Value::Null);
    link(&r, &r.term);
    let id = &r.boss.0;
    let of = |name: &str, guide: bool| json!({"agentId": id, "name": name, "guide": guide, "opened": false});
    assert_eq!(tab(&r, &r.term)["link"], of("boss", false));
    call(&r, "rename_agent", json!({"agentId": id, "name": "chief"})).unwrap();
    let args = json!({"terminalId": r.term.0, "guide": true});
    call(&r, "set_terminal_guide", args).unwrap();
    assert_eq!(tab(&r, &r.term)["link"], of("chief", true));
    let args = json!({"agentId": r.term.0, "name": "vm"});
    let renamed = call(&r, "rename_agent", args).unwrap();
    assert_eq!(
        renamed["link"],
        of("chief", true),
        "also when sent by itself"
    );
    on(&r, "unlink_terminal");
    assert_eq!(tab(&r, &r.term)["link"], Value::Null);
}

#[test]
fn commands_refuse_a_tab_that_is_no_terminal() {
    let r = Rig::new();
    let to = |term: &str, agent: &str| {
        let args = json!({"terminalId": term, "agentId": agent});
        call(&r, "link_terminal", args)
    };
    assert!(to(&r.boss.0, &r.boss.0).is_err(), "a chat is no terminal");
    assert!(to(&r.term.0, "nope").is_err());
    assert!(to(&r.term.0, &r.term.0).is_err());
    let args = json!({"terminalId": r.term.0, "guide": true});
    assert!(call(&r, "set_terminal_guide", args).is_err(), "not linked");
    assert_eq!(splits(&r), Vec::<Vec<AgentId>>::new());
}

#[test]
fn the_event_comes_on_hold_take_over_and_password() {
    let r = Rig::new();
    link(&r, &r.term);
    r.look().unwrap();
    assert_eq!(told(&r), Vec::<Value>::new(), "a look is no news");
    assert_eq!(call(&r, "terminal_uses", json!({})).unwrap(), json!([]));
    r.text("true").unwrap();
    r.key("Enter").unwrap();
    let of = |by: Value, secret: bool| {
        let id = &r.boss.0;
        json!([{"termId": r.term.0, "by": by, "agentId": id, "name": "boss", "secret": secret}])
    };
    assert_eq!(told(&r), [of(json!("agent"), false)], "once");
    on(&r, "take_over_terminal");
    let owner = of(json!("owner"), false);
    assert_eq!(told(&r).last(), Some(&owner));
    assert_eq!(call(&r, "terminal_uses", json!({})).unwrap(), owner);
    on(&r, "hand_back_terminal");
    assert_eq!(told(&r).last(), Some(&json!([])));

    r.look().unwrap();
    r.text(PASSWORD).unwrap();
    let asks = of(json!("agent"), true);
    wait_for("the question", || told(&r).last() == Some(&asks));
    on(&r, "terminal_not_a_password");
    assert_eq!(told(&r).last(), Some(&of(json!("agent"), false)));
}
