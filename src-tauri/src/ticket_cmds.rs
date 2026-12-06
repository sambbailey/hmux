//! The ticket board's `#[tauri::command]` wrappers, named as the UI invokes them.

use anyhow::Result;
use serde_json::Value;
use tauri::{AppHandle, Manager};

use hmux_runtime::tickets::commands::*;
use hmux_runtime::tickets::engine::{StartOutcome, TicketEngine};

fn engine(app: &AppHandle) -> Result<TicketEngine, String> {
    app.try_state::<TicketEngine>()
        .map(|s| s.inner().clone())
        .ok_or_else(|| "the ticket board is not available".to_string())
}

fn cmd<T>(r: Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("{e:#}"))
}

#[tauri::command(async)]
pub fn board_state(app: AppHandle, workspace_id: String) -> Result<BoardDto, String> {
    cmd(hmux_runtime::tickets::commands::board_state(
        &engine(&app)?,
        &workspace_id,
    ))
}

#[tauri::command(async)]
pub fn board_git_init(app: AppHandle, workspace_id: String) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::board_git_init(
        &engine(&app)?,
        &workspace_id,
    ))
}

#[tauri::command(async)]
pub fn ticket_create(
    app: AppHandle,
    workspace_id: String,
    title: String,
    description: String,
    acceptance: String,
    screenshots: Option<Vec<String>>,
    draft: Option<bool>,
) -> Result<TicketDto, String> {
    cmd(hmux_runtime::tickets::commands::ticket_create(
        &engine(&app)?,
        &workspace_id,
        &title,
        &description,
        &acceptance,
        &screenshots.unwrap_or_default(),
        draft.unwrap_or(false),
    ))
}

#[tauri::command(async)]
pub fn ticket_ready(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_ready(
        &engine(&app)?,
        &workspace_id,
        id,
    ))
}

#[tauri::command(async)]
pub fn ticket_update(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    title: Option<String>,
    description: Option<String>,
    acceptance: Option<String>,
) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_update(
        &engine(&app)?,
        &workspace_id,
        id,
        title,
        description,
        acceptance,
    ))
}

#[tauri::command(async)]
pub fn ticket_reorder(app: AppHandle, workspace_id: String, ids: Vec<u32>) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_reorder(
        &engine(&app)?,
        &workspace_id,
        &ids,
    ))
}

#[tauri::command(async)]
pub fn ticket_start(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<Option<String>, String> {
    cmd(
        hmux_runtime::tickets::commands::ticket_start(&engine(&app)?, &workspace_id, id).map(|o| {
            match o {
                StartOutcome::Started => None,
                StartOutcome::Queued(m) => Some(m),
            }
        }),
    )
}

#[tauri::command(async)]
pub fn ticket_move(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    to: String,
) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_move(
        &engine(&app)?,
        &workspace_id,
        id,
        &to,
    ))
}

#[tauri::command(async)]
pub fn ticket_answer(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    text: String,
) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_answer(
        &engine(&app)?,
        &workspace_id,
        id,
        &text,
    ))
}

#[tauri::command(async)]
pub fn ticket_resume(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    note: Option<String>,
) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_resume(
        &engine(&app)?,
        &workspace_id,
        id,
        note,
    ))
}

#[tauri::command(async)]
pub fn ticket_send_back(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    notes: String,
) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_send_back(
        &engine(&app)?,
        &workspace_id,
        id,
        &notes,
    ))
}

#[tauri::command(async)]
pub fn ticket_approve(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_approve(
        &engine(&app)?,
        &workspace_id,
        id,
    ))
}

#[tauri::command(async)]
pub fn ticket_reset(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_reset(
        &engine(&app)?,
        &workspace_id,
        id,
    ))
}

#[tauri::command(async)]
pub fn ticket_archive_done(app: AppHandle, workspace_id: String) -> Result<usize, String> {
    cmd(hmux_runtime::tickets::commands::ticket_archive_done(
        &engine(&app)?,
        &workspace_id,
    ))
}

#[tauri::command(async)]
pub fn ticket_delete(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::ticket_delete(
        &engine(&app)?,
        &workspace_id,
        id,
    ))
}

#[tauri::command(async)]
pub fn ticket_detail(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<TicketDetailDto, String> {
    cmd(hmux_runtime::tickets::commands::ticket_detail(
        &engine(&app)?,
        &workspace_id,
        id,
    ))
}

#[tauri::command(async)]
pub fn ticket_changes(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    since_review: bool,
) -> Result<Vec<FileChangeDto>, String> {
    cmd(hmux_runtime::tickets::commands::ticket_changes(
        &engine(&app)?,
        &workspace_id,
        id,
        since_review,
    ))
}

#[tauri::command(async)]
pub fn ticket_commits(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<TicketCommitsDto, String> {
    cmd(hmux_runtime::tickets::commands::ticket_commits(
        &engine(&app)?,
        &workspace_id,
        id,
    ))
}

#[tauri::command(async)]
pub fn ticket_commit_changes(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    hash: String,
) -> Result<Vec<FileChangeDto>, String> {
    cmd(hmux_runtime::tickets::commands::ticket_commit_changes(
        &engine(&app)?,
        &workspace_id,
        id,
        &hash,
    ))
}

#[tauri::command(async)]
pub fn board_config_get(
    app: AppHandle,
    workspace_id: Option<String>,
) -> Result<BoardConfigDto, String> {
    cmd(hmux_runtime::tickets::commands::board_config_get(
        &engine(&app)?,
        workspace_id.as_deref(),
    ))
}

#[tauri::command(async)]
pub fn board_config_set(
    app: AppHandle,
    workspace_id: Option<String>,
    partial: Value,
) -> Result<BoardConfigDto, ValidationErrors> {
    let eng = engine(&app).map_err(ValidationErrors::general)?;
    hmux_runtime::tickets::commands::board_config_set(&eng, workspace_id.as_deref(), &partial)
}

#[tauri::command(async)]
pub fn board_confirms(app: AppHandle) -> Result<Vec<BoardConfirmDto>, String> {
    Ok(hmux_runtime::tickets::commands::board_confirms(&engine(
        &app,
    )?))
}

#[tauri::command(async)]
pub fn board_confirm_respond(app: AppHandle, id: u64, allow: bool) -> Result<(), String> {
    cmd(hmux_runtime::tickets::commands::board_confirm_respond(
        &engine(&app)?,
        id,
        allow,
    ))
}

#[cfg(test)]
mod tests {
    /// A sync Tauri command runs on the main thread, and these do git (numstat,
    /// diffs, worktree removal, branch facts): all of them must be `(async)`.
    #[test]
    fn every_ticket_command_runs_off_the_main_thread() {
        let src = include_str!("ticket_cmds.rs");
        let lines: Vec<&str> = src.lines().collect();
        let mut seen = 0;
        let mut bad = Vec::new();
        for (i, l) in lines.iter().enumerate() {
            if l.trim_start().starts_with("pub fn ") {
                seen += 1;
                let attr = lines[..i]
                    .iter()
                    .rev()
                    .find(|x| x.trim_start().starts_with("#[tauri::command"))
                    .copied()
                    .unwrap_or("");
                if !attr.contains("(async)") {
                    bad.push(l.trim().to_string());
                }
            }
        }
        assert!(seen >= 14, "found {seen} commands");
        assert!(
            bad.is_empty(),
            "sync ticket commands (main thread): {bad:?}"
        );
    }
}
