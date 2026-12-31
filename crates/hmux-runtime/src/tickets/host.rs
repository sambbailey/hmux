//! What the ticket engine needs from the app: tabs, prompts, notifications.
//! Everything that touches git or checks goes straight to `git.rs` /
//! `checks.rs`; only tab and UI work crosses this trait.

use std::path::{Path, PathBuf};

use crate::host::Host;
use crate::link::board::Fail;
use anyhow::anyhow;
use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::status::{alert_surface, AlertSurface, Status, ViewCtx};
use hmux_core::store::{AgentKind, AgentWorktree};
use jiff::tz::TimeZone;
use serde_json::json;

use super::config::BoardConfig;
use super::confirm::ConfirmRequest;
use super::{Ticket, TicketState};
use crate::acp_runtime::subagents::StartPicks;
use crate::acp_runtime::{AcpError, AcpRuntime, AcpTabState};
use crate::app_state::{lock, now_ms, AppState};
use crate::eventlog;
use crate::hooks_runtime::{refresh_app_active, AgentToastEvent, AppSink, EventSink};
use crate::notify::{About, Banner, TicketRef};
use crate::stop_all::Stopped;

/// A chat tab that edited files a merge clashes with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditSession {
    pub agent_id: String,
    pub name: String,
    /// A Local chat: nothing of it goes to the merger.
    pub private: bool,
    pub last_ms: u64,
}

pub trait TicketHost: Send + Sync {
    /// The project's folder; `None` when it is gone or the owner has not
    /// trusted it: every caller goes on to run git there.
    fn project_dir(&self, project: &str) -> Option<PathBuf>;
    fn worktree_root(&self, project: &str) -> PathBuf;
    /// Where tickets' screenshots are stored (see `screenshots`).
    fn screenshots_root(&self) -> PathBuf;
    /// Where planners' UI mocks are stored (see `plan::mock_path`).
    fn mocks_root(&self) -> PathBuf;
    /// Proof's browser, scripts and run folders (see `proof_browser`).
    fn proofs_root(&self) -> PathBuf;
    /// The lock one proof at a time holds on this machine.
    fn proof_lock(&self) -> PathBuf {
        super::proof_agent::default_lock()
    }
    /// How long a Proof agent may work, not counting builds and replays.
    fn proof_limit(&self) -> std::time::Duration {
        super::proof_agent::PROOF_LIMIT
    }
    /// What Proof needs on this machine, or why it can't run.
    fn proof_preflight(&self, cfg: &BoardConfig) -> Result<(), String> {
        super::proof_browser::preflight(&self.proofs_root(), cfg)
    }
    /// What runs Proof's scripts.
    fn proof_runner(&self) -> Result<Box<dyn super::proof_replay::Runner>, String> {
        let runner = super::proof_replay::NodeRunner::at(&self.proofs_root())?;
        Ok(Box::new(runner))
    }
    /// Create the Proof agent's tab in the ticket's worktree `cwd`, on
    /// `cfg.proof_model` and `cfg.proof_effort`; `parent` is the ticket agent's tab.
    fn create_proof_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
        parent: &str,
    ) -> anyhow::Result<String>;
    /// Create an ACP tab in `cwd` and apply the model, effort and permission
    /// mode from `cfg`. `label` is the ticket it works on (`ticket_of`).
    /// Returns the agent (tab) id.
    fn create_ticket_tab(
        &self,
        project: &str,
        name: &str,
        label: &str,
        cwd: &Path,
        cfg: &BoardConfig,
    ) -> anyhow::Result<String>;
    /// After a restart, give the ticket agent's tab back the mode, model and
    /// effort of its run. Starts nothing.
    fn restore_picks(&self, agent_id: &str, cfg: &BoardConfig);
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
    /// Create the merger's tab in `cwd`, on `cfg.merger_model` and
    /// `cfg.merger_effort`; `parent` is the ticket agent's tab.
    fn create_merger_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        cfg: &BoardConfig,
        parent: &str,
    ) -> anyhow::Result<String>;
    /// The chat tabs of `project` that edited any of `paths`.
    fn sessions_that_edited(&self, project: &str, paths: &[String]) -> Vec<EditSession>;
    /// The tab's conversation as text, or `None` when it has none or is private.
    fn chat_copy(&self, agent_id: &str) -> Option<String>;
    /// Tell the tab something with its next message, starting no turn.
    fn note_agent(&self, agent_id: &str, text: &str);
    /// Let `asker` message each of `targets` with `ask_agent`, as if the owner
    /// had mentioned them.
    fn allow_asks(&self, asker: &str, targets: &[String]);
    /// Create a Backlog ticket's planning chat: a read-only ACP tab in the
    /// project folder, kept out of the tab strip (`plan_of`), on `picks`
    /// (the planner model and effort). Returns its id.
    fn create_planner_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        ticket_label: &str,
        picks: StartPicks,
    ) -> anyhow::Result<String>;
    /// A plan checker's tab: read-only, in the project folder, out of the tab
    /// strip, attached to the planner `parent`.
    fn create_plan_checker_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        model: &str,
        parent: &str,
    ) -> anyhow::Result<String>;
    /// The planning chat's conversation, oldest first: `(true, owner text)` or
    /// `(false, Claude's text)`. Tool calls, thinking and the opening brief are left out.
    fn chat_lines(&self, agent_id: &str) -> Vec<(bool, String)>;
    /// Where the chat is now: the position of its newest item.
    fn chat_mark(&self, _agent_id: &str) -> Option<String> {
        None
    }
    /// Send `text` with `files` (absolute paths; images go inline) attached.
    fn prompt(&self, agent_id: &str, text: &str, files: &[String]) -> anyhow::Result<()>;
    /// The machine this project is linked to, by name.
    fn linked_machine(&self, _project: &str) -> Option<String> {
        None
    }
    /// The linked machine's name, when new tickets are to run there.
    fn new_tickets_on(&self, _project: &str) -> Option<String> {
        None
    }
    /// True if `name` is what this machine is called.
    fn is_this_machine(&self, _name: &str) -> bool {
        false
    }
    /// Run a board tool on the linked `machine`.
    fn linked_board(
        &self,
        _project: &str,
        _machine: &str,
        _tool: &str,
        _args: &serde_json::Value,
    ) -> Result<String, Fail> {
        Err(Fail::Unlinked(
            "This workspace is not linked to another machine.".into(),
        ))
    }
    /// True while the agent is mid-turn (running, or waiting on a permission
    /// or question), so a prompt would only steer or queue.
    fn agent_busy(&self, agent_id: &str) -> bool;
    /// Refused when the owner's message could not be sent to the tab now.
    fn may_tell(&self, agent_id: &str) -> anyhow::Result<()>;
    /// Send the owner's own message, as typed in the chat: it starts the tab
    /// and lifts a stop's hold on it.
    fn tell(&self, agent_id: &str, text: &str) -> anyhow::Result<()>;
    /// An owner's message the tab has not taken in yet.
    fn message_waits(&self, agent_id: &str) -> bool;
    fn stop_agent(&self, agent_id: &str);
    /// Switch the agent's model (advisor escalation).
    fn set_model(&self, agent_id: &str, model: &str) -> anyhow::Result<()>;
    fn archive_tab(&self, agent_id: &str);
    fn tab_alive(&self, agent_id: &str) -> bool;
    fn resume(&self, agent_id: &str) -> bool;
    /// A restart cut off work the agent has not been told about.
    fn has_lost(&self, _agent_id: &str) -> bool {
        false
    }
    /// What to tell the agent it lost, once.
    fn take_lost(&self, _agent_id: &str) -> Option<String> {
        None
    }
    /// Unix seconds when the plan's usage limit lifts, while it is hit.
    fn limited_until(&self) -> Option<u64> {
        None
    }
    /// The agents' tmux server died and they are being brought back.
    fn recovering(&self) -> bool {
        false
    }
    /// Bytes free on the volume of `path` (see `disk_guard`).
    fn free_bytes(&self, path: &Path) -> Option<u64> {
        hmux_core::disk::free_bytes(path)
    }
    /// The disk limits: stop and go levels.
    fn disk_limits(&self) -> hmux_core::disk::Limits {
        hmux_core::disk::limits()
    }
    /// Alert the owner about the whole board, not one tab: a banner and a
    /// notification center entry.
    fn alert_owner(&self, title: String, body: String);
    /// Everything was stopped: nothing starts (see `stop_all`).
    fn quiet(&self) -> bool {
        false
    }
    /// When everything was stopped, while the project's tickets from before that
    /// wait for the owner.
    fn holds_project(&self, _project: &str) -> Option<u64> {
        None
    }
    /// The agent was stopped with all others and waits for the owner.
    fn holds_agent(&self, _agent_id: &str) -> bool {
        false
    }
    /// The owner starts or resumes a ticket of the project.
    fn release_project(&self, _project: &str) {}
    /// Before a top-level ticket's worktree is cut: ask a linked Mac that is
    /// connected for its latest work, waiting a few seconds at most.
    fn fresh_base(&self, _project: &str) {}
    /// Alert the owner that `ticket` reached `state`; `agent_id` is its tab.
    fn notify(&self, project: &str, ticket: &Ticket, agent_id: Option<&str>, state: TicketState);
    /// Alert the owner that `ticket`'s merge is waiting; `why` names the files.
    fn notify_waiting(&self, project: &str, ticket: &Ticket, agent_id: Option<&str>, why: &str) {
        if let Some(agent_id) = agent_id {
            let title = format!("{} is waiting to merge", ticket.label());
            let tref = TicketRef {
                workspace_id: project.to_string(),
                ticket_id: ticket.id,
            };
            self.alert(agent_id, title, why.to_string(), "needs-you", Some(tref));
        }
    }
    /// Alert the owner that planning `ticket` needs them; `agent_id` is its
    /// planner.
    fn notify_planning(
        &self,
        project: &str,
        ticket: &Ticket,
        agent_id: Option<&str>,
        title: String,
        body: String,
    );
    /// Refuse `agent_id`'s open permission prompt, telling it `why`. False when
    /// none was open.
    fn deny_permission(&self, _agent_id: &str, _why: &str) -> bool {
        false
    }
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
    /// Something shown on agents' tabs changed beside their status.
    fn agents_changed(&self) {}
    /// Mark the tab as needing the user (on) or not (off).
    fn set_needs_you(&self, agent_id: &str, on: bool);
    fn now_ms(&self) -> u64;
    /// The zone schedules' times of day are read in.
    fn time_zone(&self) -> TimeZone {
        TimeZone::system()
    }
}

/// The app's implementation: tabs are Claude (ACP) agents in the store, the
/// notifier and Tauri events carry alerts and board refreshes.
pub struct AppTicketHost<H: Host> {
    app: H,
}

impl<H: Host> AppTicketHost<H> {
    pub fn new(app: H) -> AppTicketHost<H> {
        AppTicketHost { app }
    }

    fn state(&self) -> &AppState {
        self.app.state()
    }

    fn rt(&self) -> anyhow::Result<AcpRuntime> {
        self.state()
            .acp
            .get()
            .cloned()
            .ok_or_else(|| anyhow!("Claude tabs are not available"))
    }
}

impl<H: Host> AppTicketHost<H> {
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
            None,
            vec![],
        )?;
        let saved = {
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
            store.save()
        };
        self.or_remove(&id.0, saved)?;
        rt.set_start_picks(&id.0, picks);
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id.0)
    }

    /// `r`, removing the new tab `id` again when it is an error: a tab
    /// half made must not be left behind.
    fn or_remove<T>(&self, id: &str, r: anyhow::Result<T>) -> anyhow::Result<T> {
        if let Err(e) = &r {
            eventlog::log(format!("new tab {id} removed again: {e:#}"));
            self.archive_tab(id);
        }
        r
    }

    /// Records which ticket each tab works on (`(tab id, label)`). Tabs that
    /// are gone are skipped.
    pub fn mark_ticket_tabs(&self, tabs: &[(String, String)]) -> anyhow::Result<()> {
        let mut changed = false;
        {
            let state = self.state();
            let mut store = lock(&state.store);
            for (id, label) in tabs {
                let info = store
                    .agent_mut(&AgentId(id.clone()))
                    .and_then(|a| a.acp.as_mut());
                if let Some(info) = info.filter(|i| i.ticket_of.as_ref() != Some(label)) {
                    info.ticket_of = Some(label.clone());
                    changed = true;
                }
            }
            if changed {
                store.save()?;
            }
        }
        if changed {
            AppSink(self.app.clone()).workspaces_changed();
        }
        Ok(())
    }
}

/// What a ticket agent's tab starts its sessions with.
fn ticket_picks(cfg: &BoardConfig) -> StartPicks {
    StartPicks {
        mode: Some(cfg.permission_mode.acp_id().to_string()),
        model: cfg.agent_model(),
        effort: cfg.effort.clone(),
    }
}

impl<H: Host> TicketHost for AppTicketHost<H> {
    fn chat_mark(&self, agent_id: &str) -> Option<String> {
        let rt = self.rt().ok()?;
        let newest = rt.blocks(agent_id, 0).len().checked_sub(1)?;
        Some(newest.to_string())
    }

    fn fresh_base(&self, project: &str) {
        crate::link::remote_side::ask_mac(&self.app, project, &now_ms);
    }

    fn project_dir(&self, project: &str) -> Option<PathBuf> {
        let state = self.state();
        let store = lock(&state.store);
        store
            .workspace(&WorkspaceId(project.to_string()))
            .filter(|w| hmux_core::trust::workspace_trusted(w))
            .map(|w| w.path.clone())
    }

    fn worktree_root(&self, _project: &str) -> PathBuf {
        self.state().core.paths.data_dir.join("worktrees")
    }

    fn screenshots_root(&self) -> PathBuf {
        self.state().core.paths.data_dir.join("ticket-screenshots")
    }

    fn mocks_root(&self) -> PathBuf {
        self.state().core.paths.data_dir.join("ticket-mocks")
    }

    fn proofs_root(&self) -> PathBuf {
        self.state().core.paths.data_dir.join("ticket-proofs")
    }

    /// Creates the tab without starting its adapter: that happens on the first
    /// prompt, which the engine sends only after the run record exists, so the
    /// adapter's `session/new` sees an active run and offers the `tickets` MCP
    /// feature (see `start_run`).
    fn create_ticket_tab(
        &self,
        project: &str,
        name: &str,
        label: &str,
        cwd: &Path,
        cfg: &BoardConfig,
    ) -> anyhow::Result<String> {
        let id = self.create_tab(project, name, cwd, ticket_picks(cfg))?;
        let marked = self.mark_ticket_tabs(&[(id.clone(), label.to_string())]);
        self.or_remove(&id, marked)?;
        Ok(id)
    }

    fn restore_picks(&self, agent_id: &str, cfg: &BoardConfig) {
        if let Ok(rt) = self.rt() {
            rt.restore_start_picks(agent_id, ticket_picks(cfg));
        }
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
        let saved = {
            let state = self.state();
            let mut store = lock(&state.store);
            if let Some(info) = store
                .agent_mut(&AgentId(id.clone()))
                .and_then(|a| a.acp.as_mut())
            {
                info.review_of = Some(parent.to_string());
            }
            store.save()
        };
        self.or_remove(&id, saved)?;
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id)
    }

    fn create_proof_tab(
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
                model: cfg.proof_model.clone(),
                effort: cfg.proof_effort.clone(),
            },
        )?;
        let saved = {
            let state = self.state();
            let mut store = lock(&state.store);
            if let Some(info) = store
                .agent_mut(&AgentId(id.clone()))
                .and_then(|a| a.acp.as_mut())
            {
                info.review_of = Some(parent.to_string());
            }
            store.save()
        };
        self.or_remove(&id, saved)?;
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id)
    }

    fn create_merger_tab(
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
                mode: Some(cfg.permission_mode.acp_id().to_string()),
                model: cfg.merger_model.clone(),
                effort: cfg.merger_effort.clone(),
            },
        )?;
        let saved = {
            let state = self.state();
            let mut store = lock(&state.store);
            if let Some(info) = store
                .agent_mut(&AgentId(id.clone()))
                .and_then(|a| a.acp.as_mut())
            {
                // Attached to the ticket's tab, like its reviewer.
                info.review_of = Some(parent.to_string());
                info.worktree = None;
            }
            store.save()
        };
        self.or_remove(&id, saved)?;
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id)
    }

    fn sessions_that_edited(&self, project: &str, paths: &[String]) -> Vec<EditSession> {
        let Ok(rt) = self.rt() else {
            return Vec::new();
        };
        let Some(dir) = self.project_dir(project) else {
            return Vec::new();
        };
        let chats: Vec<(String, String, bool)> = lock(&self.state().store)
            .workspace(&WorkspaceId(project.to_string()))
            .map(|w| {
                w.agents
                    .iter()
                    .filter_map(|a| {
                        let i = a.acp.as_ref()?;
                        let plain =
                            i.parent_id.is_none() && i.review_of.is_none() && i.plan_of.is_none();
                        plain.then(|| (a.id.0.clone(), a.name.clone(), i.agent == "local"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let files: Vec<_> = paths.iter().map(|p| dir.join(p)).collect();
        let changed = files
            .iter()
            .filter_map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok())
            .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .max()
            .unwrap_or(0);
        chats
            .into_iter()
            .filter(|(id, _, _)| {
                rt.blocks(id, 0).iter().any(|b| {
                    b.diff
                        .as_ref()
                        .is_some_and(|d| files.iter().any(|f| Path::new(&d.path) == f))
                })
            })
            .map(|(agent_id, name, private)| EditSession {
                agent_id,
                name,
                private,
                last_ms: changed,
            })
            .collect()
    }

    fn chat_copy(&self, agent_id: &str) -> Option<String> {
        let (name, workspace) = {
            let store = lock(&self.state().store);
            let a = store.agent(&AgentId(agent_id.to_string()))?;
            if a.acp.as_ref().is_some_and(|i| i.agent == "local") {
                return None;
            }
            let w = store.workspace(&a.workspace_id);
            (
                a.name.clone(),
                w.map(|w| w.name.clone()).unwrap_or_default(),
            )
        };
        let about = crate::chat_copy::About {
            agent: &name,
            workspace: &workspace,
            now_ms: self.now_ms(),
        };
        crate::chat_copy::chat_text(&about, &self.rt().ok()?.blocks(agent_id, 0))
    }

    fn note_agent(&self, agent_id: &str, text: &str) {
        if let Ok(rt) = self.rt() {
            let note = hmux_core::notes_model::NoteKind::FromHmux {
                text: text.to_string(),
            };
            rt.queue_note(agent_id, note);
        }
    }

    fn deny_permission(&self, agent_id: &str, why: &str) -> bool {
        self.rt()
            .is_ok_and(|rt| rt.deny_open_permission(agent_id, why))
    }

    fn allow_asks(&self, asker: &str, targets: &[String]) {
        if let Ok(rt) = self.rt() {
            rt.allow_asks(asker, targets);
        }
    }

    fn create_planner_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        ticket_label: &str,
        picks: StartPicks,
    ) -> anyhow::Result<String> {
        let id = self.create_tab(project, name, cwd, picks)?;
        let saved = {
            let state = self.state();
            let mut store = lock(&state.store);
            if let Some(info) = store
                .agent_mut(&AgentId(id.clone()))
                .and_then(|a| a.acp.as_mut())
            {
                info.plan_of = Some(ticket_label.to_string());
                // The planner works in the project folder itself, not a ticket worktree.
                info.worktree = None;
            }
            store.save()
        };
        self.or_remove(&id, saved)?;
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id)
    }

    fn create_plan_checker_tab(
        &self,
        project: &str,
        name: &str,
        cwd: &Path,
        model: &str,
        parent: &str,
    ) -> anyhow::Result<String> {
        let id = self.create_tab(
            project,
            name,
            cwd,
            StartPicks {
                mode: None,
                model: Some(model.to_string()),
                effort: None,
            },
        )?;
        let saved = {
            let state = self.state();
            let mut store = lock(&state.store);
            if let Some(info) = store
                .agent_mut(&AgentId(id.clone()))
                .and_then(|a| a.acp.as_mut())
            {
                // Attached to the planner's tab, like a reviewer's.
                info.review_of = Some(parent.to_string());
                info.worktree = None;
            }
            store.save()
        };
        self.or_remove(&id, saved)?;
        AppSink(self.app.clone()).workspaces_changed();
        Ok(id)
    }

    fn chat_lines(&self, agent_id: &str) -> Vec<(bool, String)> {
        use crate::acp_runtime::Block;
        let Ok(rt) = self.rt() else {
            return Vec::new();
        };
        rt.blocks(agent_id, 0)
            .into_iter()
            .filter_map(|b| match b.block {
                Block::Prompt { text } => Some((true, text)),
                Block::Text { text } if b.parent.is_none() => Some((false, text)),
                _ => None,
            })
            // The first prompt is hmux's brief to the planner, not the owner.
            .skip_while(|(owner, _)| !*owner)
            .skip(1)
            .collect()
    }

    fn prompt(&self, agent_id: &str, text: &str, files: &[String]) -> anyhow::Result<()> {
        // Checks or a merge that outlasted the stop do not start their agent again.
        let core = &self.state().core;
        if core.holds_agent(agent_id) {
            let project = lock(&core.store)
                .agent(&AgentId(agent_id.to_string()))
                .map(|a| a.workspace_id.0.clone());
            if project.is_some_and(|p| core.holds_project(&p).is_some()) {
                return Err(Stopped.into());
            }
        }
        self.rt()?
            .prompt_with_files(agent_id, text, files)
            .map_err(|e| match e {
                AcpError::Stopped => Stopped.into(),
                e => anyhow!("{e}"),
            })
    }

    fn linked_machine(&self, project: &str) -> Option<String> {
        crate::link::board::linked_name(&self.app, project)
    }

    fn linked_board(
        &self,
        project: &str,
        machine: &str,
        tool: &str,
        args: &serde_json::Value,
    ) -> Result<String, Fail> {
        crate::link::board::call(&self.app, project, machine, tool, args)
    }

    fn new_tickets_on(&self, project: &str) -> Option<String> {
        crate::link::board::new_tickets_on(&self.app, project)
    }

    fn is_this_machine(&self, name: &str) -> bool {
        name.eq_ignore_ascii_case(&crate::link::computer_name())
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

    fn may_tell(&self, agent_id: &str) -> anyhow::Result<()> {
        let core = &self.state().core;
        if lock(&core.store)
            .agent(&AgentId(agent_id.to_string()))
            .is_none()
        {
            return Err(anyhow!("its planning chat is gone"));
        }
        if core.quiet() {
            return Err(Stopped.into());
        }
        self.rt().map(|_| ())
    }

    fn tell(&self, agent_id: &str, text: &str) -> anyhow::Result<()> {
        self.rt()?
            .send_typed(agent_id, text, &[], &[])
            .map_err(|e| anyhow!("{e}"))
    }

    fn message_waits(&self, agent_id: &str) -> bool {
        self.rt().is_ok_and(|rt| rt.owner_message_waits(agent_id))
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

    fn has_lost(&self, agent_id: &str) -> bool {
        self.rt().is_ok_and(|rt| rt.has_lost(agent_id))
    }

    fn take_lost(&self, agent_id: &str) -> Option<String> {
        self.rt().ok()?.take_lost(agent_id)
    }

    fn limited_until(&self) -> Option<u64> {
        self.state().core.limited_until(self.now_ms())
    }

    fn recovering(&self) -> bool {
        self.state().core.recovering()
    }

    fn quiet(&self) -> bool {
        self.state().core.quiet()
    }

    fn holds_project(&self, project: &str) -> Option<u64> {
        self.state().core.holds_project(project)
    }

    fn holds_agent(&self, agent_id: &str) -> bool {
        self.state().core.holds_agent(agent_id)
    }

    fn release_project(&self, project: &str) {
        self.state().core.release_project(project)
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
                tone: Default::default(),
                toast: false,
                ticket: Some(tref),
            });
            return;
        };
        self.alert(agent_id, title, ticket.title.clone(), kind, Some(tref));
    }

    fn notify_planning(
        &self,
        project: &str,
        ticket: &Ticket,
        agent_id: Option<&str>,
        title: String,
        body: String,
    ) {
        let tref = TicketRef {
            workspace_id: project.to_string(),
            ticket_id: ticket.id,
        };
        let Some(agent_id) = agent_id else {
            // No planner tab: it still lands in the notification center.
            AppSink(self.app.clone()).agent_toast(AgentToastEvent {
                agent_id: None,
                title,
                body,
                kind: "needs-you".into(),
                sound: false,
                tone: Default::default(),
                toast: false,
                ticket: Some(tref),
            });
            return;
        };
        self.alert(agent_id, title, body, "needs-you", Some(tref));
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
            tone: Default::default(),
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
        let banner = Banner {
            agent_id: agent_id.to_string(),
            title: title.clone(),
            body: body.clone(),
            sound,
            tone: Default::default(),
            ticket: ticket.clone(),
            needs_owner: needs_owner(kind, agent_id, ticket.as_ref()),
        };
        if surface != AlertSurface::Banner && banner.needs_owner.is_some() {
            app_state.notifier.in_app(banner.clone());
        }
        match surface {
            AlertSurface::Banner => {
                app_state.notifier.notify(banner);
                sink.agent_toast(event(false, false));
            }
            AlertSurface::Toast => sink.agent_toast(event(sound, true)),
            AlertSurface::None => {}
        }
    }

    fn confirms_changed(&self, pending: &[ConfirmRequest]) {
        let confirms: Vec<_> = pending.iter().map(super::commands::confirm_dto).collect();
        self.app
            .emit("board-confirms", json!({ "confirms": confirms }));
    }

    fn board_changed(&self, project: &str) {
        self.app
            .emit("board-changed", json!({ "workspaceId": project }));
    }

    fn alert_owner(&self, title: String, body: String) {
        let mut sink = AppSink(self.app.clone());
        crate::hooks_runtime::deliver_alert(&self.state().core, title, body, &mut sink);
    }

    fn agents_changed(&self) {
        self.app.emit("workspaces-changed", json!({}));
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

/// Who an alert of `kind` says needs the owner.
fn needs_owner(kind: &str, agent_id: &str, ticket: Option<&TicketRef>) -> Option<About> {
    (kind == "needs-you").then(|| match ticket {
        Some(t) => About::Ticket(t.clone()),
        None => About::Agent(agent_id.into()),
    })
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
        TicketState::Blocked => (format!("{} needs you", ticket.label()), "needs-you"),
        TicketState::Review => (format!("{} is ready for review", ticket.label()), "done"),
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
    use crate::tickets::config::PermissionMode;
    use crate::tickets::CreatedBy;

    #[test]
    fn an_escalated_runs_picks_are_the_escalation_model_with_its_mode_and_effort() {
        let base = BoardConfig::default();
        let cfg = BoardConfig {
            advisor_enabled: true,
            model: Some(base.advisor_model.clone()),
            permission_mode: PermissionMode::AcceptEdits,
            effort: Some("high".into()),
            ..base.clone()
        };
        assert_eq!(
            ticket_picks(&cfg),
            StartPicks {
                mode: Some("acceptEdits".into()),
                model: Some(base.advisor_model.clone()),
                effort: Some("high".into()),
            }
        );
        let started = BoardConfig { model: None, ..cfg };
        assert_eq!(ticket_picks(&started).model, Some(base.advisor_base_model));
    }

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
            progress_ms: None,
            progress_tip: None,
            progress_commit: None,
            behind_base: false,
            created_ms: 0,
            updated_ms: 0,
            screenshots: vec![],
            starts_after: Vec::new(),
            base_conflicts: vec![],
            rebase_status: None,
            rebase_at: None,
            kind: crate::tickets::TicketKind::Task,
            parent_id: None,
            sub_no: None,
            design: String::new(),
            plan: Vec::new(),
            plan_approved_ms: None,
            plan_change: None,
            merge_sha: None,
            merge_in: None,
            model_pick: None,
        }
    }

    #[test]
    fn a_blocked_ticket_and_a_board_question_need_the_owner_a_review_does_not() {
        let about = |state| {
            let (_, kind, t) = ticket_alert("w1", None, &ticket(4), state).unwrap();
            needs_owner(kind, "a1", Some(&t))
        };
        let t = TicketRef {
            workspace_id: "w1".into(),
            ticket_id: 4,
        };
        assert_eq!(about(TicketState::Blocked), Some(About::Ticket(t)));
        assert_eq!(about(TicketState::Review), None);
        let asks = needs_owner("needs-you", "a1", None);
        assert_eq!(asks, Some(About::Agent("a1".into())));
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
