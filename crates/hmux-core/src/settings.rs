//! User settings (`<data dir>/settings.json`), separate from the store.
//!
//! Loading never fails: a missing or corrupt file yields defaults, and an
//! out-of-range field (e.g. hand-edited) falls back to its default alone.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};

pub const MIN_FONT_SIZE: u8 = 10;
pub const MAX_FONT_SIZE: u8 = 20;
pub const DEFAULT_FONT_SIZE: u8 = 13;
/// Max length (in characters) of the extra `claude` flags.
pub const MAX_CLAUDE_ARGS: usize = 500;
/// Allowed foreground usage check intervals (minutes).
pub const USAGE_POLL_MINS: [u8; 3] = [1, 2, 5];
pub const DEFAULT_USAGE_POLL_MINS: u8 = 1;
/// Claude tab permission modes (the ACP adapter's `session/set_mode` ids).
pub const CLAUDE_MODES: [&str; 5] = ["default", "acceptEdits", "plan", "auto", "bypassPermissions"];
/// Manual: ask before every tool use.
pub const DEFAULT_CLAUDE_MODE: &str = "default";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Extra flags appended after `claude` for new agents and restarts.
    pub claude_args: String,
    /// Show native banners at all.
    pub banners: bool,
    /// Banners play the default sound.
    pub sound: bool,
    /// Terminal font size (px), `MIN_FONT_SIZE..=MAX_FONT_SIZE`.
    pub font_size: u8,
    /// hmux's own Claude Code statusLine is installed (prod only). Off for
    /// new users; the user's own statusline is restored when turned off.
    pub hmux_statusline: bool,
    /// Claude Code skill teaching `hmux term …` is installed in `~/.claude`
    /// (prod only, opt-in).
    pub hmux_skill: bool,
    /// Model alias (`opus`/`sonnet`/`haiku`, see [`crate::models`]) new
    /// Claude agents start with (`--model <alias>`); `None` = Claude Code's
    /// own default. A `--model` in `claude_args` wins.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// Show the plan-usage meter in the title bar. Off also stops usage polling.
    pub usage_meter: bool,
    /// Keep polling Claude Code for plan usage while hmux is in the
    /// background (every 5 min). Foreground polling always runs.
    pub usage_background: bool,
    /// Foreground usage check interval in minutes: 1, 2 or 5.
    pub usage_poll_mins: u8,
    /// Show Claude agent-team teammates as tabs: launches Claude with
    /// `--teammate-mode tmux` and teams enabled, and watches team configs.
    pub agent_teams: bool,
    /// Permission mode Claude (ACP) tabs start in, one of [`CLAUDE_MODES`].
    /// The last mode picked in a Claude tab's footer.
    pub claude_mode: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            claude_args: String::new(),
            banners: true,
            sound: true,
            font_size: DEFAULT_FONT_SIZE,
            hmux_statusline: false,
            hmux_skill: false,
            default_model: None,
            usage_meter: true,
            usage_background: true,
            usage_poll_mins: DEFAULT_USAGE_POLL_MINS,
            agent_teams: false,
            claude_mode: DEFAULT_CLAUDE_MODE.into(),
        }
    }
}

fn check_claude_args(args: &str) -> anyhow::Result<()> {
    if args.contains('\n') || args.contains('\r') {
        return Err(anyhow!("claude flags must be on one line"));
    }
    if args.chars().count() > MAX_CLAUDE_ARGS {
        return Err(anyhow!(
            "claude flags must be at most {MAX_CLAUDE_ARGS} characters"
        ));
    }
    Ok(())
}

fn check_default_model(m: Option<&str>) -> anyhow::Result<()> {
    match m {
        Some(a) if !crate::models::valid_model(a) => Err(anyhow!(
            "default model must be opus, sonnet, haiku or a claude-… model id"
        )),
        _ => Ok(()),
    }
}

fn check_usage_poll_mins(m: u8) -> anyhow::Result<()> {
    if !USAGE_POLL_MINS.contains(&m) {
        return Err(anyhow!("usage check interval must be 1, 2 or 5 minutes"));
    }
    Ok(())
}

fn check_claude_mode(m: &str) -> anyhow::Result<()> {
    if !CLAUDE_MODES.contains(&m) {
        return Err(anyhow!("unknown Claude permission mode {m}"));
    }
    Ok(())
}

fn check_font_size(size: u8) -> anyhow::Result<()> {
    if !(MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&size) {
        return Err(anyhow!(
            "font size must be between {MIN_FONT_SIZE} and {MAX_FONT_SIZE}"
        ));
    }
    Ok(())
}

impl Settings {
    /// Reject (never clamp) invalid values.
    pub fn validate(&self) -> anyhow::Result<()> {
        check_font_size(self.font_size)?;
        check_default_model(self.default_model.as_deref())?;
        check_usage_poll_mins(self.usage_poll_mins)?;
        check_claude_mode(&self.claude_mode)?;
        check_claude_args(&self.claude_args)
    }

    /// Trim `claude_args`, then [`Settings::validate`].
    pub fn normalized(mut self) -> anyhow::Result<Settings> {
        self.claude_args = self.claude_args.trim().to_string();
        self.default_model = self.default_model.filter(|m| !m.trim().is_empty());
        self.validate()?;
        Ok(self)
    }

    /// Read `path`; missing or unparsable → defaults. Invalid fields are
    /// reset to their defaults individually.
    pub fn load(path: &Path) -> Settings {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Settings::default();
        };
        let mut s: Settings = serde_json::from_str(&text).unwrap_or_default();
        let d = Settings::default();
        if check_font_size(s.font_size).is_err() {
            s.font_size = d.font_size;
        }
        s.claude_args = s.claude_args.trim().to_string();
        if check_claude_args(&s.claude_args).is_err() {
            s.claude_args = d.claude_args;
        }
        if check_default_model(s.default_model.as_deref()).is_err() {
            s.default_model = None;
        }
        if check_usage_poll_mins(s.usage_poll_mins).is_err() {
            s.usage_poll_mins = d.usage_poll_mins;
        }
        if check_claude_mode(&s.claude_mode).is_err() {
            s.claude_mode = d.claude_mode;
        }
        s
    }

    /// Write atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, json).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_mode_defaults_to_manual_and_rejects_unknown_modes() {
        assert_eq!(Settings::default().claude_mode, "default");
        for m in CLAUDE_MODES {
            assert!(Settings { claude_mode: m.into(), ..Settings::default() }.validate().is_ok(), "{m}");
        }
        assert!(Settings { claude_mode: "yolo".into(), ..Settings::default() }.validate().is_err());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"claudeMode":"yolo","sound":false}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.claude_mode, "default", "bad mode alone falls back");
        assert!(!s.sound);
        std::fs::write(&p, r#"{"claudeMode":"bypassPermissions"}"#).unwrap();
        assert_eq!(Settings::load(&p).claude_mode, "bypassPermissions");
    }

    #[test]
    fn defaults() {
        let s = Settings::default();
        assert_eq!(s.claude_args, "");
        assert!(s.banners);
        assert!(s.sound);
        assert_eq!(s.font_size, 13);
        assert!(!s.hmux_statusline, "off for new users");
        assert!(!s.hmux_skill, "the Claude skill is opt-in");
        assert!(!s.agent_teams, "agent teams are opt-in");
    }

    #[test]
    fn serializes_camel_case() {
        let v = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"claudeArgs": "", "banners": true, "sound": true, "fontSize": 13, "hmuxStatusline": false, "hmuxSkill": false, "usageMeter": true, "usageBackground": true, "usagePollMins": 1, "agentTeams": false, "claudeMode": "default"})
        );
    }

    #[test]
    fn usage_settings_default_and_load_fallback() {
        let d = Settings::default();
        assert!(d.usage_background, "background polling defaults on");
        assert_eq!(d.usage_poll_mins, 1);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"usagePollMins": 7, "usageBackground": false, "sound": false}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.usage_poll_mins, 1, "invalid value resets alone");
        assert!(!s.usage_background);
        assert!(!s.sound);
    }

    #[test]
    fn usage_meter_defaults_on_and_older_files_keep_it() {
        assert!(Settings::default().usage_meter);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"sound": false}"#).unwrap();
        assert!(Settings::load(&p).usage_meter, "files without the key show the meter");
        std::fs::write(&p, r#"{"usageMeter": false}"#).unwrap();
        assert!(!Settings::load(&p).usage_meter);
    }

    #[test]
    fn usage_poll_mins_rejects_other_than_1_2_5() {
        for ok in [1, 2, 5] {
            assert!(Settings { usage_poll_mins: ok, ..Settings::default() }.validate().is_ok());
        }
        for bad in [0, 3, 4, 6, 60] {
            assert!(Settings { usage_poll_mins: bad, ..Settings::default() }.validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(&dir.path().join("nope.json")), Settings::default());
    }

    #[test]
    fn corrupt_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, "{ not json").unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
        std::fs::write(&p, r#"{"fontSize": "big"}"#).unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
    }

    #[test]
    fn partial_file_fills_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"sound": false, "future": 1}"#).unwrap();
        let s = Settings::load(&p);
        assert!(!s.sound);
        assert!(s.banners);
        assert_eq!(s.font_size, 13);
        assert!(!s.hmux_statusline, "older settings files: off");
        assert!(!s.hmux_skill, "older settings files: skill off");
    }

    #[test]
    fn invalid_fields_reset_individually_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"fontSize": 40, "claudeArgs": "a\nb", "banners": false}"#,
        )
        .unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.font_size, 13);
        assert_eq!(s.claude_args, "");
        assert!(!s.banners);
    }

    #[test]
    fn save_then_load_roundtrips_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub").join("settings.json");
        let s = Settings {
            claude_args: "--dangerously-skip-permissions".into(),
            banners: false,
            sound: false,
            font_size: 16,
            hmux_statusline: true,
            hmux_skill: true,
            default_model: Some("sonnet".into()),
            usage_meter: false,
            usage_background: false,
            usage_poll_mins: 5,
            agent_teams: true,
            claude_mode: "acceptEdits".into(),
        };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        assert!(!dir.path().join("sub").join("settings.json.tmp").exists());
    }

    #[test]
    fn validate_rejects_out_of_range_font() {
        for bad in [0u8, 9, 21, 255] {
            let s = Settings { font_size: bad, ..Settings::default() };
            assert!(s.validate().is_err(), "{bad}");
        }
        for ok in [10u8, 13, 20] {
            let s = Settings { font_size: ok, ..Settings::default() };
            assert!(s.validate().is_ok(), "{ok}");
        }
    }

    #[test]
    fn validate_rejects_newlines_and_long_args() {
        for bad in ["a\nb", "a\rb", "x\r\n"] {
            let s = Settings { claude_args: bad.into(), ..Settings::default() };
            assert!(s.validate().is_err(), "{bad:?}");
        }
        let long = Settings { claude_args: "x".repeat(501), ..Settings::default() };
        assert!(long.validate().is_err());
        let max = Settings { claude_args: "é".repeat(500), ..Settings::default() };
        assert!(max.validate().is_ok(), "limit counts characters");
    }

    #[test]
    fn normalized_trims_args() {
        let s = Settings { claude_args: "  --verbose \t".into(), ..Settings::default() }
            .normalized()
            .unwrap();
        assert_eq!(s.claude_args, "--verbose");
        // Trailing newline is trimmed away, not rejected.
        let s = Settings { claude_args: "--verbose\n".into(), ..Settings::default() }
            .normalized()
            .unwrap();
        assert_eq!(s.claude_args, "--verbose");
        assert!(Settings { claude_args: "a\nb".into(), ..Settings::default() }
            .normalized()
            .is_err());
    }

    #[test]
    fn default_model_validated_and_reset_on_load() {
        let ok = Settings { default_model: Some("opus".into()), ..Settings::default() };
        assert!(ok.validate().is_ok());
        let bad = Settings { default_model: Some("gpt".into()), ..Settings::default() };
        assert!(bad.validate().is_err());
        let id = Settings { default_model: Some("claude-fable-5-2".into()), ..Settings::default() };
        assert!(id.validate().is_ok());
        let blank = Settings { default_model: Some(" ".into()), ..Settings::default() }
            .normalized()
            .unwrap();
        assert_eq!(blank.default_model, None, "blank means Claude Code's default");
        let v = serde_json::to_value(&ok).unwrap();
        assert_eq!(v["defaultModel"], "opus");

        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"defaultModel": "nope", "sound": false}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.default_model, None);
        assert!(!s.sound);
        std::fs::write(&p, r#"{"defaultModel": "haiku"}"#).unwrap();
        assert_eq!(Settings::load(&p).default_model.as_deref(), Some("haiku"));
    }
}
