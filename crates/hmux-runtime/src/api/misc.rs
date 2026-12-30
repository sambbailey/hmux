//! Commands that don't fit a bigger group: teammate focus, prefill, pasted
//! images, transcripts, and the agent login helpers.

use std::sync::Mutex;

use hmux_core::ids::AgentId;
use serde::Deserialize;

use crate::acp_runtime::{agent_auth, agent_models, auth, claude_models, codex, grok};
use crate::app_state::lock;
use crate::host::Host;

use super::{claude_binary, NoArgs};

fn msg(e: impl std::fmt::Display) -> String {
    format!("{e:#}")
}

pub fn save_pasted(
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

pub fn preview_data_url(path: &std::path::Path) -> anyhow::Result<String> {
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

/// Plain single-line text (no control characters, so no Enter or escapes), short.
pub fn validate_prefill(text: &str) -> Result<(), String> {
    if text.is_empty() || text.chars().count() > 200 || text.chars().any(|c| c.is_control()) {
        return Err("not plain single-line text".into());
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusTeammateArgs {
    pub agent_id: String,
    pub pane_id: Option<String>,
}

/// Show a teammate in the lead's terminal (select + zoom its pane), or with
/// no `pane_id` return to the lead (unzoomed).
pub fn focus_teammate<H: Host>(host: &H, a: FocusTeammateArgs) -> Result<(), String> {
    let state = host.state();
    let session = state.tmux_session_of(&a.agent_id).map_err(msg)?;
    let lead_pane = lock(&state.store)
        .agent(&AgentId(a.agent_id.clone()))
        .and_then(|x| x.lead_pane.clone());
    let known = lock(&state.teammates)
        .get(&a.agent_id)
        .cloned()
        .unwrap_or_default();
    let (pane, zoom) =
        crate::teams_runtime::resolve_focus(&known, lead_pane.as_deref(), a.pane_id.as_deref())?;
    state.tmux.focus_pane(&session, &pane, zoom).map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefillLeadArgs {
    pub agent_id: String,
    pub text: String,
}

/// Type `text` into the agent's lead pane without pressing Enter (the pane
/// needs no attached view). Used by "Message via lead".
pub fn prefill_lead<H: Host>(host: &H, a: PrefillLeadArgs) -> Result<(), String> {
    validate_prefill(&a.text)?;
    let state = host.state();
    let session = state.tmux_session_of(&a.agent_id).map_err(msg)?;
    let lead_pane = lock(&state.store)
        .agent(&AgentId(a.agent_id.clone()))
        .and_then(|x| x.lead_pane.clone());
    match lead_pane {
        Some(p) => state.tmux.send_literal_pane(&p, &a.text),
        None => state.tmux.send_literal(&session, &a.text),
    }
    .map_err(msg)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentTranscriptArgs {
    pub agent_id: String,
    pub sub_id: String,
    pub from_offset: Option<u64>,
}

/// A slice of a background subagent's transcript, from byte `from_offset`.
pub fn subagent_transcript<H: Host>(
    host: &H,
    a: SubagentTranscriptArgs,
) -> Result<crate::subagent_transcript::Chunk, String> {
    let projects = crate::claude_skill_setup::real_claude_dir()
        .map(|d| d.join("projects"))
        .ok_or_else(|| "no Claude config directory".to_string())?;
    let path =
        crate::subagent_transcript::resolve(host.state(), &projects, &a.agent_id, &a.sub_id)?;
    let (blocks, stats, offset) =
        crate::subagent_transcript::read_blocks(&path, a.from_offset.unwrap_or(0), 500);
    Ok(crate::subagent_transcript::Chunk {
        blocks,
        stats,
        offset,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentActivityArgs {
    pub agent_id: String,
}

/// What each working subagent of this lead did last, and how long ago it was heard from.
pub fn agent_activity<H: Host>(
    host: &H,
    a: AgentActivityArgs,
) -> Result<Vec<crate::heat::ActivityRow>, String> {
    let state = host.state();
    Ok(crate::heat::activity(state, state.acp.get(), &a.agent_id))
}

/// What every chat tab did last, for a screen that shows them all.
pub fn last_actions<H: Host>(host: &H, _: NoArgs) -> Result<Vec<crate::heat::LastAction>, String> {
    let state = host.state();
    Ok(crate::heat::last_actions(state, state.acp.get()))
}

#[derive(Debug, Deserialize)]
pub struct SavePastedImageArgs {
    pub data: String,
    pub mime: String,
}

/// Save a pasted image (base64) under the data dir so it can be attached like
/// a dropped file. Returns its path on the machine hosting the runtime.
pub fn save_pasted_image<H: Host>(host: &H, a: SavePastedImageArgs) -> Result<String, String> {
    save_pasted(&host.state().paths.data_dir, &a.data, &a.mime)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(msg)
}

#[derive(Debug, Deserialize)]
pub struct ImagePreviewArgs {
    pub path: String,
}

/// A `data:` URL of an attached image, for the thumbnail in a Claude tab's
/// message box. Only png/jpeg/gif/webp up to 10 MB.
pub fn image_preview<H: Host>(_: &H, a: ImagePreviewArgs) -> Result<String, String> {
    preview_data_url(std::path::Path::new(&a.path)).map_err(msg)
}

/// Whether `grok` is logged in. `Err` when it isn't installed.
pub fn grok_auth_status<H: Host>(_: &H, _: NoArgs) -> Result<bool, String> {
    let path = hmux_core::paths::login_path();
    grok::auth_status(
        Some(std::ffi::OsStr::new(&path)),
        dirs::home_dir().as_deref(),
    )
    .map(|s| s == agent_auth::AuthStatus::LoggedIn)
}

/// The models a new Grok Build tab offers. `Err` is `not_installed`,
/// `not_logged_in` or `failed`.
pub fn grok_models<H: Host>(_: &H, _: NoArgs) -> Result<Vec<agent_models::AgentModel>, String> {
    let path = hmux_core::paths::login_path();
    grok::models(
        Some(std::ffi::OsStr::new(&path)),
        dirs::home_dir().as_deref(),
    )
    .map_err(|e| e.kind().to_string())
}

/// The models a Local tab offers: those on this Mac that chat and use tools.
/// `Err` is `not_installed`, `not_running` or `failed`.
pub fn local_models<H: Host>(_: &H, _: NoArgs) -> Result<Vec<crate::ollama::LocalModel>, String> {
    use crate::ollama::OllamaError;
    crate::ollama::models(crate::ollama::BASE).map_err(|e| {
        match e {
            OllamaError::NotInstalled => "not_installed",
            OllamaError::NotRunning => "not_running",
            OllamaError::Failed(_) => "failed",
        }
        .to_string()
    })
}

/// Start the Ollama app.
pub fn open_ollama<H: Host>(_: &H, _: NoArgs) -> Result<(), String> {
    let status = std::process::Command::new("/usr/bin/open")
        .args(["-a", "Ollama"])
        .status()
        .map_err(|e| e.to_string())?;
    status
        .success()
        .then_some(())
        .ok_or_else(|| "Ollama didn't open".to_string())
}

/// Whether `codex` is logged in. `Err` when it isn't installed.
pub fn codex_auth_status<H: Host>(_: &H, _: NoArgs) -> Result<bool, String> {
    let path = hmux_core::paths::login_path();
    codex::auth_status(
        Some(std::ffi::OsStr::new(&path)),
        dirs::home_dir().as_deref(),
    )
    .map(|s| s == agent_auth::AuthStatus::LoggedIn)
}

/// The models a new Codex tab offers. `Err` is `not_installed`,
/// `not_logged_in` or `failed`.
pub fn codex_models<H: Host>(_: &H, _: NoArgs) -> Result<Vec<agent_models::AgentModel>, String> {
    let exe = crate::app_state::own_exe().map_err(|_| "failed".to_string())?;
    let path = hmux_core::paths::login_path();
    codex::models(
        exe.parent().unwrap_or(std::path::Path::new("")),
        Some(std::ffi::OsStr::new(&path)),
        dirs::home_dir().as_deref(),
    )
    .map_err(|e| e.kind().to_string())
}

/// The models the user's Claude Code offers (cached; see
/// [`claude_models`]). `Err` is `not_installed`, `not_logged_in` or `failed`.
pub fn claude_models<H: Host>(_: &H, _: NoArgs) -> Result<Vec<claude_models::ClaudeModel>, String> {
    claude_models::list().map_err(|e| e.kind().to_string())
}

/// Run `claude <args>`, blocking.
fn run_claude_auth(
    args: &'static [&'static str],
    timeout: std::time::Duration,
) -> Result<std::process::Output, String> {
    auth::run_auth(&claude_binary()?, args, timeout)
}

/// Run `claude auth status --json`.
fn fetch_auth_status() -> Result<auth::AuthStatus, String> {
    let out = run_claude_auth(
        &["auth", "status", "--json"],
        std::time::Duration::from_secs(10),
    )?;
    auth::parse_status(&String::from_utf8_lossy(&out.stdout))
}

/// The account hmux last saw. A change seen by `acp_auth_status` (a login in a
/// Terminal tab, or outside hmux) reloads every Claude tab.
static LAST_ACCOUNT: Mutex<Option<auth::Who>> = Mutex::new(None);

/// After hmux's own login/logout reloaded the tabs: remember the new account so
/// the next `acp_auth_status` doesn't reload them again.
fn remember_account() {
    if let Ok(s) = fetch_auth_status() {
        *lock(&LAST_ACCOUNT) = Some(auth::who(&s));
    }
}

/// Set while `claude auth login` or `logout` runs; one at a time.
static AUTH_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn acp_runtime<H: Host>(host: &H) -> Result<&crate::acp_runtime::AcpRuntime, String> {
    host.state()
        .acp
        .get()
        .ok_or_else(|| "Claude tabs are not ready".to_string())
}

/// Another account from here on: its limits are its own, and every Claude tab
/// reloads to use it. `claude-account-changed` tells the app, which passes it on
/// for the tabs it runs for remotes.
///
/// `why` goes to events.log, which otherwise shows only the tabs restarting.
fn account_changed<H: Host>(host: &H, why: &str) -> Result<(), String> {
    crate::eventlog::log(format!("reloading all Claude tabs: {why}"));
    host.state().core.forget_account(crate::app_state::now_ms());
    host.poller().account_changed();
    host.emit("claude-account-changed", serde_json::Value::Null);
    acp_runtime(host)?.reload_all();
    Ok(())
}

/// Claude Code's config names another account (a login in a terminal tab, or while
/// hmux was closed): check its usage and reload the Claude tabs, unless a status
/// check already did. False while hmux's own login runs, which does so itself.
pub fn account_seen<H: Host>(host: &H, who: &auth::Who) -> bool {
    if AUTH_BUSY.load(std::sync::atomic::Ordering::Acquire) {
        return false;
    }
    let known = lock(&LAST_ACCOUNT).replace(who.clone());
    if known.as_ref() != Some(who) {
        // Fails only when no Claude tab can be open yet.
        let _ = account_changed(host, "Claude Code's config names another account");
    }
    true
}

/// Who Claude Code is logged in as. Reloads every Claude tab if that changed
/// since the last look.
pub fn acp_auth_status<H: Host>(host: &H, _: NoArgs) -> Result<auth::AuthStatus, String> {
    let s = fetch_auth_status()?;
    let changed = {
        let mut last = lock(&LAST_ACCOUNT);
        let c = auth::account_changed(&last, &s).then(|| auth::change(&last, &s));
        *last = Some(auth::who(&s));
        c
    };
    if let Some(what) = changed {
        account_changed(host, &format!("the login status check saw {what}"))?;
    }
    Ok(s)
}

/// Run `claude auth login`; on success every Claude tab reloads with the new account.
pub fn acp_auth_login<H: Host>(host: &H, _: NoArgs) -> Result<auth::LoginOutcome, String> {
    let _busy = auth::BusyGuard::acquire(&AUTH_BUSY)?;
    let out = run_claude_auth(&["auth", "login"], std::time::Duration::from_secs(300))?;
    let outcome = auth::login_outcome(&out)?;
    if outcome == auth::LoginOutcome::Done {
        account_changed(host, "logged in from hmux")?;
        remember_account();
    }
    Ok(outcome)
}

/// Run `claude auth logout`, then reload every Claude tab.
pub fn acp_auth_logout<H: Host>(host: &H, _: NoArgs) -> Result<(), String> {
    let _busy = auth::BusyGuard::acquire(&AUTH_BUSY)?;
    let out = run_claude_auth(&["auth", "logout"], std::time::Duration::from_secs(10))?;
    if !out.status.success() {
        let e = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if e.is_empty() {
            "logout failed".into()
        } else {
            e
        });
    }
    account_changed(host, "logged out from hmux")?;
    remember_account();
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FsListArgs {
    /// An absolute folder; empty means the home folder.
    pub path: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsEntry {
    pub name: String,
    pub is_repo: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FsListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FsEntry>,
}

/// The folders inside `path` (hidden ones left out), for the remote folder
/// browser. Files are never listed.
pub fn fs_list<H: Host>(_host: &H, a: FsListArgs) -> Result<FsListing, String> {
    let dir = if a.path.trim().is_empty() {
        dirs::home_dir().ok_or("no home folder")?
    } else {
        std::path::PathBuf::from(&a.path)
    };
    if !dir.is_absolute() {
        return Err(format!("not an absolute path: {}", dir.display()));
    }
    let rd = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut entries: Vec<FsEntry> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // `metadata` follows symlinks, so a linked folder counts.
            let is_dir = std::fs::metadata(e.path())
                .map(|m| m.is_dir())
                .unwrap_or(false);
            (is_dir && !name.starts_with('.')).then(|| FsEntry {
                is_repo: e.path().join(".git").exists(),
                name,
            })
        })
        .collect();
    entries.sort_by_key(|e| e.name.to_lowercase());
    Ok(FsListing {
        path: dir.to_string_lossy().into_owned(),
        parent: dir.parent().map(|p| p.to_string_lossy().into_owned()),
        entries,
    })
}
