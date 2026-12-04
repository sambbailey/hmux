//! Opt-in Claude Code skill that teaches agents `hmux term …`
//! (Settings → Claude Code → "Teach Claude about hmux terminals").
//!
//! Path-parameterised so tests run against temp dirs. Dev builds never write
//! Claude Code's config.

use std::path::{Path, PathBuf};

use anyhow::anyhow;
use hmux_core::flavor::Flavor;

use crate::app_state::settings_path;
use crate::eventlog;

const SKILL: &str = include_str!("../../crates/hmux-core/assets/hmux-terminals-skill.md");
const DEV_REFUSAL: &str = "Dev build: never changes Claude Code’s config; turn this on in hmux";

/// `<claude dir>/skills/hmux-terminals`.
pub fn skill_dir(claude_dir: &Path) -> PathBuf {
    claude_dir.join("skills").join("hmux-terminals")
}

/// Write the skill (idempotent).
pub fn install(claude_dir: &Path) -> anyhow::Result<()> {
    let dir = skill_dir(claude_dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("SKILL.md"), SKILL)?;
    Ok(())
}

/// Remove only hmux's own skill directory.
pub fn uninstall(claude_dir: &Path) -> anyhow::Result<()> {
    match std::fs::remove_dir_all(skill_dir(claude_dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

pub fn is_installed(claude_dir: &Path) -> bool {
    skill_dir(claude_dir).join("SKILL.md").is_file()
}

/// The directory holding Claude Code's `settings.json` (honours
/// `HMUX_CLAUDE_SETTINGS`).
pub fn real_claude_dir() -> Option<PathBuf> {
    settings_path().and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Install or remove the skill for this flavour. Dev refuses.
pub fn apply_for(flavor: Flavor, enabled: bool) -> anyhow::Result<()> {
    apply_at(flavor, real_claude_dir().as_deref(), enabled)
}

pub fn apply_at(flavor: Flavor, claude_dir: Option<&Path>, enabled: bool) -> anyhow::Result<()> {
    if !flavor.manages_hooks() {
        eventlog::log("terminal skill not changed: dev build");
        return Err(anyhow!(DEV_REFUSAL));
    }
    let Some(dir) = claude_dir else {
        return Err(anyhow!("no home directory to find Claude Code config"));
    };
    let res = if enabled {
        install(dir)
    } else {
        uninstall(dir)
    };
    match &res {
        Ok(()) => eventlog::log(format!(
            "terminal skill {} {}",
            if enabled { "installed" } else { "uninstalled" },
            skill_dir(dir).display()
        )),
        Err(e) => eventlog::log(format!("terminal skill change failed: {e:#}")),
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_writes_skill_and_is_idempotent() {
        let d = tempfile::tempdir().unwrap();
        install(d.path()).unwrap();
        install(d.path()).unwrap();
        let text = std::fs::read_to_string(skill_dir(d.path()).join("SKILL.md")).unwrap();
        assert!(text.starts_with("---\nname: hmux-terminals\n"), "{text}");
        assert!(text.contains("hmux term new"));
        assert!(is_installed(d.path()));
    }

    #[test]
    fn uninstall_removes_only_our_dir() {
        let d = tempfile::tempdir().unwrap();
        let other = d.path().join("skills").join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("SKILL.md"), "keep").unwrap();
        install(d.path()).unwrap();
        uninstall(d.path()).unwrap();
        assert!(!skill_dir(d.path()).exists());
        assert!(!is_installed(d.path()));
        assert_eq!(
            std::fs::read_to_string(other.join("SKILL.md")).unwrap(),
            "keep"
        );
        uninstall(d.path()).unwrap(); // already gone: fine
    }

    #[test]
    fn dev_flavor_never_touches_the_claude_dir() {
        let d = tempfile::tempdir().unwrap();
        assert!(apply_at(Flavor::Dev, Some(d.path()), true).is_err());
        assert!(!is_installed(d.path()));
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }

    #[test]
    fn prod_apply_installs_and_removes() {
        let d = tempfile::tempdir().unwrap();
        apply_at(Flavor::Prod, Some(d.path()), true).unwrap();
        assert!(is_installed(d.path()));
        apply_at(Flavor::Prod, Some(d.path()), false).unwrap();
        assert!(!is_installed(d.path()));
        assert!(apply_at(Flavor::Prod, None, true).is_err(), "no claude dir");
    }
}
