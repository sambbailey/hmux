//! In-app updates (prod release builds only), the way Zed does it: check in
//! the background, show an `Update` pill in the title bar, and on click
//! download the signed `hmux.app.tar.gz`, swap it over the running bundle and
//! relaunch. Quitting only detaches panes, so agents' tmux sessions survive the
//! restart (see `lifecycle`).
//!
//! The endpoint and public key live in `tauri.conf.json` (`plugins.updater`);
//! CI publishes `latest.json` + the tarball (`.github/workflows/release.yml`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::eventlog;

/// Payload: `UpdateDto`. Sent when a check finds a newer version.
pub const EVENT_AVAILABLE: &str = "update-available";

const FIRST_CHECK: Duration = Duration::from_secs(15);
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDto {
    pub version: String,
}

#[derive(Default)]
pub struct Pending {
    update: Mutex<Option<Update>>,
    /// Dev/QA preview (`HMUX_PREVIEW_UPDATE`): a fake pending version.
    preview: Option<String>,
    installing: AtomicBool,
}

/// Dev/QA only: `HMUX_PREVIEW_UPDATE=<version>` shows the Update pill for a
/// made-up version; clicking it fakes the download, then really restarts.
/// The relaunch drops the variable, so the pill is gone afterwards, as after
/// a real update. Ignored in prod.
pub const PREVIEW_ENV: &str = "HMUX_PREVIEW_UPDATE";
const PREVIEW_DOWNLOAD: Duration = Duration::from_secs(3);

fn preview_version(flavor: hmux_core::flavor::Flavor, env: Option<String>) -> Option<String> {
    (flavor != hmux_core::flavor::Flavor::Prod)
        .then_some(env?)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Only the prod release app updates itself: dev/QA builds and `--debug`
/// prod builds run from a checkout and must not replace themselves.
pub fn enabled() -> bool {
    crate::FLAVOR == hmux_core::flavor::Flavor::Prod && !cfg!(debug_assertions)
}

/// Setup step: register the state and, when enabled, start the check loop.
pub fn start(app: &AppHandle) {
    let preview = preview_version(crate::FLAVOR, std::env::var(PREVIEW_ENV).ok());
    if let Some(v) = &preview {
        eventlog::log(format!("update preview: pretending {v} is available"));
    }
    app.manage(Pending {
        preview,
        ..Pending::default()
    });
    if !enabled() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        loop {
            check_once(&app);
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

fn check_once(app: &AppHandle) {
    let found = tauri::async_runtime::block_on(async { app.updater()?.check().await });
    match found {
        Ok(Some(update)) => {
            let dto = UpdateDto {
                version: update.version.clone(),
            };
            let state = app.state::<Pending>();
            let mut slot = state.update.lock().unwrap_or_else(|e| e.into_inner());
            let is_new = slot
                .as_ref()
                .map(|u| u.version != update.version)
                .unwrap_or(true);
            *slot = Some(update);
            drop(slot);
            if is_new {
                eventlog::log(format!("update available: {}", dto.version));
                let _ = app.emit(EVENT_AVAILABLE, dto);
            }
        }
        Ok(None) => {}
        Err(e) => eventlog::log(format!("update check failed: {e}")),
    }
}

/// The update waiting to be installed, if any (for the UI on load).
#[tauri::command]
pub fn update_available(state: State<'_, Pending>) -> Option<UpdateDto> {
    if let Some(v) = &state.preview {
        return Some(UpdateDto { version: v.clone() });
    }
    let slot = state.update.lock().unwrap_or_else(|e| e.into_inner());
    slot.as_ref().map(|u| UpdateDto {
        version: u.version.clone(),
    })
}

/// Download and install the pending update, then relaunch. Only returns on
/// failure (or when nothing is pending); on success the app restarts.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let state = app.state::<Pending>();
    if let Some(v) = &state.preview {
        if state.installing.swap(true, Ordering::SeqCst) {
            return Err("The update is already being installed.".into());
        }
        eventlog::log(format!(
            "update preview: faking install of {v}, then restarting"
        ));
        let _ = tauri::async_runtime::spawn_blocking(|| std::thread::sleep(PREVIEW_DOWNLOAD)).await;
        // The relaunch goes through `open`, which passes our environment on:
        // drop the variable so the new instance comes back "updated".
        std::env::remove_var(PREVIEW_ENV);
        app.request_restart();
        return Ok(());
    }
    let update = state
        .update
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .ok_or("No update is available.")?;
    if state.installing.swap(true, Ordering::SeqCst) {
        return Err("The update is already being installed.".into());
    }
    eventlog::log(format!("installing update {}", update.version));
    let result = update.download_and_install(|_, _| {}, || {}).await;
    if let Err(e) = result {
        state.installing.store(false, Ordering::SeqCst);
        eventlog::log(format!("update install failed: {e}"));
        return Err(format!("Could not install the update: {e}"));
    }
    eventlog::log(format!("update {} installed: restarting", update.version));
    // Goes through RunEvent::Exit (panes detached, adapters stopped) and the
    // single-instance cleanup before relaunching via LaunchServices.
    app.request_restart();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A broken `plugins.updater` block makes the plugin fail at startup.
    #[test]
    fn checked_in_updater_config_parses() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let cfg: tauri_plugin_updater::Config =
            serde_json::from_value(conf["plugins"]["updater"].clone()).unwrap();
        assert_eq!(cfg.endpoints.len(), 1);
        assert_eq!(cfg.endpoints[0].scheme(), "https");
        assert!(cfg.endpoints[0].path().ends_with("/latest.json"));
        assert!(!cfg.pubkey.is_empty());
    }

    #[test]
    fn preview_is_dev_and_qa_only() {
        use hmux_core::flavor::Flavor;
        let v = || Some(" 9.9.9 ".to_string());
        assert_eq!(preview_version(Flavor::Dev, v()).as_deref(), Some("9.9.9"));
        assert_eq!(preview_version(Flavor::Qa, v()).as_deref(), Some("9.9.9"));
        assert_eq!(preview_version(Flavor::Prod, v()), None);
        assert_eq!(preview_version(Flavor::Dev, None), None);
        assert_eq!(preview_version(Flavor::Dev, Some("  ".into())), None);
    }

    #[test]
    fn only_prod_release_builds_update_themselves() {
        let prod = crate::FLAVOR == hmux_core::flavor::Flavor::Prod;
        assert_eq!(enabled(), prod && !cfg!(debug_assertions));
    }
}
