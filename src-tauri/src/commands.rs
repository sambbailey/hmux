//! `#[tauri::command]` handlers. Names are exact — the UI relies on them.

use std::path::Path;
use std::sync::{Arc, Mutex};

use hmux_core::claude_sessions;
use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::status::Status;
use hmux_core::store::{Agent, AgentKind, Group, Store, Workspace};
use hmux_core::tmux::restart_command_with;
use serde::Serialize;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::app_state::{default_shell, lock, now_ms, AppState};
use crate::eventlog;
use crate::hooks_runtime::{AgentIdEvent, AppSink};
use crate::hooks_setup::{self, HooksStatus};
use crate::host::TauriHost;
use crate::usage_poller::{Poller, UsageStatusDto};
use hmux_core::settings::Settings;

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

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
    /// Which ACP agent a chat tab runs (`"claude"` or `"cursor"`); absent for
    /// terminal tabs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp_agent: Option<String>,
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
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StateDto {
    pub workspaces: Vec<WorkspaceDto>,
    /// From [`Store::resolve_selection`]: an existing workspace, or none
    /// only when there are no workspaces.
    pub selected_workspace_id: Option<String>,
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
            effort: a.live_effort().map(str::to_string),
            context_pct: a.context_pct,
            teammates: Vec::new(),
            subagents: Vec::new(),
            parent_id: a.acp.as_ref().and_then(|i| i.parent_id.clone()),
            review_of: a.acp.as_ref().and_then(|i| i.review_of.clone()),
            acp_agent: a.acp.as_ref().map(|i| i.agent.clone()),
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

impl WorkspaceDto {
    /// `w` as the UI sees it; `store` says whether it is Home.
    pub fn of(store: &Store, w: &Workspace) -> Self {
        WorkspaceDto {
            is_home: store.is_home(w),
            id: w.id.0.clone(),
            name: w.name.clone(),
            path: w.path.to_string_lossy().into_owned(),
            agents: w.agents.iter().map(AgentDto::from).collect(),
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
        workspaces: store
            .workspaces
            .iter()
            .map(|w| WorkspaceDto::of(store, w))
            .collect(),
        selected_workspace_id: store.resolve_selection().0.map(|w| w.0),
    }
}

#[tauri::command]
pub fn get_state(state: State<'_, AppState>) -> StateDto {
    let mut dto = state_dto(&lock(&state.store));
    fill_teammates(&mut dto, &lock(&state.teammates));
    fill_subagents(&mut dto, &lock(&state.subagents));
    dto
}

/// Show a teammate in the lead's terminal (select + zoom its pane), or with
/// no `pane_id` return to the lead (unzoomed).
#[tauri::command]
pub fn focus_teammate(
    state: State<'_, AppState>,
    agent_id: String,
    pane_id: Option<String>,
) -> CmdResult<()> {
    let session = state
        .tmux_session_of(&agent_id)
        .map_err(|e| format!("{e:#}"))?;
    let lead_pane = lock(&state.store)
        .agent(&AgentId(agent_id.clone()))
        .and_then(|a| a.lead_pane.clone());
    let known = lock(&state.teammates)
        .get(&agent_id)
        .cloned()
        .unwrap_or_default();
    let (pane, zoom) =
        crate::teams_runtime::resolve_focus(&known, lead_pane.as_deref(), pane_id.as_deref())?;
    state
        .tmux
        .focus_pane(&session, &pane, zoom)
        .map_err(|e| format!("{e:#}"))
}

/// Plain single-line text (no control characters, so no Enter or escapes), short.
pub fn validate_prefill(text: &str) -> Result<(), String> {
    if text.is_empty() || text.chars().count() > 200 || text.chars().any(|c| c.is_control()) {
        return Err("not plain single-line text".into());
    }
    Ok(())
}

/// Type `text` into the agent's lead pane without pressing Enter (the pane
/// needs no attached view). Used by "Message via lead".
#[tauri::command]
pub fn prefill_lead(state: State<'_, AppState>, agent_id: String, text: String) -> CmdResult<()> {
    validate_prefill(&text)?;
    let session = state
        .tmux_session_of(&agent_id)
        .map_err(|e| format!("{e:#}"))?;
    let lead_pane = lock(&state.store)
        .agent(&AgentId(agent_id.clone()))
        .and_then(|a| a.lead_pane.clone());
    match lead_pane {
        Some(p) => state.tmux.send_literal_pane(&p, &text),
        None => state.tmux.send_literal(&session, &text),
    }
    .map_err(|e| format!("{e:#}"))
}

/// A slice of a background subagent's transcript, from byte `from_offset`.
#[tauri::command]
pub fn subagent_transcript(
    state: State<'_, AppState>,
    agent_id: String,
    sub_id: String,
    from_offset: Option<u64>,
) -> CmdResult<crate::subagent_transcript::Chunk> {
    let projects = crate::claude_skill_setup::real_claude_dir()
        .map(|d| d.join("projects"))
        .ok_or_else(|| "no Claude config directory".to_string())?;
    let path = crate::subagent_transcript::resolve(&state, &projects, &agent_id, &sub_id)?;
    let (blocks, stats, offset) =
        crate::subagent_transcript::read_blocks(&path, from_offset.unwrap_or(0), 500);
    Ok(crate::subagent_transcript::Chunk {
        blocks,
        stats,
        offset,
    })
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

fn workspace_dto(state: &AppState, id: &WorkspaceId) -> CmdResult<WorkspaceDto> {
    let store = lock(&state.store);
    store
        .workspace(id)
        .map(|w| WorkspaceDto::of(&store, w))
        .ok_or_else(|| format!("unknown workspace {id}"))
}

/// The main-checkout folder of a workspace, resolved from the store.
fn workspace_dir(state: &AppState, id: &str) -> CmdResult<std::path::PathBuf> {
    workspace_path(&lock(&state.store), id)
}

fn workspace_path(store: &Store, id: &str) -> CmdResult<std::path::PathBuf> {
    store
        .workspace(&WorkspaceId(id.to_string()))
        .map(|w| w.path.clone())
        .ok_or_else(|| format!("unknown workspace {id}"))
}

/// Run blocking git work off the async runtime's threads.
async fn git_blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GitLogDto {
    pub commits: Vec<crate::git_panel::CommitDto>,
    pub total: u32,
}

/// Branch, ahead/behind and changed files of the workspace's main checkout;
/// `None` when it is not a git repo.
#[tauri::command]
pub async fn git_status(
    state: State<'_, AppState>,
    workspace_id: String,
) -> CmdResult<Option<crate::git_panel::GitStatusDto>> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::status(&dir)).await
}

/// Unpushed commits (newest first, at most `limit`) and the total.
#[tauri::command]
pub async fn git_log(
    state: State<'_, AppState>,
    workspace_id: String,
    limit: u32,
) -> CmdResult<GitLogDto> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::log_ahead(&dir, limit)
            .map(|(commits, total)| GitLogDto { commits, total })
    })
    .await
}

/// All branches and tags plus the newest `limit` commits, for the Git view.
#[tauri::command]
pub async fn git_graph(
    state: State<'_, AppState>,
    workspace_id: String,
    limit: u32,
) -> CmdResult<Option<crate::git_panel::GraphDto>> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::graph(&dir, limit.clamp(1, 5000))).await
}

/// Files one commit changed, with both sides' text.
#[tauri::command]
pub async fn git_commit_files(
    state: State<'_, AppState>,
    workspace_id: String,
    hash: String,
) -> CmdResult<Vec<crate::tickets::commands::FileChangeDto>> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::commit_files(&dir, &hash)).await
}

/// The checked-out branch's newest commit (for Undo); `None` when not a repo or empty.
#[tauri::command]
pub async fn git_last_commit(
    state: State<'_, AppState>,
    workspace_id: String,
) -> CmdResult<Option<crate::git_panel::LastCommitDto>> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::last_commit(&dir)).await
}

/// Undo the last commit (it must still be `hash` and not pushed).
#[tauri::command]
pub async fn git_undo_commit(
    state: State<'_, AppState>,
    workspace_id: String,
    hash: String,
) -> CmdResult<crate::git_panel::UndoDto> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::undo_commit(&dir, &hash)
        })
    })
    .await
}

/// Put an undone commit back while HEAD is still its parent.
#[tauri::command]
pub async fn git_redo_commit(
    state: State<'_, AppState>,
    workspace_id: String,
    hash: String,
) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::redo_commit(&dir, &hash)
        })
    })
    .await
}

/// Fold the given paths and message into the last (unpushed) commit.
#[tauri::command]
pub async fn git_amend(
    state: State<'_, AppState>,
    workspace_id: String,
    paths: Vec<String>,
    message: String,
) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::amend(&dir, &paths, &message)
        })
    })
    .await
}

/// Fetch from every remote (prune); files are never touched.
#[tauri::command]
pub async fn git_fetch(state: State<'_, AppState>, workspace_id: String) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::fetch(&dir)).await
}

/// Fast-forward to the upstream; returns how many commits came in.
#[tauri::command]
pub async fn git_pull(state: State<'_, AppState>, workspace_id: String) -> CmdResult<u32> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || crate::git_panel::pull(&dir))
    })
    .await
}

/// Delete local branch `name`; returns its tip for Undo.
#[tauri::command]
pub async fn git_delete_branch(
    state: State<'_, AppState>,
    workspace_id: String,
    name: String,
) -> CmdResult<String> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::delete_branch(&dir, &name)
        })
    })
    .await
}

/// Delete several local branches; per-branch failures are reported, not fatal.
#[tauri::command]
pub async fn git_delete_branches(
    state: State<'_, AppState>,
    workspace_id: String,
    names: Vec<String>,
) -> CmdResult<Vec<crate::git_panel::BranchDeleteResult>> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            Ok(crate::git_panel::delete_branches(&dir, &names))
        })
    })
    .await
}

/// What merging `source` into the checked-out branch would do.
#[tauri::command]
pub async fn git_merge_preview(
    state: State<'_, AppState>,
    workspace_id: String,
    source: String,
) -> CmdResult<crate::git_panel::MergePreview> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::merge_preview(&dir, &source)).await
}

/// Merge `source` into the checked-out branch; conflicts are returned, not failed.
#[tauri::command]
pub async fn git_merge_branch(
    state: State<'_, AppState>,
    workspace_id: String,
    source: String,
) -> CmdResult<crate::git_panel::MergeResult> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::merge_branch(&dir, &source)
        })
    })
    .await
}

/// Conflicted files of a merge still in progress, if any.
#[tauri::command]
pub async fn git_merge_status(
    state: State<'_, AppState>,
    workspace_id: String,
) -> CmdResult<Option<Vec<String>>> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::merge_in_progress(&dir)).await
}

/// `git merge --abort`.
#[tauri::command]
pub async fn git_merge_abort(state: State<'_, AppState>, workspace_id: String) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || crate::git_panel::merge_abort(&dir))
    })
    .await
}

/// The stash stack, newest first.
#[tauri::command]
pub async fn git_stash_list(
    state: State<'_, AppState>,
    workspace_id: String,
) -> CmdResult<Vec<crate::git_panel::StashDto>> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::stash_list(&dir)).await
}

/// Apply (`pop` false) or pop the stash commit `hash`; conflicts are returned.
#[tauri::command]
pub async fn git_stash_apply(
    state: State<'_, AppState>,
    workspace_id: String,
    hash: String,
    pop: bool,
) -> CmdResult<crate::git_panel::MergeResult> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::stash_apply(&dir, &hash, pop)
        })
    })
    .await
}

/// Drop the stash commit `hash`.
#[tauri::command]
pub async fn git_stash_drop(
    state: State<'_, AppState>,
    workspace_id: String,
    hash: String,
) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::stash_drop(&dir, &hash)
        })
    })
    .await
}

/// Rename local branch `old` to `new`.
#[tauri::command]
pub async fn git_rename_branch(
    state: State<'_, AppState>,
    workspace_id: String,
    old: String,
    new: String,
) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::rename_branch(&dir, &old, &new)
        })
    })
    .await
}

/// Delete a branch on its remote (`origin/feat/x`).
#[tauri::command]
pub async fn git_delete_remote_branch(
    state: State<'_, AppState>,
    workspace_id: String,
    name: String,
) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::delete_remote_branch(&dir, &name)
        })
    })
    .await
}

/// Recreate a deleted branch at `hash`.
#[tauri::command]
pub async fn git_restore_branch(
    state: State<'_, AppState>,
    workspace_id: String,
    name: String,
    hash: String,
) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::restore_branch(&dir, &name, &hash)
        })
    })
    .await
}

/// Switch the main checkout to `name` (creating it from HEAD when `create`).
#[tauri::command]
pub async fn git_switch_branch(
    state: State<'_, AppState>,
    workspace_id: String,
    name: String,
    create: bool,
) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::switch_branch(&dir, &name, create)
        })
    })
    .await
}

/// Claude writes a commit message for the checked `paths` (`context`: the ticket, if any).
#[tauri::command]
pub async fn git_suggest_message(
    state: State<'_, AppState>,
    workspace_id: String,
    paths: Vec<String>,
    context: Option<String>,
) -> CmdResult<String> {
    let dir = workspace_dir(&state, &workspace_id)?;
    let claude = claude_binary()?;
    let path_env = hmux_core::paths::login_path();
    git_blocking(move || {
        let input = crate::git_panel::message_input(&dir, &paths, context.as_deref())?;
        crate::git_panel::ask_claude(&claude, &dir, &input, &path_env)
    })
    .await
}

/// Old and new text of one changed file.
#[tauri::command]
pub async fn git_file_diff(
    state: State<'_, AppState>,
    workspace_id: String,
    path: String,
) -> CmdResult<crate::git_panel::FileDiffDto> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || crate::git_panel::file_diff(&dir, &path)).await
}

/// Commit exactly the given paths with `message`.
#[tauri::command]
pub async fn git_commit(
    state: State<'_, AppState>,
    workspace_id: String,
    paths: Vec<String>,
    message: String,
) -> CmdResult<()> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || {
            crate::git_panel::commit(&dir, &paths, &message)
        })
    })
    .await
}

/// Push the current branch (never forced).
#[tauri::command]
pub async fn git_push(
    state: State<'_, AppState>,
    workspace_id: String,
) -> CmdResult<crate::git_panel::PushResult> {
    let dir = workspace_dir(&state, &workspace_id)?;
    git_blocking(move || {
        crate::git_panel::with_write_lock(&workspace_id, || crate::git_panel::push(&dir))
    })
    .await
}

/// Add a workspace for the folder `path` (empty `name` → the folder's base
/// name) and select it. A folder that already is a workspace returns (and
/// selects) the existing one. Emits `workspaces-changed`.
#[tauri::command]
pub fn create_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    path: String,
) -> CmdResult<WorkspaceDto> {
    let id = state
        .create_workspace(&name, Path::new(&path), &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"))?;
    workspace_dto(&state, &id)
}

/// Select a workspace (persisted) and focus its last agent. Emits
/// `workspaces-changed`.
#[tauri::command]
pub fn select_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
) -> CmdResult<()> {
    state
        .select_workspace(&workspace_id, &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"))
}

/// Rename (trimmed, 1–40 chars); emits `workspaces-changed`.
#[tauri::command]
pub fn rename_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    name: String,
) -> CmdResult<WorkspaceDto> {
    state
        .rename_workspace(&workspace_id, &name, &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"))?;
    workspace_dto(&state, &WorkspaceId(workspace_id))
}

/// Reorder the rail; `ids` must be a permutation of all workspace ids.
/// Emits `workspaces-changed`.
#[tauri::command]
pub fn reorder_workspaces(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
) -> CmdResult<()> {
    state
        .reorder_workspaces(&ids, &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"))
}

/// Replace the workspace's split groups; validated, persisted, and emits
/// `workspaces-changed`.
#[tauri::command]
pub fn set_groups(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
    groups: Vec<Group>,
) -> CmdResult<()> {
    state
        .set_groups(&workspace_id, groups, &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"))
}

/// Stop and kill all the workspace's agents, then delete it (files on disk
/// are untouched). Emits `agent-removed` per agent, `workspace-removed` and
/// `workspaces-changed`.
#[tauri::command(async)]
pub fn remove_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
) -> CmdResult<()> {
    state
        .remove_workspace(&workspace_id, &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"))
}

/// Show the workspace folder in Finder.
#[tauri::command]
pub fn reveal_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    workspace_id: String,
) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let path = lock(&state.store)
        .workspace(&WorkspaceId(workspace_id.clone()))
        .map(|w| w.path.clone())
        .ok_or_else(|| format!("unknown workspace {workspace_id}"))?;
    eventlog::log(format!(
        "reveal workspace {workspace_id} {}",
        path.display()
    ));
    app.opener().reveal_item_in_dir(&path).map_err(err)
}

/// Open a link from a transcript in the default browser. Only web and mail links.
#[tauri::command]
pub fn open_url(app: AppHandle, url: String) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    if !is_openable_url(&url) {
        return Err(format!("refusing to open {url}"));
    }
    app.opener().open_url(&url, None::<&str>).map_err(err)
}

/// Save an image pasted into a Claude tab's message box (base64), so it can be
/// attached like a dropped file. Returns its path.
#[tauri::command]
pub fn save_pasted_image(
    state: State<'_, AppState>,
    data: String,
    mime: String,
) -> CmdResult<String> {
    save_pasted(&state.paths.data_dir, &data, &mime)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(err)
}

fn save_pasted(
    data_dir: &std::path::Path,
    data: &str,
    mime: &str,
) -> anyhow::Result<std::path::PathBuf> {
    use base64::Engine;
    let ext = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => anyhow::bail!("not an image hmux can attach: {mime}"),
    };
    let bytes = base64::engine::general_purpose::STANDARD.decode(data)?;
    anyhow::ensure!(bytes.len() <= 30_000_000, "pasted image too large");
    let dir = data_dir.join("pasted");
    std::fs::create_dir_all(&dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis();
    let mut path = dir.join(format!("pasted-{stamp}.{ext}"));
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = dir.join(format!("pasted-{stamp}-{n}.{ext}"));
    }
    std::fs::write(&path, bytes)?;
    Ok(path)
}

/// A `data:` URL of an attached image, for the thumbnail in a Claude tab's
/// message box. Only png/jpeg/gif/webp up to 10 MB.
#[tauri::command]
pub fn image_preview(path: String) -> CmdResult<String> {
    preview_data_url(std::path::Path::new(&path)).map_err(err)
}

fn preview_data_url(path: &std::path::Path) -> anyhow::Result<String> {
    use base64::Engine;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => anyhow::bail!("no preview for {}", path.display()),
    };
    anyhow::ensure!(
        std::fs::metadata(path)?.len() <= 10_000_000,
        "image too large to preview"
    );
    let b64 = base64::engine::general_purpose::STANDARD.encode(std::fs::read(path)?);
    Ok(format!("data:{mime};base64,{b64}"))
}

fn is_openable_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|p| lower.starts_with(p))
}

#[tauri::command]
pub fn create_agent(
    state: State<'_, AppState>,
    workspace_id: String,
    name: Option<String>,
    kind: Option<AgentKind>,
    acp_agent: Option<String>,
) -> CmdResult<AgentDto> {
    let name = name.filter(|n| !n.trim().is_empty());
    let ws = WorkspaceId(workspace_id);
    let kind = kind.unwrap_or(AgentKind::Claude);
    let id = match (kind, acp_agent.as_deref()) {
        (AgentKind::Acp, Some(agent)) => state.spawn_acp_agent(&ws, name.as_deref(), agent),
        _ => state.spawn_agent_kind(&ws, name.as_deref(), kind, None),
    }
    .map_err(|e| format!("{e:#}"))?;
    let store = lock(&state.store);
    Ok(AgentDto::from(store.agent(&id).expect("just added")))
}

/// Attach a `tmux attach` client for the agent, streaming output over
/// `on_data`. Returns the attach generation, which the pane passes back to
/// `detach_pane` so a late detach from a replaced pane is ignored.
#[tauri::command]
pub fn attach_pane(
    app: AppHandle,
    state: State<'_, AppState>,
    agent_id: String,
    cols: u16,
    rows: u16,
    on_data: Channel<InvokeResponseBody>,
) -> CmdResult<u64> {
    let session = state
        .tmux_session_of(&agent_id)
        .map_err(|e| format!("{e:#}"))?;
    let argv = state.tmux.attach_argv(&session);
    let exit_id = agent_id.clone();
    let gen = state
        .attach_pane_with(
            &agent_id,
            &argv,
            cols,
            rows,
            move |bytes| {
                let _ = on_data.send(InvokeResponseBody::Raw(bytes.to_vec()));
            },
            move || {
                eventlog::log(format!("pane exited {exit_id}"));
                let _ = app.emit("pane-exited", AgentIdEvent { agent_id: exit_id });
                // The session may have been killed externally: update status now.
                if let Some(state) = app.try_state::<AppState>() {
                    state.reconcile_sessions(&mut AppSink(TauriHost(app.clone())));
                }
            },
        )
        .map_err(|e| format!("{e:#}"))?;
    eventlog::log(format!("attach {agent_id} gen {gen} {cols}x{rows}"));
    Ok(gen)
}

#[tauri::command]
pub fn write_pane(state: State<'_, AppState>, agent_id: String, data: String) -> CmdResult<()> {
    let ptys = lock(&state.ptys);
    let p = ptys
        .get(&agent_id)
        .ok_or_else(|| format!("pane {agent_id} not attached"))?;
    p.pty.write(data.as_bytes()).map_err(err)
}

#[tauri::command]
pub fn resize_pane(
    state: State<'_, AppState>,
    agent_id: String,
    cols: u16,
    rows: u16,
) -> CmdResult<()> {
    let ptys = lock(&state.ptys);
    let p = ptys
        .get(&agent_id)
        .ok_or_else(|| format!("pane {agent_id} not attached"))?;
    p.pty.resize(cols.max(1), rows.max(1)).map_err(err)
}

/// Close the agent's attach if it is still generation `gen` (from
/// `attach_pane`); a stale generation is a no-op.
#[tauri::command]
pub fn detach_pane(state: State<'_, AppState>, agent_id: String, gen: u64) {
    if state.detach_gen(&agent_id, gen) {
        eventlog::log(format!("detach {agent_id} gen {gen}"));
    } else {
        eventlog::log(format!("detach {agent_id} gen {gen} ignored (stale)"));
    }
}

/// Also remembers the agent as its workspace's last agent (persisted).
#[tauri::command]
pub fn set_focused_agent(app: AppHandle, state: State<'_, AppState>, agent_id: Option<String>) {
    state.set_focused_agent(agent_id, &mut AppSink(TauriHost(app)));
}

/// The board or Settings covers (or stops covering) the tabs.
#[tauri::command]
pub fn set_overlay_open(state: State<'_, AppState>, open: bool) {
    state.set_overlay_open(open);
}

#[tauri::command(async)]
pub fn stop_agent(app: AppHandle, state: State<'_, AppState>, agent_id: String) -> CmdResult<()> {
    let engine = app
        .try_state::<crate::tickets::engine::TicketEngine>()
        .map(|e| e.inner().clone());
    let r = state
        .stop_agent(&agent_id, &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"));
    if r.is_ok() {
        // A ticket's tab the owner stopped is no longer in progress.
        if let Some(e) = engine {
            // Its board confirms (terminal tabs; chat tabs end theirs as the turn stops).
            e.cancel_confirms(&agent_id);
            e.on_agent_event(&agent_id, crate::tickets::engine::AgentEvent::OwnerStopped);
        }
    }
    r
}

/// Kill the agent's session and delete it; emits `agent-removed`.
#[tauri::command(async)]
pub fn remove_agent(app: AppHandle, state: State<'_, AppState>, agent_id: String) -> CmdResult<()> {
    let engine = app
        .try_state::<crate::tickets::engine::TicketEngine>()
        .map(|e| e.inner().clone());
    let r = state
        .remove_agent(&agent_id, &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"));
    if r.is_ok() {
        // Closing a ticket's tab leaves it with no agent: block it (a no-op for other tabs).
        if let Some(e) = engine {
            // A closed terminal tab's board confirms end with it.
            e.cancel_confirms(&agent_id);
            let ev = crate::tickets::engine::AgentEvent::Exited {
                error: Some("tab closed".into()),
            };
            e.on_agent_event(&agent_id, ev);
        }
    }
    r
}

/// Rename (trimmed, 1–40 chars); emits `agent-updated`. Returns the agent.
#[tauri::command]
pub fn rename_agent(
    app: AppHandle,
    state: State<'_, AppState>,
    agent_id: String,
    name: String,
) -> CmdResult<AgentDto> {
    state
        .rename_agent(&agent_id, &name, &mut AppSink(TauriHost(app)))
        .map_err(|e| format!("{e:#}"))?;
    let store = lock(&state.store);
    store
        .agent(&AgentId(agent_id.clone()))
        .map(AgentDto::from)
        .ok_or_else(|| format!("unknown agent {agent_id}"))
}

/// Record the user's model choice for the agent (the UI calls this as it
/// types `/model <choice>`; `null` or `"default"` = Claude Code's default).
/// Persists and emits `agent-model` with the new `modelChoice`.
#[tauri::command]
pub fn set_model_choice(
    app: AppHandle,
    state: State<'_, AppState>,
    agent_id: String,
    choice: Option<String>,
) -> CmdResult<()> {
    let ev = crate::agent_model::set_choice(&state, &agent_id, choice.as_deref())
        .map_err(|e| format!("{e:#}"))?;
    app.emit("agent-model", ev).map_err(err)
}

/// Kill and relaunch the agent's session: Claude agents resume their Claude
/// session when known (`claude <flags> --resume <id>`, flags from Settings
/// plus `--model` for the agent's chosen model, else the default model);
/// shell agents get a login shell. Emits `agent-status` idle.
#[tauri::command(async)]
pub fn restart_agent(
    app: AppHandle,
    state: State<'_, AppState>,
    agent_id: String,
) -> CmdResult<()> {
    // The old Claude (and its board tools server) is going: so are its confirms.
    if let Some(e) = app.try_state::<crate::tickets::engine::TicketEngine>() {
        e.cancel_confirms(&agent_id);
    }
    restart_agent_for(&state, &agent_id, &mut AppSink(TauriHost(app))).map_err(|e| format!("{e:#}"))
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

/// QA build only: the page reports a `qa.eval` result back.
#[cfg(feature = "qa")]
#[tauri::command]
pub fn qa_result(
    results: State<'_, std::sync::Arc<crate::qa_driver::QaResults>>,
    id: u64,
    ok: bool,
    value: serde_json::Value,
) {
    results.deliver(id, ok, value);
}

/// `"<version> · <git sha>"`, or just the version when the sha is unknown.
pub fn version_string(version: &str, sha: Option<&str>) -> String {
    match sha.filter(|s| !s.is_empty()) {
        Some(sha) => format!("{version} · {sha}"),
        None => version.to_string(),
    }
}

/// App version plus the git commit it was built from (set by build.rs).
#[tauri::command]
pub fn app_version() -> String {
    version_string(env!("CARGO_PKG_VERSION"), option_env!("HMUX_GIT_SHA"))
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
    /// `"statusline" | "claude_code" | "desktop"`.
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

/// Latest plan usage, or `null` when none was ever observed.
#[tauri::command]
pub fn get_usage(state: State<'_, AppState>) -> Option<UsageDto> {
    state.usage().as_ref().map(UsageDto::from)
}

/// Usage history for the History view: this/last week, burn per local day
/// (`day_bounds_ms` = local midnights computed by the UI) and the verdict.
#[tauri::command]
pub fn get_usage_history(
    state: State<'_, AppState>,
    day_bounds_ms: Vec<i64>,
) -> crate::usage_history::analysis::UsageHistoryDto {
    state.usage_history_view(&day_bounds_ms, now_ms())
}

/// Poll state for the usage card ("next check in 4m").
#[tauri::command]
pub fn get_usage_status(poller: State<'_, Arc<Poller>>) -> UsageStatusDto {
    poller.status(now_ms())
}

/// ↻ Refresh: ask for a usage check now. `Err("next check in Ns")` inside
/// the 30 s floor or during backoff.
#[tauri::command]
pub fn refresh_usage(poller: State<'_, Arc<Poller>>) -> CmdResult<()> {
    poller.request_refresh(now_ms())
}

/// The usage card opened/closed; open counts as foreground for polling.
#[tauri::command]
pub fn set_usage_card_open(poller: State<'_, Arc<Poller>>, open: bool) {
    poller.set_card_open(open);
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> SettingsDto {
    state.settings()
}

/// Validate (font 10–20, flags ≤500 chars on one line; flags trimmed), save
/// atomically, apply, and emit `settings-changed` with the saved settings.
/// Toggling `hmuxStatusline` installs/uninstalls hmux's Claude Code
/// statusLine first (refused in dev builds; then nothing is saved).
/// Invalid input → `Err(message)`, nothing saved. Running agents are never
/// restarted; new flags apply to the next spawn/restart.
#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: SettingsDto,
) -> CmdResult<SettingsDto> {
    let backup = state.paths.statusline_backup.clone();
    // The opt-in Claude skill is installed first and put back if saving fails.
    let skill_was = state.settings().hmux_skill;
    let skill_toggled = skill_was != settings.hmux_skill;
    if skill_toggled {
        crate::claude_skill_setup::apply_for(crate::FLAVOR, settings.hmux_skill)
            .map_err(|e| format!("{e:#}"))?;
    }
    let theme_was = state.settings().theme;
    let saved = state
        .update_settings_with(settings, |enabled| {
            crate::statusline_setup::apply_for(crate::FLAVOR, &backup, enabled).map(|_| ())
        })
        .map_err(|e| {
            if skill_toggled {
                let _ = crate::claude_skill_setup::apply_for(crate::FLAVOR, skill_was);
            }
            format!("{e:#}")
        })?;
    if saved.theme != theme_was {
        crate::window_theme::apply(&app, &saved.theme);
    }
    let _ = app.emit("settings-changed", saved.clone());
    Ok(saved)
}

/// The UI reports whether the OS appearance is dark. Used when the theme
/// setting is `system`, so new Claude Code tabs launch with a matching theme.
#[tauri::command]
pub fn set_system_dark(state: State<'_, AppState>, dark: bool) {
    state.set_system_dark(dark);
}

/// `"prod"` or `"dev"` (the UI shows a DEV tag for dev builds).
#[tauri::command]
pub fn app_flavor() -> &'static str {
    crate::FLAVOR.as_str()
}

#[tauri::command]
pub fn hooks_status() -> HooksStatus {
    hooks_setup::status_for(crate::FLAVOR)
}

/// Re-run the hook installer (forced), then report the status. Refused in
/// dev builds, which never touch Claude Code's settings.
#[tauri::command]
pub fn reinstall_hooks() -> CmdResult<HooksStatus> {
    hooks_setup::install_for(crate::FLAVOR, true).map_err(|e| format!("{e:#}"))?;
    Ok(hooks_setup::status_for(crate::FLAVOR))
}

/// The ACP runtime (set at app setup).
fn acp(state: &AppState) -> CmdResult<&crate::acp_runtime::AcpRuntime> {
    state
        .acp
        .get()
        .ok_or_else(|| "Claude tabs are not ready".to_string())
}

/// Send a prompt (and attached files) to a Claude (ACP) tab, starting its
/// adapter if needed.
#[tauri::command(async)]
pub fn acp_prompt(
    app: AppHandle,
    state: State<'_, AppState>,
    agent_id: String,
    text: String,
    files: Option<Vec<String>>,
) -> CmdResult<()> {
    let files = files.unwrap_or_default();
    if text.trim().is_empty() && files.is_empty() {
        return Err("empty prompt".into());
    }
    if files.iter().any(|f| !std::path::Path::new(f).is_absolute()) {
        return Err("attached files must be absolute paths".into());
    }
    // The owner typing in a Blocked ticket's tab answers / resumes it. Only this
    // command (typed messages) tells the board; the engine's own prompts don't.
    if let Some(engine) = app.try_state::<crate::tickets::engine::TicketEngine>() {
        engine.on_owner_message(&agent_id, text.trim());
    }
    acp(&state)?
        .prompt_with_files(&agent_id, text.trim(), &files)
        .map_err(err)
}

/// The text of a Claude tab's newest assistant message.
#[tauri::command(async)]
pub fn acp_last_reply(state: State<'_, AppState>, agent_id: String) -> CmdResult<Option<String>> {
    Ok(acp(&state)?.last_reply(&agent_id))
}

/// Skip the auto-compact after this Claude tab's next turn (a handoff brief).
#[tauri::command(async)]
pub fn acp_hold_auto_compact(state: State<'_, AppState>, agent_id: String) -> CmdResult<()> {
    acp(&state)?.hold_auto_compact(&agent_id);
    Ok(())
}

/// Replace a Claude tab's session with a fresh one seeded with `brief`.
#[tauri::command(async)]
pub fn acp_rollover(state: State<'_, AppState>, agent_id: String, brief: String) -> CmdResult<()> {
    acp(&state)?.rollover(&agent_id, &brief).map_err(err)
}

/// Cancel a Claude tab's running turn.
#[tauri::command(async)]
pub fn acp_cancel(state: State<'_, AppState>, agent_id: String) -> CmdResult<()> {
    acp(&state)?.cancel(&agent_id);
    Ok(())
}

/// Messages typed while a Claude tab was busy, waiting for the turn to end.
#[tauri::command(async)]
pub fn acp_queue(
    state: State<'_, AppState>,
    agent_id: String,
) -> CmdResult<Vec<crate::acp_runtime::AcpQueued>> {
    Ok(acp(&state)?.queue(&agent_id))
}

/// Take a queued message out (to edit or drop it); `null` if it already went.
#[tauri::command(async)]
pub fn acp_unqueue(
    state: State<'_, AppState>,
    agent_id: String,
    id: u64,
) -> CmdResult<Option<crate::acp_runtime::AcpQueued>> {
    Ok(acp(&state)?.unqueue(&agent_id, id))
}

/// Send a queued message now: stops the running turn, then sends it.
#[tauri::command(async)]
pub fn acp_send_now(state: State<'_, AppState>, agent_id: String, id: u64) -> CmdResult<()> {
    acp(&state)?.send_now(&agent_id, id).map_err(err)
}

/// Answer a Claude tab's open permission request.
#[tauri::command(async)]
pub fn acp_permission(
    state: State<'_, AppState>,
    agent_id: String,
    request_id: String,
    option_id: String,
) -> CmdResult<()> {
    acp(&state)?
        .answer_permission(&agent_id, &request_id, &option_id)
        .map_err(err)
}

/// Answer a Claude tab's open question card: `accept` with the filled
/// fields, or `decline` (skipped).
#[tauri::command(async)]
pub fn acp_answer_question(
    state: State<'_, AppState>,
    agent_id: String,
    request_id: String,
    action: String,
    content: Option<serde_json::Value>,
) -> CmdResult<()> {
    let answer = question_answer(&action, content).map_err(err)?;
    acp(&state)?
        .answer_question(&agent_id, &request_id, answer)
        .map_err(err)
}

fn question_answer(
    action: &str,
    content: Option<serde_json::Value>,
) -> Result<crate::acp_runtime::QuestionAnswer, String> {
    use crate::acp_runtime::QuestionAnswer;
    match action {
        "accept" => Ok(QuestionAnswer::Accept(
            content.unwrap_or(serde_json::Value::Null),
        )),
        "decline" => Ok(QuestionAnswer::Decline),
        other => Err(format!("unknown answer action {other:?}")),
    }
}

#[derive(Serialize)]
pub struct AcpBlocksDto {
    pub blocks: Vec<crate::acp_runtime::ChatBlock>,
    pub next: usize,
}

/// A Claude tab's conversation from block `from`.
#[tauri::command(async)]
pub fn acp_blocks(
    state: State<'_, AppState>,
    agent_id: String,
    from: usize,
) -> CmdResult<AcpBlocksDto> {
    let (blocks, next) = acp(&state)?.blocks_page(&agent_id, from);
    Ok(AcpBlocksDto { blocks, next })
}

/// Load a Claude tab's stored conversation without a prompt (opened after a
/// relaunch); false when there is nothing to resume or it already runs.
#[tauri::command(async)]
pub fn acp_resume(state: State<'_, AppState>, agent_id: String) -> CmdResult<bool> {
    Ok(acp(&state)?.resume(&agent_id))
}

/// The subagents of a Claude tab, oldest first.
#[tauri::command(async)]
pub fn acp_subagents(
    state: State<'_, AppState>,
    agent_id: String,
) -> CmdResult<Vec<AcpSubagentDto>> {
    let infos = acp(&state)?.subagents(&agent_id);
    let store = lock(&state.store);
    Ok(infos
        .iter()
        .filter_map(|i| {
            store
                .agent(&AgentId(i.id.clone()))
                .map(|a| AcpSubagentDto::of(i, a))
        })
        .collect())
}

/// A Claude tab's background tasks, oldest first.
#[tauri::command(async)]
pub fn acp_bg_tasks(
    state: State<'_, AppState>,
    agent_id: String,
) -> CmdResult<Vec<crate::acp_runtime::bg_tasks::BgTask>> {
    Ok(acp(&state)?.bg_tasks(&agent_id))
}

/// Output of a background task from byte `from_offset`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BgOutputDto {
    pub text: String,
    pub offset: u64,
    /// Earlier output was left out (a long log is read from its end).
    pub skipped: bool,
}

#[tauri::command(async)]
pub fn acp_bg_task_output(
    state: State<'_, AppState>,
    agent_id: String,
    task_id: String,
    from_offset: u64,
) -> CmdResult<BgOutputDto> {
    let (text, offset, skipped) = acp(&state)?.bg_task_output(&agent_id, &task_id, from_offset)?;
    Ok(BgOutputDto {
        text,
        offset,
        skipped,
    })
}

/// Stop a running background task.
#[tauri::command(async)]
pub fn acp_bg_task_stop(
    state: State<'_, AppState>,
    agent_id: String,
    task_id: String,
) -> CmdResult<()> {
    acp(&state)?.stop_bg_task(&agent_id, &task_id)
}

/// Delete one of a Claude tab's subagents (by id or name); the lead is told.
#[tauri::command(async)]
pub fn acp_remove_subagent(
    state: State<'_, AppState>,
    lead_id: String,
    who: String,
) -> CmdResult<()> {
    acp(&state)?.remove_by_owner(&lead_id, &who).map_err(err)
}

/// The shared task list of the team a Claude tab leads (or belongs to).
#[tauri::command(async)]
pub fn acp_team_tasks(state: State<'_, AppState>, agent_id: String) -> CmdResult<Vec<TeamTaskDto>> {
    Ok(acp(&state)?
        .team_tasks(&agent_id)
        .map_err(err)?
        .into_iter()
        .map(TeamTaskDto::from)
        .collect())
}

/// A Claude tab's state.
#[tauri::command(async)]
pub fn acp_state(
    state: State<'_, AppState>,
    agent_id: String,
) -> CmdResult<crate::acp_runtime::AcpTabState> {
    Ok(acp(&state)?.state(&agent_id))
}

/// Start a Claude tab over: end its adapter and load the stored session again.
#[tauri::command(async)]
pub fn acp_reload(state: State<'_, AppState>, agent_id: String) -> CmdResult<()> {
    acp(&state)?.reload(&agent_id);
    Ok(())
}

/// The slash commands a Claude tab's adapter advertised.
#[tauri::command(async)]
pub fn acp_commands(
    state: State<'_, AppState>,
    agent_id: String,
) -> CmdResult<Vec<crate::acp_runtime::AcpCommand>> {
    Ok(acp(&state)?.commands(&agent_id))
}

/// The session config options (model, effort, ...) a Claude tab's adapter reported.
#[tauri::command(async)]
pub fn acp_config(
    state: State<'_, AppState>,
    agent_id: String,
) -> CmdResult<Vec<crate::acp_runtime::AcpConfigOption>> {
    Ok(acp(&state)?.config(&agent_id))
}

/// Set a Claude tab's config option (model, effort); only while the tab is idle.
#[tauri::command(async)]
pub fn acp_set_config(
    state: State<'_, AppState>,
    agent_id: String,
    config_id: String,
    value: String,
) -> CmdResult<()> {
    acp(&state)?
        .set_config(&agent_id, &config_id, &value)
        .map_err(|e| e.to_string())
}

/// Open a Terminal tab running the user's Claude Code (or `cursor-agent login`) so they can log in.
#[tauri::command(async)]
pub fn acp_login(
    state: State<'_, AppState>,
    workspace_id: String,
    acp_agent: Option<String>,
) -> CmdResult<AgentDto> {
    let path = hmux_core::paths::login_path();
    if acp_agent.as_deref() == Some("cursor") {
        let bin = crate::acp_runtime::launch::find_cursor_agent(
            Some(std::ffi::OsStr::new(&path)),
            dirs::home_dir().as_deref(),
        )
        .ok_or_else(|| "cursor-agent isn't installed".to_string())?;
        let id = state
            .open_cursor_login(&WorkspaceId(workspace_id), &bin)
            .map_err(|e| format!("{e:#}"))?;
        let store = lock(&state.store);
        return Ok(AgentDto::from(store.agent(&id).expect("just added")));
    }
    let claude = crate::acp_runtime::launch::find_claude(
        Some(std::ffi::OsStr::new(&path)),
        dirs::home_dir().as_deref(),
    )
    .ok_or_else(|| "Claude Code isn't installed".to_string())?;
    let id = state
        .open_claude_login(&WorkspaceId(workspace_id), &claude)
        .map_err(|e| format!("{e:#}"))?;
    let store = lock(&state.store);
    Ok(AgentDto::from(store.agent(&id).expect("just added")))
}

/// Whether `cursor-agent` is logged in. `Err` when it isn't installed.
#[tauri::command]
pub async fn cursor_auth_status() -> CmdResult<bool> {
    tauri::async_runtime::spawn_blocking(|| {
        let path = hmux_core::paths::login_path();
        crate::acp_runtime::cursor_auth::status(
            Some(std::ffi::OsStr::new(&path)),
            dirs::home_dir().as_deref(),
        )
        .map(|s| s == crate::acp_runtime::cursor_auth::AuthStatus::LoggedIn)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The models `cursor-agent models` offers. `Err` is `not_installed`,
/// `not_logged_in` or `failed`.
#[tauri::command]
pub async fn cursor_models() -> CmdResult<Vec<crate::acp_runtime::cursor_models::CursorModel>> {
    tauri::async_runtime::spawn_blocking(|| {
        let path = hmux_core::paths::login_path();
        crate::acp_runtime::cursor_models::list(
            Some(std::ffi::OsStr::new(&path)),
            dirs::home_dir().as_deref(),
        )
        .map_err(|e| e.kind().to_string())
    })
    .await
    .map_err(|_| "failed".to_string())?
}

/// The installed Claude Code, found with the login `PATH`.
fn claude_binary() -> CmdResult<std::path::PathBuf> {
    let path = hmux_core::paths::login_path();
    crate::acp_runtime::launch::find_claude(
        Some(std::ffi::OsStr::new(&path)),
        dirs::home_dir().as_deref(),
    )
    .ok_or_else(|| "Claude Code isn't installed".to_string())
}

/// Run `claude <args>` off the async runtime's threads.
async fn run_claude_auth(
    args: &'static [&'static str],
    timeout: std::time::Duration,
) -> CmdResult<std::process::Output> {
    let claude = claude_binary()?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::acp_runtime::auth::run_auth(&claude, args, timeout)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Run `claude auth status --json`.
async fn fetch_auth_status() -> CmdResult<crate::acp_runtime::auth::AuthStatus> {
    let out = run_claude_auth(
        &["auth", "status", "--json"],
        std::time::Duration::from_secs(10),
    )
    .await?;
    crate::acp_runtime::auth::parse_status(&String::from_utf8_lossy(&out.stdout))
}

/// The account hmux last saw. A change seen by `acp_auth_status` (a login in a
/// Terminal tab, or outside hmux) reloads every Claude tab.
static LAST_ACCOUNT: Mutex<Option<crate::acp_runtime::auth::Who>> = Mutex::new(None);

/// After hmux's own login/logout reloaded the tabs: remember the new account so
/// the next `acp_auth_status` doesn't reload them again.
async fn remember_account() {
    if let Ok(s) = fetch_auth_status().await {
        *lock(&LAST_ACCOUNT) = Some(crate::acp_runtime::auth::who(&s));
    }
}

/// Who Claude Code is logged in as. Reloads every Claude tab if that changed
/// since the last look.
#[tauri::command]
pub async fn acp_auth_status(
    state: State<'_, AppState>,
) -> CmdResult<crate::acp_runtime::auth::AuthStatus> {
    let s = fetch_auth_status().await?;
    let changed = {
        let mut last = lock(&LAST_ACCOUNT);
        let c = crate::acp_runtime::auth::account_changed(&last, &s);
        *last = Some(crate::acp_runtime::auth::who(&s));
        c
    };
    if changed {
        acp(&state)?.reload_all();
    }
    Ok(s)
}

/// Set while `claude auth login` or `logout` runs; one at a time app-wide.
static AUTH_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Run `claude auth login`; on success every Claude tab reloads with the new account.
#[tauri::command]
pub async fn acp_auth_login(
    state: State<'_, AppState>,
) -> CmdResult<crate::acp_runtime::auth::LoginOutcome> {
    let _busy = crate::acp_runtime::auth::BusyGuard::acquire(&AUTH_BUSY)?;
    let out = run_claude_auth(&["auth", "login"], std::time::Duration::from_secs(300)).await?;
    let outcome = crate::acp_runtime::auth::login_outcome(&out)?;
    if outcome == crate::acp_runtime::auth::LoginOutcome::Done {
        acp(&state)?.reload_all();
        remember_account().await;
    }
    Ok(outcome)
}

/// Run `claude auth logout`, then reload every Claude tab.
#[tauri::command]
pub async fn acp_auth_logout(state: State<'_, AppState>) -> CmdResult<()> {
    let _busy = crate::acp_runtime::auth::BusyGuard::acquire(&AUTH_BUSY)?;
    let out = run_claude_auth(&["auth", "logout"], std::time::Duration::from_secs(10)).await?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if e.is_empty() {
            "logout failed".into()
        } else {
            e
        });
    }
    acp(&state)?.reload_all();
    remember_account().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn acp_answer_question_rejects_unknown_action() {
        use crate::acp_runtime::QuestionAnswer;
        assert_eq!(
            super::question_answer("accept", Some(serde_json::json!({"question_0": "Blue"}))),
            Ok(QuestionAnswer::Accept(
                serde_json::json!({"question_0": "Blue"})
            ))
        );
        assert_eq!(
            super::question_answer("decline", None),
            Ok(QuestionAnswer::Decline)
        );
        assert_eq!(
            super::question_answer("cancel", None),
            Err("unknown answer action \"cancel\"".to_string())
        );
    }

    /// A sync Tauri command runs on the main thread. The Claude runtime takes its
    /// tabs lock inside event emits that wait for the main thread (tray refresh),
    /// so a main-thread command that takes the same lock deadlocks the whole app.
    #[test]
    fn every_acp_command_runs_off_the_main_thread() {
        let src = include_str!("commands.rs");
        let lines: Vec<&str> = src.lines().collect();
        let mut bad = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            let t = l.trim_start();
            // Also the commands that reach the runtime's stop/forget (they take its tabs lock).
            let reaches_runtime = [
                "pub fn stop_agent",
                "pub fn remove_agent",
                "pub fn restart_agent",
                "pub fn remove_workspace",
            ]
            .iter()
            .any(|n| t.starts_with(n));
            let is_sync_acp = t.starts_with("pub fn acp_") || reaches_runtime;
            if is_sync_acp {
                let attr = lines[..i]
                    .iter()
                    .rev()
                    .find(|x| x.trim_start().starts_with("#[tauri::command"))
                    .copied()
                    .unwrap_or("");
                if !attr.contains("async") {
                    bad.push(t.split('(').next().unwrap_or(t).to_string());
                }
            }
        }
        assert!(bad.is_empty(), "sync acp commands (main thread): {bad:?}");
    }

    #[test]
    fn reviewer_dto_attaches_to_ticket_tab() {
        let d = tempfile::tempdir().unwrap();
        let mut store = Store::load(&d.path().join("store.json")).unwrap();
        let ws = store.add_workspace("p", d.path()).unwrap().0;
        let lead = store.add_acp_agent(&ws, None, "claude").unwrap();
        let rv = store.add_acp_agent(&ws, None, "claude").unwrap();
        store
            .agent_mut(&rv)
            .and_then(|a| a.acp.as_mut())
            .unwrap()
            .review_of = Some(lead.0.clone());
        let dto = AgentDto::from(store.agent(&rv).unwrap());
        assert_eq!(dto.review_of.as_deref(), Some(lead.0.as_str()));
        assert_eq!(dto.parent_id, None);
        // Display only: the reviewer is still a lead, not a subagent.
        assert!(store.subagents_of(&lead).is_empty());
    }

    #[test]
    fn subagent_dto_flags_and_parent() {
        use crate::acp_runtime::subagents::SubagentInfo;
        use crate::acp_runtime::AcpTabState;
        let d = tempfile::tempdir().unwrap();
        let mut store = Store::load(&d.path().join("store.json")).unwrap();
        let ws = store.add_workspace("p", d.path()).unwrap().0;
        let lead = store.add_acp_agent(&ws, None, "claude").unwrap();
        let sub = store.add_acp_subagent(&ws, &lead, "tests").unwrap();
        let info = |state| SubagentInfo {
            id: sub.0.clone(),
            name: "tests".into(),
            state,
            origin_running: None,
            owner_touched: false,
            teammate: false,
            ended: false,
            tidied: false,
            worktree_branch: None,
        };
        let a = store.agent(&sub).unwrap();
        let running = AcpSubagentDto::of(&info(AcpTabState::Running), a);
        assert!(running.running && !running.needs_you);
        assert_eq!(running.agent.parent_id.as_deref(), Some(lead.0.as_str()));
        let card = AcpTabState::Permission {
            request_id: "1".into(),
            title: "t".into(),
            options: vec![],
        };
        let asking = AcpSubagentDto::of(&info(card), a);
        assert!(!asking.running && asking.needs_you);
        assert!(!AcpSubagentDto::of(&info(AcpTabState::Ready), a).running);
        let v = serde_json::to_value(&running).unwrap();
        assert_eq!(v["needsYou"], false);
        assert_eq!(v["agent"]["parentId"], lead.0.as_str());
        assert_eq!(v["teammate"], false);
        assert_eq!(v["ended"], false);
        assert!(v["worktreeBranch"].is_null());
        let mate = SubagentInfo {
            teammate: true,
            ended: true,
            worktree_branch: Some("hmux/x".into()),
            ..info(AcpTabState::Ready)
        };
        let v = serde_json::to_value(AcpSubagentDto::of(&mate, a)).unwrap();
        assert_eq!(
            (
                v["teammate"].as_bool(),
                v["ended"].as_bool(),
                v["worktreeBranch"].as_str()
            ),
            (Some(true), Some(true), Some("hmux/x"))
        );
    }

    use super::*;

    #[test]
    fn a_pasted_image_is_saved_under_the_data_dir() {
        let dir = tempfile::tempdir().unwrap();
        let path = save_pasted(dir.path(), "iVBORw==", "image/png").unwrap();
        assert!(path.starts_with(dir.path().join("pasted")));
        assert_eq!(path.extension().unwrap(), "png");
        assert_eq!(std::fs::read(&path).unwrap(), [137, 80, 78, 71]);
        let again = save_pasted(dir.path(), "iVBORw==", "image/jpeg").unwrap();
        assert_ne!(again, path, "each paste its own file");
        assert_eq!(again.extension().unwrap(), "jpg");
        assert!(save_pasted(dir.path(), "iVBORw==", "text/html").is_err());
        assert!(save_pasted(dir.path(), "not base64!", "image/png").is_err());
    }

    #[test]
    fn an_image_preview_is_a_data_url() {
        let dir = tempfile::tempdir().unwrap();
        let png = save_pasted(dir.path(), "iVBORw==", "image/png").unwrap();
        assert_eq!(
            preview_data_url(&png).unwrap(),
            "data:image/png;base64,iVBORw=="
        );
        let txt = dir.path().join("notes.txt");
        std::fs::write(&txt, "hi").unwrap();
        assert!(preview_data_url(&txt).is_err());
        assert!(preview_data_url(&dir.path().join("gone.png")).is_err());
    }

    #[test]
    fn open_url_allows_only_web_and_mail_links() {
        assert!(is_openable_url("https://tauri.app"));
        assert!(is_openable_url("HTTP://example.com"));
        assert!(is_openable_url("mailto:a@b.c"));
        assert!(!is_openable_url("file:///etc/passwd"));
        assert!(!is_openable_url("javascript:alert(1)"));
        assert!(!is_openable_url("/Applications/Calculator.app"));
    }

    #[test]
    fn agent_dto_includes_context_pct() {
        let mut a = Agent {
            id: hmux_core::ids::AgentId("a1".into()),
            workspace_id: hmux_core::ids::WorkspaceId("w1".into()),
            name: "x".into(),
            kind: AgentKind::Claude,
            session: "hmx-w1-a1".into(),
            claude_session_id: None,
            status: Status::Idle,
            status_changed_ms: 5,
            claude_active: false,
            model: None,
            model_id: None,
            model_choice: None,
            created_by: None,
            effort: None,
            effort_live: false,
            context_pct: Some(72),
            lead_pane: None,
            acp: None,
        };
        assert_eq!(
            serde_json::to_value(AgentDto::from(&a)).unwrap()["contextPct"],
            72
        );
        a.context_pct = Some(0);
        assert_eq!(
            serde_json::to_value(AgentDto::from(&a)).unwrap()["contextPct"],
            0,
            "0% is shown"
        );
        a.context_pct = None;
        assert!(serde_json::to_value(AgentDto::from(&a))
            .unwrap()
            .get("contextPct")
            .is_none());
    }

    #[test]
    fn prefill_text_must_be_plain_single_line_text() {
        assert!(validate_prefill("Tell the \"Review\" agent: ").is_ok());
        assert!(validate_prefill("").is_err());
        for bad in [
            "a\nb",
            "a\rb",
            "a\x1bb",
            "a\x7fb",
            "a\u{85}b",
            &"x".repeat(300),
        ] {
            assert!(validate_prefill(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn state_dto_marks_home() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let other = dir.path().join("other");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let mut store = Store::load(&dir.path().join("store.json")).unwrap();
        store.add_workspace("O", &other).unwrap();
        store.ensure_home(&home).unwrap();
        let dto = state_dto(&store);
        assert!(dto.workspaces[0].is_home);
        assert_eq!(dto.workspaces[0].name, "Home");
        assert!(!dto.workspaces[1].is_home);
    }

    #[test]
    fn workspace_dto_carries_groups() {
        use hmux_core::store::{Group, LayoutNode, SplitDir};
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(&dir.path().join("store.json")).unwrap();
        let ws = store.add_workspace("W", dir.path()).unwrap().0;
        let a = store.add_agent(&ws, Some("a"), AgentKind::Claude).unwrap();
        let b = store.add_agent(&ws, Some("b"), AgentKind::Claude).unwrap();
        assert!(state_dto(&store).workspaces[0].groups.is_empty());
        let group = Group {
            id: "g1".into(),
            tree: LayoutNode::Split {
                dir: SplitDir::Col,
                ratio: 0.5,
                a: Box::new(LayoutNode::Leaf { agent_id: a }),
                b: Box::new(LayoutNode::Leaf { agent_id: b }),
            },
        };
        store.set_groups(&ws, vec![group.clone()]).unwrap();
        let dto = state_dto(&store);
        assert_eq!(dto.workspaces[0].groups, vec![group]);
        let json = serde_json::to_value(&dto.workspaces[0]).unwrap();
        assert_eq!(json["groups"][0]["id"], "g1");
        assert_eq!(json["groups"][0]["tree"]["type"], "split");
        assert_eq!(json["groups"][0]["tree"]["dir"], "col");
    }

    #[test]
    fn state_dto_carries_visible_subagents() {
        use crate::subagents_runtime::{LeadSubs, Subagent};
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(&dir.path().join("store.json")).unwrap();
        let ws = store.add_workspace("W", dir.path()).unwrap().0;
        let lead = store
            .add_agent(&ws, Some("lead"), AgentKind::Claude)
            .unwrap();
        let mut dto = state_dto(&store);
        let s = Subagent {
            id: "a1".into(),
            agent_type: "general-purpose".into(),
            label: Some("Review".into()),
            started_ms: 5,
            running: true,
            last_tool: Some("Bash".into()),
            last_message: None,
            background: true,
            last_activity_ms: 5,
            finished_ms: None,
            transcript: None,
            stale_done: false,
        };
        let mut map = std::collections::HashMap::new();
        map.insert(
            lead.0.clone(),
            LeadSubs {
                session: "s".into(),
                all: vec![s.clone()],
                shown: vec![s],
                ..Default::default()
            },
        );
        fill_subagents(&mut dto, &map);
        let v = serde_json::to_value(&dto.workspaces[0].agents[0]).unwrap();
        assert_eq!(v["subagents"][0]["label"], "Review");
        assert_eq!(v["subagents"][0]["lastTool"], "Bash");
        assert!(
            v["subagents"][0].get("background").is_none(),
            "internal fields stay out of the DTO"
        );
    }

    #[test]
    fn state_dto_carries_teammates_only_for_leads_that_have_them() {
        use crate::teams_runtime::Teammate;
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(&dir.path().join("store.json")).unwrap();
        let ws = store.add_workspace("W", dir.path()).unwrap().0;
        let lead = store
            .add_agent(&ws, Some("lead"), AgentKind::Claude)
            .unwrap();
        let other = store
            .add_agent(&ws, Some("other"), AgentKind::Claude)
            .unwrap();
        let mut dto = state_dto(&store);
        let mut map = std::collections::HashMap::new();
        map.insert(
            lead.0.clone(),
            vec![Teammate {
                pane_id: "%1".into(),
                name: "alpha".into(),
                color: Some("blue".into()),
                status: hmux_core::status::Status::Running,
                done: false,
                active: false,
            }],
        );
        fill_teammates(&mut dto, &map);
        let agents = &dto.workspaces[0].agents;
        let l = serde_json::to_value(agents.iter().find(|a| a.id == lead.0).unwrap()).unwrap();
        assert_eq!(l["teammates"][0]["paneId"], "%1");
        assert_eq!(l["teammates"][0]["name"], "alpha");
        assert_eq!(l["teammates"][0]["status"], "running");
        let o = serde_json::to_value(agents.iter().find(|a| a.id == other.0).unwrap()).unwrap();
        assert!(o.get("teammates").is_none());
    }

    #[test]
    fn agent_dto_includes_effort() {
        let mut a = Agent {
            id: hmux_core::ids::AgentId("a1".into()),
            workspace_id: hmux_core::ids::WorkspaceId("w1".into()),
            name: "x".into(),
            kind: AgentKind::Claude,
            session: "hmx-w1-a1".into(),
            claude_session_id: None,
            status: Status::Idle,
            status_changed_ms: 5,
            claude_active: false,
            model: None,
            model_id: None,
            model_choice: None,
            created_by: None,
            effort: Some("xhigh".into()),
            effort_live: true,
            context_pct: None,
            lead_pane: None,
            acp: None,
        };
        assert_eq!(
            serde_json::to_value(AgentDto::from(&a)).unwrap()["effort"],
            "xhigh"
        );
        a.effort_live = false;
        assert!(
            serde_json::to_value(AgentDto::from(&a))
                .unwrap()
                .get("effort")
                .is_none(),
            "remembered but not reported now: hidden"
        );
    }

    #[test]
    fn agent_dto_includes_created_by() {
        let mut a = Agent {
            id: hmux_core::ids::AgentId("a1".into()),
            workspace_id: hmux_core::ids::WorkspaceId("w1".into()),
            name: "dev".into(),
            kind: AgentKind::Shell,
            session: "hmx-w1-a1".into(),
            claude_session_id: None,
            status: Status::Idle,
            status_changed_ms: 5,
            claude_active: false,
            model: None,
            model_id: None,
            model_choice: None,
            created_by: Some("agent 1".into()),
            effort: None,
            effort_live: false,
            context_pct: None,
            lead_pane: None,
            acp: None,
        };
        let v = serde_json::to_value(AgentDto::from(&a)).unwrap();
        assert_eq!(v["createdBy"], "agent 1");
        a.created_by = None;
        let v = serde_json::to_value(AgentDto::from(&a)).unwrap();
        assert!(
            v.get("createdBy").is_none(),
            "absent when not created by an agent"
        );
    }

    #[test]
    fn agent_dto_carries_claude_active_camel_case() {
        let a = Agent {
            id: hmux_core::ids::AgentId("a1".into()),
            workspace_id: hmux_core::ids::WorkspaceId("w1".into()),
            name: "zsh".into(),
            kind: AgentKind::Shell,
            session: "hmx-w1-a1".into(),
            claude_session_id: None,
            status: Status::Running,
            status_changed_ms: 5,
            claude_active: true,
            model: None,
            model_id: None,
            model_choice: None,
            created_by: None,
            effort: None,
            effort_live: false,
            context_pct: None,
            lead_pane: None,
            acp: None,
        };
        let v = serde_json::to_value(AgentDto::from(&a)).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"id": "a1", "name": "zsh", "status": "running", "kind": "shell",
                "statusChangedMs": 5, "claudeActive": true})
        );
    }

    #[test]
    fn agent_status_event_carries_claude_active() {
        let v = serde_json::to_value(crate::hooks_runtime::AgentStatusEvent {
            agent_id: "a1".into(),
            status: Status::Idle,
            claude_active: false,
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({"agentId": "a1", "status": "idle", "claudeActive": false})
        );
    }

    #[test]
    fn usage_dto_carries_the_source() {
        use hmux_core::usage::{Usage, UsageSource};
        let mk = |source| Usage {
            five_hour: None,
            seven_day: None,
            observed_ms: 5,
            source,
        };
        let v = serde_json::to_value(UsageDto::from(&mk(UsageSource::ClaudeCode))).unwrap();
        assert_eq!(v["source"], "claude_code");
        assert_eq!(v["observedMs"], 5);
        let v = serde_json::to_value(UsageDto::from(&mk(UsageSource::Statusline))).unwrap();
        assert_eq!(v["source"], "statusline");
    }

    #[test]
    fn settings_dto_is_camel_case_and_accepts_partial_input() {
        let v = serde_json::to_value(SettingsDto::default()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"claudeArgs": "", "banners": true, "sound": true, "fontSize": 13, "hmuxStatusline": false, "hmuxSkill": false, "usageMeter": true, "usageBackground": true, "usagePollMins": 1, "agentTeams": false, "claudeMode": "default", "cursorMode": "agent", "agentFolders": "same", "autoCompact": true, "autoCompactThreshold": 90, "useDefaultSettings": true, "theme": "dark"})
        );
        let d: SettingsDto =
            serde_json::from_value(serde_json::json!({"claudeArgs": "--x", "fontSize": 15}))
                .unwrap();
        assert_eq!(d.claude_args, "--x");
        assert_eq!(d.font_size, 15);
        assert!(d.banners && d.sound);
    }

    #[test]
    fn dto_is_camel_case() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(&dir.path().join("store.json")).unwrap();
        let ws = store.add_workspace("Scran", dir.path()).unwrap().0;
        store
            .add_agent(&ws, None, hmux_core::store::AgentKind::Claude)
            .unwrap();
        let v = serde_json::to_value(state_dto(&store)).unwrap();
        let w = &v["workspaces"][0];
        assert_eq!(w["name"], "Scran");
        assert!(w["path"].is_string());
        assert_eq!(w["agents"][0]["name"], "agent 1");
        assert_eq!(w["agents"][0]["status"], "idle");
        assert!(w["agents"][0]["id"].as_str().unwrap().starts_with('a'));
        assert_eq!(w["lastAgentId"], w["agents"][0]["id"]);
        assert_eq!(v["selectedWorkspaceId"], w["id"]);
    }

    #[test]
    fn version_string_with_and_without_sha() {
        assert_eq!(
            super::version_string("0.1.0", Some("abc1234")),
            "0.1.0 · abc1234"
        );
        assert_eq!(super::version_string("0.1.0", None), "0.1.0");
        assert_eq!(super::version_string("0.1.0", Some("")), "0.1.0");
    }

    #[test]
    fn git_status_unknown_workspace_errors() {
        let d = tempfile::tempdir().unwrap();
        let mut store = Store::load(&d.path().join("store.json")).unwrap();
        let ws = store.add_workspace("p", d.path()).unwrap().0;
        assert_eq!(
            workspace_path(&store, &ws.0).unwrap(),
            d.path().canonicalize().unwrap()
        );
        let e = workspace_path(&store, "w-nope").unwrap_err();
        assert!(e.contains("unknown workspace"), "{e}");
    }
}
