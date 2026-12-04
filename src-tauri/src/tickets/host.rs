//! What the ticket engine needs from the app: tabs, prompts, notifications.
//! Everything that touches git or checks goes straight to `git.rs` /
//! `checks.rs`; only tab and UI work crosses this trait.

use std::path::{Path, PathBuf};

use anyhow::anyhow;
use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::status::{alert_surface, AlertSurface, Status, ViewCtx};
use hmux_core::store::{AgentKind, AgentWorktree};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use super::config::BoardConfig;
use super::confirm::ConfirmRequest;
use super::{Ticket, TicketState};
use crate::acp_runtime::subagents::StartPicks;
use crate::acp_runtime::{AcpRuntime, AcpTabState};
use crate::app_state::{lock, now_ms, AppState};
use crate::eventlog;
use crate::hooks_runtime::{refresh_app_active, AgentToastEvent, AppSink, EventSink};
use crate::notify::{Banner, TicketRef};

pub trait TicketHost: Send + Sync {
    fn project_dir(&self, project: &str) -> Option<PathBuf>;
    fn worktree_root(&self, project: &str) -> PathBuf;
    /// Where tickets' screenshots are stored (see `screenshots`).
    fn screenshots_root(&self) -> PathBuf;
    /// Create an ACP tab in `cwd` and apply the model, effort and permission
    /// mode from `cfg`. Returns the agent (tab) id.
    fn create_ticket_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
    ) -> anyhow::Result<String>;
    /// Create the read-only reviewer's ACP tab in `cwd` (the ticket's
    /// worktree), on `cfg.reviewer_model` and `cfg.reviewer_effort`. Returns
    /// the agent (tab) id.
    /// `parent` is the ticket agent's tab the reviewer is attached to.
    fn create_reviewer_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
        parent: &str,
    ) -> anyhow::Result<String>;
    /// Send `text` with `files` (absolute paths; images go inline) attached.
    fn prompt(&self, agent_id: &str, text: &str, files: &[String]) -> anyhow::Result<()>;
    /// True while the agent is mid-turn (running, or waiting on a permission
    /// or question), so a prompt would only steer or queue.
    fn agent_busy(&self, agent_id: &str) -> bool;
    fn stop_agent(&self, agent_id: &str);
    /// Switch the agent's model (advisor escalation).
    fn set_model(&self, agent_id: &str, model: &str) -> anyhow::Result<()>;
    fn archive_tab(&self, agent_id: &str);
    fn tab_alive(&self, agent_id: &str) -> bool;
    fn resume(&self, agent_id: &str) -> bool;
    /// Alert the owner that `ticket` reached `state`; `agent_id` is its tab.
    fn notify(&self, project: &str, ticket: &Ticket, agent_id: Option<&str>, state: TicketState);
    /// Alert the owner about `agent_id`'s tab: a banner or a toast as
    /// Settings and the view allow, always recorded in the notification
    /// center. `ticket` makes a click open that ticket instead of the tab.
    fn alert(
        &self,
        agent_id: &str,
        title: String,
        body: String,
        kind: &str,
        ticket: Option<TicketRef>,
    );
    /// The pending chat confirms changed; `pending` is the full list.
    fn confirms_changed(&self, pending: &[ConfirmRequest]);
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
}

impl AppTicketHost {
    fn create_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        picks: StartPicks,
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
        rt.set_start_picks(&id.0, picks);
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id.0)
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

    fn screenshots_root(&self) -> PathBuf {
        self.state().core.paths.data_dir.join("ticket-screenshots")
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
        self.create_tab(
            project,
            name,
            cwd,
            StartPicks {
                mode: Some(cfg.permission_mode.acp_id().to_string()),
                model: cfg.agent_model(),
                effort: cfg.effort.clone(),
            },
        )
    }

    /// The reviewer runs in `cfg.reviewer_permission_mode` (default: asks
    /// before anything outside its allowed read commands); edits are denied
    /// outright in every mode (see `reviewer_meta`).
    fn create_reviewer_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
        parent: &str,
    ) -> anyhow::Result<String> {
        let id = self.create_tab(
            project,
            name,
            cwd,
            StartPicks {
                mode: Some(cfg.reviewer_permission_mode.acp_id().to_string()),
                model: cfg.reviewer_model.clone(),
                effort: cfg.reviewer_effort.clone(),
            },
        )?;
        {
            let state = self.state();
            let mut store = lock(&state.store);
            if let Some(info) = store
                .agent_mut(&AgentId(id.clone()))
                .and_then(|a| a.acp.as_mut())
            {
                info.review_of = Some(parent.to_string());
            }
            store.save()?;
        }
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id)
    }

    fn prompt(&self, agent_id: &str, text: &str, files: &[String]) -> anyhow::Result<()> {
        self.rt()?
            .prompt_with_files(agent_id, text, files)
            .map_err(|e| anyhow!("{e}"))
    }

    fn agent_busy(&self, agent_id: &str) -> bool {
        self.rt().is_ok_and(|rt| {
            matches!(
                rt.state(agent_id),
                AcpTabState::Running
                    | AcpTabState::Permission { .. }
                    | AcpTabState::Question { .. }
            )
        })
    }

    fn set_model(&self, agent_id: &str, model: &str) -> anyhow::Result<()> {
        self.rt()?
            .set_model(agent_id, model)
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

    fn notify(&self, project: &str, ticket: &Ticket, agent_id: Option<&str>, state: TicketState) {
        let name = lock(&self.state().store)
            .workspace(&WorkspaceId(project.to_string()))
            .map(|w| w.name.clone());
        let Some((title, kind, tref)) = ticket_alert(project, name.as_deref(), ticket, state)
        else {
            return;
        };
        let Some(agent_id) = agent_id else {
            // No agent run (e.g. blocked before one started): no banner or
            // toast, but it still lands in the notification center.
            AppSink(self.app.clone()).agent_toast(AgentToastEvent {
                agent_id: None,
                title,
                body: ticket.title.clone(),
                kind: kind.to_string(),
                sound: false,
                toast: false,
                ticket: Some(tref),
            });
            return;
        };
        self.alert(agent_id, title, ticket.title.clone(), kind, Some(tref));
    }

    fn alert(
        &self,
        agent_id: &str,
        title: String,
        body: String,
        kind: &str,
        ticket: Option<TicketRef>,
    ) {
        let app_state = self.state();
        let (banners, sound) = {
            let s = lock(&app_state.settings);
            (s.banners, s.sound)
        };
        let event = |sound: bool, toast: bool| AgentToastEvent {
            agent_id: Some(agent_id.to_string()),
            title: title.clone(),
            body: body.clone(),
            kind: kind.to_string(),
            sound,
            toast,
            ticket: ticket.clone(),
        };
        let mut sink = AppSink(self.app.clone());
        if !banners {
            // Still recorded in the notification center.
            sink.agent_toast(event(false, false));
            return;
        }
        refresh_app_active(&self.app, &app_state.core);
        let surface = {
            let v = lock(&app_state.view);
            alert_surface(ViewCtx {
                pane_focused: v.pane_focused(agent_id),
                app_active: v.app_active,
            })
        };
        match surface {
            AlertSurface::Banner => {
                app_state.notifier.notify(Banner {
                    agent_id: agent_id.to_string(),
                    title: title.clone(),
                    body: body.clone(),
                    sound,
                    ticket: ticket.clone(),
                });
                sink.agent_toast(event(false, false));
            }
            AlertSurface::Toast => sink.agent_toast(event(sound, true)),
            AlertSurface::None => {}
        }
    }

    fn confirms_changed(&self, pending: &[ConfirmRequest]) {
        let confirms: Vec<_> = pending.iter().map(super::commands::confirm_dto).collect();
        if let Err(e) = self
            .app
            .emit("board-confirms", json!({ "confirms": confirms }))
        {
            eventlog::log(format!("emit board-confirms failed: {e}"));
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
        let state = self.state();
        // A terminal Claude tab asks from inside a tool call: its turn goes on.
        let terminal = lock(&state.store)
            .agent(&AgentId(agent_id.to_string()))
            .is_some_and(|a| a.kind == AgentKind::Claude);
        let status = match (on, terminal, self.rt().map(|rt| rt.state(agent_id))) {
            (true, _, _) => Status::NeedsYou,
            (false, true, _) | (false, _, Ok(AcpTabState::Running)) => Status::Running,
            (false, _, _) => Status::Idle,
        };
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

/// The title and kind of the owner's alert when `ticket` reaches `state`, and
/// the ref a click opens. The title leads with the workspace name when known.
/// None: that state does not alert.
pub(super) fn ticket_alert(
    project: &str,
    workspace_name: Option<&str>,
    ticket: &Ticket,
    state: TicketState,
) -> Option<(String, &'static str, TicketRef)> {
    let (title, kind) = match state {
        TicketState::Blocked => (format!("T-{} needs you", ticket.id), "needs-you"),
        TicketState::Review => (format!("T-{} is ready for review", ticket.id), "done"),
        _ => return None,
    };
    let title = match workspace_name {
        Some(n) if !n.is_empty() => format!("{n} · {title}"),
        _ => title,
    };
    let tref = TicketRef {
        workspace_id: project.to_string(),
        ticket_id: ticket.id,
    };
    Some((title, kind, tref))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::TicketRef;
    use crate::tickets::CreatedBy;

    fn ticket(id: u32) -> Ticket {
        Ticket {
            id,
            project_id: "w1".into(),
            title: "Fix it".into(),
            description: String::new(),
            acceptance: String::new(),
            state: TicketState::Blocked,
            sub_status: None,
            position: 0,
            blocked_reason: None,
            created_by: CreatedBy::User,
            proposed: false,
            progress: None,
            behind_base: false,
            created_ms: 0,
            updated_ms: 0,
            screenshots: vec![],
            starts_after: None,
            base_conflicts: vec![],
            rebase_status: None,
            rebase_at: None,
        }
    }

    #[test]
    fn ticket_alert_titles() {
        let r = TicketRef {
            workspace_id: "w1".into(),
            ticket_id: 4,
        };
        assert_eq!(
            ticket_alert("w1", None, &ticket(4), TicketState::Blocked),
            Some(("T-4 needs you".to_string(), "needs-you", r.clone()))
        );
        assert_eq!(
            ticket_alert("w1", Some("agmen"), &ticket(4), TicketState::Blocked),
            Some(("agmen · T-4 needs you".to_string(), "needs-you", r.clone()))
        );
        assert_eq!(
            ticket_alert("w1", Some("agmen"), &ticket(4), TicketState::Review),
            Some(("agmen · T-4 is ready for review".to_string(), "done", r))
        );
        assert_eq!(
            ticket_alert("w1", Some("agmen"), &ticket(4), TicketState::InProgress),
            None
        );
    }
}
