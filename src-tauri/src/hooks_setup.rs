//! Claude Code hook installation (startup + Settings → "Reinstall hooks").
//!
//! Path-parameterised so tests run against temp files — never the real
//! `~/.claude/settings.json`.

use std::path::{Path, PathBuf};

use hootty_core::installer::{hooks_installed, install_hooks};
use anyhow::anyhow;
use serde::Serialize;

use crate::app_state::{settings_path, sidecar_path};
use crate::eventlog;

/// For the Settings UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HooksStatus {
    /// Every Hootty hook entry is present and points at the bundled sidecar.
    pub installed: bool,
    /// Claude Code settings file the hooks live in (none without a home dir).
    pub settings_path: Option<String>,
}

/// The real locations: Claude settings (`HOOTTY_CLAUDE_SETTINGS` override)
/// and the bundled sidecar, if it exists.
pub fn real_paths() -> (Option<PathBuf>, Option<PathBuf>) {
    (settings_path(), sidecar_path().filter(|p| p.is_file()))
}

pub fn hooks_status_at(settings: Option<&Path>, bin: Option<&Path>) -> HooksStatus {
    let installed = match (settings, bin) {
        (Some(s), Some(b)) => hooks_installed(s, b).unwrap_or(false),
        _ => false,
    };
    HooksStatus {
        installed,
        settings_path: settings.map(|p| p.to_string_lossy().into_owned()),
    }
}

/// Install Hootty's hooks into `settings` pointing at `bin`. With `force`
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
            "hooks not installed: hootty-hook sidecar missing next to {exe:?}"
        ));
        return Err(anyhow!("hootty-hook sidecar missing next to {exe:?}"));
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
        let bin = dir.path().join("hootty-hook");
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
        hootty_core::installer::uninstall_hooks(&settings).unwrap();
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
        })
        .unwrap();
        assert_eq!(v, serde_json::json!({"installed": true, "settingsPath": null}));
    }
}
