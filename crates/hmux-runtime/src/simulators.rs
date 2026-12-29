//! The simulators as the UI sees them: what `simctl` lists, plus what hmux
//! itself is doing with them. Sent as `simulators-changed` when it differs.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::app_state::lock;
use crate::eventlog;
use crate::host::Host;
use crate::sim_control::{self, SimDriver};
use crate::simctl::{SimDevice, SimState, Simctl, Touch};

pub const CHANGED_EVENT: &str = "simulators-changed";
/// How often they are looked at while a tab shows one: they can be started
/// and shut down elsewhere.
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// How long a tool waits for a device to start. The `hmux-hook mcp` bridge
/// waits hours for a reply, but the MCP client above it may give up after 60 s,
/// and the action and the look after it take some of that too.
const START_WAIT: Duration = Duration::from_secs(20);
/// The same for an agent that asked to wait.
const OPEN_WAIT: Duration = Duration::from_secs(90);
const START_POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimDeviceDto {
    #[serde(flatten)]
    pub device: SimDevice,
    /// None: not known, or it is off.
    pub touch: Option<Touch>,
    /// Why the last start failed.
    pub boot_error: Option<String>,
    /// None while nobody holds it.
    pub user: Option<SimUserDto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SimUserBy {
    Agent,
    Owner,
}

/// Who is in control of a device.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimUserDto {
    pub by: SimUserBy,
    /// The owner's: the agent it was taken from.
    pub agent_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimListDto {
    /// False: there can be no simulators, and `reason` says why. True with a
    /// `reason`: they could not be listed now, and these are the last known.
    pub available: bool,
    pub reason: Option<String>,
    pub devices: Vec<SimDeviceDto>,
}

type Find = Box<dyn Fn() -> Result<Simctl, String> + Send + Sync>;

pub struct Simulators {
    find: Mutex<Find>,
    inner: Mutex<Inner>,
    /// Held during a look, so that an older one never lands on a newer.
    looking: Mutex<()>,
    /// Held from storing a list until it is sent, so that they arrive in order.
    sending: Mutex<()>,
    driver: OnceLock<Arc<dyn SimDriver>>,
    start_wait: Mutex<Duration>,
}

#[derive(Default)]
struct Inner {
    /// Being started by hmux: `simctl` calls it booted long before it is ready.
    starting: HashSet<String>,
    boot_errors: HashMap<String, String>,
    /// Of the running ones. In here from the moment it is asked.
    touch: HashMap<String, Option<Touch>>,
    sent: Option<SimListDto>,
}

impl Default for Simulators {
    fn default() -> Self {
        Simulators {
            find: Mutex::new(Box::new(Simctl::find)),
            inner: Mutex::default(),
            looking: Mutex::default(),
            sending: Mutex::default(),
            driver: OnceLock::new(),
            start_wait: Mutex::new(START_WAIT),
        }
    }
}

impl Simulators {
    /// For tests: `f` instead of looking for Xcode.
    pub fn set_find(&self, f: impl Fn() -> Result<Simctl, String> + Send + Sync + 'static) {
        *lock(&self.find) = Box::new(f);
    }

    /// For tests: how long `wait_started` waits.
    #[cfg(test)]
    pub(crate) fn set_start_wait(&self, d: Duration) {
        *lock(&self.start_wait) = d;
    }

    /// By what is known already: no `simctl`.
    fn is_starting(&self, udid: &str) -> bool {
        let s = lock(&self.inner);
        let listed = s.sent.iter().flat_map(|l| &l.devices);
        s.starting.contains(udid)
            || listed
                .into_iter()
                .any(|d| d.device.udid == udid && d.device.state == SimState::Starting)
    }

    /// Blocks while the device is starting, but not for ever. Call it with no
    /// lock held.
    pub(crate) fn wait_started(&self, udid: &str) {
        let wait = *lock(&self.start_wait);
        self.wait_at_most(udid, wait);
    }

    /// `wait_started`, for an agent that opens a device to use it.
    pub(crate) fn wait_opened(&self, udid: &str) {
        self.wait_at_most(udid, OPEN_WAIT);
    }

    fn wait_at_most(&self, udid: &str, wait: Duration) {
        let end = Instant::now() + wait;
        while self.is_starting(udid) && Instant::now() < end {
            std::thread::sleep(START_POLL);
        }
    }

    pub fn ctl(&self) -> Result<Simctl, String> {
        // Each time: Xcode may have been installed or chosen since.
        (lock(&self.find))()
    }

    /// Set once, by the host that has the helpers.
    pub fn set_driver(&self, driver: Arc<dyn SimDriver>) {
        let _ = self.driver.set(driver);
    }

    pub fn driver(&self) -> Option<Arc<dyn SimDriver>> {
        self.driver.get().cloned()
    }

    fn look(&self) -> SimListDto {
        let (reason, listed) = match self.ctl().map(|ctl| ctl.list()) {
            Err(e) => (Some(e), vec![]),
            Ok(Ok(l)) => (None, l),
            Ok(Err(e)) => {
                // A Mac that is too busy to answer still has them.
                if let Some(l) = lock(&self.inner).sent.as_ref().filter(|l| l.available) {
                    let mut l = l.clone();
                    l.reason = Some(e);
                    return l;
                }
                (Some(e), vec![])
            }
        };
        let mut s = lock(&self.inner);
        let running = |u: &String| {
            listed
                .iter()
                .any(|d| &d.udid == u && d.state == SimState::On)
        };
        s.touch.retain(|u, _| running(u));
        s.boot_errors.retain(|u, _| !running(u));
        SimListDto {
            available: reason.is_none(),
            reason,
            devices: listed
                .into_iter()
                .map(|mut d| {
                    if s.starting.contains(&d.udid) {
                        d.state = SimState::Starting;
                    }
                    SimDeviceDto {
                        touch: s.touch.get(&d.udid).copied().flatten(),
                        boot_error: s.boot_errors.get(&d.udid).cloned(),
                        user: None,
                        device: d,
                    }
                })
                .collect(),
        }
    }
}

/// Look now; tells the UI when something changed.
pub fn refresh<H: Host>(host: &H) -> SimListDto {
    let sims = &host.state().sims;
    let _one = lock(&sims.looking);
    let now = sims.look();
    if now.reason.is_none() {
        sim_control::drop_gone(host, Some(&now));
    }
    let now = send(host, Some(now)).expect("given one");
    if now.reason.is_none() {
        check_shown(host, &now);
    }
    now
}

/// Send the last list again, with who holds what now; no `simctl`.
pub(crate) fn resend<H: Host>(host: &H) {
    send(host, None);
}

/// Puts into `now`, or else the last list, who holds what, and tells the UI if
/// that differs from what it has.
fn send<H: Host>(host: &H, now: Option<SimListDto>) -> Option<SimListDto> {
    let sims = &host.state().sims;
    let _one = lock(&sims.sending);
    let (now, changed) = {
        let mut s = lock(&sims.inner);
        let mut now = now.or_else(|| s.sent.clone())?;
        host.state().sim_control.fill(&mut now.devices);
        let changed = s.sent.as_ref() != Some(&now);
        s.sent = Some(now.clone());
        (now, changed)
    };
    if changed {
        let payload = serde_json::to_value(&now).expect("serialises");
        host.emit(CHANGED_EVENT, payload);
    }
    Some(now)
}

/// A running device that a tab shows may have been started by something else:
/// then nobody has seen to its touch.
fn check_shown<H: Host>(host: &H, list: &SimListDto) {
    let shown: HashSet<String> = lock(&host.state().store)
        .workspaces
        .iter()
        .flat_map(|w| w.sims.iter().map(|s| s.udid.clone()))
        .collect();
    for d in &list.devices {
        if d.device.state == SimState::On && shown.contains(&d.device.udid) {
            if let Ok(ctl) = host.state().sims.ctl() {
                check_touch(host, ctl, &d.device.udid);
            }
        }
    }
}

/// The listed device: nothing else is ever given to `simctl` or `hmux-sim`.
pub fn device<H: Host>(host: &H, udid: &str) -> Result<SimDevice, String> {
    let list = refresh(host);
    if let Some(why) = list.reason {
        return Err(why);
    }
    list.devices
        .into_iter()
        .map(|d| d.device)
        .find(|d| d.udid == udid)
        .ok_or_else(|| "this simulator is not installed".into())
}

/// Start it, on a thread of its own. One that runs is only checked for touch.
pub fn boot<H: Host>(host: &H, device: &SimDevice) -> Result<(), String> {
    let sims = &host.state().sims;
    let ctl = sims.ctl()?;
    if device.state == SimState::On {
        check_touch(host, ctl, &device.udid);
        return Ok(());
    }
    {
        let mut s = lock(&sims.inner);
        if !s.starting.insert(device.udid.clone()) {
            return Ok(());
        }
        s.boot_errors.remove(&device.udid);
    }
    refresh(host);
    let (host, udid) = (host.clone(), device.udid.clone());
    std::thread::spawn(move || {
        eventlog::log(format!("simulator starting {udid}"));
        let done = ctl.boot(&udid);
        eventlog::log(match &done {
            Ok(()) => format!("simulator started {udid}"),
            Err(e) => format!("simulator did not start {udid}: {e}"),
        });
        {
            let mut s = lock(&host.state().sims.inner);
            s.starting.remove(&udid);
            match done {
                // `Simctl::boot` has seen to it.
                Ok(()) => drop(s.touch.insert(udid, Some(Touch::Works))),
                Err(e) => drop(s.boot_errors.insert(udid, e)),
            }
        }
        refresh(&host);
    });
    Ok(())
}

/// Once per run of a device that something else started.
fn check_touch<H: Host>(host: &H, ctl: Simctl, udid: &str) {
    {
        let mut s = lock(&host.state().sims.inner);
        if s.touch.contains_key(udid) {
            return;
        }
        s.touch.insert(udid.into(), None);
    }
    let (host, udid) = (host.clone(), udid.to_string());
    std::thread::spawn(move || {
        // Listed as running long before it is ready.
        let found = ctl.booted(&udid).and_then(|()| ctl.touch(&udid));
        if let Err(e) = &found {
            eventlog::log(format!("simulator touch check {udid}: {e}"));
        }
        if let Some(t) = lock(&host.state().sims.inner).touch.get_mut(&udid) {
            *t = found.ok();
        }
        refresh(&host);
    });
}

pub fn shutdown<H: Host>(host: &H, udid: &str) -> Result<(), String> {
    device(host, udid)?;
    let done = host.state().sims.ctl()?.shutdown(udid);
    refresh(host);
    done
}

/// Bring dead touch back; closes the apps open on the device.
pub fn repair<H: Host>(host: &H, udid: &str) -> Result<(), String> {
    device(host, udid)?;
    let sims = &host.state().sims;
    sims.ctl()?.repair_touch(udid)?;
    lock(&sims.inner)
        .touch
        .insert(udid.into(), Some(Touch::Works));
    refresh(host);
    Ok(())
}

pub fn screenshot<H: Host>(host: &H, udid: &str) -> Result<PathBuf, String> {
    let d = device(host, udid)?;
    let desktop = dirs::desktop_dir().ok_or("there is no Desktop folder")?;
    host.state().sims.ctl()?.screenshot(udid, &d.name, &desktop)
}

/// Only while somebody could see a change.
pub(crate) fn worth_a_look<H: Host>(host: &H) -> bool {
    // Not `window_active`: the server has no window to ask, and is told.
    lock(&host.state().view).app_active
        && lock(&host.state().store)
            .workspaces
            .iter()
            .any(|w| !w.sims.is_empty())
}

pub fn start<H: Host>(host: H) {
    std::thread::spawn(move || loop {
        std::thread::sleep(LOOK_EVERY);
        if worth_a_look(&host) {
            refresh(&host);
        }
    });
}
