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

    /// Rename an agent (trimmed, 1–40 chars), persist and emit
    /// `agent-updated`. Returns the stored name.
    pub fn rename_agent(
        &self,
        agent_id: &str,
        name: &str,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<String> {
        let name = {
            let mut store = lock(&self.store);
            let name = store.rename_agent(&AgentId(agent_id.to_string()), name)?;
            store.save()?;
            name
        };
        eventlog::log(format!("agent renamed {agent_id} {name:?}"));
        sink.agent_renamed(agent_id, &name);
        Ok(name)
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

    /// Kill the agent's tmux session (if any), mark it Stopped, persist and
    /// emit. An attached pane is not detached first: its tmux client exits
    /// with the session, so the UI gets `pane-exited` and shows the pane as
    /// ended.
    pub fn stop_agent(&self, agent_id: &str, sink: &mut impl EventSink) -> anyhow::Result<()> {
        let id = AgentId(agent_id.to_string());
        let mut store = lock(&self.store);
        let session = store
            .agent(&id)
            .map(|a| a.session.clone())
            .ok_or_else(|| anyhow!("unknown agent {agent_id}"))?;
        self.tmux.kill_session_if_exists(&session)?;
        if let Some(a) = store.agent_mut(&id) {
            eventlog::log(format!(
                "transition {agent_id} {} → {} (stop)",
                status_name(a.status),
                status_name(Status::Stopped)
            ));
            a.status = Status::Stopped;
            a.status_changed_ms = now_ms();
        }
        store.save()?;
        drop(store);
        sink.agent_status(agent_id, Status::Stopped);
        Ok(())
    }

    /// Detach the pane, kill the tmux session (a missing one is fine),
    /// delete the agent from the store, persist and emit `agent-removed`.
    pub fn remove_agent(&self, agent_id: &str, sink: &mut impl EventSink) -> anyhow::Result<()> {
        self.detach(agent_id);
        let id = AgentId(agent_id.to_string());
        let mut store = lock(&self.store);
        let session = store
            .agent(&id)
            .map(|a| a.session.clone())
            .ok_or_else(|| anyhow!("unknown agent {agent_id}"))?;
        self.tmux.kill_session_if_exists(&session)?;
        store.remove_agent(&id);
        store.save()?;
        drop(store);
        {
            let mut v = lock(&self.view);
            if v.focused_agent.as_deref() == Some(agent_id) {
                v.focused_agent = None;
            }
        }
        eventlog::log(format!("agent removed {agent_id} session {session}"));
        sink.agent_removed(agent_id);
        Ok(())
    }

    /// Detach the pane, kill the session if it is still there, and start a
    /// new one in the workspace folder with the same env, running
    /// `command(claude_session_id)`. Status becomes Idle; persisted and
    /// emitted. The store stays locked throughout so the session watch
    /// cannot see the gap between kill and start.
    pub fn restart_agent(
        &self,
        agent_id: &str,
        command: impl FnOnce(Option<&str>) -> Vec<String>,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        self.detach(agent_id);
        let id = AgentId(agent_id.to_string());
        let mut store = lock(&self.store);
        let a = store
            .agent(&id)
            .ok_or_else(|| anyhow!("unknown agent {agent_id}"))?;
        let cwd = store
            .workspace(&a.workspace_id)
            .ok_or_else(|| anyhow!("unknown workspace {}", a.workspace_id))?
            .path
            .clone();
        let spec = SessionSpec {
            name: a.session.clone(),
            cwd,
            env: agent_env(&self.paths, &id),
            command: command(a.claude_session_id.as_deref()),
        };
        self.tmux.kill_session_if_exists(&spec.name)?;
        self.tmux
            .new_session(&spec)
            .context("restarting agent tmux session")?;
        let a = store.agent_mut(&id).expect("checked above");
        eventlog::log(format!(
            "transition {agent_id} {} → {} (restart) cmd {:?}",
            status_name(a.status),
            status_name(Status::Idle),
            spec.command
        ));
        a.status = Status::Idle;
        a.status_changed_ms = now_ms();
        store.save()?;
        drop(store);
        sink.agent_status(agent_id, Status::Idle);
        Ok(())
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

    mod actions {
        use super::*;
        use crate::notify::{Banner, Notifier};
        use std::sync::atomic::AtomicUsize;

        struct NoNotify;
        impl Notifier for NoNotify {
            fn request_permission(&self) {}
            fn notify(&self, _b: Banner) {}
        }

        #[derive(Debug, PartialEq)]
        enum Ev {
            Status(String, Status),
            Removed(String),
            Renamed(String, String),
        }

        #[derive(Default)]
        struct RecSink(Vec<Ev>);
        impl EventSink for RecSink {
            fn agent_status(&mut self, agent_id: &str, status: Status) {
                self.0.push(Ev::Status(agent_id.into(), status));
            }
            fn agent_removed(&mut self, agent_id: &str) {
                self.0.push(Ev::Removed(agent_id.into()));
            }
            fn agent_renamed(&mut self, agent_id: &str, name: &str) {
                self.0.push(Ev::Renamed(agent_id.into(), name.into()));
            }
        }

        /// AppState on a private tmux socket (never the default server or
        /// `agmen`); the server is killed on drop.
        struct Fx {
            state: AppState,
            ws: WorkspaceId,
            _dir: tempfile::TempDir,
        }
        impl Drop for Fx {
            fn drop(&mut self) {
                let _ = self.state.tmux.kill_server();
            }
        }

        fn sleep_cmd(_resume: Option<&str>) -> Vec<String> {
            vec!["sleep".into(), "30".into()]
        }

        fn fx() -> Fx {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = tempfile::tempdir().unwrap();
            let paths = Paths::at(dir.path());
            paths.ensure().unwrap();
            let socket = format!(
                "agmen-test-actions-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            );
            let tmux = Tmux::new(&socket, paths.tmux_conf.clone()).unwrap();
            let mut store = Store::load(&paths.store).unwrap();
            let ws = store.add_workspace("p", dir.path()).unwrap();
            let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
            Fx { state: AppState::new(core, tmux), ws, _dir: dir }
        }

        fn spawn(f: &Fx) -> (AgentId, String) {
            let id = f.state.spawn_agent(&f.ws, None, Some(sleep_cmd(None))).unwrap();
            let session = lock(&f.state.store).agent(&id).unwrap().session.clone();
            (id, session)
        }

        fn reload(f: &Fx) -> Store {
            Store::load(&f.state.paths.store).unwrap()
        }

        #[test]
        fn remove_kills_session_deletes_saves_and_emits() {
            let f = fx();
            let (a, sa) = spawn(&f);
            let (b, sb) = spawn(&f);
            lock(&f.state.view).focused_agent = Some(a.0.clone());
            let mut sink = RecSink::default();
            f.state.remove_agent(&a.0, &mut sink).unwrap();
            assert_eq!(sink.0, vec![Ev::Removed(a.0.clone())]);
            assert!(!f.state.tmux.has_session(&sa).unwrap());
            assert!(f.state.tmux.has_session(&sb).unwrap(), "other agents untouched");
            assert!(reload(&f).agent(&a).is_none());
            assert!(reload(&f).agent(&b).is_some());
            assert_eq!(lock(&f.state.view).focused_agent, None);
        }

        #[test]
        fn remove_ignores_missing_session() {
            let f = fx();
            let (a, sa) = spawn(&f);
            f.state.tmux.kill_session(&sa).unwrap();
            let mut sink = RecSink::default();
            f.state.remove_agent(&a.0, &mut sink).unwrap();
            assert_eq!(sink.0, vec![Ev::Removed(a.0.clone())]);
            assert!(reload(&f).agent(&a).is_none());
        }

        #[test]
        fn remove_unknown_agent_errors_without_emitting() {
            let f = fx();
            let mut sink = RecSink::default();
            assert!(f.state.remove_agent("anope00", &mut sink).is_err());
            assert!(sink.0.is_empty());
        }

        #[test]
        fn rename_trims_saves_and_emits() {
            let f = fx();
            let (a, _) = spawn(&f);
            let mut sink = RecSink::default();
            let name = f.state.rename_agent(&a.0, "  builder ", &mut sink).unwrap();
            assert_eq!(name, "builder");
            assert_eq!(sink.0, vec![Ev::Renamed(a.0.clone(), "builder".into())]);
            assert_eq!(reload(&f).agent(&a).unwrap().name, "builder");
            assert!(f.state.rename_agent(&a.0, " ", &mut sink).is_err());
            assert!(f.state.rename_agent(&a.0, &"x".repeat(41), &mut sink).is_err());
            assert_eq!(sink.0.len(), 1, "invalid names emit nothing");
            assert_eq!(reload(&f).agent(&a).unwrap().name, "builder");
        }

        #[test]
        fn stop_kills_session_marks_stopped_and_emits() {
            let f = fx();
            let (a, sa) = spawn(&f);
            let mut sink = RecSink::default();
            f.state.stop_agent(&a.0, &mut sink).unwrap();
            assert_eq!(sink.0, vec![Ev::Status(a.0.clone(), Status::Stopped)]);
            assert!(!f.state.tmux.has_session(&sa).unwrap());
            assert_eq!(reload(&f).agent(&a).unwrap().status, Status::Stopped);
            // Stopping again (no session) still succeeds and emits.
            f.state.stop_agent(&a.0, &mut sink).unwrap();
            assert_eq!(sink.0.len(), 2);
        }

        #[test]
        fn restart_replaces_session_with_resume_id_and_sets_idle() {
            let f = fx();
            let (a, sa) = spawn(&f);
            {
                let mut store = lock(&f.state.store);
                let ag = store.agent_mut(&a).unwrap();
                ag.claude_session_id = Some("sid-1".into());
                ag.status = Status::NeedsYou;
            }
            let marker = f._dir.path().join("restarted");
            let probe = format!("touch {}; sleep 30", marker.display());
            let mut seen = None;
            let mut sink = RecSink::default();
            f.state
                .restart_agent(
                    &a.0,
                    |r| {
                        seen = r.map(str::to_string);
                        vec!["/bin/sh".into(), "-c".into(), probe]
                    },
                    &mut sink,
                )
                .unwrap();
            assert_eq!(seen.as_deref(), Some("sid-1"));
            assert_eq!(sink.0, vec![Ev::Status(a.0.clone(), Status::Idle)]);
            assert!(f.state.tmux.live_sessions().unwrap().contains(&sa));
            // new-session would have failed on a duplicate name had the old
            // session not been killed; the marker proves the new one runs.
            wait_for(|| marker.exists());
            assert_eq!(reload(&f).agent(&a).unwrap().status, Status::Idle);
        }

        #[test]
        fn restart_starts_stopped_agent_in_workspace_with_env() {
            let f = fx();
            let (a, sa) = spawn(&f);
            let mut sink = RecSink::default();
            f.state.stop_agent(&a.0, &mut sink).unwrap();
            let out = f._dir.path().join("probe");
            let probe = format!("pwd > {0}; echo $AGMEN_AGENT_ID >> {0}; sleep 30", out.display());
            let mut seen = Some("unset".to_string());
            f.state
                .restart_agent(
                    &a.0,
                    |r| {
                        seen = r.map(str::to_string);
                        vec!["/bin/sh".into(), "-c".into(), probe]
                    },
                    &mut sink,
                )
                .unwrap();
            assert_eq!(seen, None, "no Claude session id known yet");
            assert!(f.state.tmux.live_sessions().unwrap().contains(&sa));
            wait_for(|| std::fs::read_to_string(&out).unwrap_or_default().lines().count() >= 2);
            let text = std::fs::read_to_string(&out).unwrap();
            let cwd = std::fs::canonicalize(f._dir.path()).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(std::fs::canonicalize(lines[0]).unwrap(), cwd);
            assert_eq!(lines[1], a.0);
            assert_eq!(reload(&f).agent(&a).unwrap().status, Status::Idle);
        }

        fn wait_for(cond: impl Fn() -> bool) {
            let start = std::time::Instant::now();
            while !cond() {
                assert!(start.elapsed().as_secs() < 3, "timed out");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }

    #[test]
    fn status_names_are_snake_case() {
        assert_eq!(status_name(Status::NeedsYou), "needs_you");
        assert_eq!(status_name(Status::Idle), "idle");
    }
}
