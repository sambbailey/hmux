//! Agents reading and typing into the terminals linked to them, and who is in
//! control of each: its agent or the owner. Every way in goes through here:
//! the `term_*` tools, `hmux term`, and the owner's own typing.
//!
//! Locks: a slot's lock may be held while tmux is asked, so that nothing slips
//! in between a check and the input it allows. Under it only the table's lock
//! is taken, which is a leaf. The store's is never taken under either.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use hmux_core::ids::AgentId;
use hmux_core::status::Status;
use hmux_core::store::{AgentKind, Store, TermLink};
use hmux_core::tmux::TermScreen;
use serde::Serialize;

use crate::app_state::lock;
use crate::command_alert;
use crate::eventlog;
use crate::host::Host;
use crate::simulators::SimUserBy;
use crate::term_screen::{
    asks_secret, git_prompt, like_a_prompt, prompt_of, rest, typed_by_person, typing_hidden, Rest,
};
use crate::term_wait::{self, Ended, Now, Shown, Wait};

/// How long an agent keeps a terminal that it no longer calls.
const QUIET: Duration = Duration::from_secs(60);
/// How long after the owner's last typing an agent's stays off.
const OWNER_QUIET: Duration = Duration::from_secs(5);
/// How often a terminal in use is looked at for a password prompt.
const WATCH_EVERY: Duration = Duration::from_millis(250);
/// A screen has settled once it is the same for this long, but
const SETTLED: Duration = Duration::from_millis(300);
/// not while the input has changed nothing yet: the echo may be slow.
const ECHO: Duration = Duration::from_secs(1);
const SETTLE_AT_MOST: Duration = Duration::from_secs(3);
/// How many lines above the screen are searched for text.
const ABOVE: usize = 500;

/// Why an agent may not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    NotLinked,
    Off,
    AgentTab,
    Guide,
    TakenOver,
    /// The owner has just typed in it.
    OwnerBusy,
    /// It has not seen the screen since it was last away.
    LookFirst,
    Secret,
    OneLine,
}

impl Denied {
    pub fn text(&self) -> &'static str {
        match self {
            Denied::NotLinked => "This terminal is not linked to you. The user can link it from its ⋯ menu, \"Link to agent…\". Ask them; don't work around it.",
            Denied::Off => "The user has turned linked terminals off for agents. Don't retry; ask them.",
            Denied::AgentTab => "An agent is running in this terminal. Use ask_agent to reach it.",
            Denied::Guide => "The user is typing here. Tell them what to run, then use term_wait.",
            Denied::TakenOver => "The user has taken over this terminal. Don't retry; you can still look and wait. They can hand it back.",
            Denied::OwnerBusy => "The user is typing in it right now. Look again in a few seconds.",
            Denied::LookFirst => "Look at the terminal first (term_look), so you know which machine and folder it is in.",
            Denied::Secret => "It asks for a password or code, which only the user may type. Tell them, then use term_wait. Ctrl+C and Esc still work.",
            Denied::OneLine => "Send one line at a time.",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Input<'a> {
    Text {
        text: &'a str,
        enter: bool,
    },
    /// By tmux's name ([`crate::term_screen::key_name`]).
    Key(&'a str),
}

impl Input<'_> {
    fn enters(&self) -> bool {
        matches!(
            self,
            Input::Text { enter: true, .. } | Input::Key("Enter" | "C-c")
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// A `term_*` tool.
    Tool,
    /// `hmux term`.
    Cli,
}

/// A linked terminal that somebody holds, or that asks for a password.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TermUse {
    pub term_id: String,
    pub by: Option<SimUserBy>,
    /// The linked agent.
    pub agent_id: String,
    pub name: String,
    /// It asks for a password.
    pub secret: bool,
}

#[derive(Default)]
pub struct TermControl {
    table: Mutex<Table>,
    /// Counts changes to links and modes: an input checked against an older
    /// one is checked again.
    epoch: AtomicU64,
    /// What the UI was last told. Held while telling, so that nothing older
    /// comes after.
    told: Mutex<Vec<TermUse>>,
}

#[derive(Default)]
struct Table {
    slots: HashMap<String, Arc<Slot>>,
    /// The owner's last typing in each terminal, linked or not.
    touched: HashMap<String, Instant>,
    /// The terminal each agent used last.
    used: HashMap<String, String>,
    /// Added to the clock; only tests move it.
    skew: Duration,
}

/// One terminal, for the agent it is linked to. Linking it on makes a new one.
struct Slot {
    agent_id: String,
    state: Mutex<Use>,
}

#[derive(Default)]
struct Use {
    hold: Option<Hold>,
    /// The agent has seen the screen and nobody else has typed since.
    seen: bool,
    /// It asks for a password, as of the last look at it.
    secret: bool,
    /// The question the owner said is not for a password.
    cleared: Option<u64>,
    /// The question it asks, while `secret`.
    asking: Option<u64>,
    /// The one its agent has been shown, and the one the owner was alerted to.
    told: Option<u64>,
    alerted: Option<u64>,
    /// What the agent saw last.
    shown: Option<Shown>,
    /// Its agent ended its turn and is to be woken.
    wake: Option<Wake>,
    /// [`prompt_of`] from before the last command.
    prompt: Option<String>,
    /// Something was typed since the last Enter.
    started: bool,
    /// The screen when the agent last pressed Enter, and when that was.
    entered: Option<(u64, Instant)>,
    watched: bool,
    /// How often it was restarted, for the waits from before.
    runs: u64,
}

struct Wake {
    wait: Wait,
    /// The terminal's name, for when it is gone.
    name: String,
}

struct Hold {
    owner: bool,
    /// The agent's last call.
    last: Instant,
}

impl Use {
    fn agent_holds(&self) -> bool {
        self.hold.as_ref().is_some_and(|h| !h.owner)
    }

    fn to_watch(&self) -> bool {
        self.agent_holds() || self.secret || self.wake.is_some()
    }

    fn owner_holds(&self) -> bool {
        self.hold.as_ref().is_some_and(|h| h.owner)
    }

    /// The agent is away: what it saw may not be what is there next time.
    fn let_go(&mut self) {
        (self.hold, self.seen) = (None, false);
    }

    /// The owner takes an agent's hold. False: no agent held it.
    fn seize(&mut self, term: &str) -> bool {
        let Some(h) = self.hold.as_mut().filter(|h| !h.owner) else {
            return false;
        };
        (h.owner, self.seen) = (true, false);
        eventlog::log(format!("terminal {term} taken over by the owner"));
        true
    }

    /// Whether `s` asks for a password, as far as the owner has not said no.
    fn judge(&mut self, s: &TermScreen) -> bool {
        let asks = asks_secret(s) || (!s.alternate && typing_hidden(&s.tty));
        let question = asks.then(|| question(s));
        if self.cleared != question {
            self.cleared = None;
        }
        self.secret = asks && self.cleared.is_none();
        self.asking = question.filter(|_| self.secret);
        self.secret
    }

    /// The agent gets to see `s`, the same for as long as `since`.
    fn show(&mut self, s: &TermScreen, since: Instant) {
        self.judge(s);
        self.told = self.asking;
        self.shown = Some(Shown::of(s, self.shown.as_ref(), since));
    }

    /// Whether `s` ends `wait`. `guide`: the owner types here.
    fn over(&self, wait: &mut Wait, s: &TermScreen, guide: bool) -> Option<Ended> {
        let now = Now {
            prompt: self.prompt.as_deref(),
            too_soon: self.too_soon(s),
            owner_types: guide || self.owner_holds(),
            secret: self.secret,
            started: self.started,
            runs: self.runs,
        };
        wait.step(s, &now)
    }

    /// The last Enter has changed nothing yet.
    fn too_soon(&self, s: &TermScreen) -> bool {
        self.entered
            .is_some_and(|(before, at)| before == hash_of(s) && at.elapsed() < SETTLE_AT_MOST)
    }

    /// Keeps the prompt a command is about to be typed at. A question of the
    /// last command is none, nor is an empty line.
    fn note_prompt(&mut self, s: &TermScreen) {
        let p = prompt_of(s);
        if !s.alternate && !p.is_empty() && (git_prompt(&p) || !p.ends_with([':', '?', ')', ']'])) {
            self.prompt = Some(p);
        }
    }
}

impl TermControl {
    fn now(&self) -> Instant {
        Instant::now() + lock(&self.table).skew
    }

    /// The slot of `term` for `agent`, made when there is none.
    fn slot(&self, term: &AgentId, agent: &str) -> Arc<Slot> {
        let mut t = lock(&self.table);
        let slot = t.slots.get(&term.0).filter(|s| s.agent_id == agent);
        slot.cloned().unwrap_or_else(|| {
            let slot = Arc::new(Slot {
                agent_id: agent.into(),
                state: Mutex::default(),
            });
            t.slots.insert(term.0.clone(), slot.clone());
            slot
        })
    }

    fn get(&self, term: &str) -> Option<Arc<Slot>> {
        lock(&self.table).slots.get(term).cloned()
    }

    /// `term` starts afresh, maybe on another machine: what its agent saw and
    /// typed there is no more. Only the owner's hold stays. Call it before the
    /// old session goes, and once the new one is there.
    pub(crate) fn restarted(&self, term: &str) {
        let Some(slot) = self.get(term) else {
            return;
        };
        let mut u = lock(&slot.state);
        let old = std::mem::take(&mut *u);
        *u = Use {
            hold: old.hold.filter(|h| h.owner),
            wake: old.wake,
            watched: old.watched,
            runs: old.runs + 1,
            ..Use::default()
        };
    }

    fn owner_recent(&self, term: &str) -> bool {
        let now = self.now();
        let t = lock(&self.table);
        let last = t.touched.get(term);
        last.is_some_and(|t| now.saturating_duration_since(*t) < OWNER_QUIET)
    }

    #[cfg(test)]
    pub(crate) fn advance(&self, d: Duration) {
        lock(&self.table).skew += d;
    }
}

fn hash(of: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

pub(crate) fn hash_of(s: &TermScreen) -> u64 {
    hash((&s.lines, s.cursor_x, s.cursor_y))
}

/// The line that asks, and all above it; without the `*` of a key pressed.
fn question(s: &TermScreen) -> u64 {
    let to = (s.cursor_y as usize + 1).min(s.lines.len());
    let above = &s.lines[..to.saturating_sub(1)];
    let line = s.lines.get(s.cursor_y as usize);
    hash((above, line.map(|l| l.trim_end_matches(['*', '•', ' ']))))
}

fn access(store: &Store, on: bool, agent: &str, term: &AgentId) -> Result<TermLink, Denied> {
    let t = store.agent(term).ok_or(Denied::NotLinked)?;
    if t.kind != AgentKind::Shell {
        return Err(Denied::AgentTab);
    }
    let link = t.link.clone().filter(|l| l.agent_id.0 == agent);
    let link = link.ok_or(Denied::NotLinked)?;
    if !on && !link.opened {
        return Err(Denied::Off);
    }
    if t.claude_active {
        return Err(Denied::AgentTab);
    }
    Ok(link)
}

fn link_of<H: Host>(host: &H, agent: &str, term: &AgentId) -> Result<TermLink, Denied> {
    let on = host.state().settings().agent_terminals;
    access(&lock(&host.state().store), on, agent, term)
}

/// Whether `agent` may read `term`: it is linked to it, the switch is on, and
/// no agent runs in it. Watching needs no more.
pub fn may_see<H: Host>(host: &H, agent: &str, term: &AgentId) -> Result<(), Denied> {
    link_of(host, agent, term).map(drop)
}

fn read<H: Host>(host: &H, term: &AgentId, history: usize) -> anyhow::Result<TermScreen> {
    let state = host.state();
    let session = state.tmux_session_of(&term.0)?;
    state.tmux.screen(&session, history)
}

/// The screen, for an agent. Takes no hold, but counts as a call. The outer
/// error says that it may not; the inner one why there is no screen.
pub fn look<H: Host>(
    host: &H,
    agent: &str,
    term: &AgentId,
    history: usize,
) -> Result<anyhow::Result<TermScreen>, Denied> {
    let link = link_of(host, agent, term)?;
    set_last_used(host, agent, term);
    let control = &host.state().term_control;
    let slot = control.slot(term, agent);
    let mut got = read(host, term, ABOVE.max(history));
    if let Ok(s) = &mut got {
        let now = control.now();
        let mut u = lock(&slot.state);
        u.show(s, Instant::now());
        s.history.drain(..s.history.len().saturating_sub(history));
        u.seen = true;
        if let Some(h) = &mut u.hold {
            h.last = now;
        }
        // The owner types here: the prompt they type the next command at.
        if (link.guide || u.owner_holds()) && like_a_prompt(s) {
            u.note_prompt(s);
        }
    }
    watch(host, term, &slot);
    tell(host);
    Ok(got)
}

/// Input from an agent. The checks, the hold and the input itself are under
/// one lock, so that neither a take-over nor a password prompt that is there
/// already is missed.
pub fn act<H: Host>(
    host: &H,
    agent: &str,
    term: &AgentId,
    via: Via,
    input: Input,
) -> Result<anyhow::Result<()>, Denied> {
    let control = &host.state().term_control;
    let done = loop {
        let epoch = control.epoch.load(Ordering::SeqCst);
        let link = link_of(host, agent, term)?;
        if link.guide {
            return Err(Denied::Guide);
        }
        let several = |t: &str| t.contains(['\n', '\r']);
        if matches!(input, Input::Text { text, .. } if several(text))
            && !(via == Via::Cli && link.opened)
        {
            return Err(Denied::OneLine);
        }
        let session = match host.state().tmux_session_of(&term.0) {
            Ok(s) => s,
            Err(e) => return Ok(Err(e)),
        };
        let slot = control.slot(term, agent);
        let mut u = lock(&slot.state);
        if control.epoch.load(Ordering::SeqCst) == epoch {
            break act_held(host, term, &session, &mut u, via, input);
        }
    };
    if matches!(done, Ok(Ok(()))) {
        set_last_used(host, agent, term);
    }
    watch(host, term, &control.slot(term, agent));
    tell(host);
    done
}

/// [`act`], once the link allows it, under the slot's lock.
fn act_held<H: Host>(
    host: &H,
    term: &AgentId,
    session: &str,
    u: &mut Use,
    via: Via,
    input: Input,
) -> Result<anyhow::Result<()>, Denied> {
    let control = &host.state().term_control;
    let now = control.now();
    expire(u, &term.0, now);
    if u.owner_holds() {
        return Err(Denied::TakenOver);
    }
    if u.hold.is_none() && control.owner_recent(&term.0) {
        return Err(Denied::OwnerBusy);
    }
    if via == Via::Tool && !u.seen {
        return Err(Denied::LookFirst);
    }
    let tmux = &host.state().tmux;
    let screen = match tmux.screen(session, 0) {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    if u.judge(&screen) && !matches!(input, Input::Key("C-c" | "Escape")) {
        return Err(Denied::Secret);
    }
    match &mut u.hold {
        Some(h) => h.last = now,
        None => {
            eventlog::log(format!("terminal {term} held by its agent"));
            u.hold = Some(Hold {
                owner: false,
                last: now,
            });
        }
    }
    if !u.started {
        u.note_prompt(&screen);
    }
    u.started = !input.enters();
    if input.enters() {
        u.entered = Some((hash_of(&screen), Instant::now()));
    }
    Ok(match input {
        Input::Key(key) => tmux.send_key(session, key),
        Input::Text { text, enter } => {
            tmux.send_literal(session, text).and_then(|()| match enter {
                true => tmux.send_enter(session),
                false => Ok(()),
            })
        }
    })
}

/// Ends the agent's hold if it has been quiet too long.
fn expire(u: &mut Use, term: &str, now: Instant) {
    let quiet = |h: &Hold| !h.owner && now.saturating_duration_since(h.last) >= QUIET;
    if u.hold.as_ref().is_some_and(quiet) {
        eventlog::log(format!("terminal {term} let go by its agent (quiet)"));
        u.let_go();
    }
}

/// The screen once an input has been worked off, or after 3 s, and how long it
/// has not changed. The agent has then seen it.
pub fn settled<H: Host>(
    host: &H,
    agent: &str,
    term: &AgentId,
) -> anyhow::Result<(TermScreen, Duration)> {
    let slot = host.state().term_control.slot(term, agent);
    let entered = lock(&slot.state).entered.map(|(h, _)| h);
    let begun = Instant::now();
    let mut screen = read(host, term, ABOVE)?;
    let mut changed = begun;
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let next = read(host, term, ABOVE)?;
        if next != screen {
            (screen, changed) = (next, Instant::now());
        }
        let nothing_yet = entered == Some(hash_of(&screen)) && begun.elapsed() < ECHO;
        if (changed.elapsed() >= SETTLED && !nothing_yet) || begun.elapsed() >= SETTLE_AT_MOST {
            break;
        }
    }
    let mut u = lock(&slot.state);
    u.show(&screen, changed);
    // Unless the owner took over meanwhile.
    u.seen = u.agent_holds();
    drop(u);
    screen.history.clear();
    watch(host, term, &slot);
    tell(host);
    Ok((screen, changed.elapsed()))
}

/// Whether the last command in `term` is over, going by `screen`, which has
/// been still for `still`. Right after an Enter that has changed nothing yet it
/// is not.
pub(crate) fn rest_of<H: Host>(
    host: &H,
    agent: &str,
    term: &AgentId,
    screen: &TermScreen,
    still: Duration,
) -> Rest {
    let slot = host.state().term_control.slot(term, agent);
    let u = lock(&slot.state);
    match u.too_soon(screen) {
        true => Rest::Running,
        false => rest(screen, u.prompt.as_deref(), still),
    }
}

/// [`rest_of`], for the agent to read: a prompt that it can see is not called
/// running only because it is another one than before, or has text typed at it.
pub(crate) fn rest_shown<H: Host>(
    host: &H,
    agent: &str,
    term: &AgentId,
    screen: &TermScreen,
    still: Duration,
) -> Rest {
    let now = rest_of(host, agent, term, screen, still);
    if now != Rest::Running || still < SETTLED || screen.alternate {
        return now;
    }
    let slot = host.state().term_control.slot(term, agent);
    let u = lock(&slot.state);
    let at = |p: &String| u.started && prompt_of(screen).starts_with(p.as_str());
    if u.prompt.as_ref().is_some_and(at) {
        return Rest::Finished;
    }
    let unchanged = u
        .entered
        .is_some_and(|(before, _)| before == hash_of(screen));
    match like_a_prompt(screen) && !unchanged {
        true => Rest::Maybe,
        false => Rest::Running,
    }
}

/// Whether `term` asked for a password when it was last looked at.
pub(crate) fn asks_now<H: Host>(host: &H, term: &AgentId) -> bool {
    let slot = host.state().term_control.get(&term.0);
    slot.is_some_and(|s| lock(&s.state).secret)
}

/// A wait that starts from what `agent` was last shown.
pub(crate) fn new_wait<H: Host>(
    host: &H,
    agent: &str,
    term: &AgentId,
    text: Option<String>,
) -> Result<Wait, Denied> {
    link_of(host, agent, term)?;
    set_last_used(host, agent, term);
    let slot = host.state().term_control.slot(term, agent);
    let first = lock(&slot.state).shown.is_none();
    if first {
        // Nothing to compare with: from what is there now.
        if let Ok(s) = read(host, term, ABOVE) {
            let from = Shown::of(&s, None, Instant::now());
            lock(&slot.state).shown.get_or_insert(from);
        }
    }
    let u = lock(&slot.state);
    let from = u.shown.clone().unwrap_or_else(|| {
        let empty = TermScreen::default();
        Shown::of(&empty, None, Instant::now())
    });
    let mut wait = Wait::new(text, &from, u.prompt.as_deref());
    wait.runs = u.runs;
    Ok(wait)
}

/// Why `term` has no screen; None when it may have one again.
fn lost<H: Host>(host: &H, term: &AgentId) -> Option<Ended> {
    match lock(&host.state().store).agent(term) {
        None => Some(Ended::Gone),
        Some(t) => (t.status == Status::Stopped).then_some(Ended::Stopped),
    }
}

/// One look of a blocking `wait`. It counts as a call. `secrets`: a question
/// for a password that the agent has not seen ends it.
pub(crate) fn step<H: Host>(
    host: &H,
    agent: &str,
    term: &AgentId,
    wait: &mut Wait,
    secrets: bool,
) -> Result<Option<Ended>, Denied> {
    let link = match link_of(host, agent, term) {
        Ok(l) => l,
        Err(_) if lost(host, term) == Some(Ended::Gone) => return Ok(Some(Ended::Gone)),
        Err(d) => return Err(d),
    };
    let control = &host.state().term_control;
    let slot = control.slot(term, agent);
    let Ok(s) = read(host, term, ABOVE) else {
        // Between a stop and a start there is none for a moment.
        return Ok(lost(host, term));
    };
    let now = control.now();
    let mut u = lock(&slot.state);
    u.judge(&s);
    if let Some(h) = &mut u.hold {
        h.last = now;
    }
    let ended = match secrets && u.secret && u.asking != u.told {
        true => Some(Ended::Secret),
        false => u.over(wait, &s, link.guide),
    };
    drop(u);
    watch(host, term, &slot);
    tell(host);
    Ok(ended)
}

/// Wakes `agent` when `wait` is over; instead of the one there was.
pub(crate) fn set_wake<H: Host>(
    host: &H,
    agent: &str,
    term: &AgentId,
    wait: Wait,
) -> Result<(), Denied> {
    link_of(host, agent, term)?;
    let slot = host.state().term_control.slot(term, agent);
    let name = note_waiting(host, term, true).unwrap_or_default();
    lock(&slot.state).wake = Some(Wake { wait, name });
    watch(host, term, &slot);
    Ok(())
}

/// Saves whether a wake is owed, so that a restart can say that it is lost.
/// Returns the terminal's name.
fn note_waiting<H: Host>(host: &H, term: &AgentId, waiting: bool) -> Option<String> {
    let mut store = lock(&host.state().store);
    let t = store.agent_mut(term)?;
    let name = t.name.clone();
    t.link.as_mut()?.waiting = waiting;
    if let Err(e) = store.save() {
        eventlog::log(format!("store save failed: {e:#}"));
    }
    Some(name)
}

/// The owner's input from a pane; it goes through whatever this does. Typing
/// takes the terminal from its agent, except the answer to a password prompt.
pub fn owner_input<H: Host>(host: &H, pane_key: &str, data: &[u8]) {
    if !typed_by_person(data) {
        return;
    }
    // Another client's pane is `id#client`.
    let term = pane_key.split('#').next().unwrap_or(pane_key);
    let control = &host.state().term_control;
    let slot = control.get(term);
    let mut seized = false;
    if let Some(slot) = &slot {
        let mut u = lock(&slot.state);
        if u.secret {
            return;
        }
        u.seen = false;
        u.started = !data.contains(&b'\r');
        seized = u.seize(term);
    }
    let now = control.now();
    lock(&control.table).touched.insert(term.into(), now);
    if seized {
        tell(host);
    }
}

/// The owner takes it from the agent that holds it.
pub fn take_over<H: Host>(host: &H, term: &AgentId) {
    if let Some(slot) = host.state().term_control.get(&term.0) {
        lock(&slot.state).seize(&term.0);
        tell(host);
    }
}

/// Frees it at once for its agent.
pub fn hand_back<H: Host>(host: &H, term: &AgentId) {
    let control = &host.state().term_control;
    lock(&control.table).touched.remove(&term.0);
    if let Some(slot) = control.get(&term.0) {
        let mut u = lock(&slot.state);
        if u.owner_holds() {
            eventlog::log(format!("terminal {term} handed back"));
            u.let_go();
        }
        drop(u);
        tell(host);
    }
}

/// The owner says that the question on screen is not for a password.
pub fn not_a_password<H: Host>(host: &H, term: &AgentId) {
    let Some(slot) = host.state().term_control.get(&term.0) else {
        return;
    };
    if let Ok(s) = read(host, term, 0) {
        let mut u = lock(&slot.state);
        (u.cleared, u.secret) = (Some(question(&s)), false);
    }
    tell(host);
}

/// Saves a change to a link, then ends the hold it had. Whatever its agent was
/// typing is through, or is checked again, when this returns.
fn change<H: Host, T>(
    host: &H,
    term: &AgentId,
    keep: bool,
    with: impl FnOnce(&mut Store) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let control = &host.state().term_control;
    let out = {
        let mut store = lock(&host.state().store);
        let out = with(&mut store)?;
        store.save()?;
        out
    };
    control.epoch.fetch_add(1, Ordering::SeqCst);
    if let Some(slot) = control.get(&term.0) {
        lock(&slot.state).let_go();
        if !keep {
            lock(&slot.state).wake = None;
            lock(&control.table).slots.remove(&term.0);
        }
    }
    host.emit("workspaces-changed", serde_json::json!({}));
    tell(host);
    Ok(out)
}

/// Links `term` to `agent`, in Drive.
pub fn link<H: Host>(host: &H, term: &AgentId, agent: &AgentId) -> anyhow::Result<()> {
    change(host, term, false, |s| s.link_terminal(term, agent))
}

/// False when it was not linked.
pub fn unlink<H: Host>(host: &H, term: &AgentId) -> anyhow::Result<bool> {
    change(host, term, false, |s| Ok(s.unlink_terminal(term)))
}

/// Guide: the owner types and the agent only watches.
pub fn set_guide<H: Host>(host: &H, term: &AgentId, guide: bool) -> anyhow::Result<()> {
    change(host, term, true, |s| {
        let link = s.agent_mut(term).and_then(|t| t.link.as_mut());
        link.ok_or_else(|| anyhow!("this terminal is not linked"))?
            .guide = guide;
        Ok(())
    })
}

/// An agent's holds end with its turn.
pub fn agent_status<H: Host>(host: &H, agent_id: &str, status: Status) {
    if !matches!(status, Status::Idle | Status::Done | Status::Stopped) {
        return;
    }
    let slots: Vec<(String, Arc<Slot>)> = lock(&host.state().term_control.table)
        .slots
        .iter()
        .filter(|(_, s)| s.agent_id == agent_id)
        .map(|(t, s)| (t.clone(), s.clone()))
        .collect();
    if slots.is_empty() {
        return;
    }
    for (term, slot) in slots {
        let mut u = lock(&slot.state);
        u.seen = false;
        if u.agent_holds() {
            eventlog::log(format!("terminal {term} let go by its agent"));
            u.let_go();
        }
    }
    tell(host);
}

/// After a tab or an agent went.
pub fn prune<H: Host>(host: &H) {
    let control = &host.state().term_control;
    let known: Vec<String> = {
        let t = lock(&control.table);
        let all = t.slots.keys().chain(t.touched.keys()).chain(t.used.keys());
        all.cloned().collect()
    };
    if known.is_empty() {
        return;
    }
    // Each tab there still is, and the agent it is linked to.
    let there: HashMap<String, Option<String>> = {
        let store = lock(&host.state().store);
        let tab = |id: String| {
            let a = store.agent(&AgentId(id.clone()))?;
            Some((id, a.link.as_ref().map(|l| l.agent_id.0.clone())))
        };
        known.into_iter().filter_map(tab).collect()
    };
    let gone: Vec<(String, Arc<Slot>)> = {
        let mut t = lock(&control.table);
        t.touched.retain(|term, _| there.contains_key(term));
        t.used.retain(|agent, _| there.contains_key(agent));
        let linked = |term: &String, s: &Arc<Slot>| {
            there
                .get(term)
                .is_some_and(|l| l.as_ref() == Some(&s.agent_id))
        };
        let gone = t.slots.iter().filter(|(term, s)| !linked(term, s));
        let gone = gone.map(|(t, s)| (t.clone(), s.clone())).collect();
        t.slots.retain(|term, s| linked(term, s));
        gone
    };
    if gone.is_empty() {
        return;
    }
    // Its watcher ends with the hold.
    for (term, slot) in gone {
        let mut u = lock(&slot.state);
        u.let_go();
        let wake = u.wake.take().filter(|_| !there.contains_key(&term));
        drop(u);
        if let Some(w) = wake {
            // On its own: who called may hold a lock that a wake takes.
            let host = host.clone();
            std::thread::spawn(move || {
                term_wait::fire(&host, &slot.agent_id, &w.name, Ended::Gone, None)
            });
        }
    }
    tell(host);
}

/// The terminal this agent looked at or typed into last.
pub(crate) fn last_used<H: Host>(host: &H, agent: &str) -> Option<AgentId> {
    let t = lock(&host.state().term_control.table);
    t.used.get(agent).cloned().map(AgentId)
}

/// Makes `term` the one this agent's calls without a name mean.
pub(crate) fn set_last_used<H: Host>(host: &H, agent: &str, term: &AgentId) {
    let mut t = lock(&host.state().term_control.table);
    t.used.insert(agent.into(), term.0.clone());
}

/// The linked terminals that the UI has something to say about.
pub fn list<H: Host>(host: &H) -> Vec<TermUse> {
    let slots: Vec<(String, Arc<Slot>)> = lock(&host.state().term_control.table)
        .slots
        .iter()
        .map(|(t, s)| (t.clone(), s.clone()))
        .collect();
    let mut out: Vec<TermUse> = slots
        .into_iter()
        .filter_map(|(term_id, slot)| {
            let u = lock(&slot.state);
            let by = u.hold.as_ref().map(|h| match h.owner {
                true => SimUserBy::Owner,
                false => SimUserBy::Agent,
            });
            (by.is_some() || u.secret).then(|| TermUse {
                term_id,
                by,
                agent_id: slot.agent_id.clone(),
                name: String::new(),
                secret: u.secret,
            })
        })
        .collect();
    if !out.is_empty() {
        let store = lock(&host.state().store);
        for u in &mut out {
            let agent = store.agent(&AgentId(u.agent_id.clone()));
            u.name = agent.map(|a| a.name.clone()).unwrap_or_default();
        }
    }
    out.sort_by(|a, b| a.term_id.cmp(&b.term_id));
    out
}

/// Tells the UI, when there is something new. Call it with no lock held.
fn tell<H: Host>(host: &H) {
    let mut told = lock(&host.state().term_control.told);
    let now = list(host);
    if *told != now {
        host.emit("terminals-changed", serde_json::json!(now));
        *told = now;
    }
}

/// Looks at the terminal while its agent holds it, is to be woken, or it asks
/// for a password: for the question to come and go, for a quiet agent's hold to
/// end, and for the wait to be over.
fn watch<H: Host>(host: &H, term: &AgentId, slot: &Arc<Slot>) {
    {
        let mut u = lock(&slot.state);
        if u.watched || !u.to_watch() {
            return;
        }
        u.watched = true;
    }
    let (host, term, slot) = (host.clone(), term.clone(), slot.clone());
    std::thread::spawn(move || loop {
        std::thread::sleep(WATCH_EVERY);
        // Not under the lock: the owner's typing would wait for tmux.
        let screen = read(&host, &term, ABOVE);
        let link = link_of(&host, &slot.agent_id, &term);
        let lost = screen.as_ref().err().and_then(|_| lost(&host, &term));
        let now = host.state().term_control.now();
        let (mut over, mut alert) = (None, false);
        let mut u = lock(&slot.state);
        expire(&mut u, &term.0, now);
        match &screen {
            Ok(s) => {
                u.judge(s);
                alert = u.secret && u.alerted != u.asking;
                u.alerted = u.asking;
            }
            // Closed, or not there any more.
            Err(_) => u.secret = false,
        }
        if let Some(mut w) = u.wake.take() {
            let ended = match (&link, &screen) {
                (Ok(l), Ok(s)) => u.over(&mut w.wait, s, l.guide),
                _ => lost,
            };
            match ended {
                Some(e) => over = Some((w.name, e)),
                // It ends with the link.
                None if link == Err(Denied::NotLinked) => {}
                None => u.wake = Some(w),
            }
        }
        let on = u.to_watch();
        u.watched = on;
        drop(u);
        tell(&host);
        if alert {
            command_alert::password(&host, &term);
        }
        if let Some((name, ended)) = over {
            note_waiting(&host, &term, false);
            term_wait::fire(&host, &slot.agent_id, &name, ended, screen.as_ref().ok());
        }
        if !on {
            return;
        }
    });
}
