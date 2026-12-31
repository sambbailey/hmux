//! Board calls to a linked machine: the ssh side with a stand-in command, and
//! what the machine does with a call.

use std::process::Command;
use std::time::Duration;

use hmux_core::ipc::{Request, Response, PROTOCOL_VERSION};
use hmux_core::link_board::{Call, OP, READY};
use hmux_core::store::WorkspaceLink;
use serde_json::{json, Value};

use super::board::{call, handle, linked_name, new_tickets_on, run, Fail};
use super::tests::{host_for, twin, TestHost};
use crate::hooks_runtime::AppSink;
use crate::host::Host;
use crate::tickets::config;

const S: Duration = Duration::from_secs(10);

fn sent() -> Call {
    Call {
        workspace: "w1".into(),
        tool: "board_list".into(),
        args: json!({}),
    }
}

fn over(script: &str, ready: Duration, answer: Duration) -> Result<String, String> {
    let mut c = Command::new("sh");
    c.args(["-c", script]);
    run(c, &sent(), "Box", ready, answer).map_err(Fail::text)
}

#[test]
fn an_answer_comes_back_after_whatever_the_login_prints() {
    let ok = format!("echo welcome; echo '{READY}'; read l; echo '{{\"ok\":\"board\"}}'");
    assert_eq!(over(&ok, S, S), Ok("board".into()));
    let no = format!("echo '{READY}'; read l; echo '{{\"err\":\"There is no T-9\"}}'");
    assert_eq!(over(&no, S, S), Err("There is no T-9".into()));
}

#[test]
fn before_it_is_ready_nothing_was_sent() {
    let e = over("echo 'no route to host' >&2; exit 255", S, S).unwrap_err();
    assert!(
        e.contains("no route to host") && e.contains("Nothing was sent"),
        "{e}"
    );
    for old in ["exit 0", "exit 127"] {
        let e = over(old, S, S).unwrap_err();
        assert!(
            e.contains("too old") && e.contains("Nothing was sent"),
            "{e}"
        );
    }
    let e = over("exec sleep 30", Duration::from_millis(100), S).unwrap_err();
    assert!(e.contains("did not answer. Nothing was sent"), "{e}");
}

#[test]
fn a_lost_answer_says_the_call_may_have_gone_through() {
    for end in ["exit 255", "echo '\"unsure\"'", "exec sleep 30"] {
        let script = format!("echo '{READY}'; read l; {end}");
        let e = over(&script, S, Duration::from_millis(500)).unwrap_err();
        assert!(e.contains("may have gone through"), "{end}: {e}");
    }
}

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

fn ask(
    h: &TestHost,
    token: &str,
    workspace: &str,
    tool: &str,
    args: Value,
) -> Result<String, String> {
    let req = Request {
        v: PROTOCOL_VERSION,
        id: 7,
        agent_id: "linked-mac".into(),
        op: OP.into(),
        args: json!({"token": token, "call": {"workspace": workspace, "tool": tool, "args": args}}),
        pane: None,
        session_id: None,
    };
    let r: Response = handle(h, &req).unwrap();
    assert_eq!(r.id, 7);
    match r.error {
        None => Ok(r.data.unwrap()["text"].as_str().unwrap().into()),
        Some(e) => Err(e.message),
    }
}

fn machine(trusted: bool) -> (super::tests::Twin, TestHost) {
    let t = twin();
    let h = host_for(&t.boxed, trusted);
    std::fs::write(h.state().paths.data_dir.join("daemon-token"), TOKEN).unwrap();
    (t, h)
}

#[test]
fn the_machine_answers_only_with_its_token_for_a_trusted_workspace() {
    let (_t, h) = machine(true);
    for wrong in ["", "nope"] {
        let e = ask(&h, wrong, &h.ws, "board_list", json!({})).unwrap_err();
        assert!(e.contains("not allowed"), "{e}");
    }
    assert!(ask(&h, TOKEN, "other", "board_list", json!({}))
        .unwrap_err()
        .contains("no longer"));
    assert!(ask(&h, TOKEN, &h.ws, "ticket_ask", json!({}))
        .unwrap_err()
        .contains("unknown tool"));
    assert!(ask(&h, TOKEN, &h.ws, "board_list", json!({}))
        .unwrap()
        .contains("Backlog"));
    // No token file: nobody may.
    std::fs::remove_file(h.state().paths.data_dir.join("daemon-token")).unwrap();
    assert!(ask(&h, "", &h.ws, "board_list", json!({})).is_err());
    let (_t, h) = machine(false);
    assert!(ask(&h, TOKEN, &h.ws, "board_list", json!({}))
        .unwrap_err()
        .contains("Trust"));
}

#[test]
fn the_machines_own_board_rules_hold() {
    let (_t, h) = machine(true);
    let set = |v: Value| {
        let e = h.ticket_engine().unwrap();
        e.with_db(|db| config::save_override(db, Some(&h.ws), &v))
            .unwrap();
    };
    set(json!({"agent_ticket_mode": "hold", "auto_start": false}));
    let made = ask(
        &h,
        TOKEN,
        &h.ws,
        "board_create",
        json!({"title": "From the Mac"}),
    )
    .unwrap();
    assert!(made.contains("T-1"), "{made}");
    // It asks its user first, which can't be done from here.
    let e = ask(&h, TOKEN, &h.ws, "board_delete", json!({"id": 1})).unwrap_err();
    assert!(e.contains("asks the user first"), "{e}");
    assert!(ask(&h, TOKEN, &h.ws, "board_get", json!({"id": 1})).is_ok());
    set(json!({"agent_ticket_mode": "auto", "auto_start": false}));
    ask(&h, TOKEN, &h.ws, "board_delete", json!({"id": 1})).unwrap();
    assert!(ask(&h, TOKEN, &h.ws, "board_get", json!({"id": 1})).is_err());
}

#[test]
fn only_the_linked_machine_can_be_named() {
    let t = twin();
    let h = host_for(&t.mac, true);
    let to = |m: &str| {
        call(&h, &h.ws, m, "board_list", &json!({}))
            .unwrap_err()
            .text()
    };
    assert!(to("Box").contains("not linked"));
    assert_eq!(linked_name(&h, &h.ws), None);
    let link = WorkspaceLink {
        remote_id: "r1".into(),
        remote_name: "Old name".into(),
        remote_workspace_id: "w9".into(),
        remote_path: "/p".into(),
        auto_bring_in: false,
        push_after: false,
        undo: None,
        skip_tip: None,
        new_on_remote: false,
        share_settings: false,
        numbered: false,
    };
    let put = |l: &mut Option<WorkspaceLink>| {
        *l = Some(link.clone());
        Ok(())
    };
    h.state()
        .update_link(&h.ws, put, &mut AppSink(h.clone()))
        .unwrap();
    assert!(to("Old name").contains("no longer a saved remote"));
    let remotes = json!([
        {"id": "r2", "name": "Other", "sshHost": "other"},
        {"id": "r1", "name": "Box", "sshHost": "-oProxyCommand=x", "daemonPort": 1},
    ]);
    std::fs::write(
        h.state().paths.data_dir.join("remotes.json"),
        remotes.to_string(),
    )
    .unwrap();
    assert_eq!(linked_name(&h, &h.ws).as_deref(), Some("Box"));
    assert!(to("Other").contains("linked to Box"));
    // A host that ssh would read as an option is refused.
    assert!(to("box").contains("not a valid ssh host"));
    assert_eq!(new_tickets_on(&h, &h.ws), None);
    let on = |l: &mut Option<WorkspaceLink>| {
        l.as_mut().unwrap().new_on_remote = true;
        Ok(())
    };
    h.state()
        .update_link(&h.ws, on, &mut AppSink(h.clone()))
        .unwrap();
    assert_eq!(new_tickets_on(&h, &h.ws).as_deref(), Some("Box"));
}
