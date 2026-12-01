//! In-app updates (prod release builds only), the way Zed does it: check in
//! the background, show an `Update` pill in the title bar, and on click
//! download the signed `hmux.app.tar.gz`, copy it over the running bundle in
//! place (rsync, so `hmux.app` stays the same folder and Dock pins keep
//! working) and relaunch. Quitting only detaches panes, so agents' tmux sessions survive the
//! restart (see `lifecycle`).
//!
//! The endpoint and public key live in `tauri.conf.json` (`plugins.updater`);
//! CI publishes `latest.json` + the tarball (`.github/workflows/release.yml`).

use std::path::{Path, PathBuf};
use std::process::Command;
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
        restart(&app);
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
    let result = async {
        // `download` checks the signature against plugins.updater.pubkey.
        let bytes = update.download(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let bundle = bundle_of(&exe).ok_or_else(|| format!("{} is not inside an .app", exe.display()))?;
        tauri::async_runtime::spawn_blocking(move || install_in_place(&bytes, &bundle))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())
    }
    .await;
    if let Err(e) = result {
        state.installing.store(false, Ordering::SeqCst);
        eventlog::log(format!("update install failed: {e}"));
        return Err(format!("Could not install the update: {e}"));
    }
    eventlog::log(format!("update {} installed: restarting", update.version));
    restart(&app);
    Ok(())
}

/// Start `opener bundle` once process `pid` has exited, from a detached shell
/// that outlives us (own process group, no stdio). Used instead of Tauri's
/// restart, which runs `open -n` while the old instance still runs: macOS
/// then starts a second instance, and the Dock gives it a second icon that
/// the pinned one never takes back.
fn relaunch_after_exit(pid: u32, opener: &Path, bundle: &Path) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    Command::new("/bin/sh")
        .arg("-c")
        // $1 pid, $2 opener, $3 bundle: passed as args, never interpolated.
        .arg(r#"while kill -0 "$1" 2>/dev/null; do sleep 0.1; done; exec "$2" "$3""#)
        .arg("sh")
        .arg(pid.to_string())
        .arg(opener)
        .arg(bundle)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
}

/// Quit (panes detached, adapters stopped, via RunEvent::Exit) and come back
/// as a normal launch of the bundle once this process is gone.
fn restart(app: &AppHandle) {
    let helper = std::env::current_exe()
        .ok()
        .and_then(|e| bundle_of(&e))
        .map(|b| relaunch_after_exit(std::process::id(), Path::new("/usr/bin/open"), &b));
    match helper {
        Some(Ok(())) => app.exit(0),
        Some(Err(e)) => {
            eventlog::log(format!("relaunch helper failed ({e}): restarting directly"));
            app.request_restart();
        }
        None => app.request_restart(),
    }
}

/// The `.app` the executable runs from (`…/hmux.app/Contents/MacOS/hmux`).
fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// Unpack a verified update tarball (one top-level `*.app`) and copy it over
/// `bundle` with `rsync -a --delete`, like Zed. Unlike the plugin's install,
/// which swaps in a new folder, `bundle` stays the same folder: the Dock pins
/// apps by folder, so a swapped-in bundle leaves a dead pin and a second icon.
/// macOS lets the running process keep its already-loaded binary.
fn install_in_place(tarball: &[u8], bundle: &Path) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    fn run(c: &mut Command) -> std::io::Result<()> {
        let out = c.output()?;
        if out.status.success() {
            return Ok(());
        }
        Err(Error::other(format!("{c:?} failed: {}", String::from_utf8_lossy(&out.stderr).trim())))
    }
    // Unique per call (not just per process): two installs must never share it.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let work = std::env::temp_dir().join(format!("hmux-update-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let result = (|| {
        let tgz = work.join("update.tar.gz");
        std::fs::write(&tgz, tarball)?;
        let unpacked = work.join("new");
        std::fs::create_dir(&unpacked)?;
        run(Command::new("/usr/bin/tar").arg("-xzf").arg(&tgz).arg("-C").arg(&unpacked))?;
        let new_app = std::fs::read_dir(&unpacked)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.is_dir() && p.extension().is_some_and(|x| x == "app"))
            .ok_or_else(|| Error::new(ErrorKind::InvalidData, "the update has no .app"))?;
        // Trailing slashes: copy the contents, into the existing folder.
        // --checksum: compare contents, not size + mtime (a rebuilt file can match both).
        let mut from = new_app.into_os_string();
        from.push("/");
        let mut to = bundle.as_os_str().to_owned();
        to.push("/");
        run(Command::new("/usr/bin/rsync").args(["-a", "--delete", "--checksum"]).arg(from).arg(to))
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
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
    fn bundle_of_finds_the_app_around_the_executable() {
        use std::path::Path;
        assert_eq!(
            bundle_of(Path::new("/Applications/hmux.app/Contents/MacOS/hmux")).as_deref(),
            Some(Path::new("/Applications/hmux.app"))
        );
        assert_eq!(bundle_of(Path::new("/usr/local/bin/hmux")), None);
    }

    /// The Dock pins a bundle by its folder, not its path: the update must
    /// change the files inside `hmux.app`, never swap in a new folder.
    #[test]
    fn install_in_place_keeps_the_bundle_folder() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        // The new version, packed like CI's hmux.app.tar.gz (one top-level hmux.app).
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("hmux.app/Contents/MacOS")).unwrap();
        std::fs::write(src.join("hmux.app/Contents/Info.plist"), "v2").unwrap();
        std::fs::write(src.join("hmux.app/Contents/MacOS/hmux"), "bin2").unwrap();
        std::fs::set_permissions(src.join("hmux.app/Contents/MacOS/hmux"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let tgz = dir.path().join("u.tar.gz");
        assert!(std::process::Command::new("/usr/bin/tar").arg("-czf").arg(&tgz).arg("-C").arg(&src).arg("hmux.app").status().unwrap().success());
        // The installed version, with a file the new one no longer has.
        let app = dir.path().join("Applications/hmux.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/Info.plist"), "v1").unwrap();
        std::fs::write(app.join("Contents/MacOS/hmux"), "bin1").unwrap();
        std::fs::write(app.join("Contents/old.txt"), "gone").unwrap();
        let ino = std::fs::metadata(&app).unwrap().ino();

        install_in_place(&std::fs::read(&tgz).unwrap(), &app).unwrap();

        assert_eq!(std::fs::metadata(&app).unwrap().ino(), ino, "same folder");
        assert_eq!(std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap(), "v2");
        assert_eq!(std::fs::read_to_string(app.join("Contents/MacOS/hmux")).unwrap(), "bin2");
        assert!(std::fs::metadata(app.join("Contents/MacOS/hmux")).unwrap().permissions().mode() & 0o111 != 0, "still executable");
        assert!(!app.join("Contents/old.txt").exists(), "stale files removed");
    }

    #[test]
    fn install_in_place_rejects_an_archive_without_an_app() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("hmux.app");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("keep"), "x").unwrap();
        assert!(install_in_place(b"not a tarball", &app).is_err());
        assert!(app.join("keep").exists(), "untouched");
    }

    /// The relaunch must wait for the old process to be gone: `open -n` while
    /// it still runs makes a second instance and a second Dock icon.
    #[test]
    fn relaunch_waits_for_the_old_process_to_exit() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("launched");
        let mut old = std::process::Command::new("/bin/sleep").arg("1").spawn().unwrap();
        relaunch_after_exit(old.id(), Path::new("/usr/bin/touch"), &marker).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(!marker.exists(), "launched while the old process still ran");
        old.wait().unwrap();
        let start = std::time::Instant::now();
        while !marker.exists() {
            assert!(start.elapsed() < Duration::from_secs(5), "never launched after exit");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn only_prod_release_builds_update_themselves() {
        let prod = crate::FLAVOR == hmux_core::flavor::Flavor::Prod;
        assert_eq!(enabled(), prod && !cfg!(debug_assertions));
    }
}
