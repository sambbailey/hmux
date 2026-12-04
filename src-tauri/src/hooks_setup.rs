//! Claude Code hook installation (startup + Settings → "Reinstall hooks").
//!
//! Path-parameterised so tests run against temp files — never the real
//! `~/.claude/settings.json`.

use std::path::{Path, PathBuf};

use anyhow::anyhow;
use hmux_core::flavor::Flavor;
use hmux_core::installer::{hooks_installed, install_hooks};
use serde::Serialize;

use crate::app_state::{settings_path, sidecar_path};
use crate::eventlog;

/// For the Settings UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HooksStatus {
    /// Every hmux hook entry is present and points at the bundled sidecar.
    pub installed: bool,
    /// Claude Code settings file the hooks live in (none without a home dir).
    pub settings_path: Option<String>,
    /// Dev build: hooks are prod's (installed by hmux), never touched here.
    pub dev_build: bool,
}

/// Where `npm run install:prod` puts prod's sidecar. A dev build reports
/// against it: dev agents run prod's installed hook (it routes by the
/// agent's `HMUX_SOCKET`, so events still reach hmux Dev).
pub const PROD_SIDECAR: &str = "/Applications/hmux.app/Contents/MacOS/hmux-hook";

/// The real locations: Claude settings (`HMUX_CLAUDE_SETTINGS` override)
/// and the bundled sidecar, if it exists.
pub fn real_paths() -> (Option<PathBuf>, Option<PathBuf>) {
    (settings_path(), sidecar_path().filter(|p| p.is_file()))
}

/// Status for this flavour: prod checks its own sidecar; dev checks that
/// prod's installed hooks are present.
pub fn status_for(flavor: Flavor) -> HooksStatus {
    let (settings, own) = real_paths();
    let bin = if flavor.manages_hooks() {
        own
    } else {
        Some(PathBuf::from(PROD_SIDECAR)).filter(|p| p.is_file())
    };
    status_for_at(flavor, settings.as_deref(), bin.as_deref())
}

pub fn status_for_at(flavor: Flavor, settings: Option<&Path>, bin: Option<&Path>) -> HooksStatus {
    HooksStatus {
        dev_build: !flavor.manages_hooks(),
        ..hooks_status_at(settings, bin)
    }
}

/// Install (startup) or reinstall (`force`, Settings) for this flavour.
/// Dev never writes Claude Code's settings.
pub fn install_for(flavor: Flavor, force: bool) -> anyhow::Result<bool> {
    let (settings, bin) = real_paths();
    install_for_at(flavor, settings.as_deref(), bin.as_deref(), force)
}

pub fn install_for_at(
    flavor: Flavor,
    settings: Option<&Path>,
    bin: Option<&Path>,
    force: bool,
) -> anyhow::Result<bool> {
    if !flavor.manages_hooks() {
        eventlog::log("hooks not installed: dev build uses the hooks installed by hmux");
        return Err(anyhow!("Dev build: uses the hooks installed by hmux"));
    }
    install_hooks_at(settings, bin, force)
}

pub fn hooks_status_at(settings: Option<&Path>, bin: Option<&Path>) -> HooksStatus {
    let installed = match (settings, bin) {
        (Some(s), Some(b)) => hooks_installed(s, b).unwrap_or(false),
        _ => false,
    };
    HooksStatus {
        installed,
        settings_path: settings.map(|p| p.to_string_lossy().into_owned()),
        dev_build: false,
    }
}

/// Install hmux's hooks into `settings` pointing at `bin`. With `force`
/// false, an already-correct install is left alone. Returns whether the
/// settings file changed. Every outcome is logged.
pub fn install_hooks_at(
    settings: Option<&Path>,
    bin: Option<&Path>,
    force: bool,
) -> anyhow::Result<bool> {
    let Some(settings) = settings else {
        eventlog::log("hooks not installed: no home directory");
        return Err(anyhow!("no home directory to find Claude Code settings"));
    };
    let Some(bin) = bin else {
        let exe = std::env::current_exe().ok();
        eventlog::log(format!(
            "hooks not installed: hmux-hook sidecar missing next to {exe:?}"
        ));
        return Err(anyhow!("hmux-hook sidecar missing next to {exe:?}"));
    };
    if !force && matches!(hooks_installed(settings, bin), Ok(true)) {
        eventlog::log(format!(
            "hooks installed (unchanged) {} -> {}",
            settings.display(),
            bin.display()
        ));
        return Ok(false);
    }
    match install_hooks(settings, bin) {
        Ok(changed) => {
            eventlog::log(format!(
                "hooks installed {} -> {} (changed={changed})",
                settings.display(),
                bin.display()
            ));
            Ok(changed)
        }
        Err(e) => {
            eventlog::log(format!("hooks install failed: {e:#}"));
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("claude").join("settings.json");
        let bin = dir.path().join("hmux-hook");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        (dir, settings, bin)
    }

    #[test]
    fn status_reports_missing_then_installed() {
        let (_d, settings, bin) = fixture();
        let st = hooks_status_at(Some(&settings), Some(&bin));
        assert!(!st.installed);
        assert_eq!(st.settings_path.as_deref(), settings.to_str());
        assert!(install_hooks_at(Some(&settings), Some(&bin), false).unwrap());
        assert!(hooks_status_at(Some(&settings), Some(&bin)).installed);
        // Already correct: unchanged, with or without force.
        assert!(!install_hooks_at(Some(&settings), Some(&bin), false).unwrap());
        assert!(!install_hooks_at(Some(&settings), Some(&bin), true).unwrap());
    }

    #[test]
    fn reinstall_repairs_a_removed_hook() {
        let (_d, settings, bin) = fixture();
        install_hooks_at(Some(&settings), Some(&bin), false).unwrap();
        hmux_core::installer::uninstall_hooks(&settings).unwrap();
        assert!(!hooks_status_at(Some(&settings), Some(&bin)).installed);
        assert!(install_hooks_at(Some(&settings), Some(&bin), true).unwrap());
        assert!(hooks_status_at(Some(&settings), Some(&bin)).installed);
    }

    #[test]
    fn missing_paths_are_errors_not_installed() {
        let (_d, settings, _bin) = fixture();
        assert!(install_hooks_at(None, None, true).is_err());
        assert!(install_hooks_at(Some(&settings), None, true).is_err());
        assert!(!settings.exists());
        let st = hooks_status_at(Some(&settings), None);
        assert!(!st.installed);
        assert!(st.settings_path.is_some());
        assert_eq!(hooks_status_at(None, None).settings_path, None);
    }

    #[test]
    fn corrupt_settings_is_an_error_and_untouched() {
        let (_d, settings, bin) = fixture();
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(&settings, "{ nope").unwrap();
        assert!(install_hooks_at(Some(&settings), Some(&bin), true).is_err());
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "{ nope");
        assert!(!hooks_status_at(Some(&settings), Some(&bin)).installed);
    }

    #[test]
    fn status_is_camel_case() {
        let v = serde_json::to_value(HooksStatus {
            installed: true,
            settings_path: None,
            dev_build: false,
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({"installed": true, "settingsPath": null, "devBuild": false})
        );
    }

    #[test]
    fn dev_never_writes_claude_settings() {
        let (_d, settings, bin) = fixture();
        for force in [false, true] {
            let err = install_for_at(Flavor::Dev, Some(&settings), Some(&bin), force).unwrap_err();
            assert!(format!("{err}").contains("Dev build"), "{err}");
        }
        assert!(!settings.exists(), "dev created Claude settings");
        // An existing file (prod's install) is left byte-for-byte alone.
        install_hooks_at(Some(&settings), Some(&bin), false).unwrap();
        let before = std::fs::read(&settings).unwrap();
        assert!(install_for_at(Flavor::Dev, Some(&settings), Some(&bin), true).is_err());
        assert_eq!(std::fs::read(&settings).unwrap(), before);
    }

    #[test]
    fn prod_installs_as_before() {
        let (_d, settings, bin) = fixture();
        assert!(install_for_at(Flavor::Prod, Some(&settings), Some(&bin), false).unwrap());
        let st = status_for_at(Flavor::Prod, Some(&settings), Some(&bin));
        assert!(st.installed);
        assert!(!st.dev_build);
    }

    #[test]
    fn dev_status_reports_prods_hooks() {
        let (_d, settings, bin) = fixture();
        let st = status_for_at(Flavor::Dev, Some(&settings), Some(&bin));
        assert!(st.dev_build);
        assert!(!st.installed);
        install_hooks_at(Some(&settings), Some(&bin), false).unwrap();
        assert!(status_for_at(Flavor::Dev, Some(&settings), Some(&bin)).installed);
    }
}
