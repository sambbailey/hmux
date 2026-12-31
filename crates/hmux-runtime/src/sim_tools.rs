//! The agents' simulator tools: `sim_open` shows one beside their tab, the
//! others look at it and use it. They arrive on the request socket from
//! `hmux-hook mcp`: `acp.sim_open` from a Claude chat, `tab.sim_open` from a
//! Claude Code tab.
//!
//! Every call is checked here, whatever the caller's bridge was offered: who
//! it is, the owner's two switches, and the workspace's list of simulators.

use base64::Engine;
use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::ipc::{Request, Response};
use hmux_core::store::{AgentKind, SimTab};
use serde_json::{json, Value};

use crate::api::{close_simulator, move_simulator, open_simulator, OpenSimulatorArgs, SimTabArgs};
use crate::app_state::lock;
use crate::eventlog;
use crate::host::Host;
use crate::sim_control::{self, Caller, Denied, SimPicture};
use crate::sim_input::{Input, Point};
use crate::simctl::{SimDevice, SimState, Touch};
use crate::simulators::{self, SimDeviceDto};

const TOUCH_EVENT: &str = "simulator-touch";
const TOOLS: [&str; 8] = [
    "sim_open",
    "sim_close",
    "sim_look",
    "sim_tap",
    "sim_swipe",
    "sim_type",
    "sim_press",
    "sim_steps",
];

pub(crate) type Refusal = (&'static str, String);

/// Answer `acp.<tool>` or `tab.<tool>`; `None` for any other op.
pub fn handle<H: Host>(host: &H, req: &Request) -> Option<Response> {
    let (role, tool) = req.op.split_once('.')?;
    let chat = match role {
        "acp" => true,
        "tab" => false,
        _ => return None,
    };
    if !TOOLS.contains(&tool) {
        return None;
    }
    let arg = |key: &str| {
        let v = req.args.get(key).and_then(Value::as_str);
        v.unwrap_or_default().trim()
    };
    let done = check_caller(host, &req.agent_id, arg("token"), chat).and_then(|ws| match tool {
        "sim_open" => {
            let wait = req.args["wait"] == true;
            open(host, &ws, &req.agent_id, arg("name"), wait).map(|text| json!({ "text": text }))
        }
        "sim_close" => {
            let off = req.args["shut_down"] == true;
            close(host, &ws, &req.agent_id, arg("name"), off).map(|text| json!({ "text": text }))
        }
        "sim_steps" => {
            let inputs = Input::parse_steps(&req.args).map_err(|why| ("invalid", why))?;
            in_steps(host, &ws, &req.agent_id, arg("name"), &inputs)
        }
        _ => {
            let input = Input::parse(tool, &req.args).map_err(|why| ("invalid", why))?;
            on_screen(host, &ws, &req.agent_id, arg("name"), input)
        }
    });
    let mut r = match done {
        Ok(data) => Response::ok(0, data),
        Err((code, why)) => {
            eventlog::log(format!("{tool} refused for {}: {code}", req.agent_id));
            Response::err(0, code, why)
        }
    };
    r.id = req.id;
    Some(r)
}

/// The workspace of a caller that leads its tab; `chat` for a Claude chat, else
/// a Claude Code tab. The tools for its panes are for no other.
pub(crate) fn lead_workspace<H: Host>(
    host: &H,
    agent: &str,
    token: &str,
    chat: bool,
) -> Result<WorkspaceId, Refusal> {
    let state = host.state();
    let acp = state.acp.get();
    let known = if chat {
        acp.is_some_and(|rt| rt.token_ok(agent, token))
    } else {
        let dir = crate::tab_mcp::config_dir(&state.paths.data_dir);
        crate::tab_mcp::token_ok(&dir, agent, token)
    };
    if !known {
        let why = "not this tab's tools; restart the tab to use them";
        return Err(("unauthorized", why.into()));
    }
    let tab = lock(&state.store)
        .agent(&AgentId(agent.into()))
        .map(|a| (a.kind, a.workspace_id.clone()));
    match tab {
        Some((AgentKind::Acp, ws)) if chat && acp.is_some_and(|rt| rt.may_use_panes(agent)) => {
            Ok(ws)
        }
        Some((AgentKind::Claude, ws)) if !chat => Ok(ws),
        _ => Err(("unsupported", "this tool is not available here".into())),
    }
}

/// The caller's own workspace, when it may use simulators.
fn check_caller<H: Host>(
    host: &H,
    agent: &str,
    token: &str,
    chat: bool,
) -> Result<WorkspaceId, Refusal> {
    let ws = lead_workspace(host, agent, token, chat)?;
    let state = host.state();
    if !state.core.has_simulators() {
        return Err(("unsupported", "simulators are not available here".into()));
    }
    if !state.core.agents_get_simulators() {
        let why = "The user has turned simulators off for agents. Don't retry; ask them.";
        return Err(("off", why.into()));
    }
    Ok(ws)
}

fn label(d: &SimDevice) -> String {
    format!("{} ({})", d.name, d.os)
}

fn labels(devices: &[SimDevice]) -> String {
    devices.iter().map(label).collect::<Vec<_>>().join(", ")
}

/// What this workspace has, as just listed.
struct Listed {
    all: Vec<SimDeviceDto>,
    /// Those it lets agents use.
    usable: Vec<SimDevice>,
    /// The one that opens first.
    first: Option<String>,
    /// Its simulator tabs.
    tabs: Vec<SimTab>,
}

fn listed<H: Host>(host: &H, ws: &WorkspaceId) -> Result<Listed, Refusal> {
    let list = simulators::refresh(host);
    if let Some(why) = list.reason {
        return Err(("simulator", why));
    }
    let store = lock(&host.state().store);
    let w = store
        .workspace(ws)
        .ok_or_else(|| ("simulator", "this workspace is gone".into()))?;
    let allowed = &w.sim_choice.allowed;
    let usable: Vec<SimDevice> = list
        .devices
        .iter()
        .map(|d| d.device.clone())
        .filter(|d| allowed.is_empty() || allowed.iter().any(|r| r.udid == d.udid))
        .collect();
    let ids: Vec<String> = usable.iter().map(|d| d.udid.clone()).collect();
    Ok(Listed {
        first: store.first_sim(ws, &ids),
        tabs: w.sims.clone(),
        all: list.devices,
        usable,
    })
}

/// Why `name` is none of the workspace's.
fn not_usable(usable: &[SimDevice], name: &str) -> Refusal {
    let why = if usable.is_empty() {
        "None of this workspace's simulators is installed. The user picks them in Settings › Simulators.".into()
    } else {
        format!(
            "No simulator \"{name}\" for this workspace. You can use: {}. The user picks them in Settings › Simulators.",
            labels(usable)
        )
    };
    ("simulator", why)
}

fn open<H: Host>(
    host: &H,
    ws: &WorkspaceId,
    agent: &str,
    name: &str,
    wait: bool,
) -> Result<String, Refusal> {
    let fail = |why: String| ("simulator", why);
    let Listed {
        usable,
        first,
        tabs,
        ..
    } = listed(host, ws)?;
    let open_before: Vec<String> = tabs.into_iter().map(|t| t.udid).collect();
    let device = if name.is_empty() {
        usable.iter().find(|d| Some(&d.udid) == first.as_ref())
    } else {
        pick(&usable, name).map_err(fail)?
    };
    let Some(device) = device else {
        return Err(not_usable(&usable, name));
    };
    let args = OpenSimulatorArgs {
        workspace_id: ws.0.clone(),
        udid: Some(device.udid.clone()),
        beside_id: Some(agent.into()),
    };
    let tab = open_simulator(host, args).map_err(fail)?;
    sim_control::set_last_used(host, agent, &device.udid);
    host.state().machine.note_sim_user(&device.udid, agent);
    let was_open = open_before.contains(&device.udid);
    let in_use = sim_control::other_agent_has(host, &device.udid, agent);
    let beside = share_a_split(host, ws, agent, &tab);
    let mut moved = false;
    if was_open && !beside && !in_use {
        moved = move_simulator(host, ws, &tab.id, &AgentId(agent.into())).map_err(fail)?;
    }
    let place = if moved {
        "was open elsewhere in this workspace and is now beside your tab"
    } else if was_open && beside {
        "is already open beside your tab"
    } else if beside {
        "is open beside your tab"
    } else if was_open && in_use {
        "is already open in this workspace and stays where it is: another agent is using it"
    } else if was_open {
        "is already open in this workspace and stays where it is: there is no room beside your tab"
    } else {
        "is open in a tab of its own"
    };
    let udid = &device.udid;
    let mut text = format!(
        "{} {place}. Its ID is {udid}; use that with simctl to install and launch an app.",
        label(device)
    );
    if device.state == SimState::On {
        return Ok(text);
    }
    if wait {
        host.state().sims.wait_opened(udid);
        let now = listed(host, ws)?.all;
        let now = now.into_iter().find(|d| &d.device.udid == udid);
        if let Some(why) = now.as_ref().and_then(|d| d.boot_error.as_ref()) {
            return Err(fail(format!("{} did not start: {why}", label(device))));
        }
        if now.is_some_and(|d| d.device.state == SimState::On) {
            text.push_str(" It has started.");
            return Ok(text);
        }
    }
    text.push_str(&format!(
        " It is still starting: run \"xcrun simctl bootstatus {udid}\" before you use it."
    ));
    Ok(text)
}

/// Close the pane, and shut the device down if `off`.
fn close<H: Host>(
    host: &H,
    ws: &WorkspaceId,
    agent: &str,
    name: &str,
    off: bool,
) -> Result<String, Refusal> {
    let fail = |why: String| ("simulator", why);
    let l = listed(host, ws)?;
    let device = target(host, ws, agent, name, &l)?;
    let (udid, label) = (device.udid.as_str(), label(&device));
    if sim_control::owner_has(host, udid) {
        return Err(denied(Denied::TakenOver, &label));
    }
    if sim_control::other_agent_has(host, udid, agent) {
        return Err(denied(Denied::OtherAgent("Another agent".into()), &label));
    }
    for tab in l.tabs.iter().filter(|t| t.udid == udid) {
        let tab_id = tab.id.0.clone();
        close_simulator(host, SimTabArgs { tab_id }).map_err(fail)?;
    }
    sim_control::let_go(host, udid, agent);
    let closed = format!("Closed the pane of {label}");
    if device.state == SimState::Off {
        return Ok(format!("{closed}. The device is off."));
    }
    if !off {
        return Ok(format!("{closed}. The device is still on."));
    }
    let shown = lock(&host.state().store)
        .workspaces
        .iter()
        .any(|w| w.sims.iter().any(|t| t.udid == udid));
    if shown {
        return Ok(format!(
            "{closed}. The device is still on: another workspace shows it."
        ));
    }
    Ok(match simulators::shutdown(host, udid) {
        Ok(()) => format!("{closed} and shut the device down."),
        Err(why) => format!("{closed}, but the device did not shut down: {why}"),
    })
}

/// The device a tool without `open` means: an open one of the workspace's.
fn target<H: Host>(
    host: &H,
    ws: &WorkspaceId,
    agent: &str,
    name: &str,
    l: &Listed,
) -> Result<SimDevice, Refusal> {
    let is_open = |d: &SimDevice| l.tabs.iter().any(|t| t.udid == d.udid);
    let open: Vec<SimDevice> = l.usable.iter().filter(|d| is_open(d)).cloned().collect();
    let pick = |from| pick(from, name).map_err(|why| ("simulator", why));
    if !name.is_empty() {
        if let Some(d) = pick(&open)? {
            return Ok(d.clone());
        }
        return Err(match pick(&l.usable)? {
            Some(d) => (
                "not_open",
                format!(
                    "{} is not open in this workspace. Call sim_open first.",
                    label(d)
                ),
            ),
            None => not_usable(&l.usable, name),
        });
    }
    if open.is_empty() {
        // Open, but not one the workspace allows any more.
        let other = l.all.iter().map(|d| &d.device).find(|d| is_open(d));
        return Err(match other {
            Some(d) => not_usable(&l.usable, &label(d)),
            None => (
                "not_open",
                "No simulator is open in this workspace. Call sim_open first.".into(),
            ),
        });
    }
    // Whether or not it still holds it: it must not drift to another.
    let used = sim_control::last_used(host, agent);
    if let Some(d) = open.iter().find(|d| Some(&d.udid) == used.as_ref()) {
        return Ok(d.clone());
    }
    let beside: Vec<&SimDevice> = open
        .iter()
        .filter(|d| {
            let mut tabs = l.tabs.iter().filter(|t| t.udid == d.udid);
            tabs.any(|t| share_a_split(host, ws, agent, t))
        })
        .collect();
    match (&beside[..], &open[..]) {
        ([d], _) => Ok((*d).clone()),
        (_, [d]) => Ok(d.clone()),
        _ => Err((
            "simulator",
            format!(
                "More than one simulator is open. Say which one with name: {}.",
                labels(&open)
            ),
        )),
    }
}

fn denied(d: Denied, label: &str) -> Refusal {
    match d {
        Denied::OtherAgent(other) => (
            "in_use",
            format!("{other} is using {label}. You can open a different simulator with sim_open."),
        ),
        Denied::TakenOver => (
            "taken_over",
            format!("The user has taken over {label}. Don't retry: go on with something else, or ask them to press Hand back. You can still use sim_look."),
        ),
        Denied::OwnerBusy => (
            "owner_busy",
            format!("The user is using {label} right now. Wait a few seconds, then look again."),
        ),
        Denied::LookFirst => (
            "look_first",
            "Call sim_look first: positions are pixels of the picture it returns.".into(),
        ),
    }
}

fn no_input() -> Refusal {
    let why = "Taps and keys don't work with this version of Xcode. You can still use sim_look.";
    ("no_input", why.into())
}

/// A running device of the workspace's, and the agent that calls.
struct Ready<'a, H: Host> {
    host: &'a H,
    agent: &'a str,
    /// The agent's tab.
    tab: String,
    udid: String,
    label: String,
    dead_touch: bool,
}

fn ready<'a, H: Host>(
    host: &'a H,
    ws: &WorkspaceId,
    agent: &'a str,
    name: &str,
) -> Result<Ready<'a, H>, Refusal> {
    let mut l = listed(host, ws)?;
    let mut device = target(host, ws, agent, name, &l)?;
    if device.state == SimState::Starting {
        // `bootstatus` returns before hmux's own start has finished.
        host.state().sims.wait_started(&device.udid);
        l = listed(host, ws)?;
        device = target(host, ws, agent, &device.udid, &l)?;
    }
    let label = label(&device);
    match device.state {
        SimState::On => {}
        SimState::Starting => {
            let why = format!("{label} is still starting. Try again in a few seconds.");
            return Err(("starting", why));
        }
        SimState::Off | SimState::Stopping => {
            let why = format!("{label} is off. Call sim_open to start it.");
            return Err(("device_off", why));
        }
    }
    let tab = lock(&host.state().store)
        .agent(&AgentId(agent.into()))
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let dead = |d: &SimDeviceDto| d.device.udid == device.udid && d.touch == Some(Touch::Dead);
    Ok(Ready {
        host,
        agent,
        tab,
        dead_touch: l.all.iter().any(dead),
        udid: device.udid,
        label,
    })
}

impl<H: Host> Ready<'_, H> {
    fn by(&self) -> Caller<'_> {
        Caller {
            agent_id: self.agent,
            name: &self.tab,
        }
    }

    /// Whether the device takes input, and touches if they are wanted.
    fn takes(&self, touches: bool) -> Result<(), Refusal> {
        if !sim_control::takes_input(self.host, &self.udid) {
            return Err(no_input());
        }
        if self.dead_touch && touches {
            let label = &self.label;
            let why = format!("Taps don't work on {label}. Ask the user to press Repair in its pane; it closes the apps open there.");
            return Err(("dead_touch", why));
        }
        Ok(())
    }

    fn act(&self, input: &Input, needs_look: bool) -> Result<(), Refusal> {
        let (mut gesture, mut bad) = (None, false);
        sim_control::act(self.host, &self.udid, self.by(), needs_look, |picture| {
            // Under the control lock: only compute.
            let made = input.steps(picture);
            bad = made.is_err();
            made.map(|(steps, g)| {
                gesture = g;
                steps
            })
        })
        .map_err(|d| denied(d, &self.label))?
        .map_err(|why| (if bad { "invalid" } else { "simulator" }, why))?;
        if let Some(g) = gesture {
            let point = |p: Point| json!({"x": p.x, "y": p.y});
            self.host.emit(
                TOUCH_EVENT,
                json!({"udid": self.udid, "from": point(g.from), "to": g.to.map(point)}),
            );
        }
        Ok(())
    }

    /// The screen after an `act`.
    fn after(&self) -> Result<SimPicture, String> {
        sim_control::look(self.host, &self.udid, self.by())
            .unwrap_or_else(|_| Err("another agent is using it now".into()))
    }

    /// To end the reply to an `act` with.
    fn taken(&self) -> &'static str {
        match sim_control::owner_has(self.host, &self.udid) {
            true => " The user has taken over since. Don't tap or type until they hand it back.",
            false => "",
        }
    }
}

/// `sim_look`, or an `input` and the screen after it.
fn on_screen<H: Host>(
    host: &H,
    ws: &WorkspaceId,
    agent: &str,
    name: &str,
    input: Option<Input>,
) -> Result<Value, Refusal> {
    let r = ready(host, ws, agent, name)?;
    let label = &r.label;
    let Some(input) = input else {
        let p = sim_control::look(host, &r.udid, r.by())
            .map_err(|d| denied(d, label))?
            .map_err(|why| ("simulator", why))?;
        let text = format!(
            "{label}, {} by {}. Positions for sim_tap and sim_swipe are pixels of this picture.",
            p.width, p.height
        );
        return Ok(with_picture(text, &p));
    };
    r.takes(input.touches())?;
    r.act(&input, input.touches())?;

    // From here on it is done: no reply may read as if it were not. The
    // exception is input that this Xcode ignores, when only the picture says so.
    let seen = r.after();
    let taken = r.taken();
    match seen {
        Ok(p) if !p.input => Err(no_input()),
        Ok(p) => {
            let text = format!(
                "Done. This is {label} now, {} by {}.{taken}",
                p.width, p.height
            );
            Ok(with_picture(text, &p))
        }
        Err(why) => Ok(json!({ "text": format!(
            "Done, but there is no picture of {label} now: {why}. Don't do it again; call sim_look to see the result.{taken}"
        ) })),
    }
}

/// `sim_steps`: each input once the screen has settled after the one before,
/// and the screen after the last. Stops at the first that can't be done.
fn in_steps<H: Host>(
    host: &H,
    ws: &WorkspaceId,
    agent: &str,
    name: &str,
    inputs: &[Input],
) -> Result<Value, Refusal> {
    let r = ready(host, ws, agent, name)?;
    let touches = |inputs: &[Input]| inputs.iter().any(Input::touches);
    r.takes(touches(inputs))?;
    // The positions are pixels of this one, not of those taken in between.
    let given = sim_control::seen_by(host, &r.udid, agent);
    if given.is_some() {
        for (i, input) in inputs.iter().enumerate() {
            let bad = |why| ("invalid", format!("Step {}: {why}", i + 1));
            input.steps(given).map_err(bad)?;
        }
    }

    let (mut did, mut stopped, mut seen) = (0, None, Err(String::new()));
    for (i, input) in inputs.iter().enumerate() {
        let needs_look = if i == 0 {
            touches(inputs)
        } else {
            input.touches()
        };
        match r.act(input, needs_look) {
            Ok(()) => did += 1,
            Err(refusal) if i == 0 => return Err(refusal),
            Err((_, why)) => {
                stopped = Some(why);
                break;
            }
        }
        seen = r.after();
        let left = &inputs[i + 1..];
        match &seen {
            Ok(p) if !p.input => return Err(no_input()),
            _ if left.is_empty() => {}
            Ok(p) if touches(left) && given != Some((p.width, p.height, p.orientation)) => {
                stopped = Some("the screen has turned, so the positions no longer fit".into());
                break;
            }
            Ok(_) => {}
            Err(_) => {
                stopped = Some("the screen could not be seen".into());
                break;
            }
        }
    }

    // As for one input: what is done must read as done.
    let all = inputs.len();
    let mut text = match &stopped {
        Some(why) => format!(
            "Did {did} of {all} steps, then stopped: {}.",
            why.trim_end_matches('.')
        ),
        None if all == 1 => "Did the step.".into(),
        None => format!("Did all {all} steps."),
    };
    let label = &r.label;
    match &seen {
        Ok(p) => text.push_str(&format!(
            " This is {label} now, {} by {}.",
            p.width, p.height
        )),
        Err(why) => text.push_str(&format!(
            " There is no picture of {label} now: {why}. Don't do them again; call sim_look to see the result."
        )),
    }
    if stopped.is_none() {
        text.push_str(r.taken());
    }
    Ok(match &seen {
        Ok(p) => with_picture(text, p),
        Err(_) => json!({ "text": text }),
    })
}

fn with_picture(text: String, p: &SimPicture) -> Value {
    let data = base64::engine::general_purpose::STANDARD.encode(&p.jpeg);
    json!({"text": text, "image": {"data": data, "mimeType": "image/jpeg"}})
}

/// The one called `name`: its ID, its label, or its name when no other has it.
fn pick<'a>(usable: &'a [SimDevice], name: &str) -> Result<Option<&'a SimDevice>, String> {
    let is = |s: &str| s.to_lowercase() == name.to_lowercase();
    if let Some(d) = usable.iter().find(|d| is(&d.udid)) {
        return Ok(Some(d));
    }
    for named in [label as fn(&SimDevice) -> String, |d| d.name.clone()] {
        let found: Vec<&SimDevice> = usable.iter().filter(|d| is(&named(d))).collect();
        match found[..] {
            [] => {}
            [one] => return Ok(Some(one)),
            _ => {
                // Same name and same iOS: only the ID tells them apart.
                let each: Vec<String> = found
                    .iter()
                    .map(|d| format!("{} [{}]", label(d), d.udid))
                    .collect();
                return Err(format!(
                    "More than one simulator is called \"{name}\". Pick one, by the ID in brackets: {}.",
                    each.join(", ")
                ));
            }
        }
    }
    Ok(None)
}

fn share_a_split<H: Host>(host: &H, ws: &WorkspaceId, agent: &str, tab: &SimTab) -> bool {
    let agent = AgentId(agent.into());
    lock(&host.state().store).workspace(ws).is_some_and(|w| {
        w.groups.iter().any(|g| {
            let leaves = g.tree.leaves();
            leaves.contains(&&agent) && leaves.contains(&&tab.id)
        })
    })
}
