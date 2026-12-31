//! `#[tauri::command]` handlers. Names are exact — the UI relies on them.

use std::path::PathBuf;

use hmux_core::job::Job;
use hmux_core::store::{AgentKind, Group, SimChoice, SimTab};
use hmux_runtime::simulators::SimListDto;
use hmux_runtime::term_control::TermUse;
use serde_json::{json, Value};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager};

use crate::app_state::AppState;
use crate::eventlog;
use crate::hooks_setup::HooksStatus;
use crate::tauri_host::TauriHost;
use crate::usage_poller::UsageStatusDto;
use hmux_runtime::host::Host;

use hmux_runtime::api;
pub use hmux_runtime::dto::*;

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
pub fn get_state(app: AppHandle) -> CmdResult<StateDto> {
    api::get_state(&TauriHost(app), api::NoArgs {})
}

/// A banner a remote's daemon raised (`remote-banner`), shown by this
/// machine's notification center. The daemon already applied its own
/// banner and sound settings.
#[tauri::command]
pub fn show_banner(
    app: AppHandle,
    agent_id: String,
    title: String,
    body: String,
    sound: bool,
    tone: Option<serde_json::Value>,
    ticket: Option<hmux_runtime::notify::TicketRef>,
) {
    let banner = hmux_runtime::notify::Banner {
        agent_id,
        title,
        body,
        sound,
        tone: hmux_runtime::notify::Tone::read(&tone.unwrap_or_default()),
        ticket,
        needs_owner: None,
    };
    deliver_banner(&app, banner);
}

fn deliver_banner<R: tauri::Runtime>(app: &AppHandle<R>, banner: hmux_runtime::notify::Banner) {
    if let Some(state) = app.try_state::<AppState>() {
        state.notifier.notify(banner);
    } else if let Some(notifier) = app.try_state::<crate::ClientNotifier>() {
        notifier.notify(banner);
    }
}

/// Where the page finds its runtime when that is a server on this machine.
#[derive(serde::Serialize)]
pub struct ServerConnection {
    pub port: u16,
    pub token: String,
}

/// What [`server_connection`] rejects with: a code and the log in client mode.
#[cfg(target_os = "macos")]
type ConnectionError = Box<crate::start_error::StartError>;
#[cfg(not(target_os = "macos"))]
type ConnectionError = String;

/// The server hmux QA is a client of, once it answers (off the UI thread, and
/// up to 15 s after the app started, lost it or tried again, less when another
/// program has its port); None when the runtime is in the app.
#[tauri::command]
pub async fn server_connection(
    app: AppHandle,
) -> Result<Option<ServerConnection>, ConnectionError> {
    #[cfg(target_os = "macos")]
    if let (Some(client), Some(installed)) = (
        app.try_state::<std::sync::Arc<crate::server_link::Client>>(),
        app.try_state::<std::sync::Arc<crate::server_link::Installed>>(),
    ) {
        let (client, installed) = (client.inner().clone(), installed.inner().clone());
        let wait = std::time::Duration::from_secs(15);
        let answer = tauri::async_runtime::spawn_blocking(move || {
            client
                .connection_unless(wait, crate::start_error::port_is_taken)
                .map_err(|why| Box::new(crate::start_error::describe(&client, &installed, why)))
        })
        .await;
        let (port, token) = match answer {
            Ok(answer) => answer?,
            Err(e) => {
                let facts = crate::start_error::Facts {
                    message: err(e),
                    ..Default::default()
                };
                let nobody = |_| String::new();
                return Err(Box::new(crate::start_error::start_error(facts, nobody)));
            }
        };
        return Ok(Some(ServerConnection { port, token }));
    }
    let _ = app;
    Ok(None)
}

/// "Try again": install the server anew, and ask an older one to restart once
/// more. Does nothing during a stop or another install.
#[tauri::command]
pub async fn server_retry(app: AppHandle) -> CmdResult<()> {
    #[cfg(target_os = "macos")]
    if let (Some(client), Some(installed)) = (
        app.try_state::<std::sync::Arc<crate::server_link::Client>>(),
        app.try_state::<std::sync::Arc<crate::server_link::Installed>>(),
    ) {
        let (client, installed) = (client.inner().clone(), installed.inner().clone());
        return off_main(move || {
            client.retry(|| crate::server_link::install(installed.method, &installed.spec));
            Ok(())
        })
        .await;
    }
    let _ = app;
    Ok(())
}

/// System Settings › Login Items, where the server is switched on.
#[tauri::command]
pub fn open_login_items() {
    #[cfg(target_os = "macos")]
    crate::server_agent::open_login_items();
}

/// Show the server's log in Finder.
#[tauri::command]
pub async fn show_server_log(app: AppHandle) -> CmdResult<()> {
    #[cfg(target_os = "macos")]
    if let Some(client) = app.try_state::<std::sync::Arc<crate::server_link::Client>>() {
        use tauri_plugin_opener::OpenerExt;
        let log = client.log();
        // Not written yet: its folder says as much.
        let path = if log.exists() {
            log.to_path_buf()
        } else {
            log.parent().unwrap_or(log).to_path_buf()
        };
        // It calls NSWorkspace: that stays on the main thread.
        let (tx, rx) = std::sync::mpsc::channel();
        let opener = app.clone();
        app.run_on_main_thread(move || {
            let _ = tx.send(opener.opener().reveal_item_in_dir(&path).map_err(err));
        })
        .map_err(err)?;
        return off_main(move || rx.recv().map_err(err)?).await;
    }
    let _ = app;
    Ok(())
}

/// The start screen's "Quit hmux".
#[tauri::command]
pub fn quit_app(app: AppHandle) {
    eventlog::log("quit requested from the page");
    crate::lifecycle::quit(&app, crate::lifecycle::Reason::Screen);
}

/// Settings › Sound: play `sound` (`pop`, `knock`, `system`) now, on this machine.
#[tauri::command]
pub fn preview_alert_sound(sound: String) {
    hmux_runtime::notify::play_sound(&sound);
}

/// The folders inside `path` on this machine (the daemon serves it for the
/// remote folder browser).
#[tauri::command]
pub fn fs_list(app: AppHandle, path: String) -> CmdResult<api::FsListing> {
    api::fs_list(&TauriHost(app), api::FsListArgs { path })
}

/// Show a teammate in the lead's terminal (select + zoom its pane), or with
/// no `pane_id` return to the lead (unzoomed).
#[tauri::command]
pub fn focus_teammate(app: AppHandle, agent_id: String, pane_id: Option<String>) -> CmdResult<()> {
    api::focus_teammate(
        &TauriHost(app),
        api::FocusTeammateArgs { agent_id, pane_id },
    )
}

/// Type `text` into the agent's lead pane without pressing Enter (the pane
/// needs no attached view). Used by "Message via lead".
#[tauri::command]
pub fn prefill_lead(app: AppHandle, agent_id: String, text: String) -> CmdResult<()> {
    api::prefill_lead(&TauriHost(app), api::PrefillLeadArgs { agent_id, text })
}

/// A slice of a background subagent's transcript, from byte `from_offset`.
#[tauri::command]
pub fn subagent_transcript(
    app: AppHandle,
    agent_id: String,
    sub_id: String,
    from_offset: Option<u64>,
) -> CmdResult<crate::subagent_transcript::Chunk> {
    api::subagent_transcript(
        &TauriHost(app),
        api::SubagentTranscriptArgs {
            agent_id,
            sub_id,
            from_offset,
        },
    )
}

/// What each working subagent of this lead did last, and how long ago it was heard from.
#[tauri::command]
pub fn agent_activity(
    app: AppHandle,
    agent_id: String,
) -> CmdResult<Vec<hmux_runtime::heat::ActivityRow>> {
    api::agent_activity(&TauriHost(app), api::AgentActivityArgs { agent_id })
}

/// Run blocking git work off the async runtime's threads.
async fn git_blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
}

/// Branch, ahead/behind and changed files of the workspace's main checkout;
/// `None` when it is not a git repo.
#[tauri::command]
pub async fn git_status(
    app: AppHandle,
    workspace_id: String,
) -> CmdResult<Option<crate::git_panel::GitStatusDto>> {
    git_blocking(move || api::git_status(&TauriHost(app), api::GitStatusArgs { workspace_id }))
        .await
}

/// Unpushed commits (newest first, at most `limit`) and the total.
#[tauri::command]
pub async fn git_log(
    app: AppHandle,
    workspace_id: String,
    limit: u32,
    all: Option<bool>,
) -> CmdResult<api::GitLogDto> {
    git_blocking(move || {
        api::git_log(
            &TauriHost(app),
            api::GitLogArgs {
                workspace_id,
                limit,
                all: all.unwrap_or(false),
            },
        )
    })
    .await
}

/// All branches and tags plus the newest `limit` commits, for the Git view.
#[tauri::command]
pub async fn git_graph(
    app: AppHandle,
    workspace_id: String,
    limit: u32,
) -> CmdResult<Option<crate::git_panel::GraphDto>> {
    git_blocking(move || {
        api::git_graph(
            &TauriHost(app),
            api::GitGraphArgs {
                workspace_id,
                limit,
            },
        )
    })
    .await
}

/// Files one commit changed, with both sides' text.
#[tauri::command]
pub async fn git_commit_files(
    app: AppHandle,
    workspace_id: String,
    hash: String,
) -> CmdResult<Vec<crate::tickets::commands::FileChangeDto>> {
    git_blocking(move || {
        api::git_commit_files(
            &TauriHost(app),
            api::GitCommitFilesArgs { workspace_id, hash },
        )
    })
    .await
}

/// The checked-out branch's newest commit (for Undo); `None` when not a repo or empty.
#[tauri::command]
pub async fn git_last_commit(
    app: AppHandle,
    workspace_id: String,
) -> CmdResult<Option<crate::git_panel::LastCommitDto>> {
    git_blocking(move || {
        api::git_last_commit(&TauriHost(app), api::GitLastCommitArgs { workspace_id })
    })
    .await
}

/// Undo the last commit (it must still be `hash` and not pushed).
#[tauri::command]
pub async fn git_undo_commit(
    app: AppHandle,
    workspace_id: String,
    hash: String,
) -> CmdResult<crate::git_panel::UndoDto> {
    git_blocking(move || {
        api::git_undo_commit(
            &TauriHost(app),
            api::GitUndoCommitArgs { workspace_id, hash },
        )
    })
    .await
}

/// Put an undone commit back while HEAD is still its parent.
#[tauri::command]
pub async fn git_redo_commit(app: AppHandle, workspace_id: String, hash: String) -> CmdResult<()> {
    git_blocking(move || {
        api::git_redo_commit(
            &TauriHost(app),
            api::GitRedoCommitArgs { workspace_id, hash },
        )
    })
    .await
}

/// Fold the given paths and message into the last (unpushed) commit.
#[tauri::command]
pub async fn git_amend(
    app: AppHandle,
    workspace_id: String,
    paths: Vec<String>,
    message: String,
) -> CmdResult<()> {
    git_blocking(move || {
        api::git_amend(
            &TauriHost(app),
            api::GitAmendArgs {
                workspace_id,
                paths,
                message,
            },
        )
    })
    .await
}

/// Fetch from every remote (prune); files are never touched.
#[tauri::command]
pub async fn git_fetch(app: AppHandle, workspace_id: String) -> CmdResult<()> {
    git_blocking(move || api::git_fetch(&TauriHost(app), api::GitFetchArgs { workspace_id })).await
}

/// Fast-forward to the upstream; returns how many commits came in.
#[tauri::command]
pub async fn git_pull(app: AppHandle, workspace_id: String) -> CmdResult<u32> {
    git_blocking(move || api::git_pull(&TauriHost(app), api::GitPullArgs { workspace_id })).await
}

/// Delete local branch `name`; returns its tip for Undo.
#[tauri::command]
pub async fn git_delete_branch(
    app: AppHandle,
    workspace_id: String,
    name: String,
) -> CmdResult<String> {
    git_blocking(move || {
        api::git_delete_branch(
            &TauriHost(app),
            api::GitDeleteBranchArgs { workspace_id, name },
        )
    })
    .await
}

/// Delete several local branches; per-branch failures are reported, not fatal.
#[tauri::command]
pub async fn git_delete_branches(
    app: AppHandle,
    workspace_id: String,
    names: Vec<String>,
) -> CmdResult<Vec<crate::git_panel::BranchDeleteResult>> {
    git_blocking(move || {
        api::git_delete_branches(
            &TauriHost(app),
            api::GitDeleteBranchesArgs {
                workspace_id,
                names,
            },
        )
    })
    .await
}

/// What merging `source` into the checked-out branch would do.
#[tauri::command]
pub async fn git_merge_preview(
    app: AppHandle,
    workspace_id: String,
    source: String,
) -> CmdResult<crate::git_panel::MergePreview> {
    git_blocking(move || {
        api::git_merge_preview(
            &TauriHost(app),
            api::GitMergePreviewArgs {
                workspace_id,
                source,
            },
        )
    })
    .await
}

/// Merge `source` into the checked-out branch; conflicts are returned, not failed.
#[tauri::command]
pub async fn git_merge_branch(
    app: AppHandle,
    workspace_id: String,
    source: String,
) -> CmdResult<crate::git_panel::MergeResult> {
    git_blocking(move || {
        api::git_merge_branch(
            &TauriHost(app),
            api::GitMergeBranchArgs {
                workspace_id,
                source,
            },
        )
    })
    .await
}

/// Conflicted files of a merge still in progress, if any.
#[tauri::command]
pub async fn git_merge_status(
    app: AppHandle,
    workspace_id: String,
) -> CmdResult<Option<Vec<String>>> {
    git_blocking(move || {
        api::git_merge_status(&TauriHost(app), api::GitMergeStatusArgs { workspace_id })
    })
    .await
}

/// `git merge --abort`.
#[tauri::command]
pub async fn git_merge_abort(app: AppHandle, workspace_id: String) -> CmdResult<()> {
    git_blocking(move || {
        api::git_merge_abort(&TauriHost(app), api::GitMergeAbortArgs { workspace_id })
    })
    .await
}

/// The stash stack, newest first.
#[tauri::command]
pub async fn git_stash_list(
    app: AppHandle,
    workspace_id: String,
) -> CmdResult<Vec<crate::git_panel::StashDto>> {
    git_blocking(move || {
        api::git_stash_list(&TauriHost(app), api::GitStashListArgs { workspace_id })
    })
    .await
}

/// Apply (`pop` false) or pop the stash commit `hash`; conflicts are returned.
#[tauri::command]
pub async fn git_stash_apply(
    app: AppHandle,
    workspace_id: String,
    hash: String,
    pop: bool,
) -> CmdResult<crate::git_panel::MergeResult> {
    git_blocking(move || {
        api::git_stash_apply(
            &TauriHost(app),
            api::GitStashApplyArgs {
                workspace_id,
                hash,
                pop,
            },
        )
    })
    .await
}

/// Drop the stash commit `hash`.
#[tauri::command]
pub async fn git_stash_drop(app: AppHandle, workspace_id: String, hash: String) -> CmdResult<()> {
    git_blocking(move || {
        api::git_stash_drop(
            &TauriHost(app),
            api::GitStashDropArgs { workspace_id, hash },
        )
    })
    .await
}

/// Rename local branch `old` to `new`.
#[tauri::command]
pub async fn git_rename_branch(
    app: AppHandle,
    workspace_id: String,
    old: String,
    new: String,
) -> CmdResult<()> {
    git_blocking(move || {
        api::git_rename_branch(
            &TauriHost(app),
            api::GitRenameBranchArgs {
                workspace_id,
                old,
                new,
            },
        )
    })
    .await
}

/// Delete a branch on its remote (`origin/feat/x`).
#[tauri::command]
pub async fn git_delete_remote_branch(
    app: AppHandle,
    workspace_id: String,
    name: String,
) -> CmdResult<()> {
    git_blocking(move || {
        api::git_delete_remote_branch(
            &TauriHost(app),
            api::GitDeleteRemoteBranchArgs { workspace_id, name },
        )
    })
    .await
}

/// Recreate a deleted branch at `hash`.
#[tauri::command]
pub async fn git_restore_branch(
    app: AppHandle,
    workspace_id: String,
    name: String,
    hash: String,
) -> CmdResult<()> {
    git_blocking(move || {
        api::git_restore_branch(
            &TauriHost(app),
            api::GitRestoreBranchArgs {
                workspace_id,
                name,
                hash,
            },
        )
    })
    .await
}

/// Switch the main checkout to `name` (creating it from `start`, default HEAD, when `create`).
#[tauri::command]
pub async fn git_switch_branch(
    app: AppHandle,
    workspace_id: String,
    name: String,
    create: bool,
    start: Option<String>,
) -> CmdResult<()> {
    git_blocking(move || {
        api::git_switch_branch(
            &TauriHost(app),
            api::GitSwitchBranchArgs {
                workspace_id,
                name,
                create,
                start,
            },
        )
    })
    .await
}

/// Claude writes a commit message for the checked `paths` (`context`: the ticket, if any).
#[tauri::command]
pub async fn git_suggest_message(
    app: AppHandle,
    workspace_id: String,
    paths: Vec<String>,
    context: Option<String>,
) -> CmdResult<String> {
    git_blocking(move || {
        api::git_suggest_message(
            &TauriHost(app),
            api::GitSuggestMessageArgs {
                workspace_id,
                paths,
                context,
            },
        )
    })
    .await
}

/// Old and new text of one changed file.
#[tauri::command]
pub async fn git_file_diff(
    app: AppHandle,
    workspace_id: String,
    path: String,
) -> CmdResult<crate::git_panel::FileDiffDto> {
    git_blocking(move || {
        api::git_file_diff(&TauriHost(app), api::GitFileDiffArgs { workspace_id, path })
    })
    .await
}

/// One folder of the project, for the Files view.
#[tauri::command]
pub async fn files_list(
    app: AppHandle,
    workspace_id: String,
    dir: String,
) -> CmdResult<Vec<api::FileEntry>> {
    git_blocking(move || api::files_list(&TauriHost(app), api::FilesListArgs { workspace_id, dir }))
        .await
}

/// The `@` list of a chat tab.
#[tauri::command]
pub async fn files_search(
    app: AppHandle,
    agent_id: Option<String>,
    workspace_id: Option<String>,
    query: String,
) -> CmdResult<Vec<api::FoundFile>> {
    git_blocking(move || {
        let args = api::FilesSearchArgs {
            agent_id,
            workspace_id,
            query,
        };
        api::files_search(&TauriHost(app), args)
    })
    .await
}

/// The file an `@agent` chip becomes when its message is sent.
#[tauri::command]
pub async fn chat_copy(
    app: AppHandle,
    agent_id: Option<String>,
    workspace_id: Option<String>,
    of: String,
    name: String,
) -> CmdResult<String> {
    git_blocking(move || {
        let args = api::ChatCopyArgs {
            agent_id,
            workspace_id,
            of,
            name,
        };
        api::chat_copy(&TauriHost(app), args)
    })
    .await
}

/// A project file's text and version.
#[tauri::command]
pub async fn file_read(
    app: AppHandle,
    workspace_id: String,
    path: String,
) -> CmdResult<api::FileText> {
    git_blocking(move || api::file_read(&TauriHost(app), api::FileArgs { workspace_id, path }))
        .await
}

/// A project file's version now (None when gone).
#[tauri::command]
pub async fn file_version(
    app: AppHandle,
    workspace_id: String,
    path: String,
) -> CmdResult<Option<String>> {
    git_blocking(move || api::file_version(&TauriHost(app), api::FileArgs { workspace_id, path }))
        .await
}

/// Save a project file unless it changed on disk since `base_version`.
#[tauri::command]
pub async fn file_write(
    app: AppHandle,
    workspace_id: String,
    path: String,
    text: String,
    base_version: Option<String>,
) -> CmdResult<api::FileWriteResult> {
    git_blocking(move || {
        api::file_write(
            &TauriHost(app),
            api::FileWriteArgs {
                workspace_id,
                path,
                text,
                base_version,
            },
        )
    })
    .await
}

/// Commit exactly the given paths with `message`.
#[tauri::command]
pub async fn git_commit(
    app: AppHandle,
    workspace_id: String,
    paths: Vec<String>,
    message: String,
) -> CmdResult<()> {
    git_blocking(move || {
        api::git_commit(
            &TauriHost(app),
            api::GitCommitArgs {
                workspace_id,
                paths,
                message,
            },
        )
    })
    .await
}

/// Push the current branch (never forced).
#[tauri::command]
pub async fn git_push(
    app: AppHandle,
    workspace_id: String,
) -> CmdResult<crate::git_panel::PushResult> {
    git_blocking(move || api::git_push(&TauriHost(app), api::GitPushArgs { workspace_id })).await
}

/// Add a workspace for the folder `path` (empty `name` → the folder's base
/// name) and select it. A folder that already is a workspace returns (and
/// selects) the existing one. Emits `workspaces-changed`.
#[tauri::command]
pub fn create_workspace(app: AppHandle, name: String, path: String) -> CmdResult<WorkspaceDto> {
    api::create_workspace(&TauriHost(app), api::CreateWorkspaceArgs { name, path })
}

/// Select a workspace (persisted) and focus its last agent. Emits
/// `workspaces-changed`.
#[tauri::command]
pub fn select_workspace(app: AppHandle, workspace_id: String) -> CmdResult<()> {
    api::select_workspace(&TauriHost(app), api::SelectWorkspaceArgs { workspace_id })
}

/// Rename (trimmed, 1–40 chars); emits `workspaces-changed`.
#[tauri::command]
pub fn rename_workspace(
    app: AppHandle,
    workspace_id: String,
    name: String,
) -> CmdResult<WorkspaceDto> {
    api::rename_workspace(
        &TauriHost(app),
        api::RenameWorkspaceArgs { workspace_id, name },
    )
}

/// Trust the project's folder; emits `workspaces-changed`.
#[tauri::command]
pub fn trust_workspace(app: AppHandle, workspace_id: String) -> CmdResult<WorkspaceDto> {
    api::trust_workspace(&TauriHost(app), api::WorkspaceIdArgs { workspace_id })
}

/// Add a workspace to the favorites or take it out.
#[tauri::command]
pub fn set_favorite(app: AppHandle, workspace_id: String, favorite: bool) -> CmdResult<()> {
    api::set_favorite(
        &TauriHost(app),
        api::SetFavoriteArgs {
            workspace_id,
            favorite,
        },
    )
}

/// Reorder the rail; `ids` must be a permutation of all workspace ids.
/// Emits `workspaces-changed`.
#[tauri::command]
pub fn reorder_workspaces(app: AppHandle, ids: Vec<String>) -> CmdResult<()> {
    api::reorder_workspaces(&TauriHost(app), api::ReorderWorkspacesArgs { ids })
}

/// Replace the workspace's split groups; validated, persisted, and emits
/// `workspaces-changed`.
#[tauri::command]
pub fn set_groups(app: AppHandle, workspace_id: String, groups: Vec<Group>) -> CmdResult<()> {
    api::set_groups(
        &TauriHost(app),
        api::SetGroupsArgs {
            workspace_id,
            groups,
        },
    )
}

/// The simulators on this Mac, or why there are none.
#[tauri::command(async)]
pub fn list_simulators(app: AppHandle) -> CmdResult<SimListDto> {
    api::list_simulators(&TauriHost(app), api::NoArgs {})
}

/// Open a simulator's tab and start the device if it is off.
#[tauri::command(async)]
pub fn open_simulator(
    app: AppHandle,
    workspace_id: String,
    udid: Option<String>,
    beside_id: Option<String>,
) -> CmdResult<SimTab> {
    api::open_simulator(
        &TauriHost(app),
        api::OpenSimulatorArgs {
            workspace_id,
            udid,
            beside_id,
        },
    )
}

/// Show another device in a simulator tab.
#[tauri::command(async)]
pub fn switch_simulator(app: AppHandle, tab_id: String, udid: String) -> CmdResult<()> {
    api::switch_simulator(&TauriHost(app), api::SwitchSimulatorArgs { tab_id, udid })
}

/// Close a simulator tab; the device keeps running.
#[tauri::command]
pub fn close_simulator(app: AppHandle, tab_id: String) -> CmdResult<()> {
    api::close_simulator(&TauriHost(app), api::SimTabArgs { tab_id })
}

#[tauri::command(async)]
pub fn boot_simulator(app: AppHandle, udid: String) -> CmdResult<()> {
    api::boot_simulator(&TauriHost(app), api::SimulatorArgs { udid })
}

#[tauri::command(async)]
pub fn shutdown_simulator(app: AppHandle, udid: String) -> CmdResult<()> {
    api::shutdown_simulator(&TauriHost(app), api::SimulatorArgs { udid })
}

/// Make a simulator take taps again; closes the apps open on it.
#[tauri::command(async)]
pub fn repair_simulator(app: AppHandle, udid: String) -> CmdResult<()> {
    api::repair_simulator(&TauriHost(app), api::SimulatorArgs { udid })
}

/// Take a simulator from the agent that uses it.
#[tauri::command]
pub fn take_over_simulator(app: AppHandle, udid: String) -> CmdResult<()> {
    api::take_over_simulator(&TauriHost(app), api::SimulatorArgs { udid })
}

/// Let agents use a simulator again.
#[tauri::command]
pub fn hand_back_simulator(app: AppHandle, udid: String) -> CmdResult<()> {
    api::hand_back_simulator(&TauriHost(app), api::SimulatorArgs { udid })
}

/// Link a terminal to an agent, which can then see it and type in it.
#[tauri::command(async)]
pub fn link_terminal(app: AppHandle, terminal_id: String, agent_id: String) -> CmdResult<()> {
    api::link_terminal(
        &TauriHost(app),
        api::LinkTerminalArgs {
            terminal_id,
            agent_id,
        },
    )
}

/// Take a terminal from the agent it is linked to.
#[tauri::command(async)]
pub fn unlink_terminal(app: AppHandle, terminal_id: String) -> CmdResult<()> {
    api::unlink_terminal(&TauriHost(app), api::TerminalArgs { terminal_id })
}

/// Whether only the owner types in a linked terminal.
#[tauri::command(async)]
pub fn set_terminal_guide(app: AppHandle, terminal_id: String, guide: bool) -> CmdResult<()> {
    api::set_terminal_guide(
        &TauriHost(app),
        api::TerminalGuideArgs { terminal_id, guide },
    )
}

/// Take a linked terminal from the agent that types in it.
#[tauri::command(async)]
pub fn take_over_terminal(app: AppHandle, terminal_id: String) -> CmdResult<()> {
    api::take_over_terminal(&TauriHost(app), api::TerminalArgs { terminal_id })
}

/// Let its agent type in a linked terminal again.
#[tauri::command(async)]
pub fn hand_back_terminal(app: AppHandle, terminal_id: String) -> CmdResult<()> {
    api::hand_back_terminal(&TauriHost(app), api::TerminalArgs { terminal_id })
}

/// The question in a linked terminal is not for a password.
#[tauri::command(async)]
pub fn terminal_not_a_password(app: AppHandle, terminal_id: String) -> CmdResult<()> {
    api::terminal_not_a_password(&TauriHost(app), api::TerminalArgs { terminal_id })
}

/// The linked terminals somebody holds, or that ask for a password.
#[tauri::command(async)]
pub fn terminal_uses(app: AppHandle) -> CmdResult<Vec<TermUse>> {
    api::terminal_uses(&TauriHost(app), api::NoArgs {})
}

/// Save a simulator's screen to the Desktop; answers the file's path.
#[tauri::command(async)]
pub fn simulator_screenshot(app: AppHandle, udid: String) -> CmdResult<String> {
    api::simulator_screenshot(&TauriHost(app), api::SimulatorArgs { udid })
}

/// Which simulators a workspace uses, and which opens first.
#[tauri::command]
pub fn set_simulator_choice(
    app: AppHandle,
    workspace_id: String,
    choice: SimChoice,
) -> CmdResult<()> {
    api::set_simulator_choice(
        &TauriHost(app),
        api::SimulatorChoiceArgs {
            workspace_id,
            choice,
        },
    )
}

/// Stop and kill all the workspace's agents, then delete it (files on disk
/// are untouched). Emits `agent-removed` per agent, `workspace-removed` and
/// `workspaces-changed`.
#[tauri::command(async)]
pub fn remove_workspace(app: AppHandle, workspace_id: String) -> CmdResult<()> {
    api::remove_workspace(&TauriHost(app), api::WorkspaceIdArgs { workspace_id })
}

/// The path to open, as this machine names it: the app's own runtime when there
/// is one, else the server this app is a client of. Never a remote's. Blocks for
/// up to 5 s in a client.
pub fn path_from_runtime(app: &AppHandle, method: &str, args: Value) -> Result<PathBuf, String> {
    let path = if app.try_state::<AppState>().is_some() {
        api::dispatch(&TauriHost(app.clone()), method, args).map_err(|e| e.message)?
    } else {
        path_from_server(app, method, args)?
    };
    serde_json::from_value(path).map_err(err)
}

fn path_from_server(app: &AppHandle, method: &str, args: Value) -> Result<Value, String> {
    #[cfg(target_os = "macos")]
    if let Some(client) = app.try_state::<std::sync::Arc<crate::server_link::Client>>() {
        return client.call(method, args, std::time::Duration::from_secs(5));
    }
    let _ = (app, args);
    Err(format!("{method}: the runtime is not in this app"))
}

/// Run `f` off the main thread, which must never wait for the server.
pub(crate) async fn off_main(f: impl FnOnce() -> CmdResult<()> + Send + 'static) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(err)?
}

/// Show the workspace folder in Finder.
#[tauri::command]
pub async fn reveal_workspace(app: AppHandle, workspace_id: String) -> CmdResult<()> {
    off_main(move || {
        use tauri_plugin_opener::OpenerExt;
        let args = json!({ "workspaceId": workspace_id });
        let path = path_from_runtime(&app, "workspace_path", args)?;
        eventlog::log(format!(
            "reveal workspace {workspace_id} {}",
            path.display()
        ));
        // It calls NSWorkspace: that stays on the main thread.
        let (tx, rx) = std::sync::mpsc::channel();
        let opener = app.clone();
        app.run_on_main_thread(move || {
            let _ = tx.send(opener.opener().reveal_item_in_dir(&path).map_err(err));
        })
        .map_err(err)?;
        rx.recv().map_err(err)?
    })
    .await
}

/// Open the home folder's `.hmux/commands.json` (created with an example when
/// missing) in the default editor. Other projects use the Files view.
#[tauri::command]
pub async fn edit_commands_file(app: AppHandle, workspace_id: String) -> CmdResult<()> {
    off_main(move || {
        use tauri_plugin_opener::OpenerExt;
        let args = json!({ "workspaceId": workspace_id });
        let path = path_from_runtime(&app, "home_commands_file", args)?;
        eventlog::log(format!("edit commands {workspace_id} {}", path.display()));
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(err)
    })
    .await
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
pub fn save_pasted_image(app: AppHandle, data: String, mime: String) -> CmdResult<String> {
    api::save_pasted_image(&TauriHost(app), api::SavePastedImageArgs { data, mime })
}

/// A `data:` URL of an attached image, for the thumbnail in a Claude tab's
/// message box. Only png/jpeg/gif/webp up to 10 MB.
#[tauri::command]
pub fn image_preview(app: AppHandle, path: String) -> CmdResult<String> {
    api::image_preview(&TauriHost(app), api::ImagePreviewArgs { path })
}

fn is_openable_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|p| lower.starts_with(p))
}

#[tauri::command]
pub fn create_agent(
    app: AppHandle,
    workspace_id: String,
    name: Option<String>,
    kind: Option<AgentKind>,
    acp_agent: Option<String>,
    run_on: Option<hmux_core::store::RunOn>,
) -> CmdResult<AgentDto> {
    api::create_agent(
        &TauriHost(app),
        api::CreateAgentArgs {
            workspace_id,
            name,
            kind,
            acp_agent,
            run_on,
        },
    )
}

/// Attach a tmux client for the agent, streaming output over `on_data`.
/// `native`: the pane can keep its own history. Returns which kind it got
/// and the attach generation, which the pane passes back to
/// `detach_pane` so a late detach from a replaced pane is ignored.
#[tauri::command]
pub fn attach_pane(
    app: AppHandle,
    agent_id: String,
    cols: u16,
    rows: u16,
    native: bool,
    on_data: Channel<InvokeResponseBody>,
) -> CmdResult<api::Attached> {
    api::attach_pane(
        &TauriHost(app),
        api::AttachPaneArgs {
            agent_id,
            cols,
            rows,
            native,
        },
        std::sync::Arc::new(ChannelOut(on_data)),
    )
}

/// A terminal's output channel to the webview.
struct ChannelOut(Channel<InvokeResponseBody>);

impl hmux_runtime::pty_stream::PtyOut for ChannelOut {
    fn send(&self, bytes: &[u8]) {
        let _ = self.0.send(InvokeResponseBody::Raw(bytes.to_vec()));
    }
}

#[tauri::command]
pub fn write_pane(
    app: AppHandle,
    agent_id: String,
    data: String,
    binary: Option<bool>,
) -> CmdResult<()> {
    let binary = binary.unwrap_or(false);
    api::write_pane(
        &TauriHost(app),
        api::WritePaneArgs {
            agent_id,
            data,
            binary,
        },
    )
}

#[tauri::command]
pub fn resize_pane(app: AppHandle, agent_id: String, cols: u16, rows: u16) -> CmdResult<()> {
    api::resize_pane(
        &TauriHost(app),
        api::ResizePaneArgs {
            agent_id,
            cols,
            rows,
        },
    )
}

/// The terminal's text and background colours (`#rrggbb`), for programs that ask.
#[tauri::command]
pub fn pane_colors(app: AppHandle, agent_id: String, fg: String, bg: String) -> CmdResult<()> {
    api::pane_colors(&TauriHost(app), api::PaneColorsArgs { agent_id, fg, bg })
}

/// Close the agent's attach if it is still generation `gen` (from
/// `attach_pane`); a stale generation is a no-op.
#[tauri::command]
pub fn detach_pane(app: AppHandle, agent_id: String, gen: u64) {
    let _ = api::detach_pane(&TauriHost(app), api::DetachPaneArgs { agent_id, gen });
}

/// Also remembers the agent as its workspace's last agent (persisted).
#[tauri::command]
pub fn set_focused_agent(app: AppHandle, agent_id: Option<String>) {
    let _ = api::set_focused_agent(&TauriHost(app), api::FocusedAgentArgs { agent_id });
}

/// The board or Settings covers (or stops covering) the tabs.
#[tauri::command]
pub fn set_overlay_open(app: AppHandle, open: bool) {
    let _ = api::set_overlay_open(&TauriHost(app), api::OverlayArgs { open });
}

#[tauri::command(async)]
pub fn stop_agent(app: AppHandle, agent_id: String) -> CmdResult<()> {
    api::stop_agent(&TauriHost(app), api::AgentIdArgs { agent_id })
}

#[tauri::command(async)]
pub fn close_teammate(app: AppHandle, agent_id: String) -> CmdResult<()> {
    api::close_teammate(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Kill the agent's session and delete it; emits `agent-removed`.
#[tauri::command(async)]
pub fn remove_agent(app: AppHandle, agent_id: String) -> CmdResult<()> {
    api::remove_agent(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Rename (trimmed, 1–40 chars); emits `agent-updated`. Returns the agent.
#[tauri::command]
pub fn rename_agent(app: AppHandle, agent_id: String, name: String) -> CmdResult<AgentDto> {
    api::rename_agent(&TauriHost(app), api::RenameAgentArgs { agent_id, name })
}

/// The owner's choice of a teammate's job (`null` clears it).
#[tauri::command(async)]
pub fn set_agent_job(app: AppHandle, agent_id: String, job: Option<Job>) -> CmdResult<AgentDto> {
    api::set_agent_job(&TauriHost(app), api::AgentJobArgs { agent_id, job })
}

/// Another random character for a teammate.
#[tauri::command(async)]
pub fn new_agent_look(app: AppHandle, agent_id: String) -> CmdResult<AgentDto> {
    api::new_agent_look(&TauriHost(app), api::AgentLookArgs { agent_id })
}

/// Record the user's model choice for the agent (the UI calls this as it
/// types `/model <choice>`; `null` or `"default"` = Claude Code's default).
/// Persists and emits `agent-model` with the new `modelChoice`.
#[tauri::command]
pub fn set_model_choice(app: AppHandle, agent_id: String, choice: Option<String>) -> CmdResult<()> {
    api::set_model_choice(&TauriHost(app), api::ModelChoiceArgs { agent_id, choice })
}

/// Kill and relaunch the agent's session: Claude agents resume their Claude
/// session when known (`claude <flags> --resume <id>`, flags from Settings
/// plus `--model` for the agent's chosen model, else the default model);
/// shell agents get a login shell. Emits `agent-status` idle.
#[tauri::command(async)]
pub fn restart_agent(app: AppHandle, agent_id: String) -> CmdResult<()> {
    api::restart_agent(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// The project's saved commands (`.hmux/commands.json` + `.zed/tasks.json`).
#[tauri::command]
pub fn list_commands(
    app: AppHandle,
    workspace_id: String,
) -> CmdResult<hmux_runtime::project_commands::Loaded> {
    api::list_commands(&TauriHost(app), api::WorkspaceIdArgs { workspace_id })
}

/// Run a saved command in a Terminal tab named after it, or return its open tab.
#[tauri::command(async)]
pub fn run_command(
    app: AppHandle,
    workspace_id: String,
    name: String,
) -> CmdResult<api::RunCommandDto> {
    api::run_command(&TauriHost(app), api::RunCommandArgs { workspace_id, name })
}

/// The saved servers with their connections, and the ssh config's other hosts.
#[tauri::command(async)]
pub fn servers_list(app: AppHandle) -> CmdResult<api::ServersDto> {
    api::servers_list(&TauriHost(app), api::NoArgs {})
}

#[tauri::command(async)]
pub fn servers_add(
    app: AppHandle,
    input: hmux_runtime::servers::ServerInput,
) -> CmdResult<hmux_runtime::servers::Server> {
    api::servers_add(&TauriHost(app), api::ServerAddArgs { input })
}

#[tauri::command(async)]
pub fn servers_edit(
    app: AppHandle,
    id: String,
    input: hmux_runtime::servers::ServerInput,
) -> CmdResult<hmux_runtime::servers::Server> {
    api::servers_edit(&TauriHost(app), api::ServerEditArgs { id, input })
}

#[tauri::command(async)]
pub fn servers_remove(app: AppHandle, id: String) -> CmdResult<()> {
    api::servers_remove(&TauriHost(app), api::ServerArgs { id })
}

#[tauri::command(async)]
pub fn servers_try_again(app: AppHandle, id: String) -> CmdResult<()> {
    api::servers_try_again(&TauriHost(app), api::ServerArgs { id })
}

/// Open a shell on a saved server in a new Terminal tab.
#[tauri::command(async)]
pub fn servers_open(app: AppHandle, workspace_id: String, id: String) -> CmdResult<AgentDto> {
    api::servers_open(&TauriHost(app), api::ServerOpenArgs { workspace_id, id })
}

/// The project's `.hmux/commands.json`, created when missing, for the Files view.
#[tauri::command(async)]
pub fn commands_file(app: AppHandle, workspace_id: String) -> CmdResult<std::path::PathBuf> {
    api::commands_file(&TauriHost(app), api::WorkspaceIdArgs { workspace_id })
}

/// Append a command to the project's `.hmux/commands.json`.
#[tauri::command]
pub fn add_command(
    app: AppHandle,
    workspace_id: String,
    name: String,
    command: String,
    cwd: Option<String>,
    env: Option<Vec<(String, String)>>,
) -> CmdResult<()> {
    api::add_command(
        &TauriHost(app),
        api::AddCommandArgs {
            workspace_id,
            name,
            command,
            cwd,
            env: env.unwrap_or_default(),
        },
    )
}

/// QA build only: the page reports a `qa.eval` result back.
#[cfg(feature = "qa")]
#[tauri::command]
pub fn qa_result(
    results: tauri::State<'_, std::sync::Arc<crate::qa_driver::QaResults>>,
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

/// Latest plan usage, or `null` when none was ever observed.
#[tauri::command]
pub fn get_usage(app: AppHandle) -> Option<UsageDto> {
    api::get_usage(&TauriHost(app), api::NoArgs {})
        .ok()
        .flatten()
}

/// Usage history for the History view: this/last week, burn per local day
/// (`day_bounds_ms` = local midnights computed by the UI) and the verdict.
#[tauri::command]
pub fn get_usage_history(
    app: AppHandle,
    day_bounds_ms: Vec<i64>,
) -> crate::usage_history::analysis::UsageHistoryDto {
    api::get_usage_history(&TauriHost(app), api::UsageHistoryArgs { day_bounds_ms })
        .expect("usage history cannot fail")
}

/// Context windows terminal Claude tabs reported, by model id.
#[tauri::command]
pub fn get_context_windows(app: AppHandle) -> std::collections::BTreeMap<String, u64> {
    api::get_context_windows(&TauriHost(app), api::NoArgs {}).expect("context windows cannot fail")
}

/// This machine's number of full test runs at once.
#[tauri::command]
pub fn get_full_runs(app: AppHandle) -> CmdResult<hmux_core::full_run::RunsSetting> {
    api::get_full_runs(&TauriHost(app), api::NoArgs {})
}

/// Save the number of full test runs at once in machine.conf.
#[tauri::command]
pub fn set_full_runs(app: AppHandle, runs: usize) -> CmdResult<hmux_core::full_run::RunsSetting> {
    api::set_full_runs(&TauriHost(app), api::FullRunsArgs { runs })
}

/// Poll state for the usage card ("next check in 4m").
#[tauri::command]
pub fn get_usage_status(app: AppHandle) -> UsageStatusDto {
    api::get_usage_status(&TauriHost(app), api::NoArgs {}).expect("usage status cannot fail")
}

/// ↻ Refresh: ask for a usage check now. `Err("next check in Ns")` inside
/// the 30 s floor or during backoff.
#[tauri::command]
pub fn refresh_usage(app: AppHandle) -> CmdResult<()> {
    api::refresh_usage(&TauriHost(app), api::NoArgs {})
}

/// What the Codex and Grok Build accounts have left, as far as known.
#[tauri::command]
pub fn get_agent_limits(app: AppHandle) -> Vec<hmux_runtime::agent_limits::AgentLimitsDto> {
    api::get_agent_limits(&TauriHost(app), api::NoArgs {}).unwrap_or_default()
}

/// How busy this machine is and which tab makes it so. Async: it lists every
/// process, which the main thread should not wait for.
#[tauri::command]
pub async fn machine_stats(
    app: AppHandle,
) -> CmdResult<Option<hmux_runtime::machine::MachineStatsDto>> {
    api::machine_stats(&TauriHost(app), api::NoArgs {})
}

/// ↻ Refresh in a Codex or Grok Build tab.
#[tauri::command]
pub fn refresh_agent_limits(app: AppHandle, agent: String) -> CmdResult<()> {
    api::refresh_agent_limits(&TauriHost(app), api::AgentLimitsArgs { agent })
}

/// The usage card opened/closed; open counts as foreground for polling.
#[tauri::command]
pub fn set_usage_card_open(app: AppHandle, open: bool) {
    let _ = api::set_usage_card_open(&TauriHost(app), api::CardOpenArgs { open });
}

#[tauri::command]
pub fn get_settings(app: AppHandle) -> SettingsDto {
    api::get_settings(&TauriHost(app), api::NoArgs {}).expect("settings cannot fail")
}

/// Validate (font 10–20, flags ≤500 chars on one line; flags trimmed), save
/// atomically, apply, and emit `settings-changed` with the saved settings.
/// Toggling `hmuxStatusline` installs/uninstalls hmux's Claude Code
/// statusLine first (refused in dev builds; then nothing is saved).
/// Invalid input → `Err(message)`, nothing saved. Running agents are never
/// restarted; new flags apply to the next spawn/restart.
#[tauri::command]
pub fn update_settings(app: AppHandle, settings: SettingsDto) -> CmdResult<SettingsDto> {
    let host = TauriHost(app.clone());
    let was = host.state().settings();
    let theme_was = (was.theme, was.theme_dark, was.theme_light);
    let saved = api::update_settings(&host, api::UpdateSettingsArgs { settings })?;
    // The window chrome follows the theme: a client concern, not the API's.
    if (&saved.theme, &saved.theme_dark, &saved.theme_light)
        != (&theme_was.0, &theme_was.1, &theme_was.2)
    {
        crate::window_theme::apply(&app, &saved);
    }
    Ok(saved)
}

/// The UI reports whether the OS appearance is dark. Used when the theme
/// setting is `system`, so new Claude Code tabs launch with a matching theme.
#[tauri::command]
pub fn set_system_dark(app: AppHandle, dark: bool) {
    let _ = api::set_system_dark(&TauriHost(app), api::DarkArgs { dark });
}

/// About you: the saved rules and the cards waiting for an answer.
#[tauri::command(async)]
pub fn about_you_get(app: AppHandle) -> CmdResult<hmux_runtime::about_you::AboutYouDto> {
    api::about_you_get(&TauriHost(app), api::NoArgs {})
}

#[tauri::command(async)]
pub fn about_you_set_enabled(app: AppHandle, on: bool) -> CmdResult<()> {
    api::about_you_set_enabled(&TauriHost(app), api::AboutYouEnabledArgs { on })
}

#[tauri::command(async)]
pub fn about_you_answer(app: AppHandle, id: u64, everywhere: bool, text: String) -> CmdResult<()> {
    api::about_you_answer(
        &TauriHost(app),
        api::AboutYouAnswerArgs {
            id,
            everywhere,
            text,
        },
    )
}

#[tauri::command(async)]
pub fn about_you_update_rule(app: AppHandle, old: String, new: Option<String>) -> CmdResult<()> {
    api::about_you_update_rule(&TauriHost(app), api::AboutYouRuleArgs { old, new })
}

#[tauri::command(async)]
pub fn about_you_find(app: AppHandle, agent_id: String) -> CmdResult<String> {
    api::about_you_find(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// `"prod"` or `"dev"` (the UI shows a DEV tag for dev builds).
#[tauri::command]
pub fn app_flavor() -> &'static str {
    crate::FLAVOR.as_str()
}

#[tauri::command]
pub fn hooks_status(app: AppHandle) -> HooksStatus {
    api::hooks_status(&TauriHost(app), api::NoArgs {}).expect("hooks status cannot fail")
}

/// Re-run the hook installer (forced), then report the status. Refused in
/// dev builds, which never touch Claude Code's settings.
#[tauri::command]
pub fn reinstall_hooks(app: AppHandle) -> CmdResult<HooksStatus> {
    api::reinstall_hooks(&TauriHost(app), api::NoArgs {})
}

/// Send a prompt (and attached files) to a Claude (ACP) tab, starting its
/// adapter if needed.
#[tauri::command(async)]
pub fn acp_prompt(
    app: AppHandle,
    agent_id: String,
    text: String,
    files: Option<Vec<String>>,
    mentions: Option<Vec<String>>,
    linked_mentions: Option<Vec<api::LinkedMention>>,
) -> CmdResult<()> {
    api::acp_prompt(
        &TauriHost(app),
        api::PromptArgs {
            agent_id,
            text,
            files,
            mentions,
            linked_mentions,
        },
    )
}

/// The text of a Claude tab's newest assistant message.
#[tauri::command(async)]
pub fn acp_last_reply(app: AppHandle, agent_id: String) -> CmdResult<Option<String>> {
    api::acp_last_reply(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Skip the auto-compact after this Claude tab's next turn (a handoff brief).
#[tauri::command(async)]
pub fn acp_hold_auto_compact(app: AppHandle, agent_id: String) -> CmdResult<()> {
    api::acp_hold_auto_compact(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Replace a Claude tab's session with a fresh one seeded with `brief`.
#[tauri::command(async)]
pub fn acp_rollover(app: AppHandle, agent_id: String, brief: String) -> CmdResult<()> {
    api::acp_rollover(&TauriHost(app), api::RolloverArgs { agent_id, brief })
}

/// Cancel a Claude tab's running turn.
#[tauri::command(async)]
pub fn acp_cancel(app: AppHandle, agent_id: String) -> CmdResult<()> {
    api::acp_cancel(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Messages typed while a Claude tab was busy, waiting for the turn to end.
#[tauri::command(async)]
pub fn acp_queue(
    app: AppHandle,
    agent_id: String,
) -> CmdResult<Vec<crate::acp_runtime::AcpQueued>> {
    api::acp_queue(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Take a queued message out (to edit or drop it); `null` if it already went.
#[tauri::command(async)]
pub fn acp_unqueue(
    app: AppHandle,
    agent_id: String,
    id: u64,
) -> CmdResult<Option<crate::acp_runtime::AcpQueued>> {
    api::acp_unqueue(&TauriHost(app), api::QueuedArgs { agent_id, id })
}

/// Start editing a queued message in place; false if it already went.
#[tauri::command(async)]
pub fn acp_begin_edit(app: AppHandle, agent_id: String, id: u64) -> CmdResult<bool> {
    api::acp_begin_edit(&TauriHost(app), api::QueuedArgs { agent_id, id })
}

/// End an in-place edit (saving `text`, or cancelling); false if it already went.
#[tauri::command(async)]
pub fn acp_end_edit(
    app: AppHandle,
    agent_id: String,
    id: u64,
    text: Option<String>,
) -> CmdResult<bool> {
    api::acp_end_edit(&TauriHost(app), api::EndEditArgs { agent_id, id, text })
}

/// Send a queued message now: stops the running turn, then sends it.
#[tauri::command(async)]
pub fn acp_send_now(app: AppHandle, agent_id: String, id: u64) -> CmdResult<()> {
    api::acp_send_now(&TauriHost(app), api::QueuedArgs { agent_id, id })
}

/// Answer a Claude tab's open permission request.
#[tauri::command(async)]
pub fn acp_permission(
    app: AppHandle,
    agent_id: String,
    request_id: String,
    option_id: String,
) -> CmdResult<()> {
    api::acp_permission(
        &TauriHost(app),
        api::PermissionArgs {
            agent_id,
            request_id,
            option_id,
        },
    )
}

/// Answer a Claude tab's open question card: `accept` with the filled
/// fields, or `decline` (skipped).
#[tauri::command(async)]
pub fn acp_answer_question(
    app: AppHandle,
    agent_id: String,
    request_id: String,
    action: String,
    content: Option<serde_json::Value>,
) -> CmdResult<()> {
    api::acp_answer_question(
        &TauriHost(app),
        api::AnswerQuestionArgs {
            agent_id,
            request_id,
            action,
            content,
        },
    )
}

/// A Claude tab's conversation from block `from`.
#[tauri::command(async)]
pub fn acp_blocks(app: AppHandle, agent_id: String, from: usize) -> CmdResult<api::AcpBlocksDto> {
    api::acp_blocks(&TauriHost(app), api::BlocksArgs { agent_id, from })
}

/// Load a Claude tab's stored conversation without a prompt (opened after a
/// relaunch); false when there is nothing to resume or it already runs.
#[tauri::command(async)]
pub fn acp_resume(app: AppHandle, agent_id: String) -> CmdResult<bool> {
    api::acp_resume(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// The subagents of a Claude tab, oldest first.
#[tauri::command(async)]
pub fn acp_subagents(app: AppHandle, agent_id: String) -> CmdResult<Vec<AcpSubagentDto>> {
    api::acp_subagents(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// A Claude tab's background tasks, oldest first.
#[tauri::command(async)]
pub fn acp_bg_tasks(
    app: AppHandle,
    agent_id: String,
) -> CmdResult<Vec<crate::acp_runtime::bg_tasks::BgTask>> {
    api::acp_bg_tasks(&TauriHost(app), api::AgentIdArgs { agent_id })
}

#[tauri::command(async)]
pub fn acp_bg_task_output(
    app: AppHandle,
    agent_id: String,
    task_id: String,
    from_offset: u64,
) -> CmdResult<api::BgOutputDto> {
    api::acp_bg_task_output(
        &TauriHost(app),
        api::BgOutputArgs {
            agent_id,
            task_id,
            from_offset,
        },
    )
}

/// Stop a running background task.
#[tauri::command(async)]
pub fn acp_bg_task_stop(app: AppHandle, agent_id: String, task_id: String) -> CmdResult<()> {
    api::acp_bg_task_stop(&TauriHost(app), api::BgStopArgs { agent_id, task_id })
}

/// Delete one of a Claude tab's subagents (by id or name); the lead is told.
#[tauri::command(async)]
pub fn acp_remove_subagent(app: AppHandle, lead_id: String, who: String) -> CmdResult<()> {
    api::acp_remove_subagent(&TauriHost(app), api::RemoveSubagentArgs { lead_id, who })
}

/// The shared task list of the team a Claude tab leads (or belongs to).
#[tauri::command(async)]
pub fn acp_team_tasks(app: AppHandle, agent_id: String) -> CmdResult<Vec<TeamTaskDto>> {
    api::acp_team_tasks(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// A Claude tab's state.
#[tauri::command(async)]
pub fn acp_state(app: AppHandle, agent_id: String) -> CmdResult<crate::acp_runtime::AcpTabState> {
    api::acp_state(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// The tabs whose bridge waits for an app to join it.
#[tauri::command(async)]
pub fn claude_wanted(app: AppHandle, app_id: String) -> CmdResult<Vec<crate::acp_runtime::Wanted>> {
    api::claude_wanted(&TauriHost(app), api::ClaudeWantedArgs { app_id })
}

/// The account changed on an app's Mac: reload the tabs whose Claude runs there.
#[tauri::command(async)]
pub fn claude_here_reload(app: AppHandle, app_id: String) -> CmdResult<()> {
    api::claude_here_reload(&TauriHost(app), api::ClaudeWantedArgs { app_id })
}

/// The app could not run a tab's Claude on its Mac.
#[tauri::command(async)]
pub fn claude_here_failed(
    app: AppHandle,
    agent_id: String,
    reason: crate::acp_runtime::HereFailed,
) -> CmdResult<()> {
    api::claude_here_failed(
        &TauriHost(app),
        api::ClaudeHereFailedArgs { agent_id, reason },
    )
}

/// Start a Claude tab over: end its adapter and load the stored session again.
#[tauri::command(async)]
pub fn acp_reload(app: AppHandle, agent_id: String) -> CmdResult<()> {
    api::acp_reload(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Restart a chat tab once its work is over; false when it has none.
#[tauri::command(async)]
pub fn acp_restart_when_done(app: AppHandle, agent_id: String) -> CmdResult<bool> {
    api::acp_restart_when_done(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Drop a restart that waits for the tab's work.
#[tauri::command(async)]
pub fn acp_cancel_restart(app: AppHandle, agent_id: String) -> CmdResult<()> {
    api::acp_cancel_restart(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Whether a restart waits for the tab's work.
#[tauri::command(async)]
pub fn acp_restart_waits(app: AppHandle, agent_id: String) -> CmdResult<bool> {
    api::acp_restart_waits(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// The slash commands a Claude tab's adapter advertised.
#[tauri::command(async)]
pub fn acp_commands(
    app: AppHandle,
    agent_id: String,
) -> CmdResult<Vec<crate::acp_runtime::AcpCommand>> {
    api::acp_commands(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// The session config options (model, effort, ...) a Claude tab's adapter reported.
#[tauri::command(async)]
pub fn acp_config(
    app: AppHandle,
    agent_id: String,
) -> CmdResult<Vec<crate::acp_runtime::AcpConfigOption>> {
    api::acp_config(&TauriHost(app), api::AgentIdArgs { agent_id })
}

/// Set a Claude tab's config option (model, effort); only while the tab is idle.
#[tauri::command(async)]
pub fn acp_set_config(
    app: AppHandle,
    agent_id: String,
    config_id: String,
    value: String,
    remember: Option<bool>,
) -> CmdResult<()> {
    api::acp_set_config(
        &TauriHost(app),
        api::SetConfigArgs {
            agent_id,
            config_id,
            value,
            remember: remember.unwrap_or(true),
        },
    )
}

/// Pick a not-yet-started Claude tab's model, effort or mode; applied when its adapter starts.
#[tauri::command(async)]
pub fn acp_set_start_pick(
    app: AppHandle,
    agent_id: String,
    category: String,
    value: String,
) -> CmdResult<()> {
    api::acp_set_start_pick(
        &TauriHost(app),
        api::StartPickArgs {
            agent_id,
            category,
            value,
        },
    )
}

/// Open a Terminal tab running the user's Claude Code (or `codex login`, `grok login`) so they can log in.
#[tauri::command(async)]
pub fn acp_login(
    app: AppHandle,
    workspace_id: String,
    acp_agent: Option<String>,
) -> CmdResult<AgentDto> {
    api::acp_login(
        &TauriHost(app),
        api::LoginArgs {
            workspace_id,
            acp_agent,
        },
    )
}

/// Whether `codex` is logged in. `Err` when it isn't installed.
#[tauri::command]
pub async fn codex_auth_status(app: AppHandle) -> CmdResult<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        api::codex_auth_status(&TauriHost(app), api::NoArgs {})
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Settings › Agents: every agent and its state.
#[tauri::command]
pub async fn agents_setup(
    app: AppHandle,
) -> CmdResult<Vec<hmux_runtime::agent_setup::AgentSetupDto>> {
    tauri::async_runtime::spawn_blocking(move || api::agents_setup(&TauriHost(app), api::NoArgs {}))
        .await
        .map_err(|e| e.to_string())?
}

/// Offer an agent that is on this Mac, once it is signed in.
#[tauri::command]
pub async fn agent_add(
    app: AppHandle,
    id: String,
) -> CmdResult<Vec<hmux_runtime::agent_setup::AgentSetupDto>> {
    tauri::async_runtime::spawn_blocking(move || {
        api::agent_add(&TauriHost(app), api::AgentSetupArgs { id })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Start an agent's installer in the background.
#[tauri::command]
pub async fn agent_install(app: AppHandle, id: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        api::agent_install(&TauriHost(app), api::AgentSetupArgs { id })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Stop an agent's installer.
#[tauri::command]
pub async fn agent_install_cancel(app: AppHandle, id: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        api::agent_install_cancel(&TauriHost(app), api::AgentSetupArgs { id })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Stop offering an agent.
#[tauri::command]
pub async fn agent_remove(
    app: AppHandle,
    id: String,
) -> CmdResult<Vec<hmux_runtime::agent_setup::AgentSetupDto>> {
    tauri::async_runtime::spawn_blocking(move || {
        api::agent_remove(&TauriHost(app), api::AgentSetupArgs { id })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The models a new Codex tab offers. `Err` is `not_installed`,
/// `not_logged_in` or `failed`.
#[tauri::command]
pub async fn codex_models(
    app: AppHandle,
) -> CmdResult<Vec<crate::acp_runtime::agent_models::AgentModel>> {
    tauri::async_runtime::spawn_blocking(move || api::codex_models(&TauriHost(app), api::NoArgs {}))
        .await
        .map_err(|e| e.to_string())?
}

/// Whether `grok` is logged in. `Err` when it isn't installed.
#[tauri::command]
pub async fn grok_auth_status(app: AppHandle) -> CmdResult<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        api::grok_auth_status(&TauriHost(app), api::NoArgs {})
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The models a new Grok Build tab offers. `Err` is `not_installed`,
/// `not_logged_in` or `failed`.
#[tauri::command]
pub async fn grok_models(
    app: AppHandle,
) -> CmdResult<Vec<crate::acp_runtime::agent_models::AgentModel>> {
    tauri::async_runtime::spawn_blocking(move || api::grok_models(&TauriHost(app), api::NoArgs {}))
        .await
        .map_err(|e| e.to_string())?
}

/// The models a Local tab offers. `Err` is `not_installed`, `not_running` or `failed`.
#[tauri::command]
pub async fn local_models(app: AppHandle) -> CmdResult<Vec<crate::ollama::LocalModel>> {
    tauri::async_runtime::spawn_blocking(move || api::local_models(&TauriHost(app), api::NoArgs {}))
        .await
        .map_err(|e| e.to_string())?
}

/// Start the Ollama app.
#[tauri::command(async)]
pub fn open_ollama(app: AppHandle) -> CmdResult<()> {
    api::open_ollama(&TauriHost(app), api::NoArgs {})
}

/// The models the user's Claude Code offers (cached). `Err` is
/// `not_installed`, `not_logged_in` or `failed`.
#[tauri::command]
pub async fn claude_models(
    app: AppHandle,
) -> CmdResult<Vec<crate::acp_runtime::claude_models::ClaudeModel>> {
    tauri::async_runtime::spawn_blocking(move || {
        api::claude_models(&TauriHost(app), api::NoArgs {})
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn acp_auth_status(app: AppHandle) -> CmdResult<crate::acp_runtime::auth::AuthStatus> {
    tauri::async_runtime::spawn_blocking(move || {
        api::acp_auth_status(&TauriHost(app), api::NoArgs {})
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn acp_auth_login(app: AppHandle) -> CmdResult<crate::acp_runtime::auth::LoginOutcome> {
    tauri::async_runtime::spawn_blocking(move || {
        api::acp_auth_login(&TauriHost(app), api::NoArgs {})
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn acp_auth_logout(app: AppHandle) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || {
        api::acp_auth_logout(&TauriHost(app), api::NoArgs {})
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use hmux_runtime::notify::{Banner, Notifier};

    #[test]
    fn a_banner_without_a_runtime_reaches_the_clients_notifier() {
        use std::sync::{Arc, Mutex};

        #[derive(Default)]
        struct Seen(Arc<Mutex<Vec<Banner>>>);
        impl Notifier for Seen {
            fn request_permission(&self) {}
            fn notify(&self, b: Banner) {
                self.0.lock().unwrap().push(b);
            }
        }

        let app = tauri::test::mock_app();
        let seen = Seen::default();
        let shown = seen.0.clone();
        let notifier: crate::ClientNotifier = Arc::new(seen);
        app.manage(notifier);
        let banner = Banner {
            agent_id: "a1".into(),
            title: "t".into(),
            body: "b".into(),
            sound: false,
            tone: Default::default(),
            ticket: None,
            needs_owner: None,
        };
        deliver_banner(app.handle(), banner.clone());
        assert_eq!(*shown.lock().unwrap(), [banner]);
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
                "pub fn close_teammate",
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
    use hmux_core::status::Status;
    use hmux_core::store::{Agent, Store};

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
            default_name: None,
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
            link: None,
            effort: None,
            effort_live: false,
            context_pct: Some(72),
            lead_pane: None,
            acp: None,
            run: None,
            server: None,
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
            lead_moved_on: false,
            needs_you: false,
            open_tools: 0,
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
            default_name: None,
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
            link: None,
            effort: Some("xhigh".into()),
            effort_live: true,
            context_pct: None,
            lead_pane: None,
            acp: None,
            run: None,
            server: None,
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
            default_name: None,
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
            link: None,
            effort: None,
            effort_live: false,
            context_pct: None,
            lead_pane: None,
            acp: None,
            run: None,
            server: None,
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
            default_name: None,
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
            link: None,
            effort: None,
            effort_live: false,
            context_pct: None,
            lead_pane: None,
            acp: None,
            run: None,
            server: None,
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
            run_end: None,
            server_exit: None,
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
            no_session: false,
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
            serde_json::json!({"claudeArgs": "", "banners": true, "sound": true, "alertSound": "pop", "fontSize": 13, "hmuxStatusline": false, "hmuxSkill": false, "usageMeter": true, "usageBackground": true, "usagePollMins": 1, "agentTeams": false, "claudeMode": "default", "codexMode": "agent", "grokMode": "manual", "localMode": "ask", "agentFolders": "same", "autoCompact": true, "autoCompactThreshold": 90, "useDefaultSettings": true, "theme": "dark", "themeDark": "dark", "themeLight": "light"})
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
}
