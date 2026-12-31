//! The agents' `term_*` tools, against real tmux.

use hmux_core::ids::AgentId;
use hmux_core::store::{AgentKind, LayoutNode};

use super::terminal_control::{bash, Rig, PASSWORD};
use super::*;
use crate::app_state::lock;
use crate::term_control as control;

pub(super) type Said = Result<String, (String, String)>;

/// [`Rig::linked`], but to a Claude Code tab with its token.
struct Tools {
    r: Rig,
    token: String,
}

pub(super) fn answer(h: &TestHost, op: &str, agent: &str, token: &str, mut args: Value) -> Said {
    args["token"] = json!(token);
    let req = hmux_core::ipc::Request {
        v: hmux_core::ipc::PROTOCOL_VERSION,
        id: 7,
        agent_id: agent.into(),
        op: op.into(),
        args,
        pane: None,
        session_id: None,
    };
    let r = crate::term_tools::handle(h, &req).expect("its op");
    assert_eq!(r.id, 7);
    match r.error {
        None => Ok(r.data.unwrap()["text"].as_str().unwrap().into()),
        Some(e) => Err((e.code, e.message)),
    }
}

impl Tools {
    fn new() -> Tools {
        let mut r = Rig::new();
        let (id, token) = sim_caller(&r.h, AgentKind::Claude);
        r.boss = AgentId(id);
        control::link(&r.h, &r.term, &r.boss).unwrap();
        Tools { r, token }
    }

    fn call(&self, tool: &str, args: Value) -> Said {
        let op = format!("tab.{tool}");
        answer(&self.r.h, &op, &self.r.boss.0, &self.token, args)
    }

    fn ok(&self, tool: &str, args: Value) -> String {
        self.call(tool, args).unwrap()
    }

    fn code(&self, tool: &str, args: Value) -> String {
        self.call(tool, args).unwrap_err().0
    }

    /// What it answers once it holds `part`: on a busy Mac the shell may need
    /// longer than a tool waits, and the agent would look again.
    fn until(&self, part: &str, tool: &str, args: Value) -> String {
        let mut said = self.ok(tool, args);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !said.contains(part) {
            assert!(std::time::Instant::now() < end, "no {part:?} in:\n{said}");
            said = self.ok("term_look", json!({}));
        }
        said
    }

    /// The terminal called `name`.
    fn named(&self, name: &str) -> hmux_core::store::Agent {
        let s = lock(&self.r.h.state.store);
        s.find_in_workspace(&self.r.ws, name)[0].clone()
    }
}

#[test]
fn only_leads_get_terminal_tools() {
    use crate::acp_runtime::{app::AppAcpSink, AcpRuntime, LaunchError};
    let t = Tools::new();
    let h = &t.r.h;
    assert!(t.call("term_look", json!({})).is_ok(), "a Claude Code tab");
    let e = answer(h, "tab.term_look", &t.r.boss.0, "wrong", json!({})).unwrap_err();
    assert_eq!(e.0, "unauthorized");
    let (shell, token) = sim_caller(h, AgentKind::Shell);
    let e = answer(h, "tab.term_look", &shell, &token, json!({})).unwrap_err();
    assert_eq!(e.0, "unsupported");

    let ids: Vec<String> = {
        let mut s = lock(&h.state.store);
        let ids: Vec<_> = (0..3)
            .map(|_| s.add_acp_agent(&t.r.ws, None, "claude").unwrap())
            .collect();
        let mate = s.agent_mut(&ids[1]).unwrap().acp.as_mut().unwrap();
        mate.parent_id = Some(ids[0].0.clone());
        mate.teammate = true;
        ids.into_iter().map(|i| i.0).collect()
    };
    let never =
        Arc::new(|_: &str, _: &std::path::Path, _: &str| Err(LaunchError::ClaudeNotInstalled));
    let rt = AcpRuntime::new(h.state.core.clone(), Arc::new(AppAcpSink(h.clone())), never);
    rt.set_ticket_tools(Arc::new(Planning(ids[2].clone())));
    let tokens: Vec<String> = ids.iter().map(|id| rt.issue_token(id)).collect();
    assert!(h.state.acp.set(rt).is_ok());
    control::link(h, &t.r.term, &AgentId(ids[0].clone())).unwrap();
    let look = |id: &str, token: &str| answer(h, "acp.term_look", id, token, json!({}));
    let code = |id: &str, token: &str| look(id, token).unwrap_err().0;
    assert_eq!(code(&ids[1], &tokens[1]), "unsupported", "a teammate");
    assert_eq!(code(&ids[2], &tokens[2]), "unsupported", "a planner");
    assert_eq!(code(&ids[0], &tokens[1]), "unauthorized", "another's token");
    assert!(look(&ids[0], &tokens[0]).is_ok(), "a chat");
    // The tab lost it to the chat.
    assert_eq!(
        t.code("term_look", json!({"terminal": "box"})),
        "not_linked"
    );
}

#[test]
fn term_open_links_and_does_not_take_focus() {
    let t = Tools::new();
    let front = |t: &Tools| {
        let s = lock(&t.r.h.state.store);
        s.workspace(&t.r.ws).unwrap().last_agent_id.clone()
    };
    let before = front(&t);
    let said = t.ok("term_open", json!({"name": "vm"}));
    assert!(
        said.starts_with("Opened terminal \"vm\" beside your tab."),
        "{said}"
    );
    assert!(said.contains("vm · "), "{said}");
    let vm = t.named("vm");
    let link = vm.link.clone().unwrap();
    assert!(link.opened && !link.guide && link.agent_id == t.r.boss);
    assert_eq!(front(&t), before);
    let s = lock(&t.r.h.state.store);
    let LayoutNode::Split { a, b, .. } = &s.workspace(&t.r.ws).unwrap().groups[0].tree else {
        panic!("no split");
    };
    let leaf = |id: &AgentId| LayoutNode::Leaf {
        agent_id: id.clone(),
    };
    assert_eq!((&**a, &**b), (&leaf(&t.r.boss), &leaf(&vm.id)));
    drop(s);
    // It has been seen, and is the one that calls without a name mean.
    t.ok("term_type", json!({"text": "echo v$((1+1))"}));
}

#[test]
fn term_open_checks_its_name_and_folder() {
    let t = Tools::new();
    assert_eq!(t.code("term_open", json!({"name": " "})), "invalid");
    let args = json!({"name": "vm", "cwd": "/"});
    assert_eq!(t.code("term_open", args), "invalid");
    let s = lock(&t.r.h.state.store);
    assert!(s.find_in_workspace(&t.r.ws, "vm").is_empty());
}

#[test]
fn term_open_with_a_full_split() {
    let t = Tools::new();
    {
        let mut s = lock(&t.r.h.state.store);
        for n in 0..3 {
            let id = s.add_agent(&t.r.ws, Some(&format!("t{n}")), AgentKind::Shell);
            assert!(s.move_terminal_beside(&t.r.ws, &id.unwrap(), &t.r.boss));
        }
    }
    let said = t.ok("term_open", json!({"name": "vm"}));
    let own = "Opened terminal \"vm\" in a tab of its own: there is no room beside yours.";
    assert!(said.starts_with(own), "{said}");
    assert!(t.named("vm").link.unwrap().opened);
}

#[test]
fn no_name_means_last_used_else_the_only_one() {
    let t = Tools::new();
    let two = bash(&t.r.h, &t.r.ws, "two");
    control::link(&t.r.h, &two, &t.r.boss).unwrap();
    let e = t.call("term_look", json!({})).unwrap_err();
    assert_eq!(e.0, "which");
    assert!(e.1.contains("box") && e.1.contains("two"), "{}", e.1);
    assert!(t
        .ok("term_look", json!({"terminal": "two"}))
        .starts_with("two · "));
    let said = t.ok("term_type", json!({"text": "echo a$((1+1))"}));
    assert!(said.starts_with("two · "), "{said}");
    // By its id too, and not one that isn't there.
    let by_id = json!({"terminal": t.r.term.0});
    assert!(t.ok("term_look", by_id).starts_with("box · "));
    assert_eq!(
        t.code("term_look", json!({"terminal": "nope"})),
        "not_found"
    );
    // The one it used last is not its any more: the only other one.
    control::unlink(&t.r.h, &t.r.term).unwrap();
    assert!(t.ok("term_look", json!({})).starts_with("two · "));
    control::unlink(&t.r.h, &two).unwrap();
    let e = t.call("term_look", json!({})).unwrap_err();
    assert_eq!(e.0, "not_linked");
    assert!(e.1.contains("term_open"), "{}", e.1);
}

#[test]
fn type_and_press_return_the_screen() {
    let t = Tools::new();
    let e = t.call("term_type", json!({"text": "echo no"})).unwrap_err();
    assert_eq!(e.0, "look_first");
    let said = t.ok("term_look", json!({}));
    // It has run nothing here: this can only be a guess.
    let first =
        "box · 200x50 · Drive · probably finished (a guess)\ncursor: line 1, column 3\n---\n$";
    assert_eq!(said, first);
    let at = "· Drive · at a prompt\n";
    let said = t.until(at, "term_type", json!({"text": "echo a$((1+1))"}));
    assert!(said.lines().any(|l| l == "a2"), "{said}");
    let typed = json!({"text": "echo b", "enter": false});
    let said = t.until("\n$ echo b", "term_type", typed);
    assert!(said.ends_with("\n$ echo b"), "{said}");
    t.until("\nb\n", "term_press", json!({"key": "enter"}));
    let said = t.ok("term_type", json!({"text": "sleep 30"}));
    assert!(said.contains("· still running\n"), "{said}");
    t.until(at, "term_press", json!({"key": "ctrl+c"}));
}

#[test]
fn another_machines_prompt_is_a_guess() {
    let t = Tools::new();
    t.ok("term_look", json!({}));
    let inner = "PS1='root@vm:~# ' /bin/bash --norc --noprofile";
    let guess = "· probably finished (a guess)\n";
    let said = t.until(guess, "term_type", json!({ "text": inner }));
    assert!(said.ends_with("\nroot@vm:~#"), "{said}");
}

#[test]
fn a_full_screen_program_and_what_scrolled_away() {
    let t = Tools::new();
    t.ok("term_look", json!({}));
    let said = t.until("\n90\n", "term_type", json!({"text": "seq 1 90"}));
    assert!(!said.lines().any(|l| l == "20"), "{said}");
    let said = t.ok("term_look", json!({"history": 500}));
    assert!(said.lines().any(|l| l == "20"), "{said}");
    assert!(said.contains("\n--- the screen\n"), "{said}");
    let e = t.call("term_look", json!({"history": 501})).unwrap_err();
    assert_eq!(e.0, "invalid");
    let alt = r"printf '\033[?1049h'; sleep 30";
    let full = "· full-screen program\n";
    t.until(full, "term_type", json!({ "text": alt }));
}

#[test]
fn guide_and_passwords_are_said() {
    let t = Tools::new();
    t.ok("term_look", json!({}));
    let asks = "· asks for a password: only the user may type it\n";
    t.until(asks, "term_type", json!({ "text": PASSWORD }));
    let e = t.call("term_type", json!({"text": "hunter2"})).unwrap_err();
    assert_eq!(e.0, "secret");
    t.ok("term_press", json!({"key": "ctrl+c"}));
    control::set_guide(&t.r.h, &t.r.term, true).unwrap();
    let said = t.ok("term_look", json!({}));
    let guide = "The user types here. Give them one command at a time and say what it does, then use term_wait.";
    let mut lines = said.lines();
    assert!(lines.next().unwrap().contains(" · Guide · "), "{said}");
    assert_eq!(lines.next(), Some(guide));
    assert_eq!(t.code("term_type", json!({"text": "ls"})), "guide");
}

#[test]
fn only_one_plain_line_goes_in() {
    let t = Tools::new();
    t.ok("term_look", json!({}));
    let code = |text: &str| t.code("term_type", json!({ "text": text }));
    assert_eq!(code("a\nb"), "one_line");
    assert_eq!(code("\u{3}"), "invalid");
    assert_eq!(code("\u{1b}[A"), "invalid");
    assert_eq!(code(&"é".repeat(4001)), "invalid");
    assert_eq!(t.code("term_type", json!({})), "invalid");
    assert_eq!(t.code("term_press", json!({"key": "hyper+x"})), "invalid");
    assert!(!t.r.shows("é"));
}

#[test]
fn a_shell_that_ends_is_said() {
    let t = Tools::new();
    t.ok("term_look", json!({}));
    let said = t.ok("term_type", json!({"text": "exit"}));
    assert!(
        said.contains("box") && said.contains("its shell has ended"),
        "{said}"
    );
}

#[test]
fn the_switch_off_refuses_every_tool() {
    let t = Tools::new();
    lock(&t.r.h.state.settings).agent_terminals = false;
    assert_eq!(t.code("term_look", json!({})), "off");
    assert_eq!(t.code("term_open", json!({"name": "vm"})), "off");
}
