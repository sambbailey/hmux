//! Data shapes the UI reads (`get_state`, `usage-changed`, …) and the
//! restart helper shared by the app and the QA driver.

use crate::tickets::live_checks::ChecksDto;
use hmux_core::claude_sessions;
use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::settings::Settings;
use hmux_core::status::Status;
use hmux_core::store::{Agent, AgentKind, Group, Store, Workspace};
use hmux_core::tmux::restart_command_with;
use serde::Serialize;

use crate::app_state::{default_shell, lock, AppState};
use crate::eventlog;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentDto {
    pub id: String,
    pub name: String,
    pub status: Status,
    /// `"claude"` or `"shell"`.
    pub kind: AgentKind,
    /// Unix ms of the last status change (the UI's running timer).
    pub status_changed_ms: u64,
    /// A Terminal agent is running Claude Code (shown as a Claude tab).
    pub claude_active: bool,
    /// Last reported model display name ("Opus 5.5"); absent when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Its full id (`claude-opus-5-5`); absent when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// The user's model choice (alias or id); absent = Claude Code's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_choice: Option<String>,
    /// Name of the agent that opened this tab with `hmux term new`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// The agent this terminal is linked to; [`AgentDto::of`] fills it in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<TermLinkDto>,
    /// Effort Claude Code is reporting now (`low` … `max`); absent when the
    /// model has none or nothing was reported since launch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Context window used, whole percent, as last reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_pct: Option<u8>,
    /// Agent-team teammates (panes of this agent's session); empty unless a
    /// team is running. Filled from `CoreState.teammates`, not the store.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub teammates: Vec<crate::teams_runtime::Teammate>,
    /// Running/finished background subagents (quiet chips); see `subagents_runtime`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub subagents: Vec<crate::subagents_runtime::Subagent>,
    /// The Claude tab this agent is a subagent of (hmux-owned subagents).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// The ticket agent's tab this ticket reviewer is attached to (display only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_of: Option<String>,
    /// The ticket this tab was made to work on (`T-12`, `T-12.1`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ticket_of: Option<String>,
    /// The ticket this tab is the planning chat of (`T-12`); the strip leaves it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_of: Option<String>,
    /// The app a chat tab's Claude runs on; absent when it runs here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_on: Option<hmux_core::store::RunOn>,
    /// Which ACP agent a chat tab runs (`"claude"`, `"codex"` or `"grok"`); absent for
    /// terminal tabs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_agent: Option<String>,
    /// A Local tab's Ollama model and mode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_mode: Option<String>,
    /// Whether a chat tab has a stored conversation to load; absent for terminal tabs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stored: Option<bool>,
    /// Name of the saved project command this Terminal tab runs; the tab
    /// shows a Restart button.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_name: Option<String>,
    /// How that command's latest run ended; absent while it runs or when it
    /// was stopped from hmux.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_end: Option<hmux_core::store::RunEnd>,
    /// The saved server this Terminal tab is on, and how its shell ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<hmux_core::store::ServerTab>,
    /// Waiting for the plan's usage limit, which lifts then (Unix seconds).
    /// Filled from `CoreState.limit_waits`, not the store.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited_until: Option<u64>,
    /// Its ticket's checks, while they wait for a turn or run. Filled from the
    /// ticket engine; `status` is not changed by them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<ChecksDto>,
    /// An agent-team teammate of a Claude tab.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub teammate: bool,
    /// Its job, when the lead or the owner gave one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<hmux_core::job::Job>,
    /// Its character's name; none for a teammate from before they were picked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDto {
    pub id: String,
    pub name: String,
    pub path: String,
    pub agents: Vec<AgentDto>,
    /// The agent to show for this workspace: its remembered agent if it
    /// still exists, else the first agent, else none. Never stale.
    pub last_agent_id: Option<String>,
    /// The built-in Home workspace (see `Store::ensure_home`).
    pub is_home: bool,
    /// Split groups: agent tabs shown side by side (see `Store::set_groups`).
    pub groups: Vec<Group>,
    /// The folder is inside a git repo: it gets the board and the git panel.
    /// A plain folder runs agents and terminals only.
    pub is_repo: bool,
    /// The owner trusts the folder. Until then hmux runs no git here, so the
    /// board and the git panel are off.
    pub trusted: bool,
    /// Kept at the top of the workspace menu.
    pub favorite: bool,
    /// Simulator tabs. A split names them like agents.
    pub sims: Vec<hmux_core::store::SimTab>,
    pub sim_choice: hmux_core::store::SimChoice,
    /// The remote this workspace brings work in from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<hmux_core::store::WorkspaceLink>,
    /// Remotes unlinked while a ticket move may be cut off there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unlinked: Vec<hmux_core::store::UnlinkedPair>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StateDto {
    pub workspaces: Vec<WorkspaceDto>,
    /// From [`Store::resolve_selection`]: an existing workspace, or none
    /// only when there are no workspaces.
    pub selected_workspace_id: Option<String>,
    /// How long each working agent has been silent (see `heat`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub heats: Vec<crate::heat::HeatDto>,
    /// The last save met a full disk: changes are only in memory.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unsaved: bool,
}

/// The agent a terminal is linked to.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TermLinkDto {
    pub agent_id: String,
    /// The agent's present name.
    pub name: String,
    /// The owner types, the agent only watches.
    pub guide: bool,
    /// The agent opened it.
    pub opened: bool,
}

impl AgentDto {
    /// `a` with its link; `all` are the tabs of its workspace.
    pub fn of(a: &Agent, all: &[Agent]) -> Self {
        let link = a.link.as_ref().and_then(|l| {
            let to = all.iter().find(|x| x.id == l.agent_id)?;
            Some(TermLinkDto {
                agent_id: l.agent_id.0.clone(),
                name: to.name.clone(),
                guide: l.guide,
                opened: l.opened,
            })
        });
        AgentDto {
            link,
            ..AgentDto::from(a)
        }
    }

    /// Tab `id` of `store`.
    pub fn in_store(store: &Store, id: &hmux_core::ids::AgentId) -> Option<Self> {
        let a = store.agent(id)?;
        let w = store.workspace(&a.workspace_id)?;
        Some(AgentDto::of(a, &w.agents))
    }
}

impl From<&Agent> for AgentDto {
    fn from(a: &Agent) -> Self {
        AgentDto {
            id: a.id.0.clone(),
            name: a.name.clone(),
            status: a.status,
            kind: a.kind,
            status_changed_ms: a.status_changed_ms,
            claude_active: a.claude_active,
            model: a.model.clone(),
            model_id: a.model_id.clone(),
            model_choice: a.model_choice.clone(),
            created_by: a.created_by.clone(),
            link: None,
            effort: a.live_effort().map(str::to_string),
            context_pct: a.context_pct,
            teammates: Vec::new(),
            subagents: Vec::new(),
            parent_id: a.acp.as_ref().and_then(|i| i.parent_id.clone()),
            review_of: a.acp.as_ref().and_then(|i| i.review_of.clone()),
            ticket_of: a.acp.as_ref().and_then(|i| i.ticket_of.clone()),
            plan_of: a.acp.as_ref().and_then(|i| i.plan_of.clone()),
            run_on: a.acp.as_ref().and_then(|i| i.run_on.clone()),
            acp_agent: a.acp.as_ref().map(|i| i.agent.clone()),
            acp_model: a.acp.as_ref().and_then(|i| i.model.clone()),
            acp_mode: a.acp.as_ref().and_then(|i| i.mode.clone()),
            stored: a.acp.as_ref().map(|i| i.session_id.is_some()),
            run_name: a.run.as_ref().map(|r| r.name.clone()),
            run_end: a.run.as_ref().and_then(|r| r.ended),
            server: a.server.clone(),
            limited_until: None,
            checks: None,
            teammate: a.acp.as_ref().is_some_and(|i| i.teammate),
            job: a.acp.as_ref().and_then(|i| i.shown_job()),
            look: a.acp.as_ref().and_then(|i| i.look.clone()),
        }
    }
}

/// One of a Claude tab's hmux-owned subagents, with the agent the tab strip draws.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcpSubagentDto {
    pub id: String,
    pub name: String,
    pub state: crate::acp_runtime::AcpTabState,
    /// Starting or working on a turn.
    pub running: bool,
    /// A permission card is open.
    pub needs_you: bool,
    /// You typed to it, so it stays open.
    pub owner_touched: bool,
    /// A long-lived team member (not a one-task subagent).
    pub teammate: bool,
    /// A teammate that has ended: a chip until it starts again.
    pub ended: bool,
    /// Finished and stopped by hmux: kept, but not shown as a chip.
    pub tidied: bool,
    /// The branch of its own worktree, when it has one.
    pub worktree_branch: Option<String>,
    pub agent: AgentDto,
}

/// One task on a team's shared list.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TeamTaskDto {
    pub id: u32,
    pub title: String,
    pub detail: Option<String>,
    /// `open`, `claimed` or `done`.
    pub status: hmux_core::team_tasks::TaskStatus,
    pub owner: Option<String>,
    pub note: Option<String>,
}

impl From<hmux_core::team_tasks::TeamTask> for TeamTaskDto {
    fn from(t: hmux_core::team_tasks::TeamTask) -> Self {
        TeamTaskDto {
            id: t.id,
            title: t.title,
            detail: t.detail,
            status: t.status,
            owner: t.owner,
            note: t.note,
        }
    }
}

impl AcpSubagentDto {
    pub fn of(info: &crate::acp_runtime::subagents::SubagentInfo, agent: &Agent) -> Self {
        use crate::acp_runtime::AcpTabState as S;
        AcpSubagentDto {
            id: info.id.clone(),
            name: info.name.clone(),
            running: matches!(info.state, S::Starting | S::Running),
            needs_you: matches!(info.state, S::Permission { .. } | S::Question { .. }),
            owner_touched: info.owner_touched,
            teammate: info.teammate,
            ended: info.ended,
            tidied: info.tidied,
            worktree_branch: info.worktree_branch.clone(),
            state: info.state.clone(),
            agent: AgentDto::from(agent),
        }
    }
}

/// `dir` or one of its parents has a `.git` (a folder, or a file for a
/// worktree). A cheap look at the disk; no git process.
pub fn is_repo(dir: &std::path::Path) -> bool {
    dir.ancestors().any(|d| d.join(".git").exists())
}

impl WorkspaceDto {
    /// `w` as the UI sees it; `store` says whether it is Home.
    pub fn of(store: &Store, w: &Workspace) -> Self {
        WorkspaceDto {
            is_home: store.is_home(w),
            is_repo: is_repo(&w.path),
            trusted: hmux_core::trust::workspace_trusted(w),
            favorite: w.favorite,
            sims: w.sims.clone(),
            sim_choice: w.sim_choice.clone(),
            link: w.link.clone(),
            unlinked: w.unlinked.clone(),
            id: w.id.0.clone(),
            name: w.name.clone(),
            path: w.path.to_string_lossy().into_owned(),
            agents: w
                .agents
                .iter()
                .map(|a| AgentDto::of(a, &w.agents))
                .collect(),
            groups: w.groups.clone(),
            last_agent_id: w
                .last_agent_id
                .as_ref()
                .and_then(|id| w.agents.iter().find(|a| &a.id == id))
                .or_else(|| w.agents.first())
                .map(|a| a.id.0.clone()),
        }
    }
}

pub fn state_dto(store: &Store) -> StateDto {
    StateDto {
        heats: Vec::new(),
        unsaved: store.unsaved(),
        workspaces: store
            .workspaces
            .iter()
            .map(|w| WorkspaceDto::of(store, w))
            .collect(),
        selected_workspace_id: store.resolve_selection().0.map(|w| w.0),
    }
}

/// Settings as the UI sees them (camelCase: `claudeArgs`, `banners`,
/// `sound`, `fontSize`) — the same shape as `settings.json`.
pub type SettingsDto = Settings;

/// One usage window for the UI.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindowDto {
    pub pct: f64,
    /// Unix seconds, if known.
    pub resets_at: Option<u64>,
}

/// Claude plan usage as the UI sees it (`get_usage`, `usage-changed`).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageDto {
    pub five_hour: Option<UsageWindowDto>,
    pub seven_day: Option<UsageWindowDto>,
    pub observed_ms: u64,
    /// `"statusline" | "claude_code" | "claude_tab" | "desktop"`.
    pub source: hmux_core::usage::UsageSource,
}

impl From<&hmux_core::usage::Usage> for UsageDto {
    fn from(u: &hmux_core::usage::Usage) -> UsageDto {
        let w = |w: &Option<hmux_core::usage::UsageWindow>| {
            w.as_ref().map(|w| UsageWindowDto {
                pct: w.pct,
                resets_at: w.resets_at,
            })
        };
        UsageDto {
            five_hour: w(&u.five_hour),
            seven_day: w(&u.seven_day),
            observed_ms: u.observed_ms,
            source: u.source,
        }
    }
}

pub fn workspace_dto(state: &AppState, id: &WorkspaceId) -> Result<WorkspaceDto, String> {
    let store = lock(&state.store);
    store
        .workspace(id)
        .map(|w| WorkspaceDto::of(&store, w))
        .ok_or_else(|| format!("unknown workspace {id}"))
}

/// Attach each lead's visible background subagents to its agent row.
pub fn fill_subagents(
    dto: &mut StateDto,
    subagents: &std::collections::HashMap<String, crate::subagents_runtime::LeadSubs>,
) {
    for a in dto.workspaces.iter_mut().flat_map(|w| w.agents.iter_mut()) {
        if let Some(l) = subagents.get(&a.id) {
            a.subagents = l.shown.clone();
        }
    }
}

/// Attach each lead's current teammates to its agent row.
pub fn fill_teammates(
    dto: &mut StateDto,
    teammates: &std::collections::HashMap<String, Vec<crate::teams_runtime::Teammate>>,
) {
    for a in dto.workspaces.iter_mut().flat_map(|w| w.agents.iter_mut()) {
        if let Some(t) = teammates.get(&a.id) {
            a.teammates = t.clone();
        }
    }
}

/// Mark the agents whose ticket waits for or runs its checks.
pub fn fill_checks(dto: &mut StateDto, checks: &std::collections::HashMap<String, ChecksDto>) {
    for a in dto.workspaces.iter_mut().flat_map(|w| w.agents.iter_mut()) {
        a.checks = checks.get(&a.id).cloned();
    }
}

/// Mark the agents that wait for the usage limit.
pub fn fill_limit_waits(dto: &mut StateDto, waits: &std::collections::HashMap<String, u64>) {
    for a in dto.workspaces.iter_mut().flat_map(|w| w.agents.iter_mut()) {
        a.limited_until = waits.get(&a.id).copied();
    }
}

/// The restart behind [`restart_agent`], shared with the QA driver.
pub fn restart_agent_for(
    state: &AppState,
    agent_id: &str,
    sink: &mut impl crate::hooks_runtime::EventSink,
) -> anyhow::Result<()> {
    let args = state.restart_args(agent_id);
    state.restart_agent(
        agent_id,
        |kind, resume| {
            // A session that never got a prompt has no transcript and
            // `--resume` would fail ("No conversation found"): start fresh.
            let resume = claude_sessions::resumable(resume);
            if resume.is_none() {
                eventlog::log(format!(
                    "restart {agent_id}: no transcript to resume, starting fresh"
                ));
            }
            // A terminal Claude tab gets hmux's board tools again, with a fresh token.
            let args = match kind {
                AgentKind::Claude => state.with_board_mcp(&AgentId(agent_id.to_string()), &args),
                _ => args.clone(),
            };
            restart_command_with(kind, &default_shell(), resume, &args)
        },
        sink,
    )
}
