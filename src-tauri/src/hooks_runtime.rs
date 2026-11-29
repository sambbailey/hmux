//! HookServer + spool drain → status → events/banners.
//!
//! The per-message logic lives in [`handle_msg`], which needs only a
//! [`CoreState`] and an [`EventSink`] so it is testable without Tauri.

use std::sync::Arc;

use hootty_core::hook_event::{HookEvent, HookMessage};
use hootty_core::ids::AgentId;
use hootty_core::ipc::HookServer;
use hootty_core::spool;
use hootty_core::status::{should_banner, transition, Status, ViewCtx};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::app_state::{lock, now_ms, status_name, AppState, CoreState};
use crate::eventlog;
use crate::notify::{banner_for, Banner};

/// Where status changes are published (Tauri events in the app, a recorder
/// in tests).
pub trait EventSink {
    fn agent_status(&mut self, agent_id: &str, status: Status);
    /// The agent was deleted; the UI drops its row.
    fn agent_removed(&mut self, _agent_id: &str) {}
    /// The agent's name changed.
    fn agent_renamed(&mut self, _agent_id: &str, _name: &str) {}
    /// The workspace was deleted (after its agents' `agent_removed`).
    fn workspace_removed(&mut self, _id: &str) {}
    /// Workspaces were added, removed, renamed, reordered or selected; the
    /// UI refetches `get_state`.
    fn workspaces_changed(&mut self) {}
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
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentIdEvent {
    pub agent_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentUpdatedEvent {
    pub agent_id: String,
    pub name: String,
}

/// Emits `agent-status {agentId, status}`, `agent-removed {agentId}`,
/// `agent-updated {agentId, name}`, `workspace-removed {workspaceId}` and
/// `workspaces-changed {}` to the webview.
pub struct AppSink(pub AppHandle);

impl AppSink {
    fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) {
        if let Err(e) = self.0.emit(event, payload) {
            eventlog::log(format!("emit {event} failed: {e}"));
        }
    }
}

impl EventSink for AppSink {
    fn agent_removed(&mut self, agent_id: &str) {
        self.emit(
            "agent-removed",
            AgentIdEvent {
                agent_id: agent_id.to_string(),
            },
        );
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
    }

    fn agent_status(&mut self, agent_id: &str, status: Status) {
        let ev = AgentStatusEvent {
            agent_id: agent_id.to_string(),
            status,
        };
        self.emit("agent-status", ev);
    }
}

/// Apply one hook message: record Claude session id, run the state machine,
/// persist, emit, and post a banner when the transition alerts and the user
/// is not already looking at that agent.
pub fn handle_msg(state: &CoreState, msg: HookMessage, sink: &mut impl EventSink) {
    eventlog::log(format!("hook {} {:?}", msg.agent_id, msg.event));
    let id = AgentId(msg.agent_id.clone());
    let view = {
        let v = lock(&state.view);
        ViewCtx {
            pane_focused: v.focused_agent.as_deref() == Some(msg.agent_id.as_str()),
            app_active: v.app_active,
        }
    };

    eventlog::log(format!(
        "view at hook pane_focused={} app_active={}",
        view.pane_focused, view.app_active
    ));
    let mut store = lock(&state.store);
    let Some(agent) = store.agent_mut(&id) else {
        eventlog::log(format!("hook for unknown agent {} ignored", msg.agent_id));
        return;
    };
    // A Stopped agent's session is gone; late or spooled events from it must
    // not resurrect it as Running/NeedsYou/Done or raise banners.
    if agent.status == Status::Stopped {
        eventlog::log(format!("hook for stopped agent {} ignored", msg.agent_id));
        return;
    }
    if let HookEvent::SessionStart { claude_session_id } = &msg.event {
        agent.claude_session_id = Some(claude_session_id.clone());
    }
    let old = agent.status;
    let (new, alert) = transition(old, &msg.event, view);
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

    sink.agent_status(&msg.agent_id, new);

    if let Some(alert) = alert {
        let (banners, sound) = {
            let s = lock(&state.settings);
            (s.banners, s.sound)
        };
        if !banners {
            eventlog::log(format!("banner suppressed {} (banners off)", msg.agent_id));
        } else if should_banner(view) {
            let (title, body) = banner_for(&ws_name, &agent_name, &alert);
            eventlog::log(format!(
                "banner requested {} \"{title}\" \"{body}\" sound={sound}",
                msg.agent_id
            ));
            state.notifier.notify(Banner {
                agent_id: msg.agent_id.clone(),
                title,
                body,
                sound,
            });
        } else {
            eventlog::log(format!("banner suppressed {} (pane focused)", msg.agent_id));
        }
    }
}

/// Drain the spool (messages queued while the app was down) and process
/// each one like a live message.
pub fn drain_spool(state: &CoreState, sink: &mut impl EventSink) {
    match spool::drain(&state.paths.spool) {
        Ok(msgs) => {
            if !msgs.is_empty() {
                eventlog::log(format!("spool drained {} message(s)", msgs.len()));
            }
            for m in msgs {
                handle_msg(state, m, sink);
            }
        }
        Err(e) => eventlog::log(format!("spool drain failed: {e}")),
    }
}

/// Bind the hook socket, start the server thread, then drain the spool.
/// Binding fails if another Hootty holds the socket.
/// Ask the main window whether it is really frontmost before deciding on a
/// banner. Focus-change events alone are not reliable (none arrives when the
/// window is already key at launch), which let banners through while the
/// user was looking at the agent.
fn refresh_app_active(app: &AppHandle, core: &CoreState) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    let active = w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false);
    let mut v = lock(&core.view);
    if v.app_active != active {
        eventlog::log(format!("view app_active corrected {} → {active}", v.app_active));
        v.app_active = active;
    }
}

pub fn start(app: AppHandle) -> anyhow::Result<()> {
    let core: Arc<CoreState> = app.state::<AppState>().core.clone();
    let server = HookServer::bind(&core.paths.socket)?;
    eventlog::log(format!(
        "hook server listening {}",
        core.paths.socket.display()
    ));
    let server_core = core.clone();
    let server_app = app.clone();
    server.spawn(move |msg| {
        let mut sink = AppSink(server_app.clone());
        refresh_app_active(&server_app, &server_core);
        handle_msg(&server_core, msg, &mut sink);
    });
    drain_spool(&core, &mut AppSink(app));
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use hootty_core::paths::Paths;
    use hootty_core::store::{AgentKind, Store};

    use super::*;
    use crate::notify::Notifier;

    #[derive(Default, Clone)]
    struct FakeNotifier(Arc<Mutex<Vec<Banner>>>);
    impl Notifier for FakeNotifier {
        fn request_permission(&self) {}
        fn notify(&self, b: Banner) {
            self.0.lock().unwrap().push(b);
        }
    }

    #[derive(Default)]
    struct RecSink(Vec<(String, Status)>);
    impl EventSink for RecSink {
        fn agent_status(&mut self, agent_id: &str, status: Status) {
            self.0.push((agent_id.to_string(), status));
        }
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        state: CoreState,
        banners: Arc<Mutex<Vec<Banner>>>,
        agent: String,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("Scran", dir.path()).unwrap().0;
        let a = store
            .add_agent(&ws, Some("agent 2"), AgentKind::Claude)
            .unwrap();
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
        }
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
    fn banner_on_permission_when_unfocused() {
        let f = fixture();
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        let b = f.banners.lock().unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].agent_id, f.agent);
        assert_eq!(b[0].title, "Scran · agent 2");
        assert_eq!(b[0].body, "Needs permission: Bash");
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
        *f.state.settings.lock().unwrap() = hootty_core::settings::Settings {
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
        *f.state.settings.lock().unwrap() = hootty_core::settings::Settings {
            banners: false,
            ..Default::default()
        };
        let mut sink = RecSink::default();
        handle_msg(&f.state, msg(&f.agent, perm()), &mut sink);
        assert!(f.banners.lock().unwrap().is_empty());
        assert_eq!(sink.0, vec![(f.agent.clone(), Status::NeedsYou)]);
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
        handle_msg(&f.state, msg(&f.agent, HookEvent::PromptSubmitted), &mut sink);
        handle_msg(&f.state, msg(&f.agent, HookEvent::Stopped { last_message: Some("m1".into()) }), &mut sink);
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
        drain_spool(&f.state, &mut sink);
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
}
