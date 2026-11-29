//! Lookups into Claude Code's own data directory.
//!
//! Claude Code only writes a session transcript
//! (`<config>/projects/<encoded cwd>/<session id>.jsonl`) once the session
//! has a message. A session that started but never got a prompt has no
//! transcript, and `claude --resume <id>` then fails with "No conversation
//! found". Restart uses [`transcript_exists`] to fall back to a fresh start.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Claude Code's config dir: `CLAUDE_CONFIG_DIR` if set and non-empty, else
/// `~/.claude`.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_from(std::env::var_os("CLAUDE_CONFIG_DIR"), dirs::home_dir())
}

pub fn config_dir_from(over: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    match over.filter(|v| !v.is_empty()) {
        Some(p) => Some(PathBuf::from(p)),
        None => home.map(|h| h.join(".claude")),
    }
}

/// True when any `<config>/projects/*/<session_id>.jsonl` exists. Searches
/// every project folder rather than re-deriving Claude's cwd encoding.
pub fn transcript_exists(config: &Path, session_id: &str) -> bool {
    let file = format!("{session_id}.jsonl");
    let Ok(entries) = std::fs::read_dir(config.join("projects")) else {
        return false;
    };
    entries
        .flatten()
        .any(|e| e.path().join(&file).is_file())
}

/// `resume` if its transcript exists under the default config dir, else None.
pub fn resumable(resume: Option<&str>) -> Option<&str> {
    let config = config_dir()?;
    resume.filter(|id| transcript_exists(&config, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_transcript_in_any_project_folder() {
        let d = tempfile::tempdir().unwrap();
        let proj = d.path().join("projects").join("-Users-x-Dev-Remux");
        std::fs::create_dir_all(&proj).unwrap();
        std::fs::write(proj.join("abc-123.jsonl"), "{}\n").unwrap();
        assert!(transcript_exists(d.path(), "abc-123"));
        assert!(!transcript_exists(d.path(), "never-prompted"));
    }

    #[test]
    fn missing_projects_dir_is_not_resumable() {
        let d = tempfile::tempdir().unwrap();
        assert!(!transcript_exists(d.path(), "abc-123"));
    }

    #[test]
    fn config_dir_honours_override() {
        assert_eq!(
            config_dir_from(Some("/c".into()), Some("/h".into())),
            Some(PathBuf::from("/c"))
        );
        assert_eq!(
            config_dir_from(Some("".into()), Some("/h".into())),
            Some(PathBuf::from("/h/.claude"))
        );
    }
}
