//! AppState: Store, Tmux, PtyRegistry, ViewState.
//!
//! `CoreState` holds everything the hook runtime needs (store, paths, view,
//! notifier) so it can be unit-tested without a Tauri runtime or tmux.
//! `AppState` adds tmux and the PTY registry and derefs to `CoreState`, so
//! `state.store`, `state.view`, `state.notifier`, `state.paths` all work.

use std::collections::HashMap;
use std::ffi::OsString;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use agmen_core::ids::{AgentId, WorkspaceId};
use agmen_core::paths::{login_path, Paths};
use agmen_core::pty::PtySession;
use agmen_core::status::{on_viewed, Status};
use agmen_core::store::{AgentKind, Store};
use agmen_core::tmux::{agent_command, SessionSpec, Tmux};
use anyhow::{anyhow, Context};

use crate::eventlog;
use crate::hooks_runtime::EventSink;
use crate::notify::Notifier;

/// Which pane the user is looking at and whether the app window is focused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewState {
    pub focused_agent: Option<String>,
    pub app_active: bool,
}

/// Lock a mutex, recovering from poisoning (a panicked holder must not take
/// the whole app down).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Status name as serialized for the UI / events.log (`needs_you`, ...).
pub fn status_name(s: Status) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| format!("{s:?}"))
}

/// State shared by commands and the hook runtime.
pub struct CoreState {
    pub store: Mutex<Store>,
    pub paths: Paths,
    pub view: Mutex<ViewState>,
    pub notifier: Box<dyn Notifier>,
}

impl CoreState {
    pub fn new(store: Store, paths: Paths, notifier: Box<dyn Notifier>) -> CoreState {
        CoreState {
            store: Mutex::new(store),
            paths,
            view: Mutex::new(ViewState::default()),
            notifier,
        }
    }

    /// Set (or clear) the focused agent; if the app window is active and
    /// that agent is Done it becomes Idle (viewed), is saved and emitted. A
    /// pane focused in a hidden window is marked viewed later, by
    /// [`CoreState::set_app_active`].
    pub fn set_focused_agent(&self, agent_id: Option<String>, sink: &mut impl EventSink) {
        let active = {
            let mut v = lock(&self.view);
            v.focused_agent = agent_id.clone();
            v.app_active
        };
        eventlog::log(format!("view focused_agent={agent_id:?} app_active={active}"));
        if let (true, Some(id)) = (active, agent_id) {
            self.mark_viewed(&id, sink);
        }
    }

    /// Record whether the main window is focused. Gaining focus while an
    /// agent pane is focused counts as viewing it.
    pub fn set_app_active(&self, active: bool, sink: &mut impl EventSink) {
        let focused = {
            let mut v = lock(&self.view);
            v.app_active = active;
            v.focused_agent.clone()
        };
        eventlog::log(format!("view app_active={active} focused_agent={focused:?}"));
        if let (true, Some(id)) = (active, focused) {
            self.mark_viewed(&id, sink);
        }
    }

    /// Mark agents whose tmux session has no live pane as Stopped, persist,
    /// and emit each change (which also refreshes the tray/dock count).
    /// `live` must have been captured at or after `as_of_ms`; agents whose
    /// status changed after that (e.g. just spawned) are left alone.
    pub fn reconcile_live(&self, live: &[String], as_of_ms: u64, sink: &mut impl EventSink) {
        let mut changed = Vec::new();
        {
            let mut store = lock(&self.store);
            let now = now_ms();
            for a in store.workspaces.iter_mut().flat_map(|w| w.agents.iter_mut()) {
                if a.status == Status::Stopped
                    || a.status_changed_ms > as_of_ms
                    || live.contains(&a.session)
                {
                    continue;
                }
                eventlog::log(format!(
                    "transition {} {} → {} (session gone)",
                    a.id,
                    status_name(a.status),
                    status_name(Status::Stopped)
                ));
                a.status = Status::Stopped;
                a.status_changed_ms = now;
                changed.push(a.id.0.clone());
            }
            if !changed.is_empty() {
                if let Err(e) = store.save() {
                    eventlog::log(format!("store save failed: {e:#}"));
                }
            }
        }
        for id in changed {
            sink.agent_status(&id, Status::Stopped);
        }
    }

    /// Done → Idle for a viewed agent; persists and emits on change.
    fn mark_viewed(&self, agent_id: &str, sink: &mut impl EventSink) {
        let mut store = lock(&self.store);
        let Some(a) = store.agent_mut(&AgentId(agent_id.to_string())) else {
            return;
        };
        let new = on_viewed(a.status);
        if new == a.status {
            return;
        }
        eventlog::log(format!(
            "transition {agent_id} {} → {} (viewed)",
            status_name(a.status),
            status_name(new)
        ));
        a.status = new;
        a.status_changed_ms = now_ms();
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
        drop(store);
        sink.agent_status(agent_id, new);
    }
}

/// An attached pane. `closed` is set before a deliberate close so the
/// reader's `on_exit` does not report the session as ended.
pub struct PaneEntry {
    pub pty: PtySession,
    pub closed: Arc<AtomicBool>,
}

impl PaneEntry {
    /// Kill the attach client only (the tmux session keeps running).
    pub fn close(self) {
        self.closed.store(true, Ordering::SeqCst);
        self.pty.close();
    }
}

pub struct AppState {
    pub core: Arc<CoreState>,
    pub tmux: Tmux,
    pub ptys: Mutex<HashMap<String, PaneEntry>>,
}

impl Deref for AppState {
    type Target = CoreState;
    fn deref(&self) -> &CoreState {
        &self.core
    }
}

impl AppState {
    pub fn new(core: Arc<CoreState>, tmux: Tmux) -> AppState {
        AppState {
            core,
            tmux,
            ptys: Mutex::new(HashMap::new()),
        }
    }

    /// Detach every attached pane (app quit). tmux sessions are untouched.
    pub fn detach_all(&self) {
        let panes: Vec<(String, PaneEntry)> = lock(&self.ptys).drain().collect();
        for (id, p) in panes {
            eventlog::log(format!("detach {id}"));
            p.close();
        }
    }

    /// Close the attach for one agent, if any.
    pub fn detach(&self, agent_id: &str) -> bool {
        let p = lock(&self.ptys).remove(agent_id);
        match p {
            Some(p) => {
                p.close();
                true
            }
            None => false,
        }
    }

    /// Query tmux for live sessions and mark agents without one Stopped.
    pub fn reconcile_sessions(&self, sink: &mut impl EventSink) {
        let as_of = now_ms();
        match self.tmux.live_sessions() {
            Ok(live) => self.core.reconcile_live(&live, as_of, sink),
            Err(e) => eventlog::log(format!("reconcile skipped: {e:#}")),
        }
    }

    /// Add an agent to the store and start its tmux session running
    /// `command` (default: `agent_command($SHELL)`). On tmux failure the
    /// agent is removed again.
    pub fn spawn_agent(
        &self,
        ws: &WorkspaceId,
        name: Option<&str>,
        command: Option<Vec<String>>,
    ) -> anyhow::Result<AgentId> {
        let mut store = lock(&self.store);
        let cwd = store
            .workspace(ws)
            .ok_or_else(|| anyhow!("unknown workspace {ws}"))?
            .path
            .clone();
        let id = store.add_agent(ws, name, AgentKind::Claude)?;
        let session = store.agent(&id).expect("just added").session.clone();
        let spec = SessionSpec {
            name: session.clone(),
            cwd,
            env: agent_env(&self.paths, &id),
            command: command.unwrap_or_else(|| agent_command(&default_shell())),
        };
        if let Err(e) = self.tmux.new_session(&spec) {
            store.remove_agent(&id);
            return Err(e).context("starting agent tmux session");
        }
        store.save()?;
        eventlog::log(format!(
            "agent created {id} session {session} cmd {:?}",
            spec.command
        ));
        Ok(id)
    }
}

/// `$SHELL`, else `/bin/zsh`.
pub fn default_shell() -> String {
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".to_string())
}

/// Env injected into every agent session.
pub fn agent_env(paths: &Paths, id: &AgentId) -> Vec<(String, String)> {
    vec![
        ("AGMEN_AGENT_ID".into(), id.0.clone()),
        (
            "AGMEN_SOCKET".into(),
            paths.socket.to_string_lossy().into_owned(),
        ),
        (
            "AGMEN_SPOOL".into(),
            paths.spool.to_string_lossy().into_owned(),
        ),
        ("PATH".into(), login_path()),
    ]
}

/// Claude Code user settings: `AGMEN_CLAUDE_SETTINGS` if set and non-empty,
/// else `~/.claude/settings.json`.
pub fn settings_path() -> Option<PathBuf> {
    settings_path_from(std::env::var_os("AGMEN_CLAUDE_SETTINGS"), dirs::home_dir())
}

pub fn settings_path_from(over: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    match over.filter(|v| !v.is_empty()) {
        Some(p) => Some(PathBuf::from(p)),
        None => home.map(|h| h.join(".claude").join("settings.json")),
    }
}

/// The bundled hook sidecar next to the running executable.
pub fn sidecar_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join("agmen-hook"))
}

/// Command for the autotest agent: `AGMEN_AUTOTEST_AGENT_CMD` run through
/// the login shell, else the default (real claude).
pub fn autotest_command(cmd: Option<String>) -> Vec<String> {
    match cmd.filter(|c| !c.trim().is_empty()) {
        Some(c) => vec![default_shell(), "-l".into(), "-c".into(), c],
        None => agent_command(&default_shell()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_path_override() {
        let home = Some(PathBuf::from("/Users/x"));
        assert_eq!(
            settings_path_from(Some("/tmp/s.json".into()), home.clone()),
            Some(PathBuf::from("/tmp/s.json"))
        );
        assert_eq!(
            settings_path_from(Some("".into()), home.clone()),
            Some(PathBuf::from("/Users/x/.claude/settings.json"))
        );
        assert_eq!(
            settings_path_from(None, home),
            Some(PathBuf::from("/Users/x/.claude/settings.json"))
        );
    }

    #[test]
    fn autotest_command_override() {
        let c = autotest_command(Some("/x/fake-claude.sh /y/agmen-hook".into()));
        assert_eq!(c[1..], ["-l", "-c", "/x/fake-claude.sh /y/agmen-hook"]);
        let d = autotest_command(None);
        assert_eq!(d.last().unwrap(), "exec claude");
    }

    mod reconcile {
        use super::*;
        use crate::notify::{Banner, Notifier};

        struct NoNotify;
        impl Notifier for NoNotify {
            fn request_permission(&self) {}
            fn notify(&self, _b: Banner) {}
        }

        #[derive(Default)]
        struct RecSink(Vec<(String, Status)>);
        impl EventSink for RecSink {
            fn agent_status(&mut self, agent_id: &str, status: Status) {
                self.0.push((agent_id.to_string(), status));
            }
        }

        fn core(dir: &tempfile::TempDir) -> (CoreState, AgentId, AgentId) {
            let paths = Paths::at(dir.path());
            let mut store = Store::load(&paths.store).unwrap();
            let ws = store.add_workspace("p", dir.path()).unwrap();
            let a = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
            let b = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
            store.agent_mut(&a).unwrap().status = Status::NeedsYou;
            store.agent_mut(&b).unwrap().status = Status::Running;
            (CoreState::new(store, paths, Box::new(NoNotify)), a, b)
        }

        #[test]
        fn dead_session_marked_stopped_saved_and_emitted() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, b) = core(&dir);
            let live = vec![lock(&core.store).agent(&b).unwrap().session.clone()];
            let mut sink = RecSink::default();
            core.reconcile_live(&live, now_ms() + 1, &mut sink);
            assert_eq!(sink.0, vec![(a.0.clone(), Status::Stopped)]);
            let reloaded = Store::load(&core.paths.store).unwrap();
            assert_eq!(reloaded.agent(&a).unwrap().status, Status::Stopped);
            assert_eq!(reloaded.agent(&b).unwrap().status, Status::Running);
            // Idempotent: nothing more to emit.
            let mut sink2 = RecSink::default();
            core.reconcile_live(&live, now_ms() + 1, &mut sink2);
            assert!(sink2.0.is_empty());
        }

        #[test]
        fn agents_changed_after_snapshot_are_left_alone() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _a, _b) = core(&dir);
            let mut sink = RecSink::default();
            // Snapshot taken before the agents were created/changed.
            core.reconcile_live(&[], 0, &mut sink);
            assert!(sink.0.is_empty());
        }
    }

    #[test]
    fn status_names_are_snake_case() {
        assert_eq!(status_name(Status::NeedsYou), "needs_you");
        assert_eq!(status_name(Status::Idle), "idle");
    }
}
