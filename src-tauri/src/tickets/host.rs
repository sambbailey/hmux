//! What the ticket engine needs from the app: tabs, prompts, notifications.
//! Everything that touches git or checks goes straight to `git.rs` /
//! `checks.rs`; only tab and UI work crosses this trait.

use std::path::{Path, PathBuf};

use anyhow::anyhow;
use hmux_core::ids::WorkspaceId;
use hmux_core::status::{alert_surface, AlertSurface, Status, ViewCtx};
use hmux_core::store::{AgentKind, AgentWorktree};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use super::config::BoardConfig;
use super::{Ticket, TicketState};
use crate::acp_runtime::notes::Origin;
use crate::acp_runtime::subagents::StartPicks;
use crate::acp_runtime::{AcpRuntime, AcpTabState};
use crate::app_state::{lock, now_ms, AppState};
use crate::eventlog;
use crate::hooks_runtime::{refresh_app_active, AgentToastEvent, AppSink, EventSink};
use crate::notify::Banner;

pub trait TicketHost: Send + Sync {
    fn project_dir(&self, project: &str) -> Option<PathBuf>;
    fn worktree_root(&self, project: &str) -> PathBuf;
    /// Create an ACP tab in `cwd` and apply the model, effort and permission
    /// mode from `cfg`. Returns the agent (tab) id.
    fn create_ticket_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
    ) -> anyhow::Result<String>;
    fn prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()>;
    /// Delivered at the agent's next idle point.
    fn queue_prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()>;
    fn stop_agent(&self, agent_id: &str);
    fn archive_tab(&self, agent_id: &str);
    fn tab_alive(&self, agent_id: &str) -> bool;
    fn resume(&self, agent_id: &str) -> bool;
    fn notify(&self, project: &str, ticket: &Ticket, state: TicketState);
    fn board_changed(&self, project: &str);
    /// Mark the tab as needing the user (on) or not (off).
    fn set_needs_you(&self, agent_id: &str, on: bool);
    fn now_ms(&self) -> u64;
}

/// The app's implementation: tabs are Claude (ACP) agents in the store, the
/// notifier and Tauri events carry alerts and board refreshes.
pub struct AppTicketHost {
    app: AppHandle,
}

impl AppTicketHost {
    pub fn new(app: AppHandle) -> AppTicketHost {
        AppTicketHost { app }
    }

    fn state(&self) -> tauri::State<'_, AppState> {
        self.app.state::<AppState>()
    }

    fn rt(&self) -> anyhow::Result<AcpRuntime> {
        self.state()
            .acp
            .get()
            .cloned()
            .ok_or_else(|| anyhow!("Claude tabs are not available"))
    }

    /// The newest tab of ticket `id` in `project`, by its `T-<id> ` name.
    fn tab_of_ticket(&self, project: &str, id: u32) -> Option<String> {
        let prefix = format!("T-{id} ");
        let state = self.state();
        let store = lock(&state.store);
        store
            .workspace(&WorkspaceId(project.to_string()))?
            .agents
            .iter()
            .rev()
            .find(|a| a.acp.is_some() && a.name.starts_with(&prefix))
            .map(|a| a.id.0.clone())
    }
}

impl TicketHost for AppTicketHost {
    fn project_dir(&self, project: &str) -> Option<PathBuf> {
        let state = self.state();
        let store = lock(&state.store);
        store
            .workspace(&WorkspaceId(project.to_string()))
            .map(|w| w.path.clone())
    }

    fn worktree_root(&self, _project: &str) -> PathBuf {
        self.state().core.paths.data_dir.join("worktrees")
    }

    /// Creates the tab without starting its adapter: that happens on the first
    /// prompt, which the engine sends only after the run record exists, so the
    /// adapter's `session/new` sees an active run and offers the `tickets` MCP
    /// feature (see `start_run`).
    fn create_ticket_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
    ) -> anyhow::Result<String> {
        let rt = self.rt()?;
        let state = self.state();
        let ws = WorkspaceId(project.to_string());
        let id = state.spawn_agent_full(
            &ws,
            Some(name),
            AgentKind::Acp,
            None,
            Some(cwd.to_path_buf()),
            Some("board".into()),
        )?;
        {
            // The tab works in the ticket's worktree. The empty base and branch
            // make `worktree::release` keep it: the engine owns its removal.
            let mut store = lock(&state.store);
            if let Some(info) = store.agent_mut(&id).and_then(|a| a.acp.as_mut()) {
                info.worktree = Some(AgentWorktree {
                    path: cwd.to_path_buf(),
                    branch: String::new(),
                    base: String::new(),
                    subdir: PathBuf::new(),
                });
            }
            store.save()?;
        }
        rt.set_start_picks(
            &id.0,
            StartPicks {
                mode: Some(cfg.permission_mode.acp_id().to_string()),
                model: cfg.model.clone(),
                effort: cfg.effort.clone(),
            },
        );
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id.0)
    }

    fn prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()> {
        self.rt()?
            .prompt(agent_id, text)
            .map_err(|e| anyhow!("{e}"))
    }

    fn queue_prompt(&self, agent_id: &str, text: &str) -> anyhow::Result<()> {
        // Not from the owner: waits in the end-of-turn queue instead of steering.
        self.rt()?
            .prompt_from(agent_id, text, &[], Origin::Lead)
            .map_err(|e| anyhow!("{e}"))
    }

    fn stop_agent(&self, agent_id: &str) {
        if let Ok(rt) = self.rt() {
            rt.stop(agent_id);
        }
    }

    /// Ends the adapter and removes the tab; its transcript files stay.
    fn archive_tab(&self, agent_id: &str) {
        self.stop_agent(agent_id);
        if let Err(e) = self
            .state()
            .remove_agent(agent_id, &mut AppSink(self.app.clone()))
        {
            eventlog::log(format!("archive tab {agent_id} failed: {e:#}"));
        }
    }

    fn tab_alive(&self, agent_id: &str) -> bool {
        self.rt().is_ok_and(|rt| rt.connected(agent_id))
    }

    fn resume(&self, agent_id: &str) -> bool {
        self.rt().is_ok_and(|rt| rt.resume(agent_id))
    }

    fn notify(&self, project: &str, ticket: &Ticket, state: TicketState) {
        let (title, kind) = match state {
            TicketState::Blocked => (format!("T-{} needs you", ticket.id), "needs-you"),
            TicketState::Review => (format!("T-{} is ready for review", ticket.id), "done"),
            _ => return,
        };
        let Some(agent_id) = self.tab_of_ticket(project, ticket.id) else {
            return;
        };
        let app_state = self.state();
        let (banners, sound) = {
            let s = lock(&app_state.settings);
            (s.banners, s.sound)
        };
        if !banners {
            return;
        }
        refresh_app_active(&self.app, &app_state.core);
        let surface = {
            let v = lock(&app_state.view);
            alert_surface(ViewCtx {
                pane_focused: v.focused_agent.as_deref() == Some(agent_id.as_str()),
                app_active: v.app_active,
            })
        };
        match surface {
            AlertSurface::Banner => app_state.notifier.notify(Banner {
                agent_id,
                title,
                body: ticket.title.clone(),
                sound,
            }),
            AlertSurface::Toast => AppSink(self.app.clone()).agent_toast(AgentToastEvent {
                agent_id,
                title,
                body: ticket.title.clone(),
                kind: kind.to_string(),
                sound,
            }),
            AlertSurface::None => {}
        }
    }

    fn board_changed(&self, project: &str) {
        if let Err(e) = self
            .app
            .emit("board-changed", json!({ "workspaceId": project }))
        {
            eventlog::log(format!("emit board-changed failed: {e}"));
        }
    }

    fn set_needs_you(&self, agent_id: &str, on: bool) {
        let status = match (on, self.rt().map(|rt| rt.state(agent_id))) {
            (true, _) => Status::NeedsYou,
            (false, Ok(AcpTabState::Running)) => Status::Running,
            (false, _) => Status::Idle,
        };
        let state = self.state();
        if let Err(e) = state.core.set_status_direct(
            agent_id,
            status,
            "ticket board",
            &mut AppSink(self.app.clone()),
        ) {
            eventlog::log(format!("needs-you for {agent_id} failed: {e:#}"));
        }
    }

    fn now_ms(&self) -> u64 {
        now_ms()
    }
}
