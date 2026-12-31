//! Ticket board commands. The logic lives in `tickets::commands`; these take
//! the host's engine and the UI's argument shapes.

use crate::tickets::merger::MergeView;
use serde::Deserialize;
use serde_json::Value;

use crate::app_state::{lock, now_ms};
use crate::eventlog;
use crate::host::Host;
use crate::tickets::commands as c;
use crate::tickets::commands::{
    BoardConfigDto, BoardConfirmDto, BoardDto, FileChangeDto, TicketCommitsDto, TicketDetailDto,
    TicketDto, TriggerDto, TriggersDto, ValidationErrors,
};
use crate::tickets::engine::{StartOutcome, TicketEngine};
use crate::tickets::open_tickets::{self, OpenTicket};
use crate::tickets::trigger::{Schedule, TriggerInput};

use super::NoArgs;

pub(super) fn engine<H: Host>(host: &H) -> Result<&TicketEngine, String> {
    host.ticket_engine()
        .ok_or_else(|| "the ticket board is not available".to_string())
}

pub(super) fn msg(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectArgs {
    pub workspace_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketArgs {
    pub workspace_id: String,
    pub id: u32,
}

pub fn board_state<H: Host>(host: &H, a: ProjectArgs) -> Result<BoardDto, String> {
    c::board_state(engine(host)?, &a.workspace_id).map_err(msg)
}

/// The tickets at work, waiting or just merged, of every workspace. One whose
/// tickets cannot be read is left out: it must not hide the others.
pub fn open_tickets<H: Host>(host: &H, _: NoArgs) -> Result<Vec<OpenTicket>, String> {
    let Some(eng) = host.ticket_engine() else {
        return Ok(vec![]);
    };
    let ids: Vec<String> = lock(&host.state().core.store)
        .workspaces
        .iter()
        .map(|w| w.id.0.clone())
        .collect();
    let now = now_ms();
    let mut out = vec![];
    for id in ids {
        match open_tickets::open_tickets(eng, &id, now) {
            Ok(list) => out.extend(list),
            Err(e) => eventlog::log(format!("open tickets of {id} failed: {e:#}")),
        }
    }
    Ok(out)
}

pub fn board_git_init<H: Host>(host: &H, a: ProjectArgs) -> Result<(), String> {
    c::board_git_init(engine(host)?, &a.workspace_id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketCreateArgs {
    pub workspace_id: String,
    pub title: String,
    pub description: String,
    pub acceptance: String,
    pub screenshots: Option<Vec<String>>,
    pub draft: Option<bool>,
    /// `task` (default) or `epic`.
    pub kind: Option<String>,
    pub parent_id: Option<u32>,
    /// The title is a stopgap the planner will replace.
    pub naming: Option<bool>,
}

pub fn ticket_create<H: Host>(host: &H, a: TicketCreateArgs) -> Result<TicketDto, String> {
    let mut dto = c::ticket_create(
        engine(host)?,
        &a.workspace_id,
        &a.title,
        &a.description,
        &a.acceptance,
        &a.screenshots.unwrap_or_default(),
        a.draft.unwrap_or(false),
        a.kind.as_deref().unwrap_or("task"),
        a.parent_id,
    )
    .map_err(msg)?;
    if a.naming == Some(true) {
        c::mark_naming(engine(host)?, &a.workspace_id, dto.id).map_err(msg)?;
        dto.naming = true;
    }
    Ok(dto)
}

pub fn ticket_ready<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::ticket_ready(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn ticket_park<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::ticket_park(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketUpdateArgs {
    pub workspace_id: String,
    pub id: u32,
    pub title: Option<String>,
    pub description: Option<String>,
    pub acceptance: Option<String>,
    /// The whole new list: stored paths to keep and newly picked files.
    pub screenshots: Option<Vec<String>>,
}

pub fn ticket_update<H: Host>(host: &H, a: TicketUpdateArgs) -> Result<(), String> {
    c::ticket_edit(
        engine(host)?,
        &a.workspace_id,
        a.id,
        a.title,
        a.description,
        a.acceptance,
        a.screenshots.as_deref(),
        None,
    )
    .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketPlanOpenArgs {
    pub workspace_id: String,
    pub id: u32,
    /// For a planner this opens; the board's own settings when missing.
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Files for its first turn: what the owner attached, agents as copies of their chats.
    #[serde(default)]
    pub files: Vec<String>,
}

/// Open (or reuse) a Backlog ticket's planning chat; returns its agent id.
pub fn ticket_plan_open<H: Host>(host: &H, a: TicketPlanOpenArgs) -> Result<String, String> {
    let with = crate::tickets::plan::PlanOpen {
        model: a.model,
        effort: a.effort,
        files: a.files,
    };
    crate::tickets::plan::ticket_plan_open(engine(host)?, &a.workspace_id, a.id, with).map_err(msg)
}

/// Approve the plan and start the ticket; `null` when started, else the queue message.
pub fn ticket_plan_approve<H: Host>(host: &H, a: TicketArgs) -> Result<Option<String>, String> {
    crate::tickets::plan::ticket_plan_approve(engine(host)?, &a.workspace_id, a.id)
        .map(|o| match o {
            StartOutcome::Started => None,
            StartOutcome::Queued(m) | StartOutcome::Held(m) => Some(m),
        })
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketPickModelArgs {
    pub workspace_id: String,
    pub id: u32,
    pub tier: crate::tickets::ModelTier,
}

/// The owner's pick of the model a ticket starts on.
pub fn ticket_pick_model<H: Host>(host: &H, a: TicketPickModelArgs) -> Result<(), String> {
    crate::tickets::plan::ticket_pick_model(engine(host)?, &a.workspace_id, a.id, a.tier)
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketPlanUndoArgs {
    pub workspace_id: String,
    pub id: u32,
    pub event: i64,
}

/// Undo one change the planning chat made to a ticket.
pub fn ticket_plan_undo<H: Host>(host: &H, a: TicketPlanUndoArgs) -> Result<(), String> {
    crate::tickets::plan::ticket_plan_undo(engine(host)?, &a.workspace_id, a.id, a.event)
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketReorderArgs {
    pub workspace_id: String,
    pub ids: Vec<u32>,
}

pub fn ticket_reorder<H: Host>(host: &H, a: TicketReorderArgs) -> Result<(), String> {
    c::ticket_reorder(engine(host)?, &a.workspace_id, &a.ids).map_err(msg)
}

/// `null` when started; the queue message when it is waiting for a slot.
pub fn ticket_start<H: Host>(host: &H, a: TicketArgs) -> Result<Option<String>, String> {
    c::ticket_start(engine(host)?, &a.workspace_id, a.id)
        .map(|o| match o {
            StartOutcome::Started => None,
            StartOutcome::Queued(m) | StartOutcome::Held(m) => Some(m),
        })
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketMoveArgs {
    pub workspace_id: String,
    pub id: u32,
    pub to: String,
}

pub fn ticket_move<H: Host>(host: &H, a: TicketMoveArgs) -> Result<(), String> {
    c::ticket_move(engine(host)?, &a.workspace_id, a.id, &a.to).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketAnswerArgs {
    pub workspace_id: String,
    pub id: u32,
    pub text: String,
}

/// Approve the agent's open plan change; its `ticket_plan_change` call is answered.
pub fn ticket_plan_change_approve<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::ticket_plan_change_approve(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn ticket_answer<H: Host>(host: &H, a: TicketAnswerArgs) -> Result<(), String> {
    c::ticket_answer(engine(host)?, &a.workspace_id, a.id, &a.text).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentArgs {
    pub agent_id: String,
}

/// The question the ticket agent in this tab is waiting on, if any.
pub fn ticket_open_ask<H: Host>(host: &H, a: AgentArgs) -> Result<Option<c::OpenAskDto>, String> {
    c::ticket_open_ask(engine(host)?, &a.agent_id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketFileArgs {
    pub workspace_id: String,
    pub id: u32,
    pub file: String,
}

/// Absolute path of a file a question names, checked to lie in the worktree.
pub fn ticket_file_path<H: Host>(
    host: &H,
    a: TicketFileArgs,
) -> Result<std::path::PathBuf, String> {
    c::ticket_file_path(engine(host)?, &a.workspace_id, a.id, &a.file).map_err(msg)
}

pub fn ticket_ask_picture<H: Host>(host: &H, a: TicketFileArgs) -> Result<String, String> {
    c::ticket_ask_picture(engine(host)?, &a.workspace_id, a.id, &a.file).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketMockArgs {
    pub workspace_id: String,
    pub id: u32,
}

/// Absolute path of the ticket's saved mock.
pub fn ticket_mock_path<H: Host>(
    host: &H,
    a: TicketMockArgs,
) -> Result<std::path::PathBuf, String> {
    c::ticket_mock_path(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

/// The ticket's saved mock as HTML, so another Mac can open a copy.
pub fn ticket_mock_html<H: Host>(host: &H, a: TicketMockArgs) -> Result<String, String> {
    c::ticket_mock_html(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketResumeArgs {
    pub workspace_id: String,
    pub id: u32,
    pub note: Option<String>,
}

pub fn ticket_resume<H: Host>(host: &H, a: TicketResumeArgs) -> Result<(), String> {
    c::ticket_resume(engine(host)?, &a.workspace_id, a.id, a.note).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketSendBackArgs {
    pub workspace_id: String,
    pub id: u32,
    pub notes: String,
}

pub fn ticket_send_back<H: Host>(host: &H, a: TicketSendBackArgs) -> Result<(), String> {
    c::ticket_send_back(engine(host)?, &a.workspace_id, a.id, &a.notes).map_err(msg)
}

pub fn ticket_approve<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::ticket_approve(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn ticket_reset<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::ticket_reset(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn ticket_archive_done<H: Host>(host: &H, a: ProjectArgs) -> Result<usize, String> {
    c::ticket_archive_done(engine(host)?, &a.workspace_id).map_err(msg)
}

pub fn ticket_delete<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::ticket_delete(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn ticket_stops<H: Host>(
    host: &H,
    a: ProjectArgs,
) -> Result<Vec<crate::tickets::stops::Stop>, String> {
    c::ticket_stops(engine(host)?, &a.workspace_id).map_err(msg)
}

pub fn ticket_proof_get<H: Host>(host: &H, a: TicketArgs) -> Result<Option<c::ProofView>, String> {
    c::ticket_proof_get(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn ticket_proof_picture<H: Host>(host: &H, a: TicketFileArgs) -> Result<String, String> {
    c::ticket_proof_picture(engine(host)?, &a.workspace_id, a.id, &a.file).map_err(msg)
}

pub fn ticket_proof_checks<H: Host>(
    host: &H,
    a: ProjectArgs,
) -> Result<Vec<c::ProofCheck>, String> {
    c::ticket_proof_checks(engine(host)?, &a.workspace_id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofLookedArgs {
    pub workspace_id: String,
    pub proof_id: i64,
    pub index: usize,
}

pub fn ticket_proof_looked<H: Host>(host: &H, a: ProofLookedArgs) -> Result<(), String> {
    c::ticket_proof_looked(engine(host)?, &a.workspace_id, a.proof_id, a.index).map_err(msg)
}

/// The workspace picks the machine: Proof's browser lives where its board does.
pub fn proof_browser_state<H: Host>(
    host: &H,
    _: ProjectArgs,
) -> Result<crate::tickets::proof_browser::BrowserState, String> {
    Ok(c::proof_browser_state(engine(host)?))
}

pub fn proof_browser_install<H: Host>(host: &H, _: ProjectArgs) -> Result<(), String> {
    c::proof_browser_install(engine(host)?).map_err(msg)
}

pub fn ticket_debug_report<H: Host>(host: &H, a: TicketArgs) -> Result<String, String> {
    c::ticket_debug_report(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn ticket_merge_get<H: Host>(host: &H, a: TicketArgs) -> Result<Option<MergeView>, String> {
    c::ticket_merge_get(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn ticket_merge_accept<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::ticket_merge_accept(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeSendBackArgs {
    pub workspace_id: String,
    pub id: u32,
    pub notes: String,
}

pub fn ticket_merge_send_back<H: Host>(host: &H, a: MergeSendBackArgs) -> Result<(), String> {
    c::ticket_merge_send_back(engine(host)?, &a.workspace_id, a.id, &a.notes).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeUndoArgs {
    pub workspace_id: String,
    pub merge_id: i64,
}

pub fn ticket_merge_undo<H: Host>(host: &H, a: MergeUndoArgs) -> Result<(), String> {
    c::ticket_merge_undo(engine(host)?, &a.workspace_id, a.merge_id).map_err(msg)
}

pub fn ticket_detail<H: Host>(host: &H, a: TicketArgs) -> Result<TicketDetailDto, String> {
    c::ticket_detail(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketChangesArgs {
    pub workspace_id: String,
    pub id: u32,
    pub since_review: bool,
}

pub fn ticket_changes<H: Host>(
    host: &H,
    a: TicketChangesArgs,
) -> Result<Vec<FileChangeDto>, String> {
    c::ticket_changes(engine(host)?, &a.workspace_id, a.id, a.since_review).map_err(msg)
}

pub fn ticket_commits<H: Host>(host: &H, a: TicketArgs) -> Result<TicketCommitsDto, String> {
    c::ticket_commits(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketCommitChangesArgs {
    pub workspace_id: String,
    pub id: u32,
    pub hash: String,
}

pub fn ticket_commit_changes<H: Host>(
    host: &H,
    a: TicketCommitChangesArgs,
) -> Result<Vec<FileChangeDto>, String> {
    c::ticket_commit_changes(engine(host)?, &a.workspace_id, a.id, &a.hash).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerCreateArgs {
    pub workspace_id: String,
    pub input: TriggerInput,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerUpdateArgs {
    pub workspace_id: String,
    pub id: u32,
    pub input: TriggerInput,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerPreviewArgs {
    pub workspace_id: String,
    pub schedule: Schedule,
}

pub fn trigger_list<H: Host>(host: &H, a: ProjectArgs) -> Result<TriggersDto, String> {
    c::trigger_list(engine(host)?, &a.workspace_id).map_err(msg)
}

pub fn trigger_create<H: Host>(host: &H, a: TriggerCreateArgs) -> Result<TriggerDto, String> {
    c::trigger_create(engine(host)?, &a.workspace_id, a.input).map_err(msg)
}

pub fn trigger_update<H: Host>(host: &H, a: TriggerUpdateArgs) -> Result<TriggerDto, String> {
    c::trigger_update(engine(host)?, &a.workspace_id, a.id, a.input).map_err(msg)
}

pub fn trigger_delete<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::trigger_delete(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

pub fn trigger_run_now<H: Host>(host: &H, a: TicketArgs) -> Result<(), String> {
    c::trigger_run_now(engine(host)?, &a.workspace_id, a.id).map_err(msg)
}

/// The workspace picks the host; the time itself does not depend on it.
pub fn trigger_preview<H: Host>(host: &H, a: TriggerPreviewArgs) -> Result<u64, String> {
    c::trigger_preview(engine(host)?, &a.schedule).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConfigGetArgs {
    pub workspace_id: Option<String>,
}

pub fn board_config_get<H: Host>(
    host: &H,
    a: BoardConfigGetArgs,
) -> Result<BoardConfigDto, String> {
    c::board_config_get(engine(host)?, a.workspace_id.as_deref()).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConfigSetArgs {
    pub workspace_id: Option<String>,
    pub partial: Value,
}

pub fn board_config_set<H: Host>(
    host: &H,
    a: BoardConfigSetArgs,
) -> Result<BoardConfigDto, ValidationErrors> {
    let eng = engine(host).map_err(ValidationErrors::general)?;
    let dto = c::board_config_set(eng, a.workspace_id.as_deref(), &a.partial)?;
    // `None` is the global defaults, which every workspace reads.
    host.emit(
        "board-config-changed",
        serde_json::json!({ "workspaceId": a.workspace_id }),
    );
    Ok(dto)
}

pub fn board_confirms<H: Host>(host: &H, _: NoArgs) -> Result<Vec<BoardConfirmDto>, String> {
    Ok(c::board_confirms(engine(host)?))
}

#[derive(Debug, Deserialize)]
pub struct ConfirmRespondArgs {
    pub id: u64,
    pub allow: bool,
}

pub fn board_confirm_respond<H: Host>(host: &H, a: ConfirmRespondArgs) -> Result<(), String> {
    c::board_confirm_respond(engine(host)?, a.id, a.allow).map_err(msg)
}
