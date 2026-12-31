//! The command API: one plain function per command, called by the desktop
//! app's `#[tauri::command]` wrappers and, by name, through [`dispatch`] by
//! the daemon. Each takes the [`Host`] and a deserialisable args struct
//! (camelCase fields, as the UI sends them) and returns `Result<T, String>`.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::app_state::lock;
use crate::dto::{
    fill_checks, fill_limit_waits, fill_subagents, fill_teammates, state_dto, StateDto,
};
use crate::hooks_runtime::AppSink;
use crate::host::Host;

mod about_you;
mod acp;
mod agent_setup;
mod chat_copy;
pub(crate) mod files;
mod files_search;
mod git;
mod link;
pub(crate) mod misc;
mod moves;
pub(crate) mod phone_alerts;
mod project_commands;
pub(crate) mod questions;
mod servers;
mod settings;
mod simulators;
mod terminal_links;
mod terminals;
mod tickets;
mod workspaces;
pub use about_you::*;
pub use acp::*;
pub use agent_setup::*;
pub use chat_copy::*;
pub use files::*;
pub use files_search::*;
pub use git::*;
pub use link::*;
pub use misc::*;
pub use moves::*;
pub use phone_alerts::*;
pub use project_commands::*;
pub use questions::*;
pub use servers::*;
pub use settings::*;
pub use simulators::*;
pub use terminal_links::*;
pub use terminals::*;
pub use tickets::*;
pub use workspaces::*;

use crate::stop_all::StopReport;

#[cfg(test)]
mod tests;

/// What a failed call returns over the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    /// `not_found` (no such method), `invalid_args`, or `failed` (the command
    /// ran and returned an error; `message` is its text).
    pub code: String,
    pub message: String,
}

impl From<String> for ApiError {
    fn from(m: String) -> ApiError {
        ApiError::new("failed", m)
    }
}

/// Field errors travel as `code: "validation"`, message = the JSON
/// `{ "errors": [{ "key", "message" }] }` the UI reads.
impl From<crate::tickets::commands::ValidationErrors> for ApiError {
    fn from(e: crate::tickets::commands::ValidationErrors) -> ApiError {
        ApiError::new(
            "validation",
            serde_json::to_string(&e).unwrap_or_else(|_| "invalid".into()),
        )
    }
}

impl ApiError {
    fn new(code: &str, message: impl Into<String>) -> ApiError {
        ApiError {
            code: code.into(),
            message: message.into(),
        }
    }
}

pub type ApiResult = Result<Value, ApiError>;

/// Args of a command that takes none.
#[derive(Debug, Deserialize)]
pub struct NoArgs {}

fn call<H, A, R, E>(host: &H, args: Value, f: fn(&H, A) -> Result<R, E>) -> ApiResult
where
    H: Host,
    A: DeserializeOwned,
    R: Serialize,
    E: Into<ApiError>,
{
    let args: A =
        serde_json::from_value(args).map_err(|e| ApiError::new("invalid_args", e.to_string()))?;
    let out = f(host, args).map_err(Into::into)?;
    serde_json::to_value(out).map_err(|e| ApiError::new("failed", e.to_string()))
}

/// Declares the dispatch table: `name(ArgsType) => function;`. The name is
/// the command's name as the UI invokes it.
macro_rules! rpc_commands {
    ($($name:ident($args:ty) => $f:path;)*) => {
        /// Every method [`dispatch`] answers.
        pub const METHODS: &[&str] = &[$(stringify!($name)),*];

        /// Run the command `method` with JSON `args`.
        pub fn dispatch<H: Host>(host: &H, method: &str, args: Value) -> ApiResult {
            match method {
                $(stringify!($name) => call(host, args, $f),)*
                other => Err(ApiError::new("not_found", format!("no such method: {other}"))),
            }
        }
    };
}

rpc_commands! {
    get_state(NoArgs) => get_state;
    stop_all(NoArgs) => stop_all;
    reopened(NoArgs) => reopened;
    select_workspace(SelectWorkspaceArgs) => select_workspace;
    create_workspace(CreateWorkspaceArgs) => create_workspace;
    rename_workspace(RenameWorkspaceArgs) => rename_workspace;
    trust_workspace(WorkspaceIdArgs) => trust_workspace;
    set_favorite(SetFavoriteArgs) => set_favorite;
    reorder_workspaces(ReorderWorkspacesArgs) => reorder_workspaces;
    set_groups(SetGroupsArgs) => set_groups;
    link_info(WorkspaceIdArgs) => link_info;
    link_identity(WorkspaceIdArgs) => link_identity;
    link_identity_fill(LinkIdentityFillArgs) => link_identity_fill;
    link_remove(WorkspaceIdArgs) => link_remove;
    link_forget(LinkForgetArgs) => link_forget;
    link_options(LinkOptionsArgs) => link_options;
    link_set(LinkSetArgs) => link_set;
    link_fetch(LinkEndArgs) => link_fetch;
    link_send(LinkEndArgs) => link_send;
    link_receive(LinkReceiveArgs) => link_receive;
    link_tickets(WorkspaceIdArgs) => link_tickets;
    link_state(LinkStateArgs) => link_state;
    link_bring_in(LinkBringInArgs) => link_bring_in;
    link_undo(WorkspaceIdArgs) => link_undo;
    link_push(WorkspaceIdArgs) => link_push;
    link_dismiss(WorkspaceIdArgs) => link_dismiss;
    link_fix(LinkBringInArgs) => link_fix;
    link_here(WorkspaceIdArgs) => link_here;
    link_changes(WorkspaceIdArgs) => link_changes;
    link_base_ready(LinkBaseReadyArgs) => link_base_ready;
    remove_workspace(WorkspaceIdArgs) => remove_workspace;
    list_simulators(NoArgs) => list_simulators;
    open_simulator(OpenSimulatorArgs) => open_simulator;
    switch_simulator(SwitchSimulatorArgs) => switch_simulator;
    close_simulator(SimTabArgs) => close_simulator;
    take_over_simulator(SimulatorArgs) => take_over_simulator;
    hand_back_simulator(SimulatorArgs) => hand_back_simulator;
    link_terminal(LinkTerminalArgs) => link_terminal;
    unlink_terminal(TerminalArgs) => unlink_terminal;
    set_terminal_guide(TerminalGuideArgs) => set_terminal_guide;
    take_over_terminal(TerminalArgs) => take_over_terminal;
    hand_back_terminal(TerminalArgs) => hand_back_terminal;
    terminal_not_a_password(TerminalArgs) => terminal_not_a_password;
    terminal_uses(NoArgs) => terminal_uses;
    boot_simulator(SimulatorArgs) => boot_simulator;
    shutdown_simulator(SimulatorArgs) => shutdown_simulator;
    repair_simulator(SimulatorArgs) => repair_simulator;
    simulator_screenshot(SimulatorArgs) => simulator_screenshot;
    set_simulator_choice(SimulatorChoiceArgs) => set_simulator_choice;
    workspace_path(WorkspaceIdArgs) => workspace_path;
    commands_file(WorkspaceIdArgs) => commands_file;
    home_commands_file(WorkspaceIdArgs) => home_commands_file;
    create_agent(CreateAgentArgs) => create_agent;
    set_focused_agent(FocusedAgentArgs) => set_focused_agent;
    set_overlay_open(OverlayArgs) => set_overlay_open;
    stop_agent(AgentIdArgs) => stop_agent;
    close_teammate(AgentIdArgs) => close_teammate;
    remove_agent(AgentIdArgs) => remove_agent;
    rename_agent(RenameAgentArgs) => rename_agent;
    set_model_choice(ModelChoiceArgs) => set_model_choice;
    set_agent_job(AgentJobArgs) => set_agent_job;
    new_agent_look(AgentLookArgs) => new_agent_look;
    restart_agent(AgentIdArgs) => restart_agent;
    list_commands(WorkspaceIdArgs) => list_commands;
    run_command(RunCommandArgs) => run_command;
    servers_list(NoArgs) => servers_list;
    servers_add(ServerAddArgs) => servers_add;
    servers_edit(ServerEditArgs) => servers_edit;
    servers_remove(ServerArgs) => servers_remove;
    servers_try_again(ServerArgs) => servers_try_again;
    servers_open(ServerOpenArgs) => servers_open;
    add_command(AddCommandArgs) => add_command;
    get_usage(NoArgs) => get_usage;
    get_usage_history(UsageHistoryArgs) => get_usage_history;
    get_usage_status(NoArgs) => get_usage_status;
    refresh_usage(NoArgs) => refresh_usage;
    get_agent_limits(NoArgs) => get_agent_limits;
    machine_stats(NoArgs) => machine_stats;
    refresh_agent_limits(AgentLimitsArgs) => refresh_agent_limits;
    set_usage_card_open(CardOpenArgs) => set_usage_card_open;
    get_settings(NoArgs) => get_settings;
    get_context_windows(NoArgs) => get_context_windows;
    get_full_runs(NoArgs) => get_full_runs;
    set_full_runs(FullRunsArgs) => set_full_runs;
    update_settings(UpdateSettingsArgs) => update_settings;
    set_compaction(CompactionArgs) => set_compaction;
    set_system_dark(DarkArgs) => set_system_dark;
    hooks_status(NoArgs) => hooks_status;
    reinstall_hooks(NoArgs) => reinstall_hooks;
    acp_prompt(PromptArgs) => acp_prompt;
    acp_last_reply(AgentIdArgs) => acp_last_reply;
    acp_hold_auto_compact(AgentIdArgs) => acp_hold_auto_compact;
    acp_rollover(RolloverArgs) => acp_rollover;
    acp_cancel(AgentIdArgs) => acp_cancel;
    acp_queue(AgentIdArgs) => acp_queue;
    acp_unqueue(QueuedArgs) => acp_unqueue;
    acp_begin_edit(QueuedArgs) => acp_begin_edit;
    acp_end_edit(EndEditArgs) => acp_end_edit;
    acp_send_now(QueuedArgs) => acp_send_now;
    acp_permission(PermissionArgs) => acp_permission;
    acp_answer_question(AnswerQuestionArgs) => acp_answer_question;
    acp_blocks(BlocksArgs) => acp_blocks;
    acp_resume(AgentIdArgs) => acp_resume;
    acp_subagents(AgentIdArgs) => acp_subagents;
    acp_bg_tasks(AgentIdArgs) => acp_bg_tasks;
    acp_bg_task_output(BgOutputArgs) => acp_bg_task_output;
    acp_bg_task_stop(BgStopArgs) => acp_bg_task_stop;
    acp_remove_subagent(RemoveSubagentArgs) => acp_remove_subagent;
    acp_team_tasks(AgentIdArgs) => acp_team_tasks;
    acp_state(AgentIdArgs) => acp_state;
    acp_reload(AgentIdArgs) => acp_reload;
    acp_restart_when_done(AgentIdArgs) => acp_restart_when_done;
    acp_cancel_restart(AgentIdArgs) => acp_cancel_restart;
    acp_restart_waits(AgentIdArgs) => acp_restart_waits;
    acp_commands(AgentIdArgs) => acp_commands;
    acp_config(AgentIdArgs) => acp_config;
    acp_set_config(SetConfigArgs) => acp_set_config;
    acp_set_start_pick(StartPickArgs) => acp_set_start_pick;
    acp_login(LoginArgs) => acp_login;
    claude_wanted(ClaudeWantedArgs) => claude_wanted;
    claude_here_failed(ClaudeHereFailedArgs) => claude_here_failed;
    claude_here_reload(ClaudeWantedArgs) => claude_here_reload;
    board_state(ProjectArgs) => board_state;
    open_tickets(NoArgs) => open_tickets;
    board_git_init(ProjectArgs) => board_git_init;
    ticket_create(TicketCreateArgs) => ticket_create;
    ticket_ready(TicketArgs) => ticket_ready;
    ticket_park(TicketArgs) => ticket_park;
    ticket_update(TicketUpdateArgs) => ticket_update;
    ticket_plan_open(TicketPlanOpenArgs) => ticket_plan_open;
    ticket_plan_undo(TicketPlanUndoArgs) => ticket_plan_undo;
    ticket_pick_model(TicketPickModelArgs) => ticket_pick_model;
    ticket_plan_approve(TicketArgs) => ticket_plan_approve;
    ticket_reorder(TicketReorderArgs) => ticket_reorder;
    ticket_start(TicketArgs) => ticket_start;
    ticket_move(TicketMoveArgs) => ticket_move;
    ticket_answer(TicketAnswerArgs) => ticket_answer;
    ticket_open_ask(AgentArgs) => ticket_open_ask;
    open_questions(NoArgs) => open_questions;
    answer_open_question(AnswerOpenQuestionArgs) => answer_open_question;
    phone_register(crate::phone_alerts::store::NewPhone) => phone_register;
    phone_alerts(NoArgs) => phone_alerts;
    phone_alerts_sync(PhoneAlertsSyncArgs) => phone_alerts_sync;
    phone_test(PhoneTestArgs) => phone_test;
    owner_here(NoArgs) => owner_here;
    owner_left(NoArgs) => owner_left;
    ticket_ask_picture(TicketFileArgs) => ticket_ask_picture;
    ticket_file_path(TicketFileArgs) => ticket_file_path;
    ticket_mock_path(TicketMockArgs) => ticket_mock_path;
    ticket_mock_html(TicketMockArgs) => ticket_mock_html;
    ticket_plan_change_approve(TicketArgs) => ticket_plan_change_approve;
    ticket_resume(TicketResumeArgs) => ticket_resume;
    ticket_send_back(TicketSendBackArgs) => ticket_send_back;
    ticket_approve(TicketArgs) => ticket_approve;
    ticket_reset(TicketArgs) => ticket_reset;
    ticket_archive_done(ProjectArgs) => ticket_archive_done;
    ticket_delete(TicketArgs) => ticket_delete;
    ticket_move_out(MoveOutArgs) => ticket_move_out;
    ticket_move_file(MoveFileArgs) => ticket_move_file;
    ticket_move_put(MovePutArgs) => ticket_move_put;
    ticket_move_in(MoveInArgs) => ticket_move_in;
    ticket_move_end(MoveEndArgs) => ticket_move_end;
    ticket_moves(MovesArgs) => ticket_moves;
    board_numbers(BoardNumbersArgs) => board_numbers;
    ticket_detail(TicketArgs) => ticket_detail;
    ticket_stops(ProjectArgs) => ticket_stops;
    ticket_proof_get(TicketArgs) => ticket_proof_get;
    ticket_proof_picture(TicketFileArgs) => ticket_proof_picture;
    ticket_proof_checks(ProjectArgs) => ticket_proof_checks;
    ticket_proof_looked(ProofLookedArgs) => ticket_proof_looked;
    proof_browser_state(ProjectArgs) => proof_browser_state;
    proof_browser_install(ProjectArgs) => proof_browser_install;
    ticket_debug_report(TicketArgs) => ticket_debug_report;
    ticket_merge_get(TicketArgs) => ticket_merge_get;
    ticket_merge_accept(TicketArgs) => ticket_merge_accept;
    ticket_merge_send_back(MergeSendBackArgs) => ticket_merge_send_back;
    ticket_merge_undo(MergeUndoArgs) => ticket_merge_undo;
    ticket_changes(TicketChangesArgs) => ticket_changes;
    ticket_commits(TicketArgs) => ticket_commits;
    ticket_commit_changes(TicketCommitChangesArgs) => ticket_commit_changes;
    board_config_get(BoardConfigGetArgs) => board_config_get;
    board_config_set(BoardConfigSetArgs) => board_config_set;
    board_confirms(NoArgs) => board_confirms;
    board_confirm_respond(ConfirmRespondArgs) => board_confirm_respond;
    trigger_list(ProjectArgs) => trigger_list;
    trigger_create(TriggerCreateArgs) => trigger_create;
    trigger_update(TriggerUpdateArgs) => trigger_update;
    trigger_delete(TicketArgs) => trigger_delete;
    trigger_run_now(TicketArgs) => trigger_run_now;
    trigger_preview(TriggerPreviewArgs) => trigger_preview;
    git_status(GitStatusArgs) => git_status;
    git_log(GitLogArgs) => git_log;
    git_graph(GitGraphArgs) => git_graph;
    git_commit_files(GitCommitFilesArgs) => git_commit_files;
    git_last_commit(GitLastCommitArgs) => git_last_commit;
    git_undo_commit(GitUndoCommitArgs) => git_undo_commit;
    git_redo_commit(GitRedoCommitArgs) => git_redo_commit;
    git_amend(GitAmendArgs) => git_amend;
    git_fetch(GitFetchArgs) => git_fetch;
    git_pull(GitPullArgs) => git_pull;
    git_delete_branch(GitDeleteBranchArgs) => git_delete_branch;
    git_delete_branches(GitDeleteBranchesArgs) => git_delete_branches;
    git_merge_preview(GitMergePreviewArgs) => git_merge_preview;
    git_merge_branch(GitMergeBranchArgs) => git_merge_branch;
    git_merge_status(GitMergeStatusArgs) => git_merge_status;
    git_merge_abort(GitMergeAbortArgs) => git_merge_abort;
    git_stash_list(GitStashListArgs) => git_stash_list;
    git_stash_apply(GitStashApplyArgs) => git_stash_apply;
    git_stash_drop(GitStashDropArgs) => git_stash_drop;
    git_rename_branch(GitRenameBranchArgs) => git_rename_branch;
    git_delete_remote_branch(GitDeleteRemoteBranchArgs) => git_delete_remote_branch;
    git_restore_branch(GitRestoreBranchArgs) => git_restore_branch;
    git_switch_branch(GitSwitchBranchArgs) => git_switch_branch;
    git_file_diff(GitFileDiffArgs) => git_file_diff;
    git_commit(GitCommitArgs) => git_commit;
    git_push(GitPushArgs) => git_push;
    git_suggest_message(GitSuggestMessageArgs) => git_suggest_message;
    write_pane(WritePaneArgs) => write_pane;
    resize_pane(ResizePaneArgs) => resize_pane;
    pane_colors(PaneColorsArgs) => pane_colors;
    detach_pane(DetachPaneArgs) => detach_pane;
    focus_teammate(FocusTeammateArgs) => focus_teammate;
    prefill_lead(PrefillLeadArgs) => prefill_lead;
    subagent_transcript(SubagentTranscriptArgs) => subagent_transcript;
    agent_activity(AgentActivityArgs) => agent_activity;
    last_actions(NoArgs) => last_actions;
    save_pasted_image(SavePastedImageArgs) => save_pasted_image;
    image_preview(ImagePreviewArgs) => image_preview;
    codex_auth_status(NoArgs) => codex_auth_status;
    agents_setup(NoArgs) => agents_setup;
    agent_add(AgentSetupArgs) => agent_add;
    agent_install(AgentSetupArgs) => agent_install;
    agent_install_cancel(AgentSetupArgs) => agent_install_cancel;
    agent_remove(AgentSetupArgs) => agent_remove;
    codex_models(NoArgs) => codex_models;
    grok_auth_status(NoArgs) => grok_auth_status;
    grok_models(NoArgs) => grok_models;
    local_models(NoArgs) => local_models;
    open_ollama(NoArgs) => open_ollama;
    claude_models(NoArgs) => claude_models;
    acp_auth_status(NoArgs) => acp_auth_status;
    acp_auth_login(NoArgs) => acp_auth_login;
    acp_auth_logout(NoArgs) => acp_auth_logout;
    fs_list(FsListArgs) => fs_list;
    files_list(FilesListArgs) => files_list;
    files_search(FilesSearchArgs) => files_search;
    chat_copy(ChatCopyArgs) => chat_copy;
    file_read(FileArgs) => file_read;
    file_version(FileArgs) => file_version;
    file_write(FileWriteArgs) => file_write;
    about_you_get(NoArgs) => about_you_get;
    about_you_set_enabled(AboutYouEnabledArgs) => about_you_set_enabled;
    about_you_answer(AboutYouAnswerArgs) => about_you_answer;
    about_you_update_rule(AboutYouRuleArgs) => about_you_update_rule;
    about_you_find(AgentIdArgs) => about_you_find;
}

pub fn get_state<H: Host>(host: &H, _: NoArgs) -> Result<StateDto, String> {
    let state = host.state();
    let mut dto = state_dto(&lock(&state.store));
    fill_teammates(&mut dto, &lock(&state.teammates));
    fill_subagents(&mut dto, &lock(&state.subagents));
    fill_limit_waits(&mut dto, &lock(&state.limit_waits));
    if let Some(engine) = host.ticket_engine() {
        fill_checks(&mut dto, &engine.agent_checks());
    }
    dto.heats = crate::heat::current(state);
    Ok(dto)
}

/// Stop every agent, and start nothing until [`reopened`]. Only this Mac's own
/// server answers.
pub fn stop_all<H: Host>(host: &H, _: NoArgs) -> Result<StopReport, String> {
    crate::stop_all::stop_all(host)
}

/// The owner opened hmux: after a stop, schedules run again.
pub fn reopened<H: Host>(host: &H, _: NoArgs) -> Result<(), String> {
    crate::stop_all::reopened(host)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectWorkspaceArgs {
    pub workspace_id: String,
}

/// Select a workspace (persisted) and focus its last agent. Emits
/// `workspaces-changed`.
pub fn select_workspace<H: Host>(host: &H, a: SelectWorkspaceArgs) -> Result<(), String> {
    host.state()
        .select_workspace(&a.workspace_id, &mut AppSink(host.clone()))
        .map_err(|e| format!("{e:#}"))
}
