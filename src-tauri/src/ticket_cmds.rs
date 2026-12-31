//! The ticket board's `#[tauri::command]` wrappers, named as the UI invokes
//! them. Each calls the same function the daemon dispatches by name.

use serde_json::{json, Value};
use tauri::AppHandle;

use hmux_runtime::api;
use hmux_runtime::tickets::commands::{
    BoardConfigDto, BoardConfirmDto, BoardDto, FileChangeDto, TicketCommitsDto, TicketDetailDto,
    TicketDto, TriggerDto, TriggersDto, ValidationErrors,
};
use hmux_runtime::tickets::trigger::{Schedule, TriggerInput};

use crate::commands::{off_main, path_from_runtime};
use crate::tauri_host::TauriHost;

#[tauri::command(async)]
pub fn board_state(app: AppHandle, workspace_id: String) -> Result<BoardDto, String> {
    api::board_state(&TauriHost(app), api::ProjectArgs { workspace_id })
}

#[tauri::command(async)]
pub fn board_git_init(app: AppHandle, workspace_id: String) -> Result<(), String> {
    api::board_git_init(&TauriHost(app), api::ProjectArgs { workspace_id })
}

#[tauri::command(async)]
#[allow(clippy::too_many_arguments)]
pub fn ticket_create(
    app: AppHandle,
    workspace_id: String,
    title: String,
    description: String,
    acceptance: String,
    screenshots: Option<Vec<String>>,
    draft: Option<bool>,
    kind: Option<String>,
    parent_id: Option<u32>,
    naming: Option<bool>,
) -> Result<TicketDto, String> {
    api::ticket_create(
        &TauriHost(app),
        api::TicketCreateArgs {
            workspace_id,
            title,
            description,
            acceptance,
            screenshots,
            draft,
            kind,
            parent_id,
            naming,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_ready(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    api::ticket_ready(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_park(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    api::ticket_park(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_plan_open(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    model: Option<String>,
    effort: Option<String>,
    files: Option<Vec<String>>,
) -> Result<String, String> {
    let args = api::TicketPlanOpenArgs {
        workspace_id,
        id,
        model,
        effort,
        files: files.unwrap_or_default(),
    };
    api::ticket_plan_open(&TauriHost(app), args)
}

#[tauri::command(async)]
pub fn ticket_plan_approve(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<Option<String>, String> {
    api::ticket_plan_approve(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_plan_undo(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    event: i64,
) -> Result<(), String> {
    api::ticket_plan_undo(
        &TauriHost(app),
        api::TicketPlanUndoArgs {
            workspace_id,
            id,
            event,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_pick_model(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    tier: hmux_runtime::tickets::ModelTier,
) -> Result<(), String> {
    api::ticket_pick_model(
        &TauriHost(app),
        api::TicketPickModelArgs {
            workspace_id,
            id,
            tier,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_update(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    title: Option<String>,
    description: Option<String>,
    acceptance: Option<String>,
    screenshots: Option<Vec<String>>,
) -> Result<(), String> {
    api::ticket_update(
        &TauriHost(app),
        api::TicketUpdateArgs {
            workspace_id,
            id,
            title,
            description,
            acceptance,
            screenshots,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_reorder(app: AppHandle, workspace_id: String, ids: Vec<u32>) -> Result<(), String> {
    api::ticket_reorder(
        &TauriHost(app),
        api::TicketReorderArgs { workspace_id, ids },
    )
}

#[tauri::command(async)]
pub fn ticket_start(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<Option<String>, String> {
    api::ticket_start(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_move(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    to: String,
) -> Result<(), String> {
    api::ticket_move(
        &TauriHost(app),
        api::TicketMoveArgs {
            workspace_id,
            id,
            to,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_plan_change_approve(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<(), String> {
    api::ticket_plan_change_approve(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_answer(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    text: String,
) -> Result<(), String> {
    api::ticket_answer(
        &TauriHost(app),
        api::TicketAnswerArgs {
            workspace_id,
            id,
            text,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_open_ask(
    app: AppHandle,
    agent_id: String,
) -> Result<Option<hmux_runtime::tickets::commands::OpenAskDto>, String> {
    api::ticket_open_ask(&TauriHost(app), api::AgentArgs { agent_id })
}

/// A question's picture, as a data URL.
#[tauri::command(async)]
pub fn ticket_ask_picture(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    file: String,
) -> Result<String, String> {
    api::ticket_ask_picture(
        &TauriHost(app),
        api::TicketFileArgs {
            workspace_id,
            id,
            file,
        },
    )
}

/// Open the file a question points at (a mock, a doc) in its default app.
#[tauri::command]
pub async fn ticket_open_file(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    file: String,
) -> Result<(), String> {
    let args = json!({ "workspaceId": workspace_id, "id": id, "file": file });
    open_ticket_path(app, "ticket_file_path", args).await
}

/// Open the ticket's saved mock in its default app.
#[tauri::command]
pub async fn ticket_open_mock(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    let args = json!({ "workspaceId": workspace_id, "id": id });
    open_ticket_path(app, "ticket_mock_path", args).await
}

/// The ticket's saved mock as HTML (asked of a remote's hmux).
#[tauri::command(async)]
pub fn ticket_mock_html(app: AppHandle, workspace_id: String, id: u32) -> Result<String, String> {
    api::ticket_mock_html(&TauriHost(app), api::TicketMockArgs { workspace_id, id })
}

/// The most of a remote's mock that is written here.
const MOCK_HTML_LIMIT: usize = 10_000_000;

/// Open a remote ticket's mock: its HTML, which this Mac cannot read from
/// the remote, goes into a sandboxed copy in the temp folder.
#[tauri::command]
pub async fn open_mock_html(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    html: String,
) -> Result<(), String> {
    off_main(move || {
        use tauri_plugin_opener::OpenerExt;
        if html.len() > MOCK_HTML_LIMIT {
            return Err("the mock is too large to open".into());
        }
        let root = std::env::temp_dir().join("hmux-mocks");
        let path = write_mock_copy(&root, &workspace_id, id, &html).map_err(|e| e.to_string())?;
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|e| e.to_string())
    })
    .await
}

/// A page that shows a remote's untrusted `html` in a frame that may run its
/// scripts but has no origin, no popups, no way to move the top page, and
/// (the policy is inherited) no network or local files.
fn sandboxed(html: &str) -> String {
    let doc = html.replace('&', "&amp;").replace('"', "&quot;");
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\">\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:\">\n\
         <title>Mock</title>\n\
         <style>html,body{{margin:0;height:100%}}iframe{{display:block;width:100%;height:100%;border:0}}</style>\n\
         </head><body><iframe sandbox=\"allow-scripts\" srcdoc=\"{doc}\"></iframe></body></html>\n"
    )
}

/// Write the sandboxed copy as `root/<workspace>-T-<id>.html`, replacing an
/// earlier one. The workspace part keeps only `[A-Za-z0-9_-]`.
fn write_mock_copy(
    root: &std::path::Path,
    workspace_id: &str,
    id: u32,
    html: &str,
) -> std::io::Result<std::path::PathBuf> {
    let ws: String = workspace_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    std::fs::create_dir_all(root)?;
    let path = root.join(format!("{ws}-T-{id}.html"));
    std::fs::write(&path, sandboxed(html))?;
    Ok(path)
}

async fn open_ticket_path(
    app: AppHandle,
    method: &'static str,
    args: serde_json::Value,
) -> Result<(), String> {
    off_main(move || {
        use tauri_plugin_opener::OpenerExt;
        let path = path_from_runtime(&app, method, args)?;
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command(async)]
pub fn ticket_resume(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    note: Option<String>,
) -> Result<(), String> {
    api::ticket_resume(
        &TauriHost(app),
        api::TicketResumeArgs {
            workspace_id,
            id,
            note,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_send_back(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    notes: String,
) -> Result<(), String> {
    api::ticket_send_back(
        &TauriHost(app),
        api::TicketSendBackArgs {
            workspace_id,
            id,
            notes,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_approve(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    api::ticket_approve(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_reset(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    api::ticket_reset(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_archive_done(app: AppHandle, workspace_id: String) -> Result<usize, String> {
    api::ticket_archive_done(&TauriHost(app), api::ProjectArgs { workspace_id })
}

#[tauri::command(async)]
pub fn ticket_delete(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    api::ticket_delete(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_proof_get(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<Option<hmux_runtime::tickets::commands::ProofView>, String> {
    api::ticket_proof_get(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_proof_picture(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    file: String,
) -> Result<String, String> {
    api::ticket_proof_picture(
        &TauriHost(app),
        api::TicketFileArgs {
            workspace_id,
            id,
            file,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_proof_checks(
    app: AppHandle,
    workspace_id: String,
) -> Result<Vec<hmux_runtime::tickets::commands::ProofCheck>, String> {
    api::ticket_proof_checks(&TauriHost(app), api::ProjectArgs { workspace_id })
}

#[tauri::command(async)]
pub fn ticket_proof_looked(
    app: AppHandle,
    workspace_id: String,
    proof_id: i64,
    index: usize,
) -> Result<(), String> {
    api::ticket_proof_looked(
        &TauriHost(app),
        api::ProofLookedArgs {
            workspace_id,
            proof_id,
            index,
        },
    )
}

#[tauri::command(async)]
pub fn proof_browser_state(
    app: AppHandle,
    workspace_id: String,
) -> Result<hmux_runtime::tickets::proof_browser::BrowserState, String> {
    api::proof_browser_state(&TauriHost(app), api::ProjectArgs { workspace_id })
}

#[tauri::command(async)]
pub fn proof_browser_install(app: AppHandle, workspace_id: String) -> Result<(), String> {
    api::proof_browser_install(&TauriHost(app), api::ProjectArgs { workspace_id })
}

#[tauri::command(async)]
pub fn ticket_stops(
    app: AppHandle,
    workspace_id: String,
) -> Result<Vec<hmux_runtime::tickets::stops::Stop>, String> {
    api::ticket_stops(&TauriHost(app), api::ProjectArgs { workspace_id })
}

#[tauri::command(async)]
pub fn ticket_debug_report(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<String, String> {
    api::ticket_debug_report(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_merge_get(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<Option<hmux_runtime::tickets::merger::MergeView>, String> {
    api::ticket_merge_get(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_merge_accept(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    api::ticket_merge_accept(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_merge_send_back(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    notes: String,
) -> Result<(), String> {
    api::ticket_merge_send_back(
        &TauriHost(app),
        api::MergeSendBackArgs {
            workspace_id,
            id,
            notes,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_merge_undo(
    app: AppHandle,
    workspace_id: String,
    merge_id: i64,
) -> Result<(), String> {
    api::ticket_merge_undo(
        &TauriHost(app),
        api::MergeUndoArgs {
            workspace_id,
            merge_id,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_detail(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<TicketDetailDto, String> {
    api::ticket_detail(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_changes(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    since_review: bool,
) -> Result<Vec<FileChangeDto>, String> {
    api::ticket_changes(
        &TauriHost(app),
        api::TicketChangesArgs {
            workspace_id,
            id,
            since_review,
        },
    )
}

#[tauri::command(async)]
pub fn ticket_commits(
    app: AppHandle,
    workspace_id: String,
    id: u32,
) -> Result<TicketCommitsDto, String> {
    api::ticket_commits(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn ticket_commit_changes(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    hash: String,
) -> Result<Vec<FileChangeDto>, String> {
    api::ticket_commit_changes(
        &TauriHost(app),
        api::TicketCommitChangesArgs {
            workspace_id,
            id,
            hash,
        },
    )
}

#[tauri::command(async)]
pub fn board_config_get(
    app: AppHandle,
    workspace_id: Option<String>,
) -> Result<BoardConfigDto, String> {
    api::board_config_get(&TauriHost(app), api::BoardConfigGetArgs { workspace_id })
}

#[tauri::command(async)]
pub fn trigger_list(app: AppHandle, workspace_id: String) -> Result<TriggersDto, String> {
    api::trigger_list(&TauriHost(app), api::ProjectArgs { workspace_id })
}

#[tauri::command(async)]
pub fn trigger_create(
    app: AppHandle,
    workspace_id: String,
    input: TriggerInput,
) -> Result<TriggerDto, String> {
    api::trigger_create(
        &TauriHost(app),
        api::TriggerCreateArgs {
            workspace_id,
            input,
        },
    )
}

#[tauri::command(async)]
pub fn trigger_update(
    app: AppHandle,
    workspace_id: String,
    id: u32,
    input: TriggerInput,
) -> Result<TriggerDto, String> {
    api::trigger_update(
        &TauriHost(app),
        api::TriggerUpdateArgs {
            workspace_id,
            id,
            input,
        },
    )
}

#[tauri::command(async)]
pub fn trigger_delete(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    api::trigger_delete(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn trigger_run_now(app: AppHandle, workspace_id: String, id: u32) -> Result<(), String> {
    api::trigger_run_now(&TauriHost(app), api::TicketArgs { workspace_id, id })
}

#[tauri::command(async)]
pub fn trigger_preview(
    app: AppHandle,
    workspace_id: String,
    schedule: Schedule,
) -> Result<u64, String> {
    api::trigger_preview(
        &TauriHost(app),
        api::TriggerPreviewArgs {
            workspace_id,
            schedule,
        },
    )
}

#[tauri::command(async)]
pub fn board_confirms(app: AppHandle) -> Result<Vec<BoardConfirmDto>, String> {
    api::board_confirms(&TauriHost(app), api::NoArgs {})
}

#[tauri::command(async)]
pub fn board_confirm_respond(app: AppHandle, id: u64, allow: bool) -> Result<(), String> {
    api::board_confirm_respond(&TauriHost(app), api::ConfirmRespondArgs { id, allow })
}

#[tauri::command(async)]
pub fn board_config_set(
    app: AppHandle,
    workspace_id: Option<String>,
    partial: Value,
) -> Result<BoardConfigDto, ValidationErrors> {
    api::board_config_set(
        &TauriHost(app),
        api::BoardConfigSetArgs {
            workspace_id,
            partial,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{sandboxed, write_mock_copy};

    #[test]
    fn a_remote_mock_cannot_leave_its_frame() {
        let out = sandboxed("</iframe><script>x</script>\" onload=\"y & z");
        assert_eq!(out.matches("<iframe").count(), 1);
        let sb: Vec<&str> = out.split("sandbox=\"").skip(1).collect();
        assert_eq!(sb.len(), 1);
        assert!(sb[0].starts_with("allow-scripts\""));
        let csp = out.find("Content-Security-Policy").unwrap();
        assert!(out.contains("content=\"default-src 'none';"));
        assert!(csp < out.find("<iframe").unwrap());
        assert!(!out.contains("\" onload="));
        assert!(out.contains("&quot; onload=&quot;y &amp; z"));
        assert!(!out.contains("allow-same-origin"));
    }

    #[test]
    fn a_mock_copy_stays_in_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("hmux-mocks");
        let a = write_mock_copy(&root, "../../a/b", 3, "one").unwrap();
        assert_eq!(a.parent().unwrap(), root);
        assert_eq!(a.file_name().unwrap(), "______a_b-T-3.html");
        let b = write_mock_copy(&root, "../../a/b", 3, "two").unwrap();
        assert_eq!(a, b);
        let text = std::fs::read_to_string(&b).unwrap();
        assert!(text.contains("srcdoc=\"two\""));
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    }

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
