//! Claude (ACP) tab commands.

use hmux_core::ids::{AgentId, WorkspaceId};
use serde::{Deserialize, Serialize};

use crate::acp_runtime::{
    bg_tasks::BgTask, AcpCommand, AcpConfigOption, AcpQueued, AcpRuntime, AcpTabState, ChatBlock,
    HereFailed, QuestionAnswer, Wanted,
};
use crate::app_state::{lock, AppState};
use crate::dto::{AcpSubagentDto, AgentDto, TeamTaskDto};
use crate::host::Host;

use super::AgentIdArgs;

pub(super) fn acp(state: &AppState) -> Result<&AcpRuntime, String> {
    state
        .acp
        .get()
        .ok_or_else(|| "Claude tabs are not ready".to_string())
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptArgs {
    pub agent_id: String,
    pub text: String,
    pub files: Option<Vec<String>>,
    /// Ids of the agents mentioned with @, which this tab may now message.
    pub mentions: Option<Vec<String>>,
    /// Those of the linked workspace's other machine.
    pub linked_mentions: Option<Vec<LinkedMention>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinkedMention {
    pub id: String,
    pub name: String,
}

/// Send a prompt (and attached files) to a Claude (ACP) tab, starting its
/// adapter if needed.
pub fn acp_prompt<H: Host>(host: &H, a: PromptArgs) -> Result<(), String> {
    let files = a.files.unwrap_or_default();
    if a.text.trim().is_empty() && files.is_empty() {
        return Err("empty prompt".into());
    }
    if files.iter().any(|f| !std::path::Path::new(f).is_absolute()) {
        return Err("attached files must be absolute paths".into());
    }
    // The owner typing in a Blocked ticket's tab answers / resumes it. Only this
    // command (typed messages) tells the board; the engine's own prompts don't.
    if let Some(engine) = host.ticket_engine() {
        engine.on_owner_message(&a.agent_id, a.text.trim());
    }
    let rt = acp(host.state())?;
    // The owner wrote here (only typed messages come this way, never a wake).
    rt.owner_wrote(&a.agent_id);
    // Before the prompt, which carries the note saying who may be asked.
    rt.grant_asks(&a.agent_id, &a.mentions.unwrap_or_default());
    let linked: Vec<(String, String)> = a
        .linked_mentions
        .unwrap_or_default()
        .into_iter()
        .map(|m| (m.id, m.name))
        .collect();
    rt.grant_linked_asks(&a.agent_id, &linked);
    rt.prompt_with_files(&a.agent_id, a.text.trim(), &files)
        .map_err(err)
}

/// The text of a Claude tab's newest assistant message.
pub fn acp_last_reply<H: Host>(host: &H, a: AgentIdArgs) -> Result<Option<String>, String> {
    Ok(acp(host.state())?.last_reply(&a.agent_id))
}

/// Skip the auto-compact after this Claude tab's next turn (a handoff brief).
pub fn acp_hold_auto_compact<H: Host>(host: &H, a: AgentIdArgs) -> Result<(), String> {
    acp(host.state())?.hold_auto_compact(&a.agent_id);
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RolloverArgs {
    pub agent_id: String,
    pub brief: String,
}

/// Replace a Claude tab's session with a fresh one seeded with `brief`.
pub fn acp_rollover<H: Host>(host: &H, a: RolloverArgs) -> Result<(), String> {
    acp(host.state())?
        .rollover(&a.agent_id, &a.brief)
        .map_err(err)
}

/// Cancel a Claude tab's running turn.
pub fn acp_cancel<H: Host>(host: &H, a: AgentIdArgs) -> Result<(), String> {
    acp(host.state())?.cancel(&a.agent_id);
    Ok(())
}

/// Messages typed while a Claude tab was busy, waiting for the turn to end.
pub fn acp_queue<H: Host>(host: &H, a: AgentIdArgs) -> Result<Vec<AcpQueued>, String> {
    Ok(acp(host.state())?.queue(&a.agent_id))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedArgs {
    pub agent_id: String,
    pub id: u64,
}

/// Take a queued message out (to edit or drop it); `null` if it already went.
pub fn acp_unqueue<H: Host>(host: &H, a: QueuedArgs) -> Result<Option<AcpQueued>, String> {
    Ok(acp(host.state())?.unqueue(&a.agent_id, a.id))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EndEditArgs {
    pub agent_id: String,
    pub id: u64,
    /// The new text; `None` cancels the edit.
    pub text: Option<String>,
}

/// Start editing a queued message in place; false if it already went.
pub fn acp_begin_edit<H: Host>(host: &H, a: QueuedArgs) -> Result<bool, String> {
    Ok(acp(host.state())?.begin_edit(&a.agent_id, a.id))
}

/// End an in-place edit (saving `text`, or cancelling); false if it already went.
pub fn acp_end_edit<H: Host>(host: &H, a: EndEditArgs) -> Result<bool, String> {
    Ok(acp(host.state())?.end_edit(&a.agent_id, a.id, a.text))
}

/// Send a queued message now: stops the running turn, then sends it.
pub fn acp_send_now<H: Host>(host: &H, a: QueuedArgs) -> Result<(), String> {
    acp(host.state())?.send_now(&a.agent_id, a.id).map_err(err)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionArgs {
    pub agent_id: String,
    pub request_id: String,
    pub option_id: String,
}

/// Answer a Claude tab's open permission request.
pub fn acp_permission<H: Host>(host: &H, a: PermissionArgs) -> Result<(), String> {
    acp(host.state())?
        .answer_permission(&a.agent_id, &a.request_id, &a.option_id)
        .map_err(err)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnswerQuestionArgs {
    pub agent_id: String,
    pub request_id: String,
    pub action: String,
    pub content: Option<serde_json::Value>,
}

/// Answer a Claude tab's open question card: `accept` with the filled
/// fields, or `decline` (skipped).
pub fn acp_answer_question<H: Host>(host: &H, a: AnswerQuestionArgs) -> Result<(), String> {
    let answer = question_answer(&a.action, a.content)?;
    acp(host.state())?
        .answer_question(&a.agent_id, &a.request_id, answer)
        .map_err(err)
}

pub fn question_answer(
    action: &str,
    content: Option<serde_json::Value>,
) -> Result<QuestionAnswer, String> {
    match action {
        "accept" => Ok(QuestionAnswer::Accept(
            content.unwrap_or(serde_json::Value::Null),
        )),
        "decline" => Ok(QuestionAnswer::Decline),
        other => Err(format!("unknown answer action {other:?}")),
    }
}

#[derive(Debug, Serialize)]
pub struct AcpBlocksDto {
    pub blocks: Vec<ChatBlock>,
    pub next: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlocksArgs {
    pub agent_id: String,
    pub from: usize,
}

/// A Claude tab's conversation from block `from`.
pub fn acp_blocks<H: Host>(host: &H, a: BlocksArgs) -> Result<AcpBlocksDto, String> {
    let (blocks, next) = acp(host.state())?.blocks_page(&a.agent_id, a.from);
    Ok(AcpBlocksDto { blocks, next })
}

/// Load a Claude tab's stored conversation without a prompt (opened after a
/// relaunch); false when there is nothing to resume or it already runs.
pub fn acp_resume<H: Host>(host: &H, a: AgentIdArgs) -> Result<bool, String> {
    acp(host.state())?
        .try_resume(&a.agent_id)
        .map_err(|e| e.to_string())
}

/// The subagents of a Claude tab, oldest first.
pub fn acp_subagents<H: Host>(host: &H, a: AgentIdArgs) -> Result<Vec<AcpSubagentDto>, String> {
    let state = host.state();
    let infos = acp(state)?.subagents(&a.agent_id);
    let store = lock(&state.store);
    Ok(infos
        .iter()
        .filter_map(|i| {
            store
                .agent(&AgentId(i.id.clone()))
                .map(|ag| AcpSubagentDto::of(i, ag))
        })
        .collect())
}

/// A Claude tab's background tasks, oldest first.
pub fn acp_bg_tasks<H: Host>(host: &H, a: AgentIdArgs) -> Result<Vec<BgTask>, String> {
    Ok(acp(host.state())?.bg_tasks(&a.agent_id))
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BgOutputArgs {
    pub agent_id: String,
    pub task_id: String,
    pub from_offset: u64,
}

pub fn acp_bg_task_output<H: Host>(host: &H, a: BgOutputArgs) -> Result<BgOutputDto, String> {
    let (text, offset, skipped) =
        acp(host.state())?.bg_task_output(&a.agent_id, &a.task_id, a.from_offset)?;
    Ok(BgOutputDto {
        text,
        offset,
        skipped,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BgStopArgs {
    pub agent_id: String,
    pub task_id: String,
}

/// Stop a running background task.
pub fn acp_bg_task_stop<H: Host>(host: &H, a: BgStopArgs) -> Result<(), String> {
    acp(host.state())?.stop_bg_task(&a.agent_id, &a.task_id)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveSubagentArgs {
    pub lead_id: String,
    pub who: String,
}

/// Delete one of a Claude tab's subagents (by id or name); the lead is told.
pub fn acp_remove_subagent<H: Host>(host: &H, a: RemoveSubagentArgs) -> Result<(), String> {
    acp(host.state())?
        .remove_by_owner(&a.lead_id, &a.who)
        .map_err(err)
}

/// The shared task list of the team a Claude tab leads (or belongs to).
pub fn acp_team_tasks<H: Host>(host: &H, a: AgentIdArgs) -> Result<Vec<TeamTaskDto>, String> {
    Ok(acp(host.state())?
        .team_tasks(&a.agent_id)
        .map_err(err)?
        .into_iter()
        .map(TeamTaskDto::from)
        .collect())
}

/// A Claude tab's state.
pub fn acp_state<H: Host>(host: &H, a: AgentIdArgs) -> Result<AcpTabState, String> {
    Ok(acp(host.state())?.state(&a.agent_id))
}

/// Start a Claude tab over: end its adapter and load the stored session again.
pub fn acp_reload<H: Host>(host: &H, a: AgentIdArgs) -> Result<(), String> {
    acp(host.state())?.reload(&a.agent_id);
    Ok(())
}

/// Restart a chat tab once its turn and background tasks are over. False when it
/// has none: nothing is kept, and the caller restarts it right away.
pub fn acp_restart_when_done<H: Host>(host: &H, a: AgentIdArgs) -> Result<bool, String> {
    Ok(acp(host.state())?.restart_when_done(&a.agent_id))
}

/// Drop a restart that waits for the tab's work.
pub fn acp_cancel_restart<H: Host>(host: &H, a: AgentIdArgs) -> Result<(), String> {
    acp(host.state())?.cancel_restart(&a.agent_id);
    Ok(())
}

/// Whether a restart waits for the tab's work.
pub fn acp_restart_waits<H: Host>(host: &H, a: AgentIdArgs) -> Result<bool, String> {
    Ok(acp(host.state())?.restart_waits(&a.agent_id))
}

/// The slash commands a Claude tab's adapter advertised.
pub fn acp_commands<H: Host>(host: &H, a: AgentIdArgs) -> Result<Vec<AcpCommand>, String> {
    Ok(acp(host.state())?.commands(&a.agent_id))
}

/// The session config options (model, effort, ...) a Claude tab's adapter reported.
pub fn acp_config<H: Host>(host: &H, a: AgentIdArgs) -> Result<Vec<AcpConfigOption>, String> {
    Ok(acp(host.state())?.config(&a.agent_id))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetConfigArgs {
    pub agent_id: String,
    pub config_id: String,
    pub value: String,
    /// Save an accepted mode/effort as the default (false for a keyboard cycle).
    #[serde(default = "remember_default")]
    pub remember: bool,
}

fn remember_default() -> bool {
    true
}

/// Set a Claude tab's config option (model, effort); only while the tab is idle.
pub fn acp_set_config<H: Host>(host: &H, a: SetConfigArgs) -> Result<(), String> {
    acp(host.state())?
        .set_config(&a.agent_id, &a.config_id, &a.value, a.remember)
        .map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartPickArgs {
    pub agent_id: String,
    /// `model`, `thought_level` or `mode`.
    pub category: String,
    pub value: String,
}

/// Pick a not-yet-started Claude tab's model, effort or mode; applied when its adapter starts.
pub fn acp_set_start_pick<H: Host>(host: &H, a: StartPickArgs) -> Result<(), String> {
    acp(host.state())?
        .set_start_pick(&a.agent_id, &a.category, &a.value)
        .map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeWantedArgs {
    pub app_id: String,
}

/// The tabs whose bridge waits for this app, for one that connects after
/// `claude-wanted` went out.
pub fn claude_wanted<H: Host>(host: &H, a: ClaudeWantedArgs) -> Result<Vec<Wanted>, String> {
    Ok(acp(host.state())?.claude_wanted(&a.app_id))
}

/// The account changed on this app's Mac: reload the tabs whose Claude runs there.
pub fn claude_here_reload<H: Host>(host: &H, a: ClaudeWantedArgs) -> Result<(), String> {
    acp(host.state())?.claude_here_reload(&a.app_id);
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeHereFailedArgs {
    pub agent_id: String,
    pub reason: HereFailed,
}

/// The app could not run a tab's Claude on its Mac.
pub fn claude_here_failed<H: Host>(host: &H, a: ClaudeHereFailedArgs) -> Result<(), String> {
    acp(host.state())?.claude_here_failed(&a.agent_id, a.reason);
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginArgs {
    pub workspace_id: String,
    pub acp_agent: Option<String>,
}

/// Open a Terminal tab running the user's Claude Code (or `codex login`,
/// `grok login`) so they can log in.
pub fn acp_login<H: Host>(host: &H, a: LoginArgs) -> Result<AgentDto, String> {
    let state = host.state();
    let path = hmux_core::paths::login_path();
    if a.acp_agent.as_deref() == Some("local") {
        return Err("Local has no sign-in".into());
    }
    if a.acp_agent.as_deref() == Some("codex") {
        let bin = crate::acp_runtime::codex::find(
            Some(std::ffi::OsStr::new(&path)),
            dirs::home_dir().as_deref(),
        )
        .ok_or_else(|| "Codex isn't installed".to_string())?;
        let id = state
            .open_agent_login(&WorkspaceId(a.workspace_id), "Codex login", &bin)
            .map_err(|e| format!("{e:#}"))?;
        let store = lock(&state.store);
        return Ok(AgentDto::from(store.agent(&id).expect("just added")));
    }
    if a.acp_agent.as_deref() == Some("grok") {
        let bin = crate::acp_runtime::grok::find(
            Some(std::ffi::OsStr::new(&path)),
            dirs::home_dir().as_deref(),
        )
        .ok_or_else(|| "Grok Build isn't installed".to_string())?;
        let id = state
            .open_agent_login(&WorkspaceId(a.workspace_id), "Grok login", &bin)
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
        .open_claude_login(&WorkspaceId(a.workspace_id), &claude)
        .map_err(|e| format!("{e:#}"))?;
    let store = lock(&state.store);
    Ok(AgentDto::from(store.agent(&id).expect("just added")))
}
