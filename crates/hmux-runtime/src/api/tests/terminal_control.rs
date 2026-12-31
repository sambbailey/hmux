//! Who may type into a linked terminal, and who holds it: against real tmux.

use std::time::{Duration, Instant};

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::status::Status;
use hmux_core::store::TermLink;
use hmux_core::tmux::TermScreen;

use super::*;
use crate::app_state::lock;
use crate::simulators::SimUserBy;
use crate::term_control::{self as control, Denied, Input, Via};

/// A chat "boss" and a plain bash terminal "box" with the prompt `$ `.
pub(super) struct Rig {
    pub h: TestHost,
    pub ws: WorkspaceId,
    pub boss: AgentId,
    pub term: AgentId,
}

pub(super) const PASSWORD: &str =
    r#"sh -c 'printf "Password: "; stty -echo; read x; stty echo; echo got'"#;

impl Rig {
    pub fn new() -> Rig {
        let h = host();
        let ws = WorkspaceId(first_ws_id(&h));
        let boss = lock(&h.state.store)
            .add_acp_agent(&ws, Some("boss"), "claude")
            .unwrap();
        let term = bash(&h, &ws, "box");
        let r = Rig { h, ws, boss, term };
        r.wait("the prompt", |s| s.cursor_x == 2);
        r
    }

    pub fn linked() -> Rig {
        let r = Rig::new();
        control::link(&r.h, &r.term, &r.boss).unwrap();
        r
    }

    /// Linked, and the agent has typed something.
    fn held() -> Rig {
        let r = Rig::linked();
        r.look().unwrap();
        r.text("true").unwrap();
        r
    }

    pub fn screen(&self) -> TermScreen {
        let session = self.h.state.tmux_session_of(&self.term.0).unwrap();
        self.h.state.tmux.screen(&session, 0).unwrap()
    }

    pub fn shows(&self, text: &str) -> bool {
        self.screen().lines.iter().any(|l| l.contains(text))
    }

    pub fn wait(&self, what: &str, f: impl Fn(&TermScreen) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !f(&self.screen()) {
            let shown = self.screen().lines.join("\n");
            assert!(Instant::now() < end, "no {what} in:\n{}", shown.trim_end());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn wait_line(&self, line: &str) {
        self.wait(line, |s| s.lines.iter().any(|l| l == line));
    }

    pub fn look(&self) -> Result<TermScreen, Denied> {
        control::look(&self.h, &self.boss.0, &self.term, 0).map(Result::unwrap)
    }

    fn send(&self, via: Via, input: Input) -> Result<(), Denied> {
        control::act(&self.h, &self.boss.0, &self.term, via, input).map(Result::unwrap)
    }

    /// Types a line and presses Enter, as the tool does.
    pub fn text(&self, text: &str) -> Result<(), Denied> {
        self.send(Via::Tool, Input::Text { text, enter: true })
    }

    fn cli(&self, text: &str) -> Result<(), Denied> {
        self.send(Via::Cli, Input::Text { text, enter: true })
    }

    pub fn key(&self, key: &str) -> Result<(), Denied> {
        self.send(Via::Tool, Input::Key(key))
    }

    /// The owner's pane on it.
    pub fn attach(&self) {
        let args = AttachPaneArgs {
            agent_id: self.term.0.clone(),
            cols: 100,
            rows: 30,
            native: false,
        };
        attach_pane(&self.h, args, Arc::new(Collect::default())).unwrap();
    }

    pub fn owner(&self, data: &str) {
        let args = json!({"agentId": self.term.0, "data": data});
        dispatch(&self.h, "write_pane", args).unwrap();
    }

    /// Who the UI is told holds it, and whether it asks for a password.
    pub fn told(&self) -> (Option<SimUserBy>, bool) {
        let list = control::list(&self.h);
        let mine = list.iter().find(|u| u.term_id == self.term.0);
        mine.map_or((None, false), |u| (u.by, u.secret))
    }

    fn advance(&self, secs: u64) {
        self.h.state.term_control.advance(Duration::from_secs(secs));
    }

    pub fn opened(&self) {
        let mut store = lock(&self.h.state.store);
        store.agent_mut(&self.term).unwrap().link = Some(TermLink::new(self.boss.clone(), true));
    }
}

pub(super) fn bash(h: &TestHost, ws: &WorkspaceId, name: &str) -> AgentId {
    let command = ["/bin/bash", "--norc", "--noprofile"];
    let env = [("PS1", "$ "), ("BASH_SILENCE_DEPRECATION_WARNING", "1")];
    h.state
        .spawn_agent_full(
            ws,
            Some(name),
            AgentKind::Shell,
            Some(command.map(String::from).to_vec()),
            None,
            None,
            env.map(|(k, v)| (k.into(), v.into())).to_vec(),
        )
        .unwrap()
}

const AGENT: Option<SimUserBy> = Some(SimUserBy::Agent);
const OWNER: Option<SimUserBy> = Some(SimUserBy::Owner);

#[test]
fn an_unlinked_terminal_is_closed_to_agents() {
    let r = Rig::new();
    assert_eq!(r.look().unwrap_err(), Denied::NotLinked);
    assert_eq!(r.text("echo no"), Err(Denied::NotLinked));
    assert_eq!(r.cli("echo no"), Err(Denied::NotLinked));
    assert!(!r.shows("echo no"));
}

#[test]
fn linked_to_another_agent() {
    let r = Rig::linked();
    let other = lock(&r.h.state.store)
        .add_acp_agent(&r.ws, Some("other"), "claude")
        .unwrap();
    let e = control::look(&r.h, &other.0, &r.term, 0).unwrap_err();
    assert_eq!(e, Denied::NotLinked);
    // Linked on to the other: the first one's hold goes with it.
    r.look().unwrap();
    r.text("true").unwrap();
    control::link(&r.h, &r.term, &other).unwrap();
    assert_eq!(r.told().0, None);
    assert_eq!(r.text("true"), Err(Denied::NotLinked));
    control::look(&r.h, &other.0, &r.term, 0).unwrap().unwrap();
}

#[test]
fn the_switch_off() {
    let r = Rig::linked();
    let mut s = r.h.state.settings();
    s.agent_terminals = false;
    *lock(&r.h.state.settings) = s;
    assert_eq!(r.look().unwrap_err(), Denied::Off);
    assert_eq!(r.cli("echo no"), Err(Denied::Off));
    r.opened();
    r.cli("echo a$((1+1))").unwrap();
    r.wait_line("a2");
}

#[test]
fn a_shell_running_claude_is_not_typed_into() {
    let r = Rig::linked();
    let mut store = lock(&r.h.state.store);
    store.agent_mut(&r.term).unwrap().claude_active = true;
    drop(store);
    assert_eq!(r.text("hi"), Err(Denied::AgentTab));
    assert_eq!(r.look().unwrap_err(), Denied::AgentTab);
}

#[test]
fn look_first_then_type() {
    let r = Rig::linked();
    assert_eq!(r.text("echo a$((1+1))"), Err(Denied::LookFirst));
    assert_eq!(r.told().0, None, "a refusal takes no hold");
    r.look().unwrap();
    assert_eq!(r.told().0, None, "nor does a look");
    // Nobody watches it: no pane is attached.
    r.text("echo a$((1+1))").unwrap();
    assert_eq!(r.told().0, AGENT);
    let (s, _) = control::settled(&r.h, &r.boss.0, &r.term).unwrap();
    assert!(s.lines.iter().any(|l| l == "a2"), "{:?}", s.lines);
    // The next turn starts with a look again.
    control::agent_status(&r.h, &r.boss.0, Status::Idle);
    assert_eq!(r.text("true"), Err(Denied::LookFirst));
    r.cli("echo b$((1+1))").unwrap();
    r.wait_line("b2");
}

/// It may be on another machine now: a plain terminal that was in an SSH
/// session is back on this Mac.
#[test]
fn after_a_restart_the_agent_looks_first() {
    let r = Rig::held();
    dispatch(&r.h, "restart_agent", json!({ "agentId": r.term.0 })).unwrap();
    assert_eq!(r.text("echo no"), Err(Denied::LookFirst));
    r.look().unwrap();
    r.text("true").unwrap();
    // The owner's hold is no command's: it stays.
    control::take_over(&r.h, &r.term);
    dispatch(&r.h, "restart_agent", json!({ "agentId": r.term.0 })).unwrap();
    r.look().unwrap();
    assert_eq!(r.text("echo no"), Err(Denied::TakenOver));
}

#[test]
fn guide_refuses_input_but_shows() {
    let r = Rig::held();
    control::set_guide(&r.h, &r.term, true).unwrap();
    assert_eq!(r.told().0, None, "Guide has no hold");
    assert_eq!(r.text("true"), Err(Denied::Guide));
    assert_eq!(r.cli("true"), Err(Denied::Guide));
    r.look().unwrap();
    control::set_guide(&r.h, &r.term, false).unwrap();
    r.look().unwrap();
    r.text("true").unwrap();
}

#[test]
fn typing_takes_over_and_reaches_the_shell() {
    let r = Rig::held();
    r.attach();
    assert_eq!(r.told().0, AGENT);
    r.owner("xyzzy");
    assert_eq!(r.told().0, OWNER);
    r.wait("the owner's text", |s| {
        s.lines.iter().any(|l| l == "$ xyzzy")
    });
    assert_eq!(r.text("true"), Err(Denied::TakenOver));
    assert_eq!(r.cli("true"), Err(Denied::TakenOver));
    r.look().unwrap();
    // The button does the same.
    let r = Rig::held();
    control::take_over(&r.h, &r.term);
    assert_eq!(r.told().0, OWNER);
    assert_eq!(emitted(&r.h, "terminals-changed"), 2);
}

#[test]
fn focus_and_mouse_moves_do_not() {
    let r = Rig::held();
    r.attach();
    r.owner("\x1b[I");
    r.owner("\x1b[<35;1;1M");
    assert_eq!(r.told().0, AGENT);
    r.text("true").unwrap();
}

#[test]
fn a_password_is_the_owners_and_no_take_over() {
    let r = Rig::held();
    r.attach();
    r.text(PASSWORD).unwrap();
    wait_for("the password notice", || r.told() == (AGENT, true));
    assert_eq!(r.text("echo oops"), Err(Denied::Secret));
    assert_eq!(r.cli("echo oops"), Err(Denied::Secret));
    r.owner("hunter2");
    r.owner("\r");
    // Hidden, so not even its Enter shows.
    r.wait_line("Password: got");
    wait_for("the notice to go", || r.told() == (AGENT, false));
    assert!(!r.shows("oops") && !r.shows("hunter2"));
    r.text("echo a$((1+1))").unwrap();
    r.wait_line("a2");
}

#[test]
fn ctrl_c_and_esc_pass_a_password_prompt() {
    let r = Rig::held();
    r.text(PASSWORD).unwrap();
    r.wait("the question", |s| s.cursor_x == 10);
    assert_eq!(r.key("Enter"), Err(Denied::Secret));
    r.key("Escape").unwrap();
    r.key("C-c").unwrap();
    r.wait("the shell", |s| s.cursor_x == 2);
}

#[test]
fn not_a_password_lets_it_on_until_the_line_changes() {
    let r = Rig::held();
    r.text(r#"sh -c 'for i in 1 2; do printf "Password: "; read x; echo "got $x"; done'"#)
        .unwrap();
    wait_for("the password notice", || r.told() == (AGENT, true));
    control::not_a_password(&r.h, &r.term);
    assert_eq!(r.told(), (AGENT, false));
    r.text("one").unwrap();
    r.wait_line("got one");
    assert_eq!(r.text("two"), Err(Denied::Secret));
}

#[test]
fn several_lines() {
    let r = Rig::held();
    assert_eq!(r.text("echo a\necho b"), Err(Denied::OneLine));
    assert_eq!(r.cli("echo a\recho b"), Err(Denied::OneLine));
    r.opened();
    assert_eq!(r.text("echo a\necho b"), Err(Denied::OneLine));
    r.cli("echo a$((1+1))\necho b$((1+1))").unwrap();
    // The second line may be echoed before the first one's output.
    r.wait("a2", |s| s.lines.iter().any(|l| l.ends_with("a2")));
    r.wait_line("b2");
}

#[test]
fn a_hold_ends_with_the_turn_and_after_60_s() {
    let r = Rig::held();
    control::agent_status(&r.h, &r.boss.0, Status::Running);
    control::agent_status(&r.h, "somebody", Status::Idle);
    assert_eq!(r.told().0, AGENT);
    control::agent_status(&r.h, &r.boss.0, Status::Done);
    assert_eq!(r.told().0, None);

    r.look().unwrap();
    r.text("true").unwrap();
    r.advance(59);
    r.look().unwrap();
    r.advance(59);
    assert_eq!(r.told().0, AGENT, "a look is a call");
    r.advance(2);
    wait_for("the hold to end by itself", || r.told().0.is_none());
}

#[test]
fn the_owners_hold_lasts_until_handed_back() {
    let r = Rig::held();
    control::take_over(&r.h, &r.term);
    control::agent_status(&r.h, &r.boss.0, Status::Idle);
    r.advance(3600);
    r.look().unwrap();
    assert_eq!(r.text("true"), Err(Denied::TakenOver));
    control::hand_back(&r.h, &r.term);
    assert_eq!(r.told().0, None);
    // What it saw while the owner was at work is not what is there now.
    assert_eq!(r.text("true"), Err(Denied::LookFirst));
    r.look().unwrap();
    r.text("true").unwrap();
}

#[test]
fn the_owner_typing_with_no_hold() {
    let r = Rig::linked();
    r.attach();
    r.look().unwrap();
    r.owner("e");
    assert_eq!(r.cli("true"), Err(Denied::OwnerBusy));
    r.advance(4);
    assert_eq!(r.cli("true"), Err(Denied::OwnerBusy));
    r.advance(2);
    assert_eq!(r.text("cho a$((1+1))"), Err(Denied::LookFirst));
    r.cli("cho a$((1+1))").unwrap();
    r.wait_line("a2");
}

#[test]
fn unlinking_ends_it() {
    let r = Rig::held();
    assert!(control::unlink(&r.h, &r.term).unwrap());
    assert_eq!(r.told().0, None);
    assert_eq!(r.text("true"), Err(Denied::NotLinked));
    // Closing the agent does as well.
    let r = Rig::held();
    lock(&r.h.state.store).remove_agent(&r.boss);
    control::prune(&r.h);
    assert_eq!(r.told().0, None);
}

#[test]
fn a_closed_terminal_is_an_error_not_a_hang() {
    let r = Rig::held();
    let session = r.h.state.tmux_session_of(&r.term.0).unwrap();
    r.h.state.tmux.kill_session(&session).unwrap();
    let begun = Instant::now();
    assert!(control::look(&r.h, &r.boss.0, &r.term, 0).unwrap().is_err());
    assert!(control::settled(&r.h, &r.boss.0, &r.term).is_err());
    assert!(begun.elapsed() < Duration::from_secs(30));
}

#[test]
fn nothing_typed_is_logged() {
    let log = log_file();
    let r = Rig::held();
    r.attach();
    r.text("echo plugh-agent").unwrap();
    r.owner("plugh-owner");
    let _ = r.text("plugh-refused");
    control::hand_back(&r.h, &r.term);
    let log = std::fs::read_to_string(log).unwrap();
    assert!(log.contains(&format!("terminal {}", r.term)));
    assert!(!log.contains("plugh"));
}
