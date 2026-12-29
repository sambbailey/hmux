//! Git panel commands. Each resolves the workspace's folder, then runs the
//! blocking git work; callers run these off their async threads (the desktop
//! app's wrappers use `spawn_blocking`, the daemon runs them per request).

use hmux_core::ids::WorkspaceId;
use serde::{Deserialize, Serialize};

use crate::app_state::{lock, AppState};
use crate::git_panel;
use crate::host::Host;

/// The main-checkout folder of a workspace, resolved from the store.
pub fn workspace_dir(state: &AppState, id: &str) -> Result<std::path::PathBuf, String> {
    lock(&state.store)
        .workspace(&WorkspaceId(id.to_string()))
        .map(|w| w.path.clone())
        .ok_or_else(|| format!("unknown workspace {id}"))
}

/// Whether hmux may run git in the workspace's folder.
pub fn git_allowed(state: &AppState, id: &str) -> bool {
    lock(&state.store)
        .workspace(&WorkspaceId(id.to_string()))
        .is_some_and(hmux_core::trust::workspace_trusted)
}

/// [`workspace_dir`] for running git there: refused until the owner trusts
/// the project, whose `.git/config` can name programs for git to run.
fn git_dir(state: &AppState, id: &str) -> Result<std::path::PathBuf, String> {
    let dir = workspace_dir(state, id)?;
    if git_allowed(state, id) {
        Ok(dir)
    } else {
        Err("this folder is not trusted yet".to_string())
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GitLogDto {
    pub commits: Vec<crate::git_panel::CommitDto>,
    pub total: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusArgs {
    pub workspace_id: String,
}

pub fn git_status<H: Host>(
    host: &H,
    a: GitStatusArgs,
) -> Result<Option<crate::git_panel::GitStatusDto>, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let workspace_id = a.workspace_id;
    let _ = &workspace_id;
    git_panel::status(&dir)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitLogArgs {
    pub workspace_id: String,
    pub limit: u32,
    /// The branch's whole history (the Git pane); off: only the commits not pushed yet.
    #[serde(default)]
    pub all: bool,
}

pub fn git_log<H: Host>(host: &H, a: GitLogArgs) -> Result<GitLogDto, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitLogArgs {
        workspace_id,
        limit,
        all,
    } = a;
    let _ = &workspace_id;
    let log = if all {
        git_panel::log_branch(&dir, limit)
    } else {
        git_panel::log_ahead(&dir, limit)
    };
    log.map(|(commits, total)| GitLogDto { commits, total })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitGraphArgs {
    pub workspace_id: String,
    pub limit: u32,
}

pub fn git_graph<H: Host>(
    host: &H,
    a: GitGraphArgs,
) -> Result<Option<crate::git_panel::GraphDto>, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitGraphArgs {
        workspace_id,
        limit,
    } = a;
    let _ = &workspace_id;
    git_panel::graph(&dir, limit.clamp(1, 5000))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitFilesArgs {
    pub workspace_id: String,
    pub hash: String,
}

pub fn git_commit_files<H: Host>(
    host: &H,
    a: GitCommitFilesArgs,
) -> Result<Vec<crate::tickets::commands::FileChangeDto>, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitCommitFilesArgs { workspace_id, hash } = a;
    let _ = &workspace_id;
    git_panel::commit_files(&dir, &hash)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitLastCommitArgs {
    pub workspace_id: String,
}

pub fn git_last_commit<H: Host>(
    host: &H,
    a: GitLastCommitArgs,
) -> Result<Option<crate::git_panel::LastCommitDto>, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let workspace_id = a.workspace_id;
    let _ = &workspace_id;
    git_panel::last_commit(&dir)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitUndoCommitArgs {
    pub workspace_id: String,
    pub hash: String,
}

/// A commit the linked remote already has can't be taken back or amended; the
/// message names that remote.
fn refuse_sent<H: Host>(host: &H, workspace_id: &str, dir: &std::path::Path) -> Result<(), String> {
    let name = crate::link::link_of(host, workspace_id).map(|l| l.remote_name);
    match name {
        Some(name) if git_panel::last_commit(dir)?.is_some_and(|l| l.sent && !l.pushed) => {
            Err(format!("the last commit is already sent to {name}"))
        }
        _ => Ok(()),
    }
}

pub fn git_undo_commit<H: Host>(
    host: &H,
    a: GitUndoCommitArgs,
) -> Result<crate::git_panel::UndoDto, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitUndoCommitArgs { workspace_id, hash } = a;
    refuse_sent(host, &workspace_id, &dir)?;
    git_panel::with_write_lock(&workspace_id, || git_panel::undo_commit(&dir, &hash))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRedoCommitArgs {
    pub workspace_id: String,
    pub hash: String,
}

pub fn git_redo_commit<H: Host>(host: &H, a: GitRedoCommitArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitRedoCommitArgs { workspace_id, hash } = a;
    git_panel::with_write_lock(&workspace_id, || git_panel::redo_commit(&dir, &hash))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitAmendArgs {
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub message: String,
}

pub fn git_amend<H: Host>(host: &H, a: GitAmendArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitAmendArgs {
        workspace_id,
        paths,
        message,
    } = a;
    refuse_sent(host, &workspace_id, &dir)?;
    git_panel::with_write_lock(&workspace_id, || git_panel::amend(&dir, &paths, &message))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFetchArgs {
    pub workspace_id: String,
}

pub fn git_fetch<H: Host>(host: &H, a: GitFetchArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let workspace_id = a.workspace_id;
    let _ = &workspace_id;
    git_panel::fetch(&dir)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPullArgs {
    pub workspace_id: String,
}

pub fn git_pull<H: Host>(host: &H, a: GitPullArgs) -> Result<u32, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let workspace_id = a.workspace_id;
    git_panel::with_write_lock(&workspace_id, || git_panel::pull(&dir))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDeleteBranchArgs {
    pub workspace_id: String,
    pub name: String,
}

pub fn git_delete_branch<H: Host>(host: &H, a: GitDeleteBranchArgs) -> Result<String, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitDeleteBranchArgs { workspace_id, name } = a;
    git_panel::with_write_lock(&workspace_id, || git_panel::delete_branch(&dir, &name))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDeleteBranchesArgs {
    pub workspace_id: String,
    pub names: Vec<String>,
}

pub fn git_delete_branches<H: Host>(
    host: &H,
    a: GitDeleteBranchesArgs,
) -> Result<Vec<crate::git_panel::BranchDeleteResult>, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitDeleteBranchesArgs {
        workspace_id,
        names,
    } = a;
    git_panel::with_write_lock(&workspace_id, || {
        Ok(git_panel::delete_branches(&dir, &names))
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitMergePreviewArgs {
    pub workspace_id: String,
    pub source: String,
}

pub fn git_merge_preview<H: Host>(
    host: &H,
    a: GitMergePreviewArgs,
) -> Result<crate::git_panel::MergePreview, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitMergePreviewArgs {
        workspace_id,
        source,
    } = a;
    let _ = &workspace_id;
    git_panel::merge_preview(&dir, &source)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitMergeBranchArgs {
    pub workspace_id: String,
    pub source: String,
}

pub fn git_merge_branch<H: Host>(
    host: &H,
    a: GitMergeBranchArgs,
) -> Result<crate::git_panel::MergeResult, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitMergeBranchArgs {
        workspace_id,
        source,
    } = a;
    git_panel::with_write_lock(&workspace_id, || git_panel::merge_branch(&dir, &source))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitMergeStatusArgs {
    pub workspace_id: String,
}

pub fn git_merge_status<H: Host>(
    host: &H,
    a: GitMergeStatusArgs,
) -> Result<Option<Vec<String>>, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let workspace_id = a.workspace_id;
    let _ = &workspace_id;
    git_panel::merge_in_progress(&dir)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitMergeAbortArgs {
    pub workspace_id: String,
}

pub fn git_merge_abort<H: Host>(host: &H, a: GitMergeAbortArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let workspace_id = a.workspace_id;
    git_panel::with_write_lock(&workspace_id, || git_panel::merge_abort(&dir))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStashListArgs {
    pub workspace_id: String,
}

pub fn git_stash_list<H: Host>(
    host: &H,
    a: GitStashListArgs,
) -> Result<Vec<crate::git_panel::StashDto>, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let workspace_id = a.workspace_id;
    let _ = &workspace_id;
    git_panel::stash_list(&dir)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStashApplyArgs {
    pub workspace_id: String,
    pub hash: String,
    pub pop: bool,
}

pub fn git_stash_apply<H: Host>(
    host: &H,
    a: GitStashApplyArgs,
) -> Result<crate::git_panel::MergeResult, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitStashApplyArgs {
        workspace_id,
        hash,
        pop,
    } = a;
    git_panel::with_write_lock(&workspace_id, || git_panel::stash_apply(&dir, &hash, pop))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStashDropArgs {
    pub workspace_id: String,
    pub hash: String,
}

pub fn git_stash_drop<H: Host>(host: &H, a: GitStashDropArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitStashDropArgs { workspace_id, hash } = a;
    git_panel::with_write_lock(&workspace_id, || git_panel::stash_drop(&dir, &hash))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRenameBranchArgs {
    pub workspace_id: String,
    pub old: String,
    pub new: String,
}

pub fn git_rename_branch<H: Host>(host: &H, a: GitRenameBranchArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitRenameBranchArgs {
        workspace_id,
        old,
        new,
    } = a;
    git_panel::with_write_lock(&workspace_id, || git_panel::rename_branch(&dir, &old, &new))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDeleteRemoteBranchArgs {
    pub workspace_id: String,
    pub name: String,
}

pub fn git_delete_remote_branch<H: Host>(
    host: &H,
    a: GitDeleteRemoteBranchArgs,
) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitDeleteRemoteBranchArgs { workspace_id, name } = a;
    git_panel::with_write_lock(&workspace_id, || {
        git_panel::delete_remote_branch(&dir, &name)
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitRestoreBranchArgs {
    pub workspace_id: String,
    pub name: String,
    pub hash: String,
}

pub fn git_restore_branch<H: Host>(host: &H, a: GitRestoreBranchArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitRestoreBranchArgs {
        workspace_id,
        name,
        hash,
    } = a;
    git_panel::with_write_lock(&workspace_id, || {
        git_panel::restore_branch(&dir, &name, &hash)
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSwitchBranchArgs {
    pub workspace_id: String,
    pub name: String,
    pub create: bool,
    #[serde(default)]
    pub start: Option<String>,
}

pub fn git_switch_branch<H: Host>(host: &H, a: GitSwitchBranchArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitSwitchBranchArgs {
        workspace_id,
        name,
        create,
        start,
    } = a;
    git_panel::with_write_lock(&workspace_id, || {
        git_panel::switch_branch(&dir, &name, create, start.as_deref())
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitFileDiffArgs {
    pub workspace_id: String,
    pub path: String,
}

pub fn git_file_diff<H: Host>(
    host: &H,
    a: GitFileDiffArgs,
) -> Result<crate::git_panel::FileDiffDto, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitFileDiffArgs { workspace_id, path } = a;
    let _ = &workspace_id;
    git_panel::file_diff(&dir, &path)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitArgs {
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub message: String,
}

pub fn git_commit<H: Host>(host: &H, a: GitCommitArgs) -> Result<(), String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let GitCommitArgs {
        workspace_id,
        paths,
        message,
    } = a;
    git_panel::with_write_lock(&workspace_id, || git_panel::commit(&dir, &paths, &message))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPushArgs {
    pub workspace_id: String,
}

pub fn git_push<H: Host>(host: &H, a: GitPushArgs) -> Result<crate::git_panel::PushResult, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let workspace_id = a.workspace_id;
    git_panel::with_write_lock(&workspace_id, || git_panel::push(&dir))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitSuggestMessageArgs {
    pub workspace_id: String,
    pub paths: Vec<String>,
    pub context: Option<String>,
}

/// A commit message for `paths`, written by the machine's Claude Code.
pub fn git_suggest_message<H: Host>(host: &H, a: GitSuggestMessageArgs) -> Result<String, String> {
    let dir = git_dir(host.state(), &a.workspace_id)?;
    let claude = claude_binary()?;
    let path_env = hmux_core::paths::login_path();
    let input = git_panel::message_input(&dir, &a.paths, a.context.as_deref())?;
    git_panel::ask_claude(&claude, &dir, &input, &path_env)
}

/// The installed Claude Code, found with the login `PATH`.
pub fn claude_binary() -> Result<std::path::PathBuf, String> {
    let path = hmux_core::paths::login_path();
    crate::acp_runtime::launch::find_claude(
        Some(std::ffi::OsStr::new(&path)),
        dirs::home_dir().as_deref(),
    )
    .ok_or_else(|| "Claude Code isn't installed".to_string())
}
