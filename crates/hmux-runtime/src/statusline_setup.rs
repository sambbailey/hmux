//! hmux's Claude Code statusLine (Settings → Claude Code → "Use hmux
//! statusline"): install/uninstall on toggle, repair at prod startup.
//!
//! Path-parameterised so tests run against temp files — never the real
//! `~/.claude/settings.json`. Dev builds never write Claude Code's settings.

use std::path::Path;

use anyhow::anyhow;
use hmux_core::flavor::Flavor;
use hmux_core::installer::{install_statusline, statusline_status, uninstall_statusline};

use crate::eventlog;
use crate::hooks_setup::real_paths;

const DEV_REFUSAL: &str = "Dev build: never changes Claude Code’s settings; turn this on in hmux";

/// Toggle for this flavour, against the real Claude settings and sidecar.
pub fn apply_for(flavor: Flavor, backup: &Path, enabled: bool) -> anyhow::Result<bool> {
    let (settings, bin) = real_paths();
    apply_at(flavor, settings.as_deref(), bin.as_deref(), backup, enabled)
}

/// Install (`enabled`) or uninstall hmux's statusLine. Dev refuses.
pub fn apply_at(
    flavor: Flavor,
    settings: Option<&Path>,
    bin: Option<&Path>,
    backup: &Path,
    enabled: bool,
) -> anyhow::Result<bool> {
    if !flavor.manages_hooks() {
        eventlog::log("statusline not changed: dev build");
        return Err(anyhow!(DEV_REFUSAL));
    }
    let Some(settings) = settings else {
        return Err(anyhow!("no home directory to find Claude Code settings"));
    };
    let res = if enabled {
        let Some(bin) = bin else {
            let exe = std::env::current_exe().ok();
            eventlog::log(format!(
                "statusline not installed: hmux-hook missing next to {exe:?}"
            ));
            return Err(anyhow!("hmux-hook sidecar missing next to {exe:?}"));
        };
        install_statusline(settings, bin, backup)
    } else {
        uninstall_statusline(settings, backup)
    };
    match &res {
        Ok(changed) => eventlog::log(format!(
            "statusline {} {} (changed={changed})",
            if enabled { "installed" } else { "uninstalled" },
            settings.display()
        )),
        Err(e) => eventlog::log(format!("statusline change failed: {e:#}")),
    }
    res
}

/// Startup: when the setting is on but our statusLine is not exactly in
/// place (the app moved or was updated, or it was removed), install it
/// again. Off → nothing is touched. Dev → nothing, ever.
pub fn repair_for(flavor: Flavor, backup: &Path, enabled: bool) -> anyhow::Result<bool> {
    let (settings, bin) = real_paths();
    repair_at(flavor, settings.as_deref(), bin.as_deref(), backup, enabled)
}

pub fn repair_at(
    flavor: Flavor,
    settings: Option<&Path>,
    bin: Option<&Path>,
    backup: &Path,
    enabled: bool,
) -> anyhow::Result<bool> {
    if !enabled || !flavor.manages_hooks() {
        return Ok(false);
    }
    if let (Some(s), Some(b)) = (settings, bin) {
        if statusline_status(s, b, backup).is_ok_and(|st| st.installed) {
            return Ok(false);
        }
    }
    apply_at(flavor, settings, bin, backup, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::path::PathBuf;

    struct Fx {
        _d: tempfile::TempDir,
        settings: PathBuf,
        bin: PathBuf,
        backup: PathBuf,
    }

    fn fx() -> Fx {
        let d = tempfile::tempdir().unwrap();
        let settings = d.path().join("claude").join("settings.json");
        let bin = d.path().join("hmux-hook");
        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        let backup = d.path().join("data").join("statusline-backup.json");
        std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
        std::fs::write(
            &settings,
            serde_json::to_string_pretty(&json!({"statusLine": {"type": "command", "command": "~/.claude/statusline-command.sh"}, "model": "opus"})).unwrap(),
        )
        .unwrap();
        Fx {
            _d: d,
            settings,
            bin,
            backup,
        }
    }

    fn read(p: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn prod_toggle_installs_then_restores() {
        let f = fx();
        let before = read(&f.settings);
        assert!(apply_at(
            Flavor::Prod,
            Some(&f.settings),
            Some(&f.bin),
            &f.backup,
            true
        )
        .unwrap());
        let cmd = read(&f.settings)["statusLine"]["command"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(cmd, format!("'{}' statusline", f.bin.display()));
        assert!(f.backup.exists());
        assert!(apply_at(
            Flavor::Prod,
            Some(&f.settings),
            Some(&f.bin),
            &f.backup,
            false
        )
        .unwrap());
        assert_eq!(read(&f.settings), before);
        assert!(!f.backup.exists());
    }

    #[test]
    fn dev_refuses_and_never_writes_claude_settings() {
        let f = fx();
        let before = std::fs::read(&f.settings).unwrap();
        for enabled in [true, false] {
            let e = apply_at(
                Flavor::Dev,
                Some(&f.settings),
                Some(&f.bin),
                &f.backup,
                enabled,
            )
            .unwrap_err();
            assert!(format!("{e}").contains("Dev build"), "{e}");
            assert!(!repair_at(
                Flavor::Dev,
                Some(&f.settings),
                Some(&f.bin),
                &f.backup,
                enabled
            )
            .unwrap());
        }
        assert_eq!(std::fs::read(&f.settings).unwrap(), before);
        assert!(!f.backup.exists());
        // Missing settings: dev doesn't create one.
        let missing = f.settings.with_file_name("nope.json");
        assert!(apply_at(Flavor::Dev, Some(&missing), Some(&f.bin), &f.backup, true).is_err());
        assert!(!missing.exists());
    }

    #[test]
    fn startup_repairs_a_moved_app_only_when_enabled() {
        let f = fx();
        let old_bin = f.bin.with_file_name("old").join("hmux-hook");
        install_statusline(&f.settings, &old_bin, &f.backup).unwrap();
        let backup_before = std::fs::read(&f.backup).unwrap();
        // Off: left alone.
        assert!(!repair_at(
            Flavor::Prod,
            Some(&f.settings),
            Some(&f.bin),
            &f.backup,
            false
        )
        .unwrap());
        assert!(read(&f.settings)["statusLine"]["command"]
            .as_str()
            .unwrap()
            .contains("/old/"));
        // On: path fixed, user's backup kept.
        assert!(repair_at(
            Flavor::Prod,
            Some(&f.settings),
            Some(&f.bin),
            &f.backup,
            true
        )
        .unwrap());
        assert!(
            statusline_status(&f.settings, &f.bin, &f.backup)
                .unwrap()
                .installed
        );
        assert_eq!(std::fs::read(&f.backup).unwrap(), backup_before);
        // Already right: untouched.
        let text = std::fs::read(&f.settings).unwrap();
        assert!(!repair_at(
            Flavor::Prod,
            Some(&f.settings),
            Some(&f.bin),
            &f.backup,
            true
        )
        .unwrap());
        assert_eq!(std::fs::read(&f.settings).unwrap(), text);
    }

    #[test]
    fn missing_sidecar_is_an_error() {
        let f = fx();
        let before = std::fs::read(&f.settings).unwrap();
        assert!(apply_at(Flavor::Prod, Some(&f.settings), None, &f.backup, true).is_err());
        assert!(apply_at(Flavor::Prod, None, Some(&f.bin), &f.backup, true).is_err());
        assert_eq!(std::fs::read(&f.settings).unwrap(), before);
    }
}
