//! HookServer + spool drain → status → events/banners.
//!
//! The per-message logic lives in [`handle_msg`], which needs only a
//! [`CoreState`] and an [`EventSink`] so it is testable without Tauri.

use std::sync::Arc;

use crate::usage_history::analysis::VerdictDto;
use hmux_core::hook_event::{HookEvent, HookMessage, Origin};
use hmux_core::ids::AgentId;
use hmux_core::ipc::HookServer;
use hmux_core::spool;
use hmux_core::status::{alert_surface, transition, Alert, AlertSurface, Status, ViewCtx};
use hmux_core::store::AgentKind;
use hmux_core::usage::Usage;
use hmux_core::usage_alert::{self, RunOut, WindowKind};
use serde::Serialize;
use std::sync::atomic::Ordering;

use crate::app_state::{lock, now_ms, status_name, CoreState};
use crate::dto::UsageDto;
use crate::eventlog;
use crate::host::Host;
use crate::notify::{banner_for, About, Banner};

/// Where status changes are published (Tauri events in the app, a recorder
/// in tests).
pub trait EventSink {
    /// The agent's status (and whether a Terminal agent is running Claude
    /// Code, see [`hmux_core::store::Agent::claude_active`]) is now this.
    fn agent_status(&mut self, agent_id: &str, status: Status, claude_active: bool);
    /// The agent was deleted; the UI drops its row.
    fn agent_removed(&mut self, _agent_id: &str) {}
    /// The agent's name changed.
    fn agent_renamed(&mut self, _agent_id: &str, _name: &str) {}
    /// The workspace was deleted (after its agents' `agent_removed`).
    fn workspace_removed(&mut self, _id: &str) {}
    /// Workspaces were added, removed, renamed, reordered or selected; the
    /// UI refetches `get_state`.
    fn workspaces_changed(&mut self) {}
    /// Newer plan usage arrived.
    fn usage_changed(&mut self, _usage: &UsageDto) {}
    /// Usage poll state (next check, backoff) changed.
    fn usage_status(&mut self, _status: &crate::usage_poller::UsageStatusDto) {}
    /// What the Codex and Grok Build accounts have left changed (the whole list).
    fn agent_limits(&mut self, _limits: &[crate::agent_limits::AgentLimitsDto]) {}
    /// The lead agent's teammates changed (the whole current list).
    fn teammates_changed(
        &mut self,
        _agent_id: &str,
        _teammates: &[crate::teams_runtime::Teammate],
    ) {
    }
    /// The lead agent's visible background subagents changed (the whole list).
    fn subagents_changed(
        &mut self,
        _agent_id: &str,
        _subagents: &[crate::subagents_runtime::Subagent],
    ) {
    }
    /// An alert should show as an in-app toast (hmux is the active app).
    fn agent_toast(&mut self, _event: AgentToastEvent) {}
}

/// Payload of the `agent-toast` event. `kind` is `"needs-you"` or `"done"`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToastEvent {
    /// The tab it is about. None: no tab to open (a ticket alert for a ticket
    /// with no agent run); recorded in the notification center only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub title: String,
    pub body: String,
    pub kind: String,
    /// Play the alert sound with it (Settings → Play sound).
    pub sound: bool,
    #[serde(skip_serializing_if = "crate::notify::Tone::is_agent")]
    pub tone: crate::notify::Tone,
    /// Show it as an in-app toast. false: only record it in the UI's
    /// notification center (a macOS banner showed instead, or banners are off).
    pub toast: bool,
    /// A ticket alert: a click opens the ticket's drawer on its board.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticket: Option<crate::notify::TicketRef>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentsEvent {
    pub agent_id: String,
    pub subagents: Vec<crate::subagents_runtime::Subagent>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeammatesEvent {
    pub agent_id: String,
    pub teammates: Vec<crate::teams_runtime::Teammate>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceIdEvent {
    pub workspace_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatusEvent {
    pub agent_id: String,
    pub status: Status,
    pub claude_active: bool,
    /// How the tab's saved command ended, once it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_end: Option<hmux_core::store::RunEnd>,
    /// How the shell on a saved server ended, once it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_exit: Option<i32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentIdEvent {
    pub agent_id: String,
}

/// Payload of the `open-ticket` event: show this ticket's drawer on its board.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenTicketEvent {
    pub workspace_id: String,
    pub ticket_id: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentUpdatedEvent {
    pub agent_id: String,
    pub name: String,
}

/// Emits `agent-status {agentId, status, claudeActive}`, `agent-removed {agentId}`,
/// `agent-updated {agentId, name}`, `workspace-removed {workspaceId}` and
/// `workspaces-changed {}` to the webview.
pub struct AppSink<H: Host>(pub H);

impl<H: Host> AppSink<H> {
    fn emit<S: Serialize>(&self, event: &str, payload: S) {
        match serde_json::to_value(payload) {
            Ok(v) => self.0.emit(event, v),
            Err(e) => eventlog::log(format!("emit {event} failed: {e}")),
        }
    }
}

impl<H: Host> EventSink for AppSink<H> {
    fn agent_toast(&mut self, event: AgentToastEvent) {
        if event.sound {
            self.0.play_alert_sound(event.tone);
        }
        self.emit("agent-toast", event);
    }

    fn agent_removed(&mut self, agent_id: &str) {
        self.emit(
            "agent-removed",
            AgentIdEvent {
                agent_id: agent_id.to_string(),
            },
        );
        crate::sim_control::prune(&self.0);
        crate::term_control::prune(&self.0);
    }

    fn agent_renamed(&mut self, agent_id: &str, name: &str) {
        self.emit(
            "agent-updated",
            AgentUpdatedEvent {
                agent_id: agent_id.to_string(),
                name: name.to_string(),
            },
        );
    }

    fn workspace_removed(&mut self, id: &str) {
        self.emit(
            "workspace-removed",
            WorkspaceIdEvent {
                workspace_id: id.to_string(),
            },
        );
    }

    fn workspaces_changed(&mut self) {
        self.emit("workspaces-changed", serde_json::json!({}));
        // A simulator's or a terminal's tab may have gone.
        crate::sim_control::prune(&self.0);
        crate::term_control::prune(&self.0);
    }

    fn usage_changed(&mut self, usage: &UsageDto) {
        self.emit("usage-changed", usage.clone());
    }

    fn usage_status(&mut self, status: &crate::usage_poller::UsageStatusDto) {
        self.emit("usage-status", status.clone());
    }

    fn agent_limits(&mut self, limits: &[crate::agent_limits::AgentLimitsDto]) {
        self.emit("agent-limits-changed", limits.to_vec());
    }

    fn subagents_changed(
        &mut self,
        agent_id: &str,
        subagents: &[crate::subagents_runtime::Subagent],
    ) {
        self.emit(
            "subagents-changed",
            SubagentsEvent {
                agent_id: agent_id.to_string(),
                subagents: subagents.to_vec(),
            },
        );
    }

    fn teammates_changed(&mut self, agent_id: &str, teammates: &[crate::teams_runtime::Teammate]) {
        self.emit(
            "teammates-changed",
            TeammatesEvent {
                agent_id: agent_id.to_string(),
                teammates: teammates.to_vec(),
            },
        );
    }

    fn agent_status(&mut self, agent_id: &str, status: Status, claude_active: bool) {
        let (run_end, server_exit) = lock(&self.0.state().store)
            .agent(&AgentId(agent_id.to_string()))
            .map(|a| {
                let ended = a.run.as_ref().and_then(|r| r.ended);
                (ended, a.server.as_ref().and_then(|s| s.exit))
            })
            .unwrap_or_default();
        let ev = AgentStatusEvent {
            agent_id: agent_id.to_string(),
            status,
            claude_active,
            run_end,
            server_exit,
        };
        self.emit("agent-status", ev);
        // Also reached for ACP tabs, through `AppAcpSink`.
        crate::sim_control::agent_status(&self.0, agent_id, status);
        crate::term_control::agent_status(&self.0, agent_id, status);
    }
}

/// The event for the log: never a message body (those can be long and private).
pub fn event_for_log(ev: &HookEvent) -> String {
    match ev {
        HookEvent::Stopped { last_message } => {
            format!(
                "Stopped {{ last_message: {} chars }}",
                last_message.as_deref().map_or(0, |m| m.chars().count())
            )
        }
        HookEvent::SubagentStopped {
            last_message,
            transcript_path,
        } => format!(
            "SubagentStopped {{ last_message: {} chars, transcript_path: {:?} }}",
            last_message.as_deref().map_or(0, |m| m.chars().count()),
            transcript_path
        ),
        other => format!("{other:?}"),
    }
}

/// A hook from a teammate's pane updates that teammate (not the lead):
/// activity → running, Stop → idle + done, SessionEnd → gone. Unknown panes
/// and other events change nothing.
fn route_teammate(
    state: &CoreState,
    agent_id: &str,
    pane: &str,
    event: &HookEvent,
    sink: &mut impl EventSink,
) {
    let mut map = lock(&state.teammates);
    let Some(list) = map.get_mut(agent_id) else {
        return;
    };
    let Some(i) = list.iter().position(|t| t.pane_id == pane) else {
        return;
    };
    match event {
        HookEvent::PromptSubmitted
        | HookEvent::TaskNotification
        | HookEvent::ToolStarting { .. }
        | HookEvent::ToolFinished => {
            list[i].status = Status::Running;
            list[i].done = false;
        }
        HookEvent::Stopped { .. } => {
            list[i].status = Status::Idle;
            list[i].done = true;
        }
        HookEvent::SessionEnded { .. } => {
            list.remove(i);
        }
        _ => return,
    }
    let snapshot = list.clone();
    if snapshot.is_empty() {
        map.remove(agent_id);
    }
    drop(map);
    sink.teammates_changed(agent_id, &snapshot);
}

/// Whether a hook from `origin` is the lead's, recording its process as the
/// lead's. A `claude` started inside the agent's tab (e.g. `claude -p` from
/// the lead's Bash tool) inherits the tab's env and pane, so its hooks look
/// like the lead's; but it runs under the lead's process. So a hook whose
/// Claude process has the known lead among its ancestors is not the lead's.
/// Any other new process becomes the lead: the agent was restarted, a
/// Terminal agent ran another `claude`, or a nested one was seen first.
fn claim_lead(
    leads: &mut std::collections::HashMap<String, u32>,
    agent_id: &str,
    origin: &Origin,
) -> bool {
    match leads.get(agent_id) {
        Some(&lead) if lead == origin.claude_pid => true,
        Some(lead) if origin.ancestors.contains(lead) => false,
        _ => {
            leads.insert(agent_id.to_string(), origin.claude_pid);
            true
        }
    }
}

/// Apply one hook message: record Claude session id, run the state machine,
/// persist, emit, and post a banner when the transition alerts and the user
/// is not already looking at that agent.
///
/// A Terminal (shell) agent's hooks come from `claude` run inside it: any
/// event marks it `claude_active`; `SessionEnded` clears that and leaves it
/// Idle (the shell is still alive), so a later `claude` is tracked again.
///
/// `session_live(name)` says whether a tmux session exists. Hooks for a
/// Stopped agent are ignored unless its session is live, in which case the
/// agent was marked Stopped wrongly and is revived (treated as Idle before
/// this event).
pub fn handle_msg_with(
    state: &CoreState,
    msg: HookMessage,
    sink: &mut impl EventSink,
    session_live: &dyn Fn(&str) -> bool,
) {
    eventlog::log(format!(
        "hook {} {}",
        msg.agent_id,
        event_for_log(&msg.event)
    ));
    let id = AgentId(msg.agent_id.clone());
    let view = {
        let v = lock(&state.view);
        ViewCtx {
            pane_focused: v.pane_focused(&msg.agent_id),
            app_active: v.app_active,
        }
    };

    eventlog::log(format!(
        "view at hook pane_focused={} app_active={}",
        view.pane_focused, view.app_active
    ));
    // A Stopped agent whose session is gone: late or spooled events must not
    // resurrect it or raise banners. tmux runs without the store lock held.
    let stopped_session = {
        let store = lock(&state.store);
        let Some(agent) = store.agent(&id) else {
            eventlog::log(format!("hook for unknown agent {} ignored", msg.agent_id));
            return;
        };
        (agent.status == Status::Stopped).then(|| agent.session.clone())
    };
    if let Some(session) = &stopped_session {
        if !session_live(session) {
            eventlog::log(format!("hook for stopped agent {} ignored", msg.agent_id));
            return;
        }
    }
    let mut store = lock(&state.store);
    let Some(agent) = store.agent_mut(&id) else {
        eventlog::log(format!("hook for unknown agent {} ignored", msg.agent_id));
        return;
    };
    if agent.status == Status::Stopped {
        if stopped_session.is_none() {
            // Stopped (e.g. by the user) while tmux was being asked.
            eventlog::log(format!("hook for stopped agent {} ignored", msg.agent_id));
            return;
        }
        eventlog::log(format!(
            "revive {} (stopped but session live)",
            msg.agent_id
        ));
    }
    // A `claude` nested in the lead's tab: none of its hooks are the lead's
    // (teammate panes are routed below, by pane).
    let teammate_pane =
        matches!((agent.lead_pane.as_deref(), msg.pane.as_deref()), (Some(l), Some(p)) if l != p);
    if let (false, Some(origin)) = (teammate_pane, &msg.origin) {
        if !claim_lead(&mut lock(&state.lead_claude), &msg.agent_id, origin) {
            eventlog::log(format!(
                "hook for {} from nested claude pid {} not the lead's; dropped",
                msg.agent_id, origin.claude_pid
            ));
            return;
        }
    }
    // A hook that ran inside a subagent is not the lead's: it never drives the
    // lead's status or session id. Permission prompts still need the owner on
    // the lead tab, so they fall through.
    if let Some(s) = &msg.sub {
        let needs_owner = matches!(
            msg.event,
            HookEvent::PermissionRequested { .. }
                | HookEvent::Notification {
                    kind: hmux_core::hook_event::NotificationKind::PermissionPrompt,
                    ..
                }
        );
        if needs_owner {
            lock(&state.subagents)
                .entry(msg.agent_id.clone())
                .or_default()
                .prompting = Some(s.id.clone());
        } else {
            // The subagent that raised a permission prompt moving on means the
            // owner answered: the lead is no longer waiting on them.
            let answered = lock(&state.subagents)
                .get_mut(&msg.agent_id)
                .is_some_and(|l| {
                    l.prompting.as_deref() == Some(s.id.as_str()) && l.prompting.take().is_some()
                });
            // A teammate's own subagents ran in a teammate pane: not this lead's.
            let foreign = matches!((agent.lead_pane.as_deref(), msg.pane.as_deref()), (Some(l), Some(p)) if l != p);
            let recovered = answered && agent.status == Status::NeedsYou;
            let claude_active = agent.claude_active;
            if recovered {
                agent.status = Status::Running;
                agent.status_changed_ms = now_ms();
            }
            if recovered {
                if let Err(e) = store.save() {
                    eventlog::log(format!("store save failed: {e:#}"));
                }
            }
            eventlog::log(format!(
                "hook for {} from subagent {} ({}) not the lead's",
                msg.agent_id, s.id, s.agent_type
            ));
            drop(store);
            if recovered {
                sink.agent_status(&msg.agent_id, Status::Running, claude_active);
            }
            if !foreign {
                crate::subagents_runtime::apply_event(
                    state,
                    &msg.agent_id,
                    s,
                    &msg.event,
                    now_ms(),
                    sink,
                );
            }
            return;
        }
    }
    // Agent-team teammates run in other panes of this agent's session with
    // the lead's HMUX_AGENT_ID: their hooks are not the lead's.
    if let (Some(lead), Some(pane)) = (agent.lead_pane.as_deref(), msg.pane.as_deref()) {
        if lead != pane {
            eventlog::log(format!(
                "hook for {} from teammate pane {pane} (lead pane {lead}) not the lead's",
                msg.agent_id
            ));
            drop(store);
            route_teammate(state, &msg.agent_id, pane, &msg.event, sink);
            return;
        }
    }
    if msg.sub.is_none() {
        lock(&state.lead_heard).insert(msg.agent_id.clone(), now_ms());
    }
    if let HookEvent::SessionStart { claude_session_id } = &msg.event {
        agent.claude_session_id = Some(claude_session_id.clone());
    }
    let old = agent.status;
    let base = if old == Status::Stopped {
        Status::Idle
    } else {
        old
    };
    let was_active = agent.claude_active;
    if agent.kind == AgentKind::Shell {
        agent.claude_active = !matches!(msg.event, HookEvent::SessionEnded { .. });
    }
    let (mut new, mut alert) = transition(base, &msg.event, view);
    // The lead ending its own turn while its background subagents or running
    // teammates are still working is not "done": it stays idle (plan decision
    // 2) and raises no Finished banner. The final Stop, with none running,
    // is the one that finishes.
    if matches!(msg.event, HookEvent::Stopped { .. })
        && new == Status::Done
        && (crate::subagents_runtime::has_running(state, &msg.agent_id, now_ms())
            || crate::teams_runtime::has_running(state, &msg.agent_id))
    {
        eventlog::log(format!(
            "stop for {} with subagents/teammates running: idle, no banner",
            msg.agent_id
        ));
        new = Status::Idle;
        alert = None;
    }
    // An idle prompt ends a turn the user interrupted, but a lead waiting on
    // background subagents/teammates is idle at its prompt while work runs.
    if matches!(
        &msg.event,
        HookEvent::Notification {
            kind: hmux_core::hook_event::NotificationKind::IdlePrompt,
            ..
        }
    ) && old == Status::Running
        && new == Status::Idle
        && (crate::subagents_runtime::has_running(state, &msg.agent_id, now_ms())
            || crate::teams_runtime::has_running(state, &msg.agent_id))
    {
        new = Status::Running;
    }
    // A spawned subagent finishing tells its lead, not the owner: the lead
    // reports when the work is done. "Needs you" alerts still show.
    if matches!(alert, Some(Alert::Done { .. }))
        && agent.acp.as_ref().is_some_and(|i| i.parent_id.is_some())
    {
        eventlog::log(format!(
            "done banner suppressed {} (subagent)",
            msg.agent_id
        ));
        alert = None;
    }
    // A ticket's tab already notified when the ticket went to review: its own
    // "Finished" would be a second alert for the same thing. Plain agents keep it.
    if matches!(alert, Some(Alert::Done { .. })) {
        let is_ticket = lock(&state.is_ticket_tab).clone();
        if is_ticket.is_some_and(|f| f(&msg.agent_id)) {
            eventlog::log(format!(
                "done banner suppressed {} (ticket tab)",
                msg.agent_id
            ));
            alert = None;
        }
    }
    let claude_active = agent.claude_active;
    if claude_active != was_active {
        eventlog::log(format!(
            "claude_active {} {was_active} → {claude_active}",
            msg.agent_id
        ));
    }
    if new != old {
        agent.status = new;
        agent.status_changed_ms = now_ms();
        eventlog::log(format!(
            "transition {} {} → {}",
            msg.agent_id,
            status_name(old),
            status_name(new)
        ));
    }
    let agent_name = agent.name.clone();
    let ws_id = agent.workspace_id.clone();
    let ws_name = store
        .workspace(&ws_id)
        .map(|w| w.name.clone())
        .unwrap_or_default();
    if let Err(e) = store.save() {
        eventlog::log(format!("store save failed: {e:#}"));
    }
    drop(store);

    crate::subagents_runtime::lead_activity(state, &msg.agent_id, &msg.event, now_ms(), sink);
    sink.agent_status(&msg.agent_id, new, claude_active);

    if let Some(alert) = alert {
        let (banners, sound) = {
            let s = lock(&state.settings);
            (s.banners, s.sound)
        };
        let (title, body) = banner_for(&ws_name, &agent_name, &alert);
        let kind = match alert {
            Alert::NeedsYou { .. } => "needs-you",
            Alert::Done { .. } => "done",
        };
        // Every alert the owner is not already looking at lands in the
        // notification center; `toast` says whether it also pops up in-app.
        let event = |sound: bool, toast: bool| AgentToastEvent {
            agent_id: Some(msg.agent_id.clone()),
            title: title.clone(),
            body: body.clone(),
            kind: kind.to_string(),
            sound,
            tone: Default::default(),
            toast,
            ticket: None,
        };
        if !banners {
            eventlog::log(format!("banner suppressed {} (banners off)", msg.agent_id));
            sink.agent_toast(event(false, false));
        } else {
            let surface = alert_surface(view);
            let with_sound = sound;
            // A burst of alerts makes one sound (every banner and toast still shows).
            let sound = sound
                && surface != AlertSurface::None
                && state.sound_gate.allow(std::time::Instant::now());
            let banner = |sound: bool| Banner {
                agent_id: msg.agent_id.clone(),
                title: title.clone(),
                body: body.clone(),
                sound,
                tone: Default::default(),
                ticket: None,
                needs_owner: matches!(alert, Alert::NeedsYou { .. })
                    .then(|| About::Agent(msg.agent_id.clone())),
            };
            if surface != AlertSurface::Banner && matches!(alert, Alert::NeedsYou { .. }) {
                state.notifier.in_app(banner(with_sound));
            }
            match surface {
                AlertSurface::Banner => {
                    eventlog::log(format!(
                        "banner requested {} \"{title}\" \"{body}\" sound={sound}",
                        msg.agent_id
                    ));
                    state.notifier.notify(banner(sound));
                    sink.agent_toast(event(false, false));
                }
                AlertSurface::Toast => {
                    eventlog::log(format!("toast requested {} {kind}", msg.agent_id));
                    sink.agent_toast(event(sound, true));
                }
                AlertSurface::None => {
                    eventlog::log(format!("banner suppressed {} (pane focused)", msg.agent_id));
                }
            }
        }
    }
}

/// Apply a usage observation from `hmux-hook usage`: keep it if newer,
/// persist, emit `usage-changed`. Older (out-of-order) updates are ignored.
pub fn handle_usage(state: &CoreState, usage: Usage, sink: &mut impl EventSink) {
    // Emit what was stored (missing windows carried over), not the raw
    // update: a statusline line without five_hour (e.g. right after /model)
    // must not make the UI drop the Session gauge.
    if state.apply_usage(usage) {
        if let Some(current) = state.usage() {
            sink.usage_changed(&UsageDto::from(&current));
            alert_red_usage(state, &current, sink);
            alert_run_out(state, sink);
        }
    }
}

/// Which windows already raised an alert, kept across restarts.
fn usage_alerts_path(state: &CoreState) -> std::path::PathBuf {
    state.paths.data_dir.join("usage-alerts.json")
}

/// Let every window alert again.
pub(crate) fn forget_red_usage(state: &CoreState) {
    let _held = lock(&state.usage_alert_lock);
    if let Err(e) = std::fs::remove_file(usage_alerts_path(state)) {
        if e.kind() != std::io::ErrorKind::NotFound {
            eventlog::log(format!("usage alerts not reset: {e}"));
        }
    }
}

/// Tell the owner, once per window, that plan usage turned red: a banner even while
/// hmux is focused (no tab shows it), and a notification center entry.
fn alert_red_usage(state: &CoreState, usage: &Usage, sink: &mut impl EventSink) {
    let settings = state.settings();
    if !settings.usage_meter {
        return;
    }
    let now = now_ms() / 1000;
    let alerts = update_alerted(state, |alerted| usage_alert::due(alerted, usage, now));
    for alert in alerts {
        let (title, body) = usage_alert::text(&alert, now, local_time);
        deliver_alert(state, title, body, sink);
    }
}

/// Change the saved [`usage_alert::Alerted`] under its lock.
fn update_alerted<T>(state: &CoreState, change: impl FnOnce(&mut usage_alert::Alerted) -> T) -> T {
    let _held = lock(&state.usage_alert_lock);
    let path = usage_alerts_path(state);
    let old: usage_alert::Alerted = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut alerted = old.clone();
    let out = change(&mut alerted);
    if alerted != old {
        let saved = serde_json::to_vec(&alerted)
            .map_err(anyhow::Error::from)
            .and_then(|b| hmux_core::atomic::write(&path, b));
        if let Err(e) = saved {
            eventlog::log(format!("usage alerts save failed: {e:#}"));
        }
    }
    out
}

/// A banner for the owner (usage, a full disk) and its notification center entry.
pub(crate) fn deliver_alert(
    state: &CoreState,
    title: String,
    body: String,
    sink: &mut impl EventSink,
) {
    let settings = state.settings();
    let banners = settings.banners;
    let sound = banners && settings.sound && state.sound_gate.allow(std::time::Instant::now());
    eventlog::log(format!(
        "alert \"{title}\" \"{body}\" banner={banners} sound={sound}"
    ));
    if banners {
        state.notifier.notify(Banner {
            agent_id: String::new(),
            title: title.clone(),
            body: body.clone(),
            sound,
            tone: Default::default(),
            ticket: None,
            needs_owner: None,
        });
    }
    sink.agent_toast(AgentToastEvent {
        agent_id: None,
        title,
        body,
        kind: "needs-you".into(),
        sound: false,
        tone: Default::default(),
        toast: false,
        ticket: None,
    });
}

/// How often the forecast is checked: it reads the whole usage history.
const RUN_OUT_CHECK_MS: u64 = 60_000;

/// Tell the owner, once per window, that the forecast has the session or week
/// running out before it resets.
fn alert_run_out(state: &CoreState, sink: &mut impl EventSink) {
    if !state.settings().usage_meter {
        return;
    }
    let now_ms = now_ms();
    let checked = state.run_out_checked_ms.load(Ordering::Relaxed);
    if now_ms.saturating_sub(checked) < RUN_OUT_CHECK_MS {
        return;
    }
    state.run_out_checked_ms.store(now_ms, Ordering::Relaxed);
    let view = state.usage_history_view(&[], now_ms);
    let outs: Vec<RunOut> = [
        (WindowKind::Session, view.session_verdict),
        (WindowKind::Week, view.verdict),
    ]
    .into_iter()
    .filter_map(|(window, verdict)| match verdict {
        VerdictDto::HitsLimit {
            at_ms,
            resets_at_ms,
        } => Some(RunOut {
            window,
            at: at_ms / 1000,
            resets_at: resets_at_ms / 1000,
        }),
        _ => None,
    })
    .collect();
    if outs.is_empty() {
        return;
    }
    let now = now_ms / 1000;
    let due = update_alerted(state, |alerted| {
        outs.into_iter()
            .filter(|out| usage_alert::due_run_out(alerted, out, now))
            .collect::<Vec<_>>()
    });
    for out in due {
        let (title, body) = usage_alert::run_out_text(&out, now, local_time);
        deliver_alert(state, title, body, sink);
    }
}

/// Unix seconds `at` on this machine's clock.
fn local_time(at: u64) -> usage_alert::LocalTime {
    let t = at as libc::time_t;
    // SAFETY: `tm` is plain data, and localtime_r only writes the one it is given.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    };
    usage_alert::LocalTime {
        weekday: tm.tm_wday as u8,
        hour: tm.tm_hour as u8,
        minute: tm.tm_min as u8,
    }
}

/// Drain the spool (messages queued while the app was down) and process
/// each one like a live message.
pub fn drain_spool(
    state: &CoreState,
    sink: &mut impl EventSink,
    session_live: &dyn Fn(&str) -> bool,
) {
    match spool::drain(&state.paths.spool) {
        Ok(msgs) => {
            if !msgs.is_empty() {
                eventlog::log(format!("spool drained {} message(s)", msgs.len()));
            }
            for m in msgs {
                handle_msg_with(state, m, sink, session_live);
            }
        }
        Err(e) => eventlog::log(format!("spool drain failed: {e}")),
    }
}

/// Ask the main window whether it is really frontmost before deciding on a
/// banner. Focus-change events alone are not reliable (none arrives when the
/// window is already key at launch), which let banners through while the
/// user was looking at the agent.
pub(crate) fn refresh_app_active(host: &impl Host, core: &CoreState) {
    let Some(active) = host.window_active() else {
        return;
    };
    let mut v = lock(&core.view);
    if v.app_active != active {
        eventlog::log(format!(
            "view app_active corrected {} → {active}",
            v.app_active
        ));
        v.app_active = active;
    }
}

/// Whether tmux has session `name`; a tmux error counts as not live.
fn tmux_session_live(host: &impl Host, name: &str) -> bool {
    match host.state().tmux.has_session(name) {
        Ok(live) => live,
        Err(e) => {
            eventlog::log(format!("has-session {name} failed: {e:#}"));
            false
        }
    }
}

/// A terminal Claude tab's own Claude (not a subagent or a teammate's pane)
/// started a new prompt or session: whatever tool call was waiting on a board
/// confirm was interrupted, so its card must not be answerable any more.
pub fn ends_board_confirms(state: &CoreState, msg: &HookMessage) -> bool {
    if msg.sub.is_some()
        || !matches!(
            msg.event,
            HookEvent::PromptSubmitted
                | HookEvent::SessionStart { .. }
                | HookEvent::SessionEnded { .. }
        )
    {
        return false;
    }
    let store = lock(&state.store);
    let Some(agent) = store.agent(&AgentId(msg.agent_id.clone())) else {
        return false;
    };
    agent.kind == AgentKind::Claude
        && !matches!((agent.lead_pane.as_deref(), msg.pane.as_deref()), (Some(l), Some(p)) if l != p)
}

/// Drain the spool, then serve the hook socket that [`crate::boot::claim`]
/// bound. In that order: hooks sent since the bind queue on the socket, so what
/// is spooled is older. The one exception is a message too big for the socket's
/// buffer, which times out meanwhile and is spooled; the second drain takes it.
pub fn start<H: Host>(app: H, server: HookServer) -> anyhow::Result<()> {
    let core: Arc<CoreState> = app.state().core.clone();
    let live = |s: &str| tmux_session_live(&app, s);
    drain_spool(&core, &mut AppSink(app.clone()), &live);
    let server_core = core.clone();
    let server_app = app.clone();
    let usage_core = core.clone();
    let usage_app = app.clone();
    let request_app = app.clone();
    server.spawn_full(
        move |msg| {
            let mut sink = AppSink(server_app.clone());
            refresh_app_active(&server_app, &server_core);
            if ends_board_confirms(&server_core, &msg) {
                if let Some(e) = server_app.ticket_engine() {
                    e.cancel_confirms(&msg.agent_id);
                }
            }
            let live = |s: &str| tmux_session_live(&server_app, s);
            let titled = crate::session_title::wants(&msg.event).then(|| msg.clone());
            handle_msg_with(&server_core, msg, &mut sink, &live);
            if let (Some(msg), Some(dir)) = (titled, crate::claude_skill_setup::real_claude_dir()) {
                let projects = dir.join("projects");
                crate::session_title::on_hook(&server_core, &projects, &msg, &mut sink);
            }
        },
        move |msg| crate::agent_model::handle(&usage_core, msg, &usage_app),
        move |req| {
            let state = request_app.state();
            // The QA build answers `qa.*` first; every other build has no such code.
            #[cfg(feature = "qa")]
            if let Some(resp) = request_app.qa_request(&req) {
                return resp;
            }
            if let Some(resp) = crate::sim_tools::handle(&request_app, &req) {
                return resp;
            }
            if let Some(resp) = crate::term_tools::handle(&request_app, &req) {
                return resp;
            }
            // A board call from a linked Mac (`hmux-hook link-board`).
            if let Some(resp) = crate::link::board::handle(&request_app, &req) {
                return resp;
            }
            // A terminal Claude Code tab's board tools (`hmux-hook mcp`, role `tab`).
            let caller = |id: &str| {
                lock(&state.store)
                    .agent(&AgentId(id.to_string()))
                    .map(|a| (a.kind, a.workspace_id.0.clone()))
            };
            let tools = request_app
                .ticket_engine()
                .map(|e| e as &dyn crate::acp_runtime::TicketTools);
            if let Some(resp) = crate::tab_mcp::handle(
                &crate::tab_mcp::config_dir(&state.paths.data_dir),
                &caller,
                tools,
                state.about_you.get(),
                &req,
            ) {
                return resp;
            }
            // A Claude tab's subagent tools (`hmux-hook mcp`).
            if let Some(resp) = state
                .acp
                .get()
                .and_then(|rt| crate::acp_runtime::mcp::handle(rt, &req))
            {
                return resp;
            }
            crate::term_ops::handle(&request_app, req, &mut AppSink(request_app.clone()))
        },
    );
    eventlog::log(format!(
        "hook server listening {}",
        core.paths.socket.display()
    ));
    drain_spool(&core, &mut AppSink(app.clone()), &live);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use hmux_core::paths::Paths;
    use hmux_core::store::Store;

    use super::*;

    #[test]
    fn a_terminal_tabs_next_prompt_ends_its_board_confirms() {
        let f = fixture();
        set_lead_pane(&f, Some("%0"));
        let ends = |m: HookMessage| ends_board_confirms(&f.state, &m);
        assert!(ends(msg_pane(&f.agent, HookEvent::PromptSubmitted, "%0")));
        assert!(ends(msg(&f.agent, HookEvent::PromptSubmitted)));
        assert!(ends(msg(
            &f.agent,
            HookEvent::SessionEnded {
                reason: "exit".into()
            }
        )));
        assert!(ends(msg(
            &f.agent,
            HookEvent::SessionStart {
                claude_session_id: "s".into()
            }
        )));
        // A teammate's pane, a subagent, or any other event: the lead's call still waits.
        assert!(!ends(msg_pane(&f.agent, HookEvent::PromptSubmitted, "%1")));
        assert!(!ends(msg_sub(&f.agent, HookEvent::PromptSubmitted)));
        assert!(!ends(msg(
            &f.agent,
            HookEvent::ToolStarting {
                tool_name: "mcp__hmux__board_delete".into()
            }
        )));
        assert!(!ends(msg(
            &f.agent,
            HookEvent::Stopped { last_message: None }
        )));
        assert!(!ends(msg("gone", HookEvent::PromptSubmitted)));
        // A shell tab running claude by hand has no board tools.
        let sh = fixture_of(AgentKind::Shell);
        assert!(!ends_board_confirms(
            &sh.state,
            &msg(&sh.agent, HookEvent::PromptSubmitted)
        ));
    }

    #[test]
    fn agent_toast_event_without_agent_omits_agent_id() {
        let ev = |agent_id: Option<&str>| AgentToastEvent {
            agent_id: agent_id.map(String::from),
            title: "T-1 needs you".into(),
            body: "Fix it".into(),
            kind: "needs-you".into(),
            sound: false,
            tone: Default::default(),
            toast: false,
            ticket: None,
        };
        let with = serde_json::to_value(ev(Some("a1"))).unwrap();
        assert_eq!(with["agentId"], "a1");
        let without = serde_json::to_value(ev(None)).unwrap();
        assert!(without.get("agentId").is_none(), "{without}");
        assert_eq!(without["title"], "T-1 needs you");
    }

    #[test]
    fn toast_event_omits_ticket_when_none_and_camel_cases_it_when_set() {
        let ev = |ticket: Option<crate::notify::TicketRef>| AgentToastEvent {
            agent_id: Some("a1".into()),
            title: "T-4 needs you".into(),
            body: "Fix it".into(),
            kind: "needs-you".into(),
            sound: false,
            tone: Default::default(),
            toast: true,
            ticket,
        };
        let plain = serde_json::to_value(ev(None)).unwrap();
        assert!(plain.get("ticket").is_none(), "{plain}");
        let with = serde_json::to_value(ev(Some(crate::notify::TicketRef {
            workspace_id: "w1".into(),
            ticket_id: 4,
        })))
        .unwrap();
        assert_eq!(
            with["ticket"],
            serde_json::json!({"workspaceId": "w1", "ticketId": 4})
        );
    }
    use crate::notify::Notifier;

    /// No tmux in these tests: every session is gone unless a test says so.
    fn handle_msg(state: &CoreState, msg: HookMessage, sink: &mut impl EventSink) {
        handle_msg_with(state, msg, sink, &|_: &str| false);
    }

    #[derive(Default, Clone)]
    struct FakeNotifier(Arc<Mutex<Vec<Banner>>>, Arc<Mutex<Vec<Banner>>>);
    impl Notifier for FakeNotifier {
        fn request_permission(&self) {}
        fn notify(&self, b: Banner) {
            self.0.lock().unwrap().push(b);
        }
        fn in_app(&self, b: Banner) {
            self.1.lock().unwrap().push(b);
        }
    }

    /// Status events, plus the `claude_active` flag each one carried.
    #[derive(Default)]
    struct RecSink(Vec<(String, Status)>, Vec<bool>, Vec<AgentToastEvent>);
    impl EventSink for RecSink {
        fn agent_status(&mut self, agent_id: &str, status: Status, claude_active: bool) {
            self.0.push((agent_id.to_string(), status));
            self.1.push(claude_active);
        }
        fn agent_toast(&mut self, event: AgentToastEvent) {
            self.2.push(event);
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        state: CoreState,
        banners: Arc<Mutex<Vec<Banner>>>,
        agent: String,
    }

    fn fixture() -> Fixture {
        fixture_of(AgentKind::Claude)
    }

    fn fixture_of(kind: AgentKind) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("Scran", dir.path()).unwrap().0;
        let a = store.add_agent(&ws, Some("agent 2"), kind).unwrap();
        let fake = FakeNotifier::default();
        let banners = fake.0.clone();
        let state = CoreState::new(store, paths, Box::new(fake));
        Fixture {
            _dir: dir,
            state,
            banners,
            agent: a.0,
        }
    }

    fn msg(agent: &str, event: HookEvent) -> HookMessage {
        HookMessage {
            agent_id: agent.to_string(),
            event,
            ts_ms: 1,
            pane: None,
            sub: None,
            origin: None,
        }
    }

    fn msg_pane(agent: &str, event: HookEvent, pane: &str) -> HookMessage {
        HookMessage {
            pane: Some(pane.into()),
            ..msg(agent, event)
        }
    }

    fn msg_sub(agent: &str, event: HookEvent) -> HookMessage {
        HookMessage {
            sub: Some(hmux_core::hook_event::SubRef {
                id: "s1".into(),
                agent_type: "Explore".into(),
            }),
            ..msg(agent, event)
        }
    }

    fn set_lead_pane(f: &Fixture, pane: Option<&str>) {
        let mut store = f.state.store.lock().unwrap();
        store
            .agent_mut(&AgentId(f.agent.clone()))
            .unwrap()
            .lead_pane = pane.map(String::from);
    }

    fn perm() -> HookEvent {
        HookEvent::PermissionRequested {
            tool_name: "Bash".into(),
        }
    }

    fn set_view(f: &Fixture, focused: bool, active: bool) {
        let mut v = f.state.view.lock().unwrap();
        v.focused_agent = focused.then(|| f.agent.clone());
        v.app_active = active;
    }

    #[test]
    fn active_unfocused_alert_toasts_and_does_not_banner() {
        let f = fixture();
        set_view(&f, false, true);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert_eq!(sink.2.len(), 1);
        let t = &sink.2[0];
        assert_eq!(t.agent_id, Some(f.agent));
        assert_eq!(t.kind, "needs-you");
        assert_eq!(t.title, "Scran · agent 2");
        assert_eq!(t.body, "Needs permission: Bash");
        assert!(t.toast);
    }

    #[test]
    fn toast_carries_sound_setting() {
        let f = fixture();
        set_view(&f, false, true);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        // Back to Running so the next permission alerts again.
        f.state
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(f.agent.clone()))
            .unwrap()
            .status = Status::Running;
        *f.state.settings.lock().unwrap() = hmux_core::settings::Settings {
            sound: false,
            ..Default::default()
        };
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert_eq!(
            sink.2.iter().map(|t| t.sound).collect::<Vec<_>>(),
            vec![true, false]
        );
    }

    #[test]
    fn a_burst_of_alerts_plays_one_sound_but_shows_every_toast() {
        let f = fixture();
        set_view(&f, false, true);
        let mut sink = RecSink::default();
        for _ in 0..3 {
            // Back to Running so the next permission alerts again.
            f.state
                .store
                .lock()
                .unwrap()
                .agent_mut(&AgentId(f.agent.clone()))
                .unwrap()
                .status = Status::Running;
            handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        }
        assert_eq!(
            sink.2.iter().map(|t| t.sound).collect::<Vec<_>>(),
            vec![true, false, false]
        );
    }

    #[test]
    fn a_banner_right_after_a_sounded_toast_is_silent() {
        let f = fixture();
        set_view(&f, false, true);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        f.state
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(f.agent.clone()))
            .unwrap()
            .status = Status::Running;
        set_view(&f, false, false);
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert!(sink.2[0].sound);
        let b = f.banners.lock().unwrap();
        assert_eq!(b.len(), 1);
        assert!(!b[0].sound, "one sound per burst, banner or toast");
    }

    #[test]
    fn inactive_alert_banners_and_does_not_toast() {
        let f = fixture();
        set_view(&f, false, false);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
        // Recorded in the notification center only: no toast, no second sound.
        assert_eq!(sink.2.len(), 1);
        assert!(!sink.2[0].toast);
        assert!(!sink.2[0].sound);
        assert_eq!(sink.2[0].kind, "needs-you");
        assert_eq!(sink.2[0].title, "Scran · agent 2");
    }

    #[test]
    fn focused_alert_does_neither() {
        let f = fixture();
        set_view(&f, true, true);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert!(sink.2.is_empty());
    }

    #[test]
    fn banners_off_suppresses_toast_but_records_it() {
        let f = fixture();
        set_view(&f, false, true);
        *f.state.settings.lock().unwrap() = hmux_core::settings::Settings {
            banners: false,
            ..Default::default()
        };
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert_eq!(sink.2.len(), 1);
        assert!(!sink.2[0].toast);
        assert!(!sink.2[0].sound);
    }

    #[test]
    fn done_alert_toast_kind_is_done() {
        let f = fixture();
        set_view(&f, false, true);
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(
                &f.agent,
                HookEvent::Stopped {
                    last_message: Some("All tests pass\nmore".into()),
                },
            ),
            &mut sink,
        );
        assert!(f.banners.lock().unwrap().is_empty());
        assert_eq!(sink.2.len(), 1);
        assert_eq!(sink.2[0].kind, "done");
        assert_eq!(sink.2[0].title, "Scran · agent 2");
        assert_eq!(sink.2[0].body, "Finished — All tests pass");
    }

    #[test]
    fn subagent_done_raises_no_alert_but_needs_you_still_does() {
        let f = fixture();
        f.state
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(f.agent.clone()))
            .unwrap()
            .acp = Some(hmux_core::store::AcpAgentInfo {
            parent_id: Some("lead".into()),
            ..Default::default()
        });
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(
                &f.agent,
                HookEvent::Stopped {
                    last_message: Some("done".into()),
                },
            ),
            &mut sink,
        );
        assert!(f.banners.lock().unwrap().is_empty());
        assert!(sink.2.is_empty());
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
    }

    #[test]
    fn ticket_tab_done_raises_no_alert_but_needs_you_still_does() {
        let f = fixture();
        let agent = f.agent.clone();
        *f.state.is_ticket_tab.lock().unwrap() = Some(Arc::new(move |id: &str| id == agent));
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(
                &f.agent,
                HookEvent::Stopped {
                    last_message: Some("done".into()),
                },
            ),
            &mut sink,
        );
        assert!(f.banners.lock().unwrap().is_empty());
        assert!(sink.2.is_empty());
        assert_eq!(sink.0.last().map(|s| s.1), Some(Status::Done));
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
    }

    #[test]
    fn non_ticket_tab_done_still_alerts_when_probe_set() {
        let f = fixture();
        *f.state.is_ticket_tab.lock().unwrap() = Some(Arc::new(|_: &str| false));
        set_view(&f, false, true);
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(
                &f.agent,
                HookEvent::Stopped {
                    last_message: Some("done".into()),
                },
            ),
            &mut sink,
        );
        assert_eq!(sink.2.len(), 1);
    }

    #[test]
    fn banner_on_permission_when_unfocused() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        let b = f.banners.lock().unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].agent_id, f.agent);
        assert_eq!(b[0].title, "Scran · agent 2");
        assert_eq!(b[0].body, "Needs permission: Bash");
        assert_eq!(b[0].needs_owner, Some(About::Agent(f.agent.clone())));
        assert_eq!(sink.0, vec![(f.agent.clone(), Status::NeedsYou)]);
        // persisted
        let reloaded = Store::load(&f.state.paths.store).unwrap();
        assert_eq!(
            reloaded.agent(&AgentId(f.agent.clone())).unwrap().status,
            Status::NeedsYou
        );
    }

    #[test]
    fn banner_carries_sound_setting() {
        let f = fixture();
        assert!(f.state.settings().sound);
        handle_msg(&f.state, msg(&f.agent, perm()), &mut RecSink::default());
        // Back to Running so the next permission alerts again.
        f.state
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(f.agent.clone()))
            .unwrap()
            .status = Status::Running;
        *f.state.settings.lock().unwrap() = hmux_core::settings::Settings {
            sound: false,
            ..Default::default()
        };
        handle_msg(&f.state, msg(&f.agent, perm()), &mut RecSink::default());
        let b = f.banners.lock().unwrap();
        assert_eq!(b.len(), 2);
        assert!(b[0].sound);
        assert!(!b[1].sound);
    }

    #[test]
    fn banners_off_suppresses_banner_but_not_status() {
        let f = fixture();
        *f.state.settings.lock().unwrap() = hmux_core::settings::Settings {
            banners: false,
            ..Default::default()
        };
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert_eq!(sink.0, vec![(f.agent.clone(), Status::NeedsYou)]);
    }

    #[test]
    fn an_ask_shown_in_the_app_is_told_to_the_notifier_and_other_news_is_not() {
        for focused in [true, false] {
            let mut f = fixture();
            let fake = FakeNotifier::default();
            let in_app = fake.1.clone();
            f.state.notifier = Box::new(fake);
            set_view(&f, focused, true);
            let mut sink = RecSink::default();
            handle_msg(&f.state, msg(&f.agent, stop()), &mut sink);
            assert!(in_app.lock().unwrap().is_empty());
            handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
            let seen = in_app.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].needs_owner, Some(About::Agent(f.agent.clone())));
            // As it would be raised now, whatever the toast did.
            assert!(seen[0].sound);
        }
    }

    #[test]
    fn no_banner_when_focused_and_active() {
        let f = fixture();
        set_view(&f, true, true);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert_eq!(sink.0, vec![(f.agent.clone(), Status::NeedsYou)]);
    }

    #[test]
    fn banner_when_focused_but_app_inactive() {
        let f = fixture();
        set_view(&f, true, false);
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(
                &f.agent,
                HookEvent::Stopped {
                    last_message: Some("All tests pass\nmore".into()),
                },
            ),
            &mut sink,
        );
        let b = f.banners.lock().unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].body, "Finished — All tests pass");
    }

    #[test]
    fn unknown_agent_ignored() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg("a999999", perm()), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert!(sink.0.is_empty());
        let store = f.state.store.lock().unwrap();
        assert_eq!(
            store.agent(&AgentId(f.agent.clone())).unwrap().status,
            Status::Idle
        );
    }

    #[test]
    fn events_for_stopped_agent_ignored() {
        let f = fixture();
        f.state
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(f.agent.clone()))
            .unwrap()
            .status = Status::Stopped;
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        handle_msg(
            &f.state,
            msg(
                &f.agent,
                HookEvent::Stopped {
                    last_message: Some("m1".into()),
                },
            ),
            &mut sink,
        );
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert!(sink.0.is_empty());
        let store = f.state.store.lock().unwrap();
        assert_eq!(
            store.agent(&AgentId(f.agent.clone())).unwrap().status,
            Status::Stopped
        );
    }

    #[test]
    fn teammate_pane_hooks_do_not_touch_the_lead() {
        let f = fixture();
        set_lead_pane(&f, Some("%0"));
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg_pane(&f.agent, HookEvent::PromptSubmitted, "%0"),
            &mut sink,
        );
        let before = sink.0.len();
        // A teammate's tool call, stop and session start/end: all from %1.
        for e in [
            HookEvent::ToolStarting {
                tool_name: "Write".into(),
            },
            HookEvent::Stopped { last_message: None },
            HookEvent::SessionStart {
                claude_session_id: "teammate-sess".into(),
            },
            HookEvent::SessionEnded {
                reason: "other".into(),
            },
        ] {
            handle_msg(&f.state, msg_pane(&f.agent, e, "%1"), &mut sink);
        }
        assert_eq!(
            sink.0.len(),
            before,
            "teammate events must not emit lead status"
        );
        let store = f.state.store.lock().unwrap();
        let a = store.agent(&AgentId(f.agent.clone())).unwrap();
        assert_eq!(a.status, Status::Running);
        assert_eq!(a.claude_session_id, None);
    }

    fn with_teammates(f: &Fixture, list: Vec<crate::teams_runtime::Teammate>) {
        set_lead_pane(f, Some("%0"));
        f.state
            .teammates
            .lock()
            .unwrap()
            .insert(f.agent.clone(), list);
    }

    fn tm(pane: &str, name: &str, status: Status) -> crate::teams_runtime::Teammate {
        crate::teams_runtime::Teammate {
            pane_id: pane.into(),
            name: name.into(),
            color: None,
            status,
            done: false,
            active: false,
        }
    }

    #[derive(Default)]
    struct TmSink(Vec<Vec<(String, Status, bool)>>);
    impl EventSink for TmSink {
        fn agent_status(&mut self, _: &str, _: Status, _: bool) {}
        fn teammates_changed(&mut self, _: &str, t: &[crate::teams_runtime::Teammate]) {
            self.0.push(
                t.iter()
                    .map(|m| (m.name.clone(), m.status, m.done))
                    .collect(),
            );
        }
    }

    fn lead_status(f: &Fixture) -> Status {
        f.state
            .store
            .lock()
            .unwrap()
            .agent(&AgentId(f.agent.clone()))
            .unwrap()
            .status
    }

    #[test]
    fn teammate_hook_sets_teammate_running_not_lead() {
        let f = fixture();
        with_teammates(
            &f,
            vec![
                tm("%1", "alpha", Status::Idle),
                tm("%2", "beta", Status::Idle),
            ],
        );
        let mut sink = TmSink::default();
        let before = lead_status(&f);
        handle_msg(
            &f.state,
            msg_pane(
                &f.agent,
                HookEvent::ToolStarting {
                    tool_name: "Write".into(),
                },
                "%2",
            ),
            &mut sink,
        );
        assert_eq!(lead_status(&f), before);
        assert_eq!(
            sink.0.last().unwrap(),
            &vec![
                ("alpha".to_string(), Status::Idle, false),
                ("beta".to_string(), Status::Running, false)
            ]
        );
    }

    #[test]
    fn teammate_stop_marks_done_and_session_end_removes() {
        let f = fixture();
        with_teammates(&f, vec![tm("%1", "alpha", Status::Running)]);
        let mut sink = TmSink::default();
        handle_msg(
            &f.state,
            msg_pane(&f.agent, HookEvent::Stopped { last_message: None }, "%1"),
            &mut sink,
        );
        assert_eq!(
            sink.0.last().unwrap(),
            &vec![("alpha".to_string(), Status::Idle, true)]
        );
        handle_msg(
            &f.state,
            msg_pane(
                &f.agent,
                HookEvent::SessionEnded {
                    reason: "other".into(),
                },
                "%1",
            ),
            &mut sink,
        );
        assert!(sink.0.last().unwrap().is_empty());
        assert!(f
            .state
            .teammates
            .lock()
            .unwrap()
            .get(&f.agent)
            .is_none_or(|v| v.is_empty()));
    }

    #[test]
    fn unknown_pane_hook_changes_nothing() {
        let f = fixture();
        with_teammates(&f, vec![tm("%1", "alpha", Status::Idle)]);
        let mut sink = TmSink::default();
        let before = lead_status(&f);
        handle_msg(
            &f.state,
            msg_pane(&f.agent, HookEvent::PromptSubmitted, "%9"),
            &mut sink,
        );
        assert!(sink.0.is_empty());
        assert_eq!(lead_status(&f), before);
    }

    #[test]
    fn subagent_events_never_change_the_leads_status_or_session_id() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        let before = sink.0.len();
        for e in [
            HookEvent::ToolStarting {
                tool_name: "Bash".into(),
            },
            HookEvent::ToolFinished,
            HookEvent::SessionStart {
                claude_session_id: "sub-sess".into(),
            },
            HookEvent::Stopped { last_message: None },
            HookEvent::SubagentStarted,
            HookEvent::SubagentStopped {
                last_message: None,
                transcript_path: None,
            },
        ] {
            handle_msg(&f.state, msg_sub(&f.agent, e), &mut sink);
        }
        assert_eq!(
            sink.0.len(),
            before,
            "no lead status events from a subagent"
        );
        let store = f.state.store.lock().unwrap();
        let a = store.agent(&AgentId(f.agent.clone())).unwrap();
        assert_eq!(a.status, Status::Running);
        assert_eq!(a.claude_session_id, None);
    }

    fn stop() -> HookEvent {
        HookEvent::Stopped {
            last_message: Some("Both launched. Waiting.".into()),
        }
    }

    fn start_sub(f: &Fixture, sink: &mut RecSink) {
        handle_msg(
            &f.state,
            msg_sub(&f.agent, HookEvent::SubagentStarted),
            sink,
        );
    }

    #[test]
    fn lead_stop_with_running_subagent_goes_idle_without_banner() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        start_sub(&f, &mut sink);
        handle_msg(&f.state, msg(&f.agent, stop()), &mut sink);
        assert_eq!(lead_status(&f), Status::Idle);
        assert!(
            f.banners.lock().unwrap().is_empty(),
            "no Finished banner while a subagent runs"
        );
    }

    #[test]
    fn one_finished_banner_when_the_last_subagent_is_done() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        start_sub(&f, &mut sink);
        handle_msg(&f.state, msg(&f.agent, stop()), &mut sink);
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        handle_msg(
            &f.state,
            msg_sub(
                &f.agent,
                HookEvent::SubagentStopped {
                    last_message: None,
                    transcript_path: None,
                },
            ),
            &mut sink,
        );
        handle_msg(&f.state, msg(&f.agent, stop()), &mut sink);
        assert_eq!(lead_status(&f), Status::Done);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
    }

    #[test]
    fn only_the_leads_own_hooks_count_as_heard() {
        let f = fixture();
        let mut sink = RecSink::default();
        let heard = || f.state.lead_heard.lock().unwrap().contains_key(&f.agent);
        start_sub(&f, &mut sink);
        assert!(!heard(), "a subagent's hook");
        with_teammates(&f, vec![tm("%1", "alpha", Status::Running)]);
        handle_msg(&f.state, msg_pane(&f.agent, stop(), "%1"), &mut sink);
        assert!(!heard(), "a teammate's hook");
        handle_msg(&f.state, msg_pane(&f.agent, stop(), "%0"), &mut sink);
        assert!(heard());
    }

    #[test]
    fn a_stale_subagent_does_not_hold_the_lead_back() {
        let f = fixture();
        let mut sink = RecSink::default();
        start_sub(&f, &mut sink);
        f.state
            .subagents
            .lock()
            .unwrap()
            .get_mut(&f.agent)
            .unwrap()
            .all[0]
            .last_activity_ms = 0;
        handle_msg(&f.state, msg(&f.agent, stop()), &mut sink);
        assert_eq!(lead_status(&f), Status::Done);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
    }

    #[test]
    fn lead_stop_with_a_running_teammate_goes_idle_but_idle_teammates_do_not_hold_it() {
        let f = fixture();
        with_teammates(&f, vec![tm("%1", "alpha", Status::Running)]);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg_pane(&f.agent, stop(), "%0"), &mut sink);
        assert_eq!(lead_status(&f), Status::Idle);
        assert!(f.banners.lock().unwrap().is_empty());
        with_teammates(&f, vec![tm("%1", "alpha", Status::Idle)]);
        handle_msg(&f.state, msg_pane(&f.agent, stop(), "%0"), &mut sink);
        assert_eq!(lead_status(&f), Status::Done);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
    }

    #[test]
    fn needs_you_banners_are_unaffected_by_running_subagents() {
        let f = fixture();
        let mut sink = RecSink::default();
        start_sub(&f, &mut sink);
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert_eq!(lead_status(&f), Status::NeedsYou);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_teammates_own_subagent_events_are_not_the_leads_subagents() {
        let f = fixture();
        set_lead_pane(&f, Some("%0"));
        let mut sink = RecSink::default();
        let m = HookMessage {
            pane: Some("%3".into()),
            ..msg_sub(&f.agent, HookEvent::SubagentStarted)
        };
        handle_msg(&f.state, m, &mut sink);
        assert!(f
            .state
            .subagents
            .lock()
            .unwrap()
            .get(&f.agent)
            .is_none_or(|l| l.all.is_empty()));
        // The same event from the lead's own pane is tracked.
        let m = HookMessage {
            pane: Some("%0".into()),
            ..msg_sub(&f.agent, HookEvent::SubagentStarted)
        };
        handle_msg(&f.state, m, &mut sink);
        assert_eq!(
            f.state
                .subagents
                .lock()
                .unwrap()
                .get(&f.agent)
                .unwrap()
                .all
                .len(),
            1
        );
    }

    #[test]
    fn the_lead_recovers_from_a_subagents_permission_prompt_on_that_subagents_next_event() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        handle_msg(&f.state, msg_sub(&f.agent, perm()), &mut sink);
        assert_eq!(lead_status(&f), Status::NeedsYou);
        // An unrelated subagent's event does not clear it.
        let other = HookMessage {
            sub: Some(hmux_core::hook_event::SubRef {
                id: "other".into(),
                agent_type: "x".into(),
            }),
            ..msg(&f.agent, HookEvent::ToolFinished)
        };
        handle_msg(&f.state, other, &mut sink);
        assert_eq!(lead_status(&f), Status::NeedsYou);
        // The subagent that asked moves on: the owner answered.
        handle_msg(
            &f.state,
            msg_sub(&f.agent, HookEvent::ToolFinished),
            &mut sink,
        );
        assert_eq!(lead_status(&f), Status::Running);
        assert_eq!(sink.0.last().unwrap().1, Status::Running);
    }

    #[test]
    fn a_leads_own_needs_you_is_not_cleared_by_subagent_events() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        handle_msg(
            &f.state,
            msg_sub(&f.agent, HookEvent::ToolFinished),
            &mut sink,
        );
        assert_eq!(lead_status(&f), Status::NeedsYou);
    }

    #[test]
    fn event_log_text_never_carries_a_message_body() {
        let ev = HookEvent::SubagentStopped {
            last_message: Some("SECRET body".into()),
            transcript_path: Some("/p/x.jsonl".into()),
        };
        let s = event_for_log(&ev);
        assert!(!s.contains("SECRET"), "{s}");
        assert!(s.contains("SubagentStopped"));
        let ev = HookEvent::Stopped {
            last_message: Some("SECRET body".into()),
        };
        assert!(!event_for_log(&ev).contains("SECRET"));
        assert!(event_for_log(&HookEvent::ToolStarting {
            tool_name: "Bash".into()
        })
        .contains("Bash"));
    }

    #[test]
    fn a_subagents_permission_prompt_still_needs_you_on_the_lead() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg_sub(&f.agent, perm()), &mut sink);
        assert_eq!(sink.0.last().unwrap().1, Status::NeedsYou);
    }

    #[test]
    fn lead_pane_hooks_still_apply() {
        let f = fixture();
        set_lead_pane(&f, Some("%0"));
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg_pane(
                &f.agent,
                HookEvent::SessionStart {
                    claude_session_id: "lead".into(),
                },
                "%0",
            ),
            &mut sink,
        );
        handle_msg(
            &f.state,
            msg_pane(&f.agent, HookEvent::PromptSubmitted, "%0"),
            &mut sink,
        );
        let store = f.state.store.lock().unwrap();
        let a = store.agent(&AgentId(f.agent.clone())).unwrap();
        assert_eq!(a.status, Status::Running);
        assert_eq!(a.claude_session_id.as_deref(), Some("lead"));
    }

    #[test]
    fn hooks_without_a_pane_or_without_a_known_lead_pane_apply_as_before() {
        let f = fixture();
        let mut sink = RecSink::default();
        // No lead pane known (agent from before this feature): pane ignored.
        handle_msg(
            &f.state,
            msg_pane(&f.agent, HookEvent::PromptSubmitted, "%7"),
            &mut sink,
        );
        assert_eq!(
            f.state
                .store
                .lock()
                .unwrap()
                .agent(&AgentId(f.agent.clone()))
                .unwrap()
                .status,
            Status::Running
        );
        // Lead pane known but an old hook binary sent no pane.
        set_lead_pane(&f, Some("%0"));
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::Stopped { last_message: None }),
            &mut sink,
        );
        assert_ne!(
            f.state
                .store
                .lock()
                .unwrap()
                .agent(&AgentId(f.agent.clone()))
                .unwrap()
                .status,
            Status::Running
        );
    }

    #[test]
    fn session_start_records_claude_session_id() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(
                &f.agent,
                HookEvent::SessionStart {
                    claude_session_id: "s-1".into(),
                },
            ),
            &mut sink,
        );
        let store = f.state.store.lock().unwrap();
        assert_eq!(
            store
                .agent(&AgentId(f.agent.clone()))
                .unwrap()
                .claude_session_id
                .as_deref(),
            Some("s-1")
        );
        drop(store);
        let reloaded = Store::load(&f.state.paths.store).unwrap();
        assert_eq!(
            reloaded
                .agent(&AgentId(f.agent.clone()))
                .unwrap()
                .claude_session_id
                .as_deref(),
            Some("s-1")
        );
    }

    fn session_start(id: &str) -> HookEvent {
        HookEvent::SessionStart {
            claude_session_id: id.into(),
        }
    }

    fn ended() -> HookEvent {
        HookEvent::SessionEnded {
            reason: "prompt_input_exit".into(),
        }
    }

    fn stored(f: &Fixture) -> hmux_core::store::Agent {
        f.state
            .store
            .lock()
            .unwrap()
            .agent(&AgentId(f.agent.clone()))
            .unwrap()
            .clone()
    }

    #[test]
    fn claude_in_a_shell_marks_it_claude_active_and_follows_hooks() {
        let f = fixture_of(AgentKind::Shell);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, session_start("s-1")), &mut sink);
        assert!(stored(&f).claude_active);
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert_eq!(stored(&f).status, Status::NeedsYou);
        assert_eq!(
            sink.0,
            vec![
                (f.agent.clone(), Status::Idle),
                (f.agent.clone(), Status::Running),
                (f.agent.clone(), Status::NeedsYou)
            ]
        );
        assert_eq!(sink.1, vec![true, true, true]);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
        let reloaded = Store::load(&f.state.paths.store).unwrap();
        assert!(
            reloaded
                .agent(&AgentId(f.agent.clone()))
                .unwrap()
                .claude_active
        );
    }

    #[test]
    fn claude_exiting_a_shell_leaves_it_idle_and_trackable() {
        let f = fixture_of(AgentKind::Shell);
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, session_start("s-1")), &mut sink);
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        handle_msg(&f.state, msg(&f.agent, ended()), &mut sink);
        let a = stored(&f);
        assert_eq!(a.status, Status::Idle, "zsh is still alive");
        assert!(!a.claude_active);
        assert_eq!(sink.0.last().unwrap(), &(f.agent.clone(), Status::Idle));
        assert_eq!(sink.1.last(), Some(&false));
        assert!(f.banners.lock().unwrap().is_empty());
        let reloaded = Store::load(&f.state.paths.store).unwrap();
        assert!(
            !reloaded
                .agent(&AgentId(f.agent.clone()))
                .unwrap()
                .claude_active
        );
        // Running claude again in the same terminal is tracked.
        handle_msg(&f.state, msg(&f.agent, session_start("s-2")), &mut sink);
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        let a = stored(&f);
        assert!(a.claude_active);
        assert_eq!(a.status, Status::Running);
        assert_eq!(a.claude_session_id.as_deref(), Some("s-2"));
    }

    #[test]
    fn claude_clear_ends_session_but_keeps_tracking() {
        // Real log: SessionEnded{reason:"clear"} then SessionStart 90 ms later.
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, session_start("s-1")), &mut sink);
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        handle_msg(
            &f.state,
            msg(
                &f.agent,
                HookEvent::SessionEnded {
                    reason: "clear".into(),
                },
            ),
            &mut sink,
        );
        let a = stored(&f);
        assert_eq!(a.status, Status::Idle, "Claude is still alive in the pane");
        assert!(!a.claude_active, "claude-kind agents never set the flag");
        assert_eq!(
            a.claude_session_id.as_deref(),
            Some("s-1"),
            "kept until the next start"
        );
        handle_msg(&f.state, msg(&f.agent, session_start("s-2")), &mut sink);
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
        );
        let a = stored(&f);
        assert_eq!(a.status, Status::Running);
        assert_eq!(a.claude_session_id.as_deref(), Some("s-2"));
        assert!(f.banners.lock().unwrap().is_empty());
    }

    fn set_stopped(f: &Fixture) {
        f.state
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(f.agent.clone()))
            .unwrap()
            .status = Status::Stopped;
    }

    #[test]
    fn stuck_stopped_agent_with_live_session_is_revived() {
        let f = fixture();
        set_stopped(&f);
        let session = stored(&f).session;
        let live = |s: &str| s == session;
        let mut sink = RecSink::default();
        handle_msg_with(
            &f.state,
            msg(&f.agent, session_start("s-9")),
            &mut sink,
            &live,
        );
        assert_eq!(stored(&f).status, Status::Idle);
        assert_eq!(stored(&f).claude_session_id.as_deref(), Some("s-9"));
        handle_msg_with(
            &f.state,
            msg(&f.agent, HookEvent::PromptSubmitted),
            &mut sink,
            &live,
        );
        assert_eq!(stored(&f).status, Status::Running);
        assert_eq!(
            sink.0,
            vec![
                (f.agent.clone(), Status::Idle),
                (f.agent.clone(), Status::Running)
            ]
        );
        let reloaded = Store::load(&f.state.paths.store).unwrap();
        assert_eq!(
            reloaded.agent(&AgentId(f.agent.clone())).unwrap().status,
            Status::Running
        );
    }

    #[test]
    fn revived_by_a_mid_session_event_follows_it() {
        // A Notification that keeps the current status must not leave a
        // revived agent Stopped.
        let f = fixture();
        set_stopped(&f);
        let live = |_: &str| true;
        let mut sink = RecSink::default();
        handle_msg_with(
            &f.state,
            msg(
                &f.agent,
                HookEvent::Notification {
                    kind: hmux_core::hook_event::NotificationKind::IdlePrompt,
                    message: String::new(),
                },
            ),
            &mut sink,
            &live,
        );
        assert_eq!(stored(&f).status, Status::Idle);
        assert_eq!(sink.0, vec![(f.agent.clone(), Status::Idle)]);
    }

    #[test]
    fn idle_prompt_ends_a_running_turn_without_alert() {
        let f = fixture();
        f.state
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(f.agent.clone()))
            .unwrap()
            .status = Status::Running;
        let mut sink = RecSink::default();
        let idle = || HookEvent::Notification {
            kind: hmux_core::hook_event::NotificationKind::IdlePrompt,
            message: String::new(),
        };
        handle_msg_with(&f.state, msg(&f.agent, idle()), &mut sink, &|_: &str| true);
        assert_eq!(stored(&f).status, Status::Idle);
        assert!(f.banners.lock().unwrap().is_empty());
    }

    #[test]
    fn stopped_agent_whose_session_is_gone_stays_stopped() {
        let f = fixture();
        set_stopped(&f);
        let mut sink = RecSink::default();
        handle_msg_with(
            &f.state,
            msg(&f.agent, session_start("s-9")),
            &mut sink,
            &|_: &str| false,
        );
        handle_msg_with(&f.state, msg(&f.agent, perm()), &mut sink, &|_: &str| false);
        assert_eq!(stored(&f).status, Status::Stopped);
        assert!(sink.0.is_empty());
        assert!(f.banners.lock().unwrap().is_empty());
    }

    #[derive(Clone)]
    struct StartHost {
        state: Arc<crate::app_state::AppState>,
        events: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
        poller: Arc<crate::usage_poller::Poller>,
    }

    impl Host for StartHost {
        fn emit(&self, event: &str, payload: serde_json::Value) {
            self.events.lock().unwrap().push((event.into(), payload));
        }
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

    fn start_host(f: Fixture) -> (tempfile::TempDir, StartHost) {
        let tmux_conf = f.state.paths.tmux_conf.clone();
        let tmux = hmux_core::tmux::Tmux::new("hmux-test-unused", tmux_conf).unwrap();
        let core = Arc::new(f.state);
        let host = StartHost {
            poller: Arc::new(crate::usage_poller::Poller::new(core.clone())),
            state: Arc::new(crate::app_state::AppState::new(core, tmux)),
            events: Default::default(),
        };
        (f._dir, host)
    }

    /// The statuses `host` has emitted, waiting up to 5 s for `n` of them.
    fn emitted_statuses(host: &StartHost, n: usize) -> Vec<serde_json::Value> {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let got: Vec<_> = host
                .events
                .lock()
                .unwrap()
                .iter()
                .filter(|(name, _)| name == "agent-status")
                .map(|(_, p)| p["status"].clone())
                .collect();
            if got.len() >= n || std::time::Instant::now() >= end {
                return got;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    fn needs_you_then_done() -> [serde_json::Value; 2] {
        [Status::NeedsYou, Status::Done].map(|s| serde_json::to_value(s).unwrap())
    }

    #[test]
    fn start_handles_spooled_messages_before_queued_ones() {
        let f = fixture();
        let (paths, agent) = (f.state.paths.clone(), f.agent.clone());
        let (_dir, host) = start_host(f);
        let server = HookServer::bind(&paths.socket).unwrap();
        // Older: spooled while hmux was down. Newer: sent once the socket was claimed.
        spool::append(&paths.spool, &msg(&agent, perm())).unwrap();
        let newer = msg(&agent, HookEvent::Stopped { last_message: None });
        hmux_core::ipc::send(&paths.socket, &newer, std::time::Duration::from_secs(1)).unwrap();
        // Hold the drain back, so a server already serving would get in first.
        let spooled = std::fs::File::open(&paths.spool).unwrap();
        spooled.lock().unwrap();
        let starter = host.clone();
        let started = std::thread::spawn(move || start(starter, server));
        std::thread::sleep(std::time::Duration::from_millis(500));
        drop(spooled);
        started.join().unwrap().unwrap();

        assert_eq!(emitted_statuses(&host, 2), needs_you_then_done());
    }

    #[test]
    fn start_picks_up_a_message_spooled_while_it_drained() {
        let f = fixture();
        let (paths, agent) = (f.state.paths.clone(), f.agent.clone());
        let (_dir, host) = start_host(f);
        let server = HookServer::bind(&paths.socket).unwrap();
        spool::append(&paths.spool, &msg(&agent, perm())).unwrap();
        // Holds the first drain after it has taken the spool.
        let spooled = std::fs::File::open(&paths.spool).unwrap();
        spooled.lock().unwrap();
        let starter = host.clone();
        let started = std::thread::spawn(move || start(starter, server));
        std::thread::sleep(std::time::Duration::from_millis(500));
        // A send that timed out: a new spool file, not the one being drained.
        let late = msg(&agent, HookEvent::Stopped { last_message: None });
        spool::append(&paths.spool, &late).unwrap();
        drop(spooled);
        started.join().unwrap().unwrap();
        assert_eq!(emitted_statuses(&host, 2), needs_you_then_done());
    }

    #[test]
    fn spool_drained_on_start_produces_banner() {
        let f = fixture();
        spool::append(
            &f.state.paths.spool,
            &msg(&f.agent, HookEvent::PromptSubmitted),
        )
        .unwrap();
        spool::append(&f.state.paths.spool, &msg(&f.agent, perm())).unwrap();
        let mut sink = RecSink::default();
        drain_spool(&f.state, &mut sink, &|_: &str| false);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
        assert_eq!(
            sink.0,
            vec![
                (f.agent.clone(), Status::Running),
                (f.agent.clone(), Status::NeedsYou)
            ]
        );
        // spool emptied
        assert!(spool::drain(&f.state.paths.spool).unwrap().is_empty());
    }

    #[test]
    fn focusing_done_agent_while_app_hidden_keeps_done() {
        // A pane mounted in a hidden (--background) window reports focus,
        // but the user has not seen the result yet.
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::Stopped { last_message: None }),
            &mut sink,
        );
        f.state.set_focused_agent(Some(f.agent.clone()), &mut sink);
        assert_eq!(sink.0.last().unwrap(), &(f.agent.clone(), Status::Done));
        // Window comes forward: now it counts as viewed.
        f.state.set_app_active(true, &mut sink);
        assert_eq!(sink.0.last().unwrap(), &(f.agent.clone(), Status::Idle));
    }

    #[test]
    fn focusing_done_agent_marks_idle() {
        let f = fixture();
        f.state.view.lock().unwrap().app_active = true;
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            msg(&f.agent, HookEvent::Stopped { last_message: None }),
            &mut sink,
        );
        f.state.set_focused_agent(Some(f.agent.clone()), &mut sink);
        assert_eq!(sink.0.last().unwrap(), &(f.agent.clone(), Status::Idle));
        let reloaded = Store::load(&f.state.paths.store).unwrap();
        assert_eq!(
            reloaded.agent(&AgentId(f.agent.clone())).unwrap().status,
            Status::Idle
        );
    }

    #[derive(Default)]
    struct UsageSink(Vec<UsageDto>, Vec<AgentToastEvent>);
    impl EventSink for UsageSink {
        fn agent_status(&mut self, _: &str, _: Status, _: bool) {}
        fn usage_changed(&mut self, u: &UsageDto) {
            self.0.push(u.clone());
        }
        fn agent_toast(&mut self, event: AgentToastEvent) {
            self.1.push(event);
        }
    }

    fn usage(ms: u64, pct: f64) -> Usage {
        Usage {
            five_hour: Some(hmux_core::usage::UsageWindow {
                poll_only: false,
                pct,
                resets_at: Some(1_764_445_800),
            }),
            seven_day: None,
            observed_ms: ms,
            source: hmux_core::usage::UsageSource::default(),
            no_session: false,
        }
    }

    fn red(ms: u64, pct: f64) -> Usage {
        let mut u = usage(ms, pct);
        u.five_hour.as_mut().unwrap().resets_at = Some(4_000_000_000);
        u
    }

    /// Weekly readings an hour apart, two days into the week, ending at `pct`.
    fn burn_week(f: &Fixture, sink: &mut UsageSink, pct: f64) {
        f.state.start_usage_history();
        let now = now_ms();
        for k in (0..6u64).rev() {
            f.state.run_out_checked_ms.store(0, Ordering::Relaxed);
            let usage = Usage {
                five_hour: None,
                seven_day: Some(hmux_core::usage::UsageWindow {
                    poll_only: false,
                    pct: pct - k as f64,
                    resets_at: Some(now / 1000 + 5 * 86_400),
                }),
                observed_ms: now - k * 3_600_000,
                source: Default::default(),
                no_session: false,
            };
            handle_usage(&f.state, usage, sink);
        }
    }

    #[test]
    fn a_forecast_run_out_notifies_once() {
        let f = fixture();
        let mut sink = UsageSink::default();
        burn_week(&f, &mut sink, 60.0);
        let banners = f.banners.lock().unwrap();
        assert_eq!(banners.len(), 1);
        assert_eq!(banners[0].title, "Claude week running out");
        assert!(banners[0].body.starts_with("Runs out ~"));
        assert_eq!(sink.1.len(), 1);
    }

    #[test]
    fn a_pace_that_lasts_raises_no_run_out() {
        let f = fixture();
        burn_week(&f, &mut UsageSink::default(), 10.0);
        assert!(f.banners.lock().unwrap().is_empty());
    }

    #[test]
    fn run_out_is_checked_once_a_minute() {
        let f = fixture();
        let at = now_ms();
        f.state.run_out_checked_ms.store(at, Ordering::Relaxed);
        handle_usage(&f.state, usage(1, 10.0), &mut UsageSink::default());
        assert_eq!(f.state.run_out_checked_ms.load(Ordering::Relaxed), at);
    }

    #[test]
    fn red_usage_notifies_once_even_after_restart() {
        let f = fixture();
        let mut sink = UsageSink::default();
        handle_usage(&f.state, red(1, 92.0), &mut sink);
        handle_usage(&f.state, red(2, 93.0), &mut sink);
        assert_eq!(f.banners.lock().unwrap().len(), 1);
        assert_eq!(f.banners.lock().unwrap()[0].title, "Claude usage 92%");
        assert_eq!(f.banners.lock().unwrap()[0].agent_id, "");
        assert_eq!(f.banners.lock().unwrap()[0].needs_owner, None);
        assert_eq!(sink.1.len(), 1);
        assert!(!sink.1[0].toast && sink.1[0].agent_id.is_none());

        // Restart: same data dir, fresh state.
        let paths = f.state.paths.clone();
        let fake = FakeNotifier::default();
        let banners = fake.0.clone();
        let state = CoreState::new(Store::load(&paths.store).unwrap(), paths, Box::new(fake));
        handle_usage(&state, red(3, 94.0), &mut sink);
        assert!(banners.lock().unwrap().is_empty());
    }

    #[test]
    fn red_usage_with_banners_off_only_records() {
        let f = fixture();
        f.state.settings.lock().unwrap().banners = false;
        let mut sink = UsageSink::default();
        handle_usage(&f.state, red(1, 92.0), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert_eq!(sink.1.len(), 1);
    }

    #[test]
    fn corrupt_alert_state_still_alerts() {
        let f = fixture();
        std::fs::write(f.state.paths.data_dir.join("usage-alerts.json"), "{nope").unwrap();
        handle_usage(&f.state, red(1, 92.0), &mut UsageSink::default());
        assert_eq!(f.banners.lock().unwrap().len(), 1);
    }

    /// Another account's window can reset before the one already alerted for.
    #[test]
    fn red_usage_of_a_new_account_notifies_again() {
        let f = fixture();
        let mut sink = UsageSink::default();
        handle_usage(&f.state, red(1, 92.0), &mut sink);
        f.state.forget_account(2);
        let mut other = red(3, 95.0);
        other.five_hour.as_mut().unwrap().resets_at = Some(3_900_000_000);
        handle_usage(&f.state, other, &mut sink);
        let titles: Vec<_> = f
            .banners
            .lock()
            .unwrap()
            .iter()
            .map(|b| b.title.clone())
            .collect();
        assert_eq!(titles, ["Claude usage 92%", "Claude usage 95%"]);
    }

    #[test]
    fn red_usage_with_the_meter_off_is_silent() {
        let f = fixture();
        f.state.settings.lock().unwrap().usage_meter = false;
        let mut sink = UsageSink::default();
        handle_usage(&f.state, red(1, 92.0), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty() && sink.1.is_empty());
    }

    #[test]
    fn emitted_usage_keeps_a_window_the_update_omits() {
        let f = fixture();
        let mut sink = UsageSink::default();
        let w = |p| {
            Some(hmux_core::usage::UsageWindow {
                poll_only: false,
                pct: p,
                resets_at: Some(4_000_000_000),
            })
        };
        handle_usage(
            &f.state,
            Usage {
                five_hour: w(8.0),
                seven_day: w(75.0),
                observed_ms: 1,
                source: hmux_core::usage::UsageSource::default(),
                no_session: false,
            },
            &mut sink,
        );
        // e.g. right after /model: the statusline line has no five_hour.
        handle_usage(
            &f.state,
            Usage {
                five_hour: None,
                seven_day: w(76.0),
                observed_ms: 2,
                source: hmux_core::usage::UsageSource::default(),
                no_session: false,
            },
            &mut sink,
        );
        let last = sink.0.last().unwrap();
        assert_eq!(
            last.five_hour.as_ref().map(|x| x.pct),
            Some(8.0),
            "{last:?}"
        );
        assert_eq!(last.seven_day.as_ref().map(|x| x.pct), Some(76.0));
    }

    #[test]
    fn a_removed_session_window_is_emitted_as_none() {
        let f = fixture();
        let mut sink = UsageSink::default();
        let w = |pct| {
            Some(hmux_core::usage::UsageWindow {
                poll_only: false,
                pct,
                resets_at: Some(4_000_000_000),
            })
        };
        let at = |observed_ms, five_hour: Option<hmux_core::usage::UsageWindow>, week| Usage {
            no_session: five_hour.is_none(),
            five_hour,
            seven_day: w(week),
            observed_ms,
            source: hmux_core::usage::UsageSource::ClaudeCode,
        };
        handle_usage(&f.state, at(1, w(8.0), 75.0), &mut sink);
        handle_usage(&f.state, at(2, None, 76.0), &mut sink);
        let last = sink.0.last().unwrap();
        assert!(last.five_hour.is_none(), "{last:?}");
        assert_eq!(last.seven_day.as_ref().map(|x| x.pct), Some(76.0));
    }

    #[test]
    fn usage_applied_persisted_emitted_and_stale_ignored() {
        let f = fixture();
        assert_eq!(f.state.usage(), None);
        let mut sink = UsageSink::default();
        handle_usage(&f.state, usage(100, 26.0), &mut sink);
        assert_eq!(f.state.usage(), Some(usage(100, 26.0)));
        assert_eq!(
            hmux_core::usage::load(&f.state.paths.usage),
            Some(usage(100, 26.0))
        );
        assert_eq!(sink.0.len(), 1);
        let json = serde_json::to_value(&sink.0[0]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "fiveHour": {"pct": 26.0, "resetsAt": 1_764_445_800u64},
                "sevenDay": null,
                "observedMs": 100,
                "source": "statusline"
            })
        );
        // Older (out of order) and equal observations are ignored.
        handle_usage(&f.state, usage(50, 90.0), &mut sink);
        handle_usage(&f.state, usage(100, 91.0), &mut sink);
        assert_eq!(sink.0.len(), 1);
        assert_eq!(f.state.usage(), Some(usage(100, 26.0)));
        handle_usage(&f.state, usage(200, 30.0), &mut sink);
        assert_eq!(sink.0.len(), 2);
        assert_eq!(
            hmux_core::usage::load(&f.state.paths.usage),
            Some(usage(200, 30.0))
        );
    }

    #[test]
    fn usage_loaded_on_startup() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        hmux_core::usage::save(&paths.usage, &usage(7, 12.0)).unwrap();
        let store = Store::load(&paths.store).unwrap();
        let state = CoreState::new(store, paths, Box::new(FakeNotifier::default()));
        assert_eq!(state.usage(), Some(usage(7, 12.0)));
    }

    // --- A `claude` started inside the agent's tab (nested) ---------------

    /// The lead claude is pid 100 (the pane process, under tmux 50).
    const LEAD_PID: u32 = 100;

    fn from_pid(m: HookMessage, pid: u32, ancestors: &[u32]) -> HookMessage {
        HookMessage {
            origin: Some(hmux_core::hook_event::Origin {
                claude_pid: pid,
                ancestors: ancestors.to_vec(),
            }),
            ..m
        }
    }

    fn from_lead(m: HookMessage) -> HookMessage {
        from_pid(m, LEAD_PID, &[50, 1])
    }

    /// A `claude -p` run by the lead's Bash tool: lead → zsh 150 → claude 200.
    fn from_nested(m: HookMessage) -> HookMessage {
        from_pid(m, 200, &[150, LEAD_PID, 50, 1])
    }

    fn session_id(f: &Fixture) -> Option<String> {
        f.state
            .store
            .lock()
            .unwrap()
            .agent(&AgentId(f.agent.clone()))
            .unwrap()
            .claude_session_id
            .clone()
    }

    #[test]
    fn a_nested_claudes_session_start_does_not_replace_the_leads_session_id() {
        let f = fixture();
        set_lead_pane(&f, Some("%0"));
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            from_lead(msg_pane(&f.agent, session_start("s-lead"), "%0")),
            &mut sink,
        );
        handle_msg(
            &f.state,
            from_lead(msg_pane(&f.agent, HookEvent::PromptSubmitted, "%0")),
            &mut sink,
        );
        let events = sink.0.len();
        handle_msg(
            &f.state,
            from_nested(msg_pane(&f.agent, session_start("s-foreign"), "%0")),
            &mut sink,
        );
        assert_eq!(session_id(&f).as_deref(), Some("s-lead"));
        assert_eq!(lead_status(&f), Status::Running);
        assert_eq!(sink.0.len(), events, "no status event from a nested claude");
    }

    #[test]
    fn a_nested_claudes_activity_never_drives_the_lead() {
        let f = fixture();
        set_lead_pane(&f, Some("%0"));
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            from_lead(msg_pane(&f.agent, session_start("s-lead"), "%0")),
            &mut sink,
        );
        handle_msg(
            &f.state,
            from_lead(msg_pane(&f.agent, HookEvent::PromptSubmitted, "%0")),
            &mut sink,
        );
        let events = sink.0.len();
        for e in [
            HookEvent::PromptSubmitted,
            HookEvent::ToolStarting {
                tool_name: "Bash".into(),
            },
            perm(),
            HookEvent::Stopped { last_message: None },
            HookEvent::SessionEnded {
                reason: "other".into(),
            },
        ] {
            handle_msg(
                &f.state,
                from_nested(msg_pane(&f.agent, e, "%0")),
                &mut sink,
            );
        }
        // Its own subagents are not the lead's either.
        let sub = HookMessage {
            pane: Some("%0".into()),
            ..msg_sub(&f.agent, HookEvent::SubagentStarted)
        };
        handle_msg(&f.state, from_nested(sub), &mut sink);
        assert_eq!(lead_status(&f), Status::Running);
        assert_eq!(sink.0.len(), events);
        assert!(f.banners.lock().unwrap().is_empty());
        assert!(f
            .state
            .subagents
            .lock()
            .unwrap()
            .get(&f.agent)
            .is_none_or(|l| l.all.is_empty()));
        // The lead's own events still apply.
        handle_msg(
            &f.state,
            from_lead(msg_pane(
                &f.agent,
                HookEvent::Stopped { last_message: None },
                "%0",
            )),
            &mut sink,
        );
        assert_eq!(lead_status(&f), Status::Done);
    }

    #[test]
    fn the_leads_own_new_session_after_clear_is_recorded() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            from_lead(msg(&f.agent, session_start("s-1"))),
            &mut sink,
        );
        handle_msg(
            &f.state,
            from_lead(msg(&f.agent, session_start("s-2"))),
            &mut sink,
        );
        assert_eq!(session_id(&f).as_deref(), Some("s-2"));
    }

    #[test]
    fn hooks_without_an_origin_are_still_the_leads() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            from_lead(msg(&f.agent, session_start("s-1"))),
            &mut sink,
        );
        // An older hook binary (or spool file) sends no origin.
        handle_msg(
            &f.state,
            msg(&f.agent, session_start("s-legacy")),
            &mut sink,
        );
        assert_eq!(session_id(&f).as_deref(), Some("s-legacy"));
    }

    #[test]
    fn a_new_claude_that_is_not_nested_in_the_lead_becomes_the_lead() {
        // e.g. the agent was restarted, or a Terminal agent's claude exited
        // and the user ran another one.
        let f = fixture_of(AgentKind::Shell);
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            from_pid(msg(&f.agent, session_start("s-1")), 300, &[250, 50, 1]),
            &mut sink,
        );
        handle_msg(
            &f.state,
            from_pid(msg(&f.agent, session_start("s-2")), 400, &[250, 50, 1]),
            &mut sink,
        );
        assert_eq!(session_id(&f).as_deref(), Some("s-2"));
        // And a claude nested in that one is not.
        handle_msg(
            &f.state,
            from_pid(
                msg(&f.agent, session_start("s-3")),
                500,
                &[450, 400, 250, 50, 1],
            ),
            &mut sink,
        );
        assert_eq!(session_id(&f).as_deref(), Some("s-2"));
    }

    #[test]
    fn a_nested_claude_seen_first_gives_way_to_the_lead() {
        // After an app restart the nested claude's hook may arrive first.
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(
            &f.state,
            from_nested(msg(&f.agent, session_start("s-foreign"))),
            &mut sink,
        );
        handle_msg(
            &f.state,
            from_lead(msg(&f.agent, session_start("s-lead"))),
            &mut sink,
        );
        handle_msg(
            &f.state,
            from_nested(msg(&f.agent, session_start("s-foreign"))),
            &mut sink,
        );
        assert_eq!(session_id(&f).as_deref(), Some("s-lead"));
    }
}
