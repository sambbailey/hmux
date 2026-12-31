//! Agents looking at and acting on a simulator, and who is in control of it:
//! one agent or the owner.

use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use hmux_core::ids::AgentId;
use hmux_core::status::Status;
use serde_json::{json, Value};

use crate::app_state::lock;
use crate::eventlog;
use crate::host::Host;
use crate::simctl::SimState;
use crate::simulators::{self, SimDeviceDto, SimListDto, SimUserBy, SimUserDto};

/// How long an agent keeps a device that it no longer calls.
const QUIET: Duration = Duration::from_secs(60);
/// How long after the owner's last input an agent's stays off.
const OWNER_QUIET: Duration = Duration::from_secs(5);
const NO_DRIVER: &str = "there are no simulators here";

/// The screen, as the device is held.
#[derive(Debug, Clone, PartialEq)]
pub struct SimPicture {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub orientation: u32,
    /// False: this device takes no input.
    pub input: bool,
}

/// One part of a gesture or of typing.
#[derive(Debug, Clone, PartialEq)]
pub enum SimStep {
    /// Input as a pane gives it.
    Send(Value),
    Wait(Duration),
}

/// What hmux can do with a simulator, whether or not a pane shows it.
pub trait SimDriver: Send + Sync {
    /// The screen once it has settled. Blocks for up to 5 s.
    fn look(&self, udid: &str) -> Result<SimPicture, String>;
    /// Queues them, in order, behind what is queued already. Never blocks.
    fn act(&self, udid: &str, steps: Vec<SimStep>) -> Result<(), String>;
}

/// Why an agent may not.
#[derive(Debug, Clone, PartialEq)]
pub enum Denied {
    /// The other one's name.
    OtherAgent(String),
    TakenOver,
    /// The owner has just used it.
    OwnerBusy,
    /// This hold has not seen the screen yet.
    LookFirst,
}

#[derive(Debug, Clone, Copy)]
pub struct Caller<'a> {
    pub agent_id: &'a str,
    pub name: &'a str,
}

/// Who holds what. Its lock is a leaf: the store's and `Simulators`' are never
/// taken, and nothing is emitted, while it is held.
#[derive(Default)]
pub struct SimControl {
    table: Mutex<Table>,
    /// A hold went, or the clock was moved: the watching threads look again.
    changed: Condvar,
}

#[derive(Default)]
struct Table {
    holds: HashMap<String, Hold>,
    /// The owner's last input to each device.
    touched: HashMap<String, Instant>,
    /// Devices whose last look said they take no input.
    deaf: HashSet<String>,
    /// The device each agent last opened, looked at or acted on. It outlives the hold.
    used: HashMap<String, String>,
    next: u64,
    /// Added to the clock; only tests move it.
    skew: Duration,
}

struct Hold {
    /// Anew for each holder: what an earlier one left running finds no match.
    id: u64,
    owner: bool,
    /// The owner's: the agent it was taken from.
    agent_id: String,
    name: String,
    /// Width, height and orientation as the holder last saw them.
    picture: Option<(u32, u32, u32)>,
    last: Instant,
    /// Looks that are running.
    looking: u32,
}

impl Table {
    fn now(&self) -> Instant {
        Instant::now() + self.skew
    }

    /// How long an agent's hold has left. A running look is a call.
    fn left(&self, h: &Hold) -> Duration {
        match h.looking {
            0 => (h.last + QUIET).saturating_duration_since(self.now()),
            _ => QUIET,
        }
    }

    /// Ends the agent's hold on `udid` if it has been quiet too long.
    fn expire(&mut self, udid: &str) -> bool {
        let quiet = |h: &Hold| !h.owner && self.left(h).is_zero();
        let Some(h) = self.holds.get(udid).filter(|h| quiet(h)) else {
            return false;
        };
        eventlog::log(format!(
            "simulator {udid} let go by agent {} (quiet)",
            h.agent_id
        ));
        self.holds.remove(udid);
        true
    }

    fn owner_recent(&self, udid: &str) -> bool {
        let now = self.now();
        self.touched
            .get(udid)
            .is_some_and(|t| now.saturating_duration_since(*t) < OWNER_QUIET)
    }

    fn begin(&mut self, udid: &str, by: Caller) -> &mut Hold {
        self.next += 1;
        eventlog::log(format!("simulator {udid} held by agent {}", by.agent_id));
        let hold = Hold {
            id: self.next,
            owner: false,
            agent_id: by.agent_id.into(),
            name: by.name.into(),
            picture: None,
            last: self.now(),
            looking: 0,
        };
        self.holds.entry(udid.into()).insert_entry(hold).into_mut()
    }

    /// The owner takes an agent's hold. False: no agent held it.
    fn seize<H: Host>(&mut self, host: &H, udid: &str) -> bool {
        let Some(h) = self.holds.get_mut(udid).filter(|h| !h.owner) else {
            return false;
        };
        self.next += 1;
        (h.id, h.owner, h.picture) = (self.next, true, None);
        eventlog::log(format!(
            "simulator {udid} taken over from agent {}",
            h.agent_id
        ));
        // Behind what the agent has queued, ahead of what the owner does next.
        if let Some(driver) = host.state().sims.driver() {
            let _ = driver.act(udid, vec![SimStep::Send(json!({"t": "letgo"}))]);
        }
        true
    }
}

impl SimControl {
    /// Puts into each device who holds it.
    pub(crate) fn fill(&self, devices: &mut [SimDeviceDto]) {
        let t = lock(&self.table);
        for d in devices {
            d.user = t.holds.get(&d.device.udid).map(|h| SimUserDto {
                by: match h.owner {
                    true => SimUserBy::Owner,
                    false => SimUserBy::Agent,
                },
                agent_id: h.agent_id.clone(),
                name: h.name.clone(),
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn advance(&self, d: Duration) {
        lock(&self.table).skew += d;
        self.changed.notify_all();
    }

    /// Whether the owner holds it, and the agent's ID.
    #[cfg(test)]
    pub(crate) fn holder(&self, udid: &str) -> Option<(bool, String)> {
        let t = lock(&self.table);
        t.holds.get(udid).map(|h| (h.owner, h.agent_id.clone()))
    }
}

/// Tells the UI, and ends the new hold once its agent is quiet.
fn watch<H: Host>(host: &H, udid: &str, id: u64) {
    simulators::resend(host);
    let (host, udid) = (host.clone(), udid.to_string());
    std::thread::spawn(move || {
        let control = &host.state().sim_control;
        let mut t = lock(&control.table);
        loop {
            let Some(h) = t.holds.get(&udid).filter(|h| h.id == id && !h.owner) else {
                return;
            };
            let left = t.left(h);
            if left.is_zero() {
                break;
            }
            t = control
                .changed
                .wait_timeout(t, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        t.expire(&udid);
        drop(t);
        simulators::resend(&host);
    });
}

/// The screen, for an agent. Takes the hold unless the owner is at it. The
/// outer error says the agent may not; the inner one why there is no picture.
pub fn look<H: Host>(
    host: &H,
    udid: &str,
    by: Caller,
) -> Result<Result<SimPicture, String>, Denied> {
    let Some(driver) = host.state().sims.driver() else {
        return Ok(Err(NO_DRIVER.into()));
    };
    let control = &host.state().sim_control;
    // The hold this look is a call of, and whether it began it.
    let (mine, new, expired) = {
        let mut t = lock(&control.table);
        let expired = t.expire(udid);
        let (now, owner_recent) = (t.now(), t.owner_recent(udid));
        let (hold, new) = match t.holds.get_mut(udid) {
            Some(h) if h.owner => (None, false),
            Some(h) if h.agent_id != by.agent_id => return Err(Denied::OtherAgent(h.name.clone())),
            Some(h) => (Some(h), false),
            None if owner_recent => (None, false),
            None => (Some(t.begin(udid, by)), true),
        };
        let mine = hold.map(|h| {
            h.looking += 1;
            h.last = now;
            h.id
        });
        t.used.insert(by.agent_id.into(), udid.into());
        (mine, new, expired)
    };
    match mine {
        Some(id) if new => watch(host, udid, id),
        _ if expired => simulators::resend(host),
        _ => {}
    }
    let got = driver.look(udid);
    if let Ok(p) = &got {
        let mut t = lock(&control.table);
        match p.input {
            true => t.deaf.remove(udid),
            false => t.deaf.insert(udid.into()),
        };
    }
    if let Some(id) = mine {
        let mut t = lock(&control.table);
        let now = t.now();
        if let Some(h) = t.holds.get_mut(udid).filter(|h| h.id == id) {
            h.looking -= 1;
            h.last = now;
            if let Ok(p) = &got {
                h.picture = Some((p.width, p.height, p.orientation));
            }
        }
    }
    Ok(got)
}

/// Input from an agent; `steps` gets the last picture's (width, height,
/// orientation). It runs under the control lock, so it must only compute.
pub fn act<H: Host>(
    host: &H,
    udid: &str,
    by: Caller,
    needs_look: bool,
    steps: impl FnOnce(Option<(u32, u32, u32)>) -> Result<Vec<SimStep>, String>,
) -> Result<Result<(), String>, Denied> {
    let Some(driver) = host.state().sims.driver() else {
        return Ok(Err(NO_DRIVER.into()));
    };
    let mut began = None;
    let (expired, done) = {
        let mut t = lock(&host.state().sim_control.table);
        let expired = t.expire(udid);
        let (now, owner_recent) = (t.now(), t.owner_recent(udid));
        let hold = match t.holds.get(udid) {
            Some(h) if h.owner => Err(Denied::TakenOver),
            Some(h) if h.agent_id != by.agent_id => Err(Denied::OtherAgent(h.name.clone())),
            Some(_) => Ok(()),
            None if owner_recent => Err(Denied::OwnerBusy),
            None => {
                began = Some(t.begin(udid, by).id);
                Ok(())
            }
        };
        if !matches!(hold, Err(Denied::OtherAgent(_))) {
            t.used.insert(by.agent_id.into(), udid.into());
        }
        let hold = hold.map(|_| t.holds.get_mut(udid).expect("just held"));
        // Queued under the lock, so that a take-over can't slip in between.
        let done = hold.and_then(|h| {
            h.last = now;
            if needs_look && h.picture.is_none() {
                return Err(Denied::LookFirst);
            }
            Ok(steps(h.picture).and_then(|s| driver.act(udid, s)))
        });
        (expired, done)
    };
    match began {
        Some(id) => watch(host, udid, id),
        None if expired => simulators::resend(host),
        None => {}
    }
    done
}

/// The owner's event from a pane. False: drop it.
pub fn owner_input<H: Host>(host: &H, udid: &str, event: &Value) -> bool {
    let control = &host.state().sim_control;
    match event["t"].as_str() {
        // A pane that loses focus must not lift the agent's finger.
        Some("letgo") => return lock(&control.table).holds.get(udid).is_none_or(|h| h.owner),
        // Letting go is no sign that the owner wants the device. It always
        // goes through: a key pressed before the agent came must not stay down.
        Some("key") if event["down"] == false => return true,
        Some("touch" | "key" | "text" | "paste" | "home" | "rotate") => {}
        _ => return true,
    }
    let changed = {
        let mut t = lock(&control.table);
        let expired = t.expire(udid);
        let now = t.now();
        t.touched.insert(udid.into(), now);
        t.seize(host, udid) || expired
    };
    if changed {
        control.changed.notify_all();
        simulators::resend(host);
    }
    true
}

/// The owner takes it from the agent that holds it.
pub fn take_over<H: Host>(host: &H, udid: &str) {
    let control = &host.state().sim_control;
    let changed = {
        let mut t = lock(&control.table);
        let expired = t.expire(udid);
        t.seize(host, udid) || expired
    };
    if changed {
        control.changed.notify_all();
        simulators::resend(host);
    }
}

/// Frees it at once for agents.
pub fn hand_back<H: Host>(host: &H, udid: &str) {
    let changed = {
        let mut t = lock(&host.state().sim_control.table);
        t.touched.remove(udid);
        let held = t.holds.get(udid).filter(|h| h.owner);
        if let Some(h) = held {
            eventlog::log(format!(
                "simulator {udid} handed back (agent {})",
                h.agent_id
            ));
            t.holds.remove(udid);
            true
        } else {
            false
        }
    };
    if changed {
        simulators::resend(host);
    }
}

/// An agent's holds end with its turn.
pub fn agent_status<H: Host>(host: &H, agent_id: &str, status: Status) {
    if !matches!(status, Status::Idle | Status::Done | Status::Stopped) {
        return;
    }
    let control = &host.state().sim_control;
    let changed = {
        let mut t = lock(&control.table);
        let before = t.holds.len();
        t.holds.retain(|udid, h| {
            let ends = !h.owner && h.agent_id == agent_id;
            if ends {
                eventlog::log(format!("simulator {udid} let go by agent {agent_id}"));
            }
            !ends
        });
        t.holds.len() != before
    };
    if changed {
        control.changed.notify_all();
        simulators::resend(host);
    }
}

/// Whether the owner holds it.
pub(crate) fn owner_has<H: Host>(host: &H, udid: &str) -> bool {
    let t = lock(&host.state().sim_control.table);
    t.holds.get(udid).is_some_and(|h| h.owner)
}

/// False once a look has said that it takes none.
pub(crate) fn takes_input<H: Host>(host: &H, udid: &str) -> bool {
    !lock(&host.state().sim_control.table).deaf.contains(udid)
}

/// Width, height and orientation as this agent last saw them, while it holds it.
pub(crate) fn seen_by<H: Host>(host: &H, udid: &str, agent_id: &str) -> Option<(u32, u32, u32)> {
    let t = lock(&host.state().sim_control.table);
    let held = t.holds.get(udid);
    held.filter(|h| !h.owner && h.agent_id == agent_id)?.picture
}

/// This agent is done with it.
pub(crate) fn let_go<H: Host>(host: &H, udid: &str, agent_id: &str) {
    let control = &host.state().sim_control;
    {
        let mut t = lock(&control.table);
        let held = t.holds.get(udid);
        if !held.is_some_and(|h| !h.owner && h.agent_id == agent_id) {
            return;
        }
        t.holds.remove(udid);
    }
    eventlog::log(format!(
        "simulator {udid} let go by agent {agent_id} (closed)"
    ));
    control.changed.notify_all();
    simulators::resend(host);
}

/// Whether an agent other than `agent_id` holds it, not the owner.
pub(crate) fn other_agent_has<H: Host>(host: &H, udid: &str, agent_id: &str) -> bool {
    let t = lock(&host.state().sim_control.table);
    t.holds
        .get(udid)
        .is_some_and(|h| !h.owner && h.agent_id != agent_id)
}

/// Makes `udid` the one this agent's calls without a name mean; takes no hold.
pub(crate) fn set_last_used<H: Host>(host: &H, agent_id: &str, udid: &str) {
    lock(&host.state().sim_control.table)
        .used
        .insert(agent_id.into(), udid.into());
}

/// The device this agent last opened, looked at or acted on, held by it or not.
pub(crate) fn last_used<H: Host>(host: &H, agent_id: &str) -> Option<String> {
    lock(&host.state().sim_control.table)
        .used
        .get(agent_id)
        .cloned()
}

/// Forgets what agents that are gone used last.
fn forget_gone<H: Host>(host: &H) {
    let control = &host.state().sim_control;
    let mut agents: Vec<String> = lock(&control.table).used.keys().cloned().collect();
    {
        let store = lock(&host.state().store);
        agents.retain(|a| store.agent(&AgentId(a.clone())).is_none());
    }
    let mut t = lock(&control.table);
    for a in agents {
        t.used.remove(&a);
    }
}

/// Drops the holds that have nothing to hold on to: the agent is gone, no tab
/// shows the owner's device any more, or `list` says the device is off.
pub(crate) fn drop_gone<H: Host>(host: &H, list: Option<&SimListDto>) -> bool {
    forget_gone(host);
    let control = &host.state().sim_control;
    let held: Vec<(String, u64, bool, String)> = lock(&control.table)
        .holds
        .iter()
        .map(|(u, h)| (u.clone(), h.id, h.owner, h.agent_id.clone()))
        .collect();
    if held.is_empty() {
        return false;
    }
    let off = |udid: &str| {
        list.is_some_and(|l| {
            !l.devices
                .iter()
                .any(|d| d.device.udid == udid && d.device.state != SimState::Off)
        })
    };
    let gone: Vec<(String, u64)> = {
        let store = lock(&host.state().store);
        let shown = |udid: &str| {
            let mut tabs = store.workspaces.iter().flat_map(|w| &w.sims);
            tabs.any(|s| s.udid == udid)
        };
        held.into_iter()
            .filter(|(udid, _, owner, agent)| {
                off(udid)
                    || (*owner && !shown(udid))
                    || store.agent(&AgentId(agent.clone())).is_none()
            })
            .map(|(udid, id, ..)| (udid, id))
            .collect()
    };
    let mut changed = false;
    {
        let mut t = lock(&control.table);
        for (udid, id) in gone {
            if t.holds.get(&udid).is_some_and(|h| h.id == id) {
                let h = t.holds.remove(&udid).expect("just seen");
                eventlog::log(format!(
                    "simulator {udid} no longer held (agent {})",
                    h.agent_id
                ));
                changed = true;
            }
        }
    }
    if changed {
        control.changed.notify_all();
    }
    changed
}

/// After a tab or an agent went.
pub(crate) fn prune<H: Host>(host: &H) {
    if drop_gone(host, None) {
        simulators::resend(host);
    }
}

/// A driver that records what it is given, for tests.
#[cfg(test)]
pub(crate) mod testing {
    use std::sync::mpsc::{Receiver, Sender};
    use std::sync::Mutex;

    use super::*;
    use crate::app_state::lock;

    #[derive(Default)]
    pub struct FakeDriver {
        pub acted: Mutex<Vec<(String, Vec<SimStep>)>>,
        /// Set: a look says it has begun, then waits to be let go.
        pub gate: Mutex<Option<(Sender<()>, Receiver<()>)>>,
        /// What a look answers; None: a 4 by 8 picture.
        pub shows: Mutex<Option<Result<SimPicture, String>>>,
    }

    impl SimDriver for FakeDriver {
        fn look(&self, _: &str) -> Result<SimPicture, String> {
            if let Some((begun, go)) = lock(&self.gate).take() {
                let _ = begun.send(());
                let _ = go.recv_timeout(Duration::from_secs(10));
            }
            lock(&self.shows).clone().unwrap_or_else(|| {
                Ok(SimPicture {
                    jpeg: vec![1],
                    width: 4,
                    height: 8,
                    orientation: 1,
                    input: true,
                })
            })
        }

        fn act(&self, udid: &str, steps: Vec<SimStep>) -> Result<(), String> {
            lock(&self.acted).push((udid.into(), steps));
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;
    use std::sync::Arc;

    use hmux_core::status::Status;
    use serde_json::json;

    use super::testing::FakeDriver;
    use super::*;
    use crate::app_state::{lock, AppState, CoreState};
    use crate::host::Host;

    struct NoNotify;
    impl crate::notify::Notifier for NoNotify {
        fn request_permission(&self) {}
        fn notify(&self, _: crate::notify::Banner) {}
    }

    const UDID: &str = "UDID-1";
    const A: Caller = Caller {
        agent_id: "a1",
        name: "Fix login",
    };
    const B: Caller = Caller {
        agent_id: "a2",
        name: "Add search",
    };

    struct TestHost {
        state: Arc<AppState>,
        poller: Arc<crate::usage_poller::Poller>,
        driver: Arc<FakeDriver>,
        _dir: Arc<tempfile::TempDir>,
        /// The host the test made, not a clone: see the `Drop`.
        made: bool,
    }

    impl Clone for TestHost {
        fn clone(&self) -> Self {
            TestHost {
                state: self.state.clone(),
                poller: self.poller.clone(),
                driver: self.driver.clone(),
                _dir: self._dir.clone(),
                made: false,
            }
        }
    }

    /// A call still waiting in a thread when the test ends keeps a clone, and
    /// with it the folder: the host the test made removes it.
    impl Drop for TestHost {
        fn drop(&mut self) {
            if self.made {
                hmux_test_util::remove_for_good(self._dir.path());
            }
        }
    }

    impl Host for TestHost {
        fn emit(&self, _: &str, _: Value) {}
        fn state(&self) -> &AppState {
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

    fn host() -> TestHost {
        let dir = tempfile::tempdir().unwrap();
        let paths = hmux_core::paths::Paths::at(dir.path());
        paths.ensure().unwrap();
        let tmux =
            hmux_core::tmux::Tmux::for_tests("hmux-test-simcontrol", paths.tmux_conf.clone())
                .unwrap();
        let store = hmux_core::store::Store::load(&paths.store).unwrap();
        let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
        let driver = Arc::new(FakeDriver::default());
        let state = Arc::new(AppState::new(core.clone(), tmux));
        state.sims.set_driver(driver.clone());
        TestHost {
            poller: Arc::new(crate::usage_poller::Poller::new(core)),
            state,
            driver,
            _dir: Arc::new(dir),
            made: true,
        }
    }

    impl TestHost {
        fn advance(&self, secs: u64) {
            self.state.sim_control.advance(Duration::from_secs(secs));
        }

        fn look(&self, by: Caller) -> Result<(), Denied> {
            look(self, UDID, by).map(|p| drop(p.unwrap()))
        }

        /// An act that needs no look.
        fn act(&self, by: Caller) -> Result<(), Denied> {
            act(self, UDID, by, false, |_| Ok(vec![])).map(Result::unwrap)
        }

        /// An act that needs a look.
        fn tap(&self, by: Caller) -> Result<(), Denied> {
            act(self, UDID, by, true, |_| Ok(vec![])).map(Result::unwrap)
        }

        fn owner(&self, t: &str) -> bool {
            owner_input(self, UDID, &json!({"t": t}))
        }

        fn holder(&self) -> Option<(bool, String)> {
            self.state.sim_control.holder(UDID)
        }

        fn letgos(&self) -> usize {
            let letgo = vec![SimStep::Send(json!({"t": "letgo"}))];
            let acted = lock(&self.driver.acted);
            acted
                .iter()
                .filter(|(u, s)| u == UDID && *s == letgo)
                .count()
        }
    }

    fn other() -> Denied {
        Denied::OtherAgent("Fix login".into())
    }

    #[test]
    fn the_first_call_takes_the_hold_and_a_second_agent_is_refused() {
        for first in [TestHost::look, TestHost::act] {
            let h = host();
            assert_eq!(h.holder(), None);
            first(&h, A).unwrap();
            assert_eq!(h.holder(), Some((false, "a1".into())));
            assert_eq!(h.look(B), Err(other()));
            assert_eq!(h.act(B), Err(other()));
        }
    }

    #[test]
    fn only_a_refusal_for_another_agent_is_no_use_of_a_device() {
        let h = host();
        let used = |by: Caller| last_used(&h, by.agent_id);
        h.look(A).unwrap();
        assert_eq!(used(A).as_deref(), Some(UDID));
        h.look(B).unwrap_err();
        h.act(B).unwrap_err();
        assert_eq!(used(B), None);

        // The owner's: refused, or only looked at.
        for call in [TestHost::look, TestHost::act, TestHost::tap] {
            let h = host();
            h.owner("touch");
            let _ = call(&h, A);
            assert_eq!(last_used(&h, "a1").as_deref(), Some(UDID));
        }
        let h = host();
        h.tap(A).unwrap_err();
        assert_eq!(last_used(&h, "a1").as_deref(), Some(UDID));
    }

    #[test]
    fn it_ends_with_the_turn() {
        let h = host();
        for status in [Status::Running, Status::NeedsYou] {
            h.act(A).unwrap();
            agent_status(&h, "a1", status);
            assert_eq!(h.act(B), Err(other()), "{status:?}");
        }
        for status in [Status::Idle, Status::Done, Status::Stopped] {
            h.act(A).unwrap();
            // Somebody else's turn.
            agent_status(&h, "a2", status);
            assert_eq!(h.act(B), Err(other()), "{status:?}");
            agent_status(&h, "a1", status);
            h.act(B).unwrap();
            agent_status(&h, "a2", status);
        }
    }

    #[test]
    fn a_quiet_agent_loses_it_and_a_call_starts_the_60_s_again() {
        let h = host();
        h.act(A).unwrap();
        h.advance(59);
        assert_eq!(h.act(B), Err(other()));
        h.act(A).unwrap();
        h.advance(59);
        assert_eq!(h.act(B), Err(other()));
        h.advance(2);
        h.act(B).unwrap();
        assert_eq!(h.holder(), Some((false, "a2".into())));
    }

    #[test]
    fn a_running_look_counts_as_a_call_and_so_does_its_end() {
        let h = host();
        let (begun_tx, begun) = channel();
        let (go, go_rx) = channel();
        *lock(&h.driver.gate) = Some((begun_tx, go_rx));
        let looking = {
            let h = h.clone();
            std::thread::spawn(move || h.look(A))
        };
        begun.recv_timeout(Duration::from_secs(10)).unwrap();
        h.advance(120);
        assert_eq!(h.act(B), Err(other()));
        go.send(()).unwrap();
        looking.join().unwrap().unwrap();
        h.advance(59);
        assert_eq!(h.act(B), Err(other()));
    }

    #[test]
    fn the_owners_touch_takes_over_and_reaches_the_device() {
        for event in ["touch", "key", "text", "paste", "home", "rotate"] {
            let h = host();
            h.tap(A).unwrap_err();
            assert!(h.owner(event), "{event}");
            assert_eq!(h.tap(A), Err(Denied::TakenOver), "{event}");
            h.look(A).unwrap();
            h.look(B).unwrap();
            assert_eq!(h.holder(), Some((true, "a1".into())));
        }
    }

    #[test]
    fn a_turn_or_quiet_does_not_end_the_owners_hold() {
        let h = host();
        h.act(A).unwrap();
        take_over(&h, UDID);
        agent_status(&h, "a1", Status::Idle);
        agent_status(&h, "a1", Status::Running);
        h.advance(3600);
        assert_eq!(h.act(A), Err(Denied::TakenOver));
    }

    #[test]
    fn a_look_that_was_running_at_take_over_still_returns_its_picture() {
        let h = host();
        let (begun_tx, begun) = channel();
        let (go, go_rx) = channel();
        *lock(&h.driver.gate) = Some((begun_tx, go_rx));
        let looking = {
            let h = h.clone();
            std::thread::spawn(move || look(&h, UDID, A))
        };
        begun.recv_timeout(Duration::from_secs(10)).unwrap();
        take_over(&h, UDID);
        go.send(()).unwrap();
        assert_eq!(looking.join().unwrap().unwrap().unwrap().width, 4);
        hand_back(&h, UDID);
        assert_eq!(h.tap(A), Err(Denied::LookFirst));
    }

    #[test]
    fn letgo_from_a_pane_does_not_lift_an_agents_finger() {
        let h = host();
        assert!(h.owner("letgo"));
        h.act(A).unwrap();
        assert!(!h.owner("letgo"));
        assert!(h.owner("keyframe"));
        assert!(h.owner("restart"));
        assert_eq!(h.holder(), Some((false, "a1".into())));
        take_over(&h, UDID);
        assert!(h.owner("letgo"));
    }

    #[test]
    fn take_over_lets_go_of_the_agents_finger() {
        let h = host();
        take_over(&h, UDID);
        assert_eq!((h.holder(), h.letgos()), (None, 0));
        h.act(A).unwrap();
        take_over(&h, UDID);
        assert_eq!(h.letgos(), 1);
        take_over(&h, UDID);
        assert_eq!(h.letgos(), 1);
    }

    #[test]
    fn hand_back_lets_the_agent_go_on_after_a_look() {
        let h = host();
        h.look(A).unwrap();
        h.tap(A).unwrap();
        h.owner("touch");
        // Seen while the owner had it: not what the agent acts on later.
        h.look(A).unwrap();
        hand_back(&h, UDID);
        assert_eq!(h.tap(A), Err(Denied::LookFirst));
        h.look(A).unwrap();
        h.tap(A).unwrap();
    }

    #[test]
    fn steps_get_the_picture_of_the_holders_last_look() {
        let h = host();
        h.look(A).unwrap();
        let mut got = None;
        act(&h, UDID, A, true, |p| {
            got = p;
            Ok(vec![SimStep::Wait(Duration::ZERO)])
        })
        .unwrap()
        .unwrap();
        assert_eq!(got, Some((4, 8, 1)));
        assert_eq!(
            lock(&h.driver.acted).last().unwrap().1,
            [SimStep::Wait(Duration::ZERO)]
        );
        let e = act(&h, UDID, A, false, |_| Err("no such key".into()));
        assert_eq!(e, Ok(Err("no such key".into())));
    }

    #[test]
    fn the_owner_at_work_keeps_agents_input_off_for_5_s() {
        let h = host();
        h.owner("touch");
        assert_eq!(h.act(A), Err(Denied::OwnerBusy));
        h.look(A).unwrap();
        assert_eq!(h.holder(), None);
        h.advance(4);
        assert_eq!(h.act(A), Err(Denied::OwnerBusy));
        h.advance(2);
        h.act(A).unwrap();
        agent_status(&h, "a1", Status::Idle);
        // Hand back frees it at once.
        h.owner("touch");
        hand_back(&h, UDID);
        h.act(A).unwrap();
    }
}
