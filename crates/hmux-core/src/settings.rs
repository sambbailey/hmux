//! User settings (`<data dir>/settings.json`), separate from the store.
//!
//! Loading never fails: a missing or corrupt file yields defaults, and an
//! out-of-range field (e.g. hand-edited) falls back to its default alone.

use std::path::Path;

use anyhow::anyhow;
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
pub const CLAUDE_MODES: [&str; 5] = [
    "default",
    "acceptEdits",
    "plan",
    "auto",
    "bypassPermissions",
];
/// Manual: ask before every tool use.
pub const DEFAULT_CLAUDE_MODE: &str = "default";

/// Alert sounds: hmux's own Pop and Knock, or the macOS ones (`system`).
pub const ALERT_SOUNDS: &[&str] = &["pop", "knock", "system"];
pub const DEFAULT_ALERT_SOUND: &str = "pop";
/// Codex tab modes (the codex-acp `session/set_mode` ids).
pub const CODEX_MODES: [&str; 4] = ["read-only", "workspace-write", "agent", "agent-full-access"];
/// Codex's own default: it asks only for actions it judges unsafe.
pub const DEFAULT_CODEX_MODE: &str = "agent";
/// What a Grok tab runs without asking: nothing it would ask about, what Grok's
/// own review passes, or everything. Not its session modes (one is `ask`).
pub const GROK_MODES: [&str; 3] = ["manual", "auto", "always-approve"];
/// Grok's own default for a session started by another app.
pub const DEFAULT_GROK_MODE: &str = "manual";
/// What a Local tab runs without asking: no edit or command, or everything.
pub const LOCAL_MODES: [&str; 2] = ["ask", "full"];
pub const DEFAULT_LOCAL_MODE: &str = "ask";
/// Where a Claude tab's subagents work: `same` folder as the lead, its own
/// worktree for `lead` only, or `always` a worktree per agent.
pub const AGENT_FOLDERS: [&str; 3] = ["same", "lead", "always"];
pub const DEFAULT_AGENT_FOLDERS: &str = "same";
/// Auto-compact fires when a Claude tab's context reaches this percent (like Zed: 90).
pub const DEFAULT_AUTO_COMPACT_THRESHOLD: u8 = 90;
pub const MIN_AUTO_COMPACT_THRESHOLD: u8 = 50;
pub const MAX_AUTO_COMPACT_THRESHOLD: u8 = 95;
/// The context windows (tokens) a Claude tab's context can be measured
/// against when the user picks one instead of Auto.
pub const CONTEXT_WINDOWS: [u64; 3] = [200_000, 400_000, 1_000_000];
/// A built-in theme: its id, whether it is dark, and its window background
/// (keep `bg` in sync with `--pane-bg` in ui/src/styles.css).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeInfo {
    pub id: &'static str,
    pub dark: bool,
    pub bg: (u8, u8, u8),
}

/// Built-in themes, picker order. The `theme` setting is one of these ids or
/// `system`, which follows the OS between [`Settings::theme_dark`] and
/// [`Settings::theme_light`].
pub const THEMES: [ThemeInfo; 15] = [
    ThemeInfo {
        id: "dark",
        dark: true,
        bg: (0x0a, 0x0a, 0x0b),
    },
    ThemeInfo {
        id: "light",
        dark: false,
        bg: (0xff, 0xff, 0xff),
    },
    ThemeInfo {
        id: "nord",
        dark: true,
        bg: (0x2e, 0x34, 0x40),
    },
    ThemeInfo {
        id: "tokyo-night",
        dark: true,
        bg: (0x1a, 0x1b, 0x26),
    },
    ThemeInfo {
        id: "mocha",
        dark: true,
        bg: (0x1e, 0x1e, 0x2e),
    },
    ThemeInfo {
        id: "gruvbox",
        dark: true,
        bg: (0x28, 0x28, 0x28),
    },
    ThemeInfo {
        id: "rose-pine",
        dark: true,
        bg: (0x19, 0x17, 0x24),
    },
    ThemeInfo {
        id: "kanagawa-wave",
        dark: true,
        bg: (0x1f, 0x1f, 0x28),
    },
    ThemeInfo {
        id: "kanagawa-dragon",
        dark: true,
        bg: (0x18, 0x16, 0x16),
    },
    ThemeInfo {
        id: "everforest",
        dark: true,
        bg: (0x2d, 0x35, 0x3b),
    },
    ThemeInfo {
        id: "github-dimmed",
        dark: true,
        bg: (0x22, 0x27, 0x2e),
    },
    ThemeInfo {
        id: "gruvbox-material",
        dark: true,
        bg: (0x28, 0x28, 0x28),
    },
    ThemeInfo {
        id: "cutie-pro",
        dark: true,
        bg: (0x18, 0x18, 0x18),
    },
    ThemeInfo {
        id: "latte",
        dark: false,
        bg: (0xef, 0xf1, 0xf5),
    },
    ThemeInfo {
        id: "solarized-light",
        dark: false,
        bg: (0xfd, 0xf6, 0xe3),
    },
];
pub const DEFAULT_THEME: &str = "dark";
pub const DEFAULT_THEME_DARK: &str = "dark";
pub const DEFAULT_THEME_LIGHT: &str = "light";

/// The built-in theme `id` (not `system`).
pub fn theme_info(id: &str) -> Option<&'static ThemeInfo> {
    THEMES.iter().find(|t| t.id == id)
}
/// The agents Settings › Agents lists, in the order they are shown. `claude`
/// covers the Claude and Claude Code tabs.
pub const AGENT_IDS: [&str; 4] = ["claude", "codex", "grok", "local"];
/// Max length (in characters) of a remembered model/effort value.
pub const MAX_PICK_LEN: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Extra flags appended after `claude` for new agents and restarts.
    pub claude_args: String,
    /// Show native banners at all.
    pub banners: bool,
    /// Banners play the default sound.
    pub sound: bool,
    /// Which sound plays (with `sound` on): one of [`ALERT_SOUNDS`].
    pub alert_sound: String,
    /// Terminal font size (px), `MIN_FONT_SIZE..=MAX_FONT_SIZE`.
    pub font_size: u8,
    /// hmux's own Claude Code statusLine is installed (prod only). Off for
    /// new users; the user's own statusline is restored when turned off.
    pub hmux_statusline: bool,
    /// Claude Code skill teaching `hmux term …` is installed in `~/.claude`
    /// (prod only, opt-in).
    pub hmux_skill: bool,
    /// Terminal tabs keep their own history (tmux control mode). Not in the
    /// Settings window: turning it off in settings.json brings back plain
    /// `tmux attach` tabs.
    #[serde(skip_serializing_if = "is_true")]
    pub native_terminal: bool,
    /// Hold off the Mac's idle sleep while local agents work.
    #[serde(skip_serializing_if = "is_true")]
    pub keep_awake: bool,
    /// With [`Settings::keep_awake`], hold it off as long as hmux runs, agents
    /// working or not. A field of its own so older versions can still read
    /// the file.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub keep_awake_always: bool,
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
    /// Also gates teams in Claude (SDK) tabs.
    pub agent_teams: bool,
    /// Permission mode Claude (ACP) tabs start in, one of [`CLAUDE_MODES`].
    /// The last mode picked in a Claude tab's footer.
    pub claude_mode: String,
    /// Model new Codex tabs start on; `None` = whatever Codex's own config says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_model: Option<String>,
    /// Mode new Codex tabs start in, one of [`CODEX_MODES`].
    pub codex_mode: String,
    /// Model new Grok tabs start on; `None` = whatever Grok's own config says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grok_model: Option<String>,
    /// What Grok tabs run without asking, one of [`GROK_MODES`].
    pub grok_mode: String,
    /// The Ollama model new Local tabs start on; `None` = none picked yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_model: Option<String>,
    /// Mode new Local tabs start in, one of [`LOCAL_MODES`].
    pub local_mode: String,
    /// Which folder Claude tab subagents work in, one of [`AGENT_FOLDERS`].
    pub agent_folders: String,
    /// The effort last picked, remembered like `claude_mode`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_effort: Option<String>,
    /// Compact a Claude tab's conversation by itself when its context reaches
    /// `auto_compact_threshold`.
    pub auto_compact: bool,
    /// Percent of the context window, `MIN..=MAX_AUTO_COMPACT_THRESHOLD`.
    pub auto_compact_threshold: u8,
    /// The window (tokens, one of [`CONTEXT_WINDOWS`]) Claude tabs measure
    /// context against; `None` = Auto, what Claude Code reports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// Claude tabs load the owner's Claude Code settings, plugins, skills,
    /// hooks and CLAUDE.md, and start with Claude Code's own model, effort and
    /// mode instead of hmux's remembered picks.
    pub use_default_settings: bool,
    /// UI theme: a [`THEMES`] id or `system`.
    pub theme: String,
    /// The dark theme `system` uses when the OS is dark.
    pub theme_dark: String,
    /// The light theme `system` uses when the OS is light.
    pub theme_light: String,
    /// iOS simulators as tabs. Off: no way to open one, and theirs are hidden.
    #[serde(skip_serializing_if = "is_true")]
    pub show_simulators: bool,
    /// Claude may open them too (its `sim_open` tool). Needs `show_simulators`.
    #[serde(skip_serializing_if = "is_true")]
    pub agent_simulators: bool,
    /// New chats are told to queue whole test suites with `hmux full-run`.
    #[serde(skip_serializing_if = "is_true")]
    pub queue_full_runs: bool,
    /// Agents may use the terminals the owner links to them, and have the
    /// `term_*` tools.
    #[serde(skip_serializing_if = "is_true")]
    pub agent_terminals: bool,
    /// The agents offered for new tabs, from [`AGENT_IDS`]; `None` = never
    /// chosen (filled at the first start with the ones found on this Mac).
    /// Changed only through `CoreState::set_agent_added` and `fill_agents`.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "known_agents"
    )]
    pub agents: Option<Vec<String>>,
}

/// The agent list from any JSON: unknown ids are dropped, and anything but a
/// list of names counts as never chosen.
fn known_agents<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    let names: Option<Vec<String>> = serde_json::from_value(v).unwrap_or_default();
    Ok(names.map(|n| in_order(|id| n.iter().any(|x| x == id))))
}

/// The [`AGENT_IDS`] that `keep` accepts, in their order.
fn in_order(keep: impl Fn(&str) -> bool) -> Vec<String> {
    AGENT_IDS
        .into_iter()
        .filter(|id| keep(id))
        .map(String::from)
        .collect()
}

fn is_true(b: &bool) -> bool {
    *b
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            claude_args: String::new(),
            banners: true,
            sound: true,
            alert_sound: DEFAULT_ALERT_SOUND.into(),
            font_size: DEFAULT_FONT_SIZE,
            hmux_statusline: false,
            hmux_skill: false,
            native_terminal: true,
            keep_awake: true,
            keep_awake_always: false,
            default_model: None,
            usage_meter: true,
            usage_background: true,
            usage_poll_mins: DEFAULT_USAGE_POLL_MINS,
            agent_teams: false,
            claude_mode: DEFAULT_CLAUDE_MODE.into(),
            codex_model: None,
            codex_mode: DEFAULT_CODEX_MODE.into(),
            grok_model: None,
            grok_mode: DEFAULT_GROK_MODE.into(),
            local_model: None,
            local_mode: DEFAULT_LOCAL_MODE.into(),
            agent_folders: DEFAULT_AGENT_FOLDERS.into(),
            claude_effort: None,
            auto_compact: true,
            auto_compact_threshold: DEFAULT_AUTO_COMPACT_THRESHOLD,
            context_window: None,
            use_default_settings: true,
            theme: DEFAULT_THEME.into(),
            theme_dark: DEFAULT_THEME_DARK.into(),
            theme_light: DEFAULT_THEME_LIGHT.into(),
            show_simulators: true,
            agent_simulators: true,
            queue_full_runs: true,
            agent_terminals: true,
            agents: None,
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

fn check_alert_sound(s: &str) -> anyhow::Result<()> {
    if !ALERT_SOUNDS.contains(&s) {
        return Err(anyhow!("unknown alert sound {s}"));
    }
    Ok(())
}

fn check_claude_mode(m: &str) -> anyhow::Result<()> {
    if !CLAUDE_MODES.contains(&m) {
        return Err(anyhow!("unknown Claude permission mode {m}"));
    }
    Ok(())
}

fn check_codex_mode(m: &str) -> anyhow::Result<()> {
    if !CODEX_MODES.contains(&m) {
        return Err(anyhow!("unknown Codex mode {m}"));
    }
    Ok(())
}

fn check_grok_mode(m: &str) -> anyhow::Result<()> {
    if !GROK_MODES.contains(&m) {
        return Err(anyhow!("unknown Grok mode {m}"));
    }
    Ok(())
}

fn check_local_mode(m: &str) -> anyhow::Result<()> {
    if !LOCAL_MODES.contains(&m) {
        return Err(anyhow!("unknown Local mode {m}"));
    }
    Ok(())
}

/// A saved Codex, Grok or Local model (`who`): an opaque id, only its shape is checked.
fn check_agent_model(who: &str, m: Option<&str>) -> anyhow::Result<()> {
    match m {
        Some(v) if v.is_empty() || v.chars().any(char::is_whitespace) => {
            Err(anyhow!("{who} model must not contain whitespace"))
        }
        Some(v) if v.chars().count() > MAX_PICK_LEN => Err(anyhow!(
            "{who} model must be at most {MAX_PICK_LEN} characters"
        )),
        _ => Ok(()),
    }
}

fn check_theme(t: &str) -> anyhow::Result<()> {
    if t != "system" && theme_info(t).is_none() {
        return Err(anyhow!("unknown theme {t}"));
    }
    Ok(())
}

/// `t` is a built-in theme of the given kind (for System's pair).
fn check_theme_kind(t: &str, dark: bool) -> anyhow::Result<()> {
    match theme_info(t) {
        Some(i) if i.dark == dark => Ok(()),
        _ => Err(anyhow!(
            "System's {} theme must be a {} theme, not {t}",
            if dark { "dark" } else { "light" },
            if dark { "dark" } else { "light" }
        )),
    }
}

fn check_agent_folders(m: &str) -> anyhow::Result<()> {
    if !AGENT_FOLDERS.contains(&m) {
        return Err(anyhow!("unknown agent folders mode {m}"));
    }
    Ok(())
}

fn check_pick(v: Option<&str>) -> anyhow::Result<()> {
    match v {
        Some(v) if v.chars().count() > MAX_PICK_LEN => Err(anyhow!(
            "a remembered pick must be at most {MAX_PICK_LEN} characters"
        )),
        _ => Ok(()),
    }
}

fn check_auto_compact_threshold(t: u8) -> anyhow::Result<()> {
    if !(MIN_AUTO_COMPACT_THRESHOLD..=MAX_AUTO_COMPACT_THRESHOLD).contains(&t) {
        return Err(anyhow!("auto-compact threshold must be between {MIN_AUTO_COMPACT_THRESHOLD} and {MAX_AUTO_COMPACT_THRESHOLD} percent"));
    }
    Ok(())
}

fn check_context_window(w: Option<u64>) -> anyhow::Result<()> {
    match w {
        Some(w) if !CONTEXT_WINDOWS.contains(&w) => {
            Err(anyhow!("context window must be Auto, 200k, 400k or 1M"))
        }
        _ => Ok(()),
    }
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
    /// The theme actually shown: `system` picks the pair's dark or light
    /// theme by the OS appearance; others are themselves.
    pub fn resolved_theme(&self, system_dark: bool) -> &str {
        match self.theme.as_str() {
            "system" if system_dark => &self.theme_dark,
            "system" => &self.theme_light,
            t => t,
        }
    }

    /// Add or remove one agent. `Err` for an id that isn't in [`AGENT_IDS`].
    pub fn set_agent_added(&mut self, id: &str, added: bool) -> anyhow::Result<()> {
        anyhow::ensure!(AGENT_IDS.contains(&id), "unknown agent {id:?}");
        let cur = self.agents.take().unwrap_or_default();
        self.agents = Some(in_order(|x| {
            if x == id {
                added
            } else {
                cur.iter().any(|c| c == x)
            }
        }));
        Ok(())
    }

    /// Reject (never clamp) invalid values.
    pub fn validate(&self) -> anyhow::Result<()> {
        check_font_size(self.font_size)?;
        check_default_model(self.default_model.as_deref())?;
        check_usage_poll_mins(self.usage_poll_mins)?;
        check_claude_mode(&self.claude_mode)?;
        check_alert_sound(&self.alert_sound)?;
        check_codex_mode(&self.codex_mode)?;
        check_agent_model("Codex", self.codex_model.as_deref())?;
        check_grok_mode(&self.grok_mode)?;
        check_agent_model("Grok", self.grok_model.as_deref())?;
        check_local_mode(&self.local_mode)?;
        check_agent_model("Local", self.local_model.as_deref())?;
        check_agent_folders(&self.agent_folders)?;
        check_theme(&self.theme)?;
        check_theme_kind(&self.theme_dark, true)?;
        check_theme_kind(&self.theme_light, false)?;
        check_pick(self.claude_effort.as_deref())?;
        check_auto_compact_threshold(self.auto_compact_threshold)?;
        check_context_window(self.context_window)?;
        check_claude_args(&self.claude_args)
    }

    /// Trim `claude_args`, then [`Settings::validate`].
    pub fn normalized(mut self) -> anyhow::Result<Settings> {
        self.claude_args = self.claude_args.trim().to_string();
        self.default_model = self.default_model.filter(|m| !m.trim().is_empty());
        self.claude_effort = self
            .claude_effort
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        self.codex_model = self
            .codex_model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        self.grok_model = self
            .grok_model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        self.local_model = self
            .local_model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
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
        if check_alert_sound(&s.alert_sound).is_err() {
            s.alert_sound = d.alert_sound;
        }
        s.codex_model = s
            .codex_model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        s.grok_model = s
            .grok_model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        if check_agent_model("Codex", s.codex_model.as_deref()).is_err() {
            s.codex_model = None;
        }
        if check_codex_mode(&s.codex_mode).is_err() {
            s.codex_mode = d.codex_mode;
        }
        if check_agent_model("Grok", s.grok_model.as_deref()).is_err() {
            s.grok_model = None;
        }
        if check_grok_mode(&s.grok_mode).is_err() {
            s.grok_mode = d.grok_mode;
        }
        s.local_model = s
            .local_model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        if check_agent_model("Local", s.local_model.as_deref()).is_err() {
            s.local_model = None;
        }
        if check_local_mode(&s.local_mode).is_err() {
            s.local_mode = d.local_mode;
        }
        if check_agent_folders(&s.agent_folders).is_err() {
            s.agent_folders = d.agent_folders;
        }
        if check_theme(&s.theme).is_err() {
            s.theme = d.theme;
        }
        if check_theme_kind(&s.theme_dark, true).is_err() {
            s.theme_dark = d.theme_dark;
        }
        if check_theme_kind(&s.theme_light, false).is_err() {
            s.theme_light = d.theme_light;
        }
        s.claude_effort = s
            .claude_effort
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        if check_pick(s.claude_effort.as_deref()).is_err() {
            s.claude_effort = None;
        }
        if check_auto_compact_threshold(s.auto_compact_threshold).is_err() {
            s.auto_compact_threshold = d.auto_compact_threshold;
        }
        if check_context_window(s.context_window).is_err() {
            s.context_window = None;
        }
        s
    }

    /// Write atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        crate::atomic::write(path, serde_json::to_string_pretty(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_default_settings_defaults_true() {
        assert!(Settings::default().use_default_settings);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"sound":false}"#).unwrap();
        assert!(Settings::load(&p).use_default_settings);
        std::fs::write(&p, r#"{"useDefaultSettings":false}"#).unwrap();
        assert!(!Settings::load(&p).use_default_settings);
    }

    /// Tabs are always in the sidebar now; files from before still say where.
    #[test]
    fn an_old_agent_tabs_setting_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"agentTabs":"top","sound":false}"#).unwrap();
        let s = Settings::load(&p);
        assert!(!s.sound);
        assert!(!serde_json::to_string(&s).unwrap().contains("agentTabs"));
    }

    #[test]
    fn alert_sound_defaults_to_pop_and_rejects_unknown_sounds() {
        assert_eq!(Settings::default().alert_sound, "pop");
        for s in ALERT_SOUNDS {
            assert!(Settings {
                alert_sound: (*s).into(),
                ..Settings::default()
            }
            .validate()
            .is_ok());
        }
        assert!(Settings {
            alert_sound: "boom".into(),
            ..Settings::default()
        }
        .validate()
        .is_err());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"alertSound":"boom"}"#).unwrap();
        assert_eq!(Settings::load(&p).alert_sound, "pop");
        std::fs::write(&p, r#"{"alertSound":"knock"}"#).unwrap();
        assert_eq!(Settings::load(&p).alert_sound, "knock");
    }

    #[test]
    fn claude_mode_defaults_to_manual_and_rejects_unknown_modes() {
        assert_eq!(Settings::default().claude_mode, "default");
        for m in CLAUDE_MODES {
            assert!(
                Settings {
                    claude_mode: m.into(),
                    ..Settings::default()
                }
                .validate()
                .is_ok(),
                "{m}"
            );
        }
        assert!(Settings {
            claude_mode: "yolo".into(),
            ..Settings::default()
        }
        .validate()
        .is_err());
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
    fn a_file_with_the_old_cursor_fields_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"cursorMode":"plan","cursorModel":"gpt-5","sound":false}"#,
        )
        .unwrap();
        assert!(!Settings::load(&p).sound, "the rest is kept");
    }

    #[test]
    fn codex_settings_check_and_fall_back_alone() {
        let d = Settings::default();
        assert_eq!((d.codex_model.as_deref(), &*d.codex_mode), (None, "agent"));
        for m in CODEX_MODES {
            let s = Settings {
                codex_mode: m.into(),
                ..Settings::default()
            };
            assert!(s.validate().is_ok(), "{m}");
        }
        let bad_mode = Settings {
            codex_mode: "plan".into(),
            ..Settings::default()
        };
        assert!(bad_mode.validate().is_err());
        let bad_model = Settings {
            codex_model: Some("a b".into()),
            ..Settings::default()
        };
        assert!(bad_model.validate().is_err());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"codexMode":"yolo","codexModel":"gpt-6-luna","sound":false}"#,
        )
        .unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.codex_mode, "agent");
        assert_eq!(s.codex_model.as_deref(), Some("gpt-6-luna"));
        assert!(!s.sound);
    }

    #[test]
    fn grok_settings_check_and_fall_back_alone() {
        let d = Settings::default();
        assert_eq!((d.grok_model.as_deref(), &*d.grok_mode), (None, "manual"));
        for m in GROK_MODES {
            let s = Settings {
                grok_mode: m.into(),
                ..Settings::default()
            };
            assert!(s.validate().is_ok(), "{m}");
        }
        let bad_mode = Settings {
            grok_mode: "plan".into(),
            ..Settings::default()
        };
        assert!(bad_mode.validate().is_err());
        let bad_model = Settings {
            grok_model: Some("a b".into()),
            ..Settings::default()
        };
        assert!(bad_model.validate().is_err());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"grokMode":"yolo","grokModel":"grok-4.7","sound":false}"#,
        )
        .unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.grok_mode, "manual");
        assert_eq!(s.grok_model.as_deref(), Some("grok-4.7"));
        assert!(!s.sound);
    }

    #[test]
    fn local_settings_check_and_fall_back_alone() {
        let d = Settings::default();
        assert_eq!((d.local_model.as_deref(), &*d.local_mode), (None, "ask"));
        for m in LOCAL_MODES {
            let s = Settings {
                local_mode: m.into(),
                ..Settings::default()
            };
            assert!(s.validate().is_ok(), "{m}");
        }
        let bad_mode = Settings {
            local_mode: "yolo".into(),
            ..Settings::default()
        };
        assert!(bad_mode.validate().is_err());
        let bad_model = Settings {
            local_model: Some("a b".into()),
            ..Settings::default()
        };
        assert!(bad_model.validate().is_err());
        let s = load_text(r#"{"localMode":"yolo","localModel":"gemma4:26b","sound":false}"#);
        assert_eq!(s.local_mode, "ask");
        assert_eq!(s.local_model.as_deref(), Some("gemma4:26b"));
        assert!(!s.sound);
    }

    #[test]
    fn agent_model_rejects_whitespace_and_newlines() {
        for bad in ["a b", "a\nb", "a\tb"] {
            let s = Settings {
                codex_model: Some(bad.into()),
                ..Settings::default()
            };
            assert!(s.validate().is_err(), "{bad:?}");
        }
        let long = Settings {
            codex_model: Some("x".repeat(MAX_PICK_LEN + 1)),
            ..Settings::default()
        };
        assert!(long.validate().is_err());
        let ok = Settings {
            codex_model: Some("gpt-5[reasoning=high]".into()),
            ..Settings::default()
        };
        assert!(ok.validate().is_ok());
        // Blank is Auto.
        let blank = Settings {
            codex_model: Some("  ".into()),
            ..Settings::default()
        };
        assert_eq!(blank.normalized().unwrap().codex_model, None);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"codexModel":"a b"}"#).unwrap();
        assert_eq!(Settings::load(&p).codex_model, None);
    }

    #[test]
    fn agent_folders_defaults_and_normalises() {
        assert_eq!(Settings::default().agent_folders, "same");
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"agentFolders":"bogus","sound":false}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.agent_folders, "same");
        assert!(!s.sound);
        std::fs::write(&p, r#"{"agentFolders":"always"}"#).unwrap();
        assert_eq!(Settings::load(&p).agent_folders, "always");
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
    fn theme_defaults_to_dark() {
        assert_eq!(Settings::default().theme, "dark");
    }

    #[test]
    fn older_file_without_theme_is_dark() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"sound": false}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.theme, "dark");
        assert!(!s.sound);
    }

    #[test]
    fn unknown_theme_resets_alone_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"theme": "bogus", "banners": false}"#).unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.theme, "dark");
        assert!(!s.banners);
        std::fs::write(&p, r#"{"theme": "system"}"#).unwrap();
        assert_eq!(Settings::load(&p).theme, "system");
    }

    #[test]
    fn validate_accepts_each_theme_and_rejects_others() {
        for t in THEMES.iter().map(|t| t.id).chain(["system"]) {
            assert!(Settings {
                theme: t.into(),
                ..Settings::default()
            }
            .validate()
            .is_ok());
        }
        for t in ["", "Dark", "bogus"] {
            assert!(Settings {
                theme: t.into(),
                ..Settings::default()
            }
            .validate()
            .is_err());
        }
    }

    #[test]
    fn theme_table_knows_kinds_and_backgrounds() {
        assert!(!theme_info("latte").unwrap().dark);
        assert!(theme_info("gruvbox").unwrap().dark);
        assert_eq!(theme_info("tokyo-night").unwrap().bg, (0x1a, 0x1b, 0x26));
        for (id, bg) in [
            ("kanagawa-wave", (0x1f, 0x1f, 0x28)),
            ("kanagawa-dragon", (0x18, 0x16, 0x16)),
            ("everforest", (0x2d, 0x35, 0x3b)),
            ("github-dimmed", (0x22, 0x27, 0x2e)),
            ("gruvbox-material", (0x28, 0x28, 0x28)),
            ("cutie-pro", (0x18, 0x18, 0x18)),
        ] {
            let t = theme_info(id).unwrap();
            assert!(t.dark, "{id}");
            assert_eq!(t.bg, bg, "{id}");
        }
        let ids: Vec<_> = THEMES.iter().map(|t| t.id).collect();
        assert_eq!(
            &ids[6..12],
            [
                "rose-pine",
                "kanagawa-wave",
                "kanagawa-dragon",
                "everforest",
                "github-dimmed",
                "gruvbox-material"
            ]
        );
        assert!(theme_info("system").is_none());
        assert!(theme_info("bogus").is_none());
    }

    #[test]
    fn system_pair_must_match_its_kind() {
        let ok = Settings {
            theme_dark: "mocha".into(),
            theme_light: "latte".into(),
            ..Settings::default()
        };
        assert!(ok.validate().is_ok());
        assert!(Settings {
            theme_dark: "latte".into(),
            ..Settings::default()
        }
        .validate()
        .is_err());
        assert!(Settings {
            theme_light: "mocha".into(),
            ..Settings::default()
        }
        .validate()
        .is_err());
        assert!(Settings {
            theme_dark: "system".into(),
            ..Settings::default()
        }
        .validate()
        .is_err());
    }

    #[test]
    fn wrong_kind_pair_resets_alone_on_load() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"theme": "system", "themeDark": "latte", "themeLight": "solarized-light"}"#,
        )
        .unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.theme, "system");
        assert_eq!(s.theme_dark, "dark");
        assert_eq!(s.theme_light, "solarized-light");
    }

    #[test]
    fn resolved_theme_uses_the_pair_for_system() {
        let s = Settings {
            theme: "system".into(),
            theme_dark: "mocha".into(),
            theme_light: "latte".into(),
            ..Settings::default()
        };
        assert_eq!(s.resolved_theme(true), "mocha");
        assert_eq!(s.resolved_theme(false), "latte");
        let g = Settings {
            theme: "gruvbox".into(),
            ..Settings::default()
        };
        assert_eq!(g.resolved_theme(false), "gruvbox");
    }

    #[test]
    fn serializes_camel_case() {
        let v = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"claudeArgs": "", "banners": true, "sound": true, "alertSound": "pop", "fontSize": 13, "hmuxStatusline": false, "hmuxSkill": false, "usageMeter": true, "usageBackground": true, "usagePollMins": 1, "agentTeams": false, "claudeMode": "default", "codexMode": "agent", "grokMode": "manual", "localMode": "ask", "agentFolders": "same", "autoCompact": true, "autoCompactThreshold": 90, "useDefaultSettings": true, "theme": "dark", "themeDark": "dark", "themeLight": "light"})
        );
    }

    #[test]
    fn usage_settings_default_and_load_fallback() {
        let d = Settings::default();
        assert!(d.usage_background, "background polling defaults on");
        assert_eq!(d.usage_poll_mins, 1);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"usagePollMins": 7, "usageBackground": false, "sound": false}"#,
        )
        .unwrap();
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
        assert!(
            Settings::load(&p).usage_meter,
            "files without the key show the meter"
        );
        std::fs::write(&p, r#"{"usageMeter": false}"#).unwrap();
        assert!(!Settings::load(&p).usage_meter);
    }

    #[test]
    fn usage_poll_mins_rejects_other_than_1_2_5() {
        for ok in [1, 2, 5] {
            assert!(Settings {
                usage_poll_mins: ok,
                ..Settings::default()
            }
            .validate()
            .is_ok());
        }
        for bad in [0, 3, 4, 6, 60] {
            assert!(
                Settings {
                    usage_poll_mins: bad,
                    ..Settings::default()
                }
                .validate()
                .is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            Settings::load(&dir.path().join("nope.json")),
            Settings::default()
        );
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
    fn older_settings_files_default_native_on() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.native_terminal);
        // Hidden: written only once someone turned it off, and kept then.
        assert!(!serde_json::to_string(&s)
            .unwrap()
            .contains("nativeTerminal"));
        let off: Settings = serde_json::from_str(r#"{"nativeTerminal": false}"#).unwrap();
        assert!(!off.native_terminal);
        assert!(serde_json::to_string(&off)
            .unwrap()
            .contains(r#""nativeTerminal":false"#));
    }

    #[test]
    fn keep_awake_is_on_unless_the_file_turns_it_off() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.keep_awake);
        assert!(!serde_json::to_string(&s).unwrap().contains("keepAwake"));
        let off: Settings = serde_json::from_str(r#"{"keepAwake": false}"#).unwrap();
        assert!(!off.keep_awake);
        assert!(serde_json::to_string(&off)
            .unwrap()
            .contains(r#""keepAwake":false"#));
    }

    #[test]
    fn keep_awake_always_is_written_only_when_on() {
        let s = Settings::default();
        assert!(!s.keep_awake_always);
        assert!(!serde_json::to_string(&s)
            .unwrap()
            .contains("keepAwakeAlways"));
        let on: Settings = serde_json::from_str(r#"{"keepAwakeAlways": true}"#).unwrap();
        assert!(on.keep_awake && on.keep_awake_always);
        assert!(serde_json::to_string(&on)
            .unwrap()
            .contains(r#""keepAwakeAlways":true"#));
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
            alert_sound: "knock".into(),
            font_size: 16,
            hmux_statusline: true,
            hmux_skill: true,
            native_terminal: false,
            keep_awake: false,
            keep_awake_always: true,
            default_model: Some("sonnet".into()),
            usage_meter: false,
            usage_background: false,
            usage_poll_mins: 5,
            agent_teams: true,
            claude_mode: "acceptEdits".into(),
            codex_model: Some("gpt-6-luna".into()),
            codex_mode: "read-only".into(),
            grok_model: Some("grok-4.7".into()),
            grok_mode: "auto".into(),
            local_model: Some("gemma4:26b".into()),
            local_mode: "full".into(),
            agent_folders: "always".into(),
            claude_effort: Some("high".into()),
            auto_compact: false,
            auto_compact_threshold: 75,
            context_window: Some(400_000),
            use_default_settings: false,
            theme: "nord".into(),
            theme_dark: "gruvbox".into(),
            theme_light: "latte".into(),
            show_simulators: false,
            agent_simulators: false,
            queue_full_runs: false,
            agent_terminals: false,
            agents: Some(vec!["claude".into()]),
        };
        s.save(&p).unwrap();
        assert_eq!(Settings::load(&p), s);
        assert!(!dir.path().join("sub").join("settings.json.tmp").exists());
    }

    #[test]
    fn agents_use_linked_terminals_unless_switched_off() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.agent_terminals);
        let on = serde_json::to_value(&s).unwrap();
        assert!(on.get("agentTerminals").is_none(), "{on}");
        let off = Settings {
            agent_terminals: false,
            ..s
        };
        let v = serde_json::to_value(&off).unwrap();
        assert_eq!(v["agentTerminals"], false);
        assert_eq!(serde_json::from_value::<Settings>(v).unwrap(), off);
    }

    #[test]
    fn agents_use_simulators_unless_switched_off() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.agent_simulators);
        let on = serde_json::to_value(&s).unwrap();
        assert!(on.get("agentSimulators").is_none(), "{on}");
        let off = Settings {
            agent_simulators: false,
            ..s
        };
        let v = serde_json::to_value(&off).unwrap();
        assert_eq!(v["agentSimulators"], false);
        assert_eq!(serde_json::from_value::<Settings>(v).unwrap(), off);
    }

    #[test]
    fn chats_are_told_to_queue_unless_switched_off() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(s.queue_full_runs);
        let on = serde_json::to_value(&s).unwrap();
        assert!(on.get("queueFullRuns").is_none(), "{on}");
        let off = Settings {
            queue_full_runs: false,
            ..s
        };
        let v = serde_json::to_value(&off).unwrap();
        assert_eq!(v["queueFullRuns"], false);
        assert_eq!(serde_json::from_value::<Settings>(v).unwrap(), off);
    }

    #[test]
    fn validate_rejects_out_of_range_font() {
        for bad in [0u8, 9, 21, 255] {
            let s = Settings {
                font_size: bad,
                ..Settings::default()
            };
            assert!(s.validate().is_err(), "{bad}");
        }
        for ok in [10u8, 13, 20] {
            let s = Settings {
                font_size: ok,
                ..Settings::default()
            };
            assert!(s.validate().is_ok(), "{ok}");
        }
    }

    #[test]
    fn validate_rejects_newlines_and_long_args() {
        for bad in ["a\nb", "a\rb", "x\r\n"] {
            let s = Settings {
                claude_args: bad.into(),
                ..Settings::default()
            };
            assert!(s.validate().is_err(), "{bad:?}");
        }
        let long = Settings {
            claude_args: "x".repeat(501),
            ..Settings::default()
        };
        assert!(long.validate().is_err());
        let max = Settings {
            claude_args: "é".repeat(500),
            ..Settings::default()
        };
        assert!(max.validate().is_ok(), "limit counts characters");
    }

    #[test]
    fn normalized_trims_args() {
        let s = Settings {
            claude_args: "  --verbose \t".into(),
            ..Settings::default()
        }
        .normalized()
        .unwrap();
        assert_eq!(s.claude_args, "--verbose");
        // Trailing newline is trimmed away, not rejected.
        let s = Settings {
            claude_args: "--verbose\n".into(),
            ..Settings::default()
        }
        .normalized()
        .unwrap();
        assert_eq!(s.claude_args, "--verbose");
        assert!(Settings {
            claude_args: "a\nb".into(),
            ..Settings::default()
        }
        .normalized()
        .is_err());
    }

    #[test]
    fn default_model_validated_and_reset_on_load() {
        let ok = Settings {
            default_model: Some("opus".into()),
            ..Settings::default()
        };
        assert!(ok.validate().is_ok());
        let bad = Settings {
            default_model: Some("gpt".into()),
            ..Settings::default()
        };
        assert!(bad.validate().is_err());
        let id = Settings {
            default_model: Some("claude-fable-5-2".into()),
            ..Settings::default()
        };
        assert!(id.validate().is_ok());
        let blank = Settings {
            default_model: Some(" ".into()),
            ..Settings::default()
        }
        .normalized()
        .unwrap();
        assert_eq!(
            blank.default_model, None,
            "blank means Claude Code's default"
        );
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

    #[test]
    fn auto_compact_defaults_on_at_90() {
        let d = Settings::default();
        assert!(d.auto_compact);
        assert_eq!(d.auto_compact_threshold, 90);
        assert_eq!(
            (MIN_AUTO_COMPACT_THRESHOLD, MAX_AUTO_COMPACT_THRESHOLD),
            (50, 95)
        );
    }

    #[test]
    fn auto_compact_threshold_rejects_outside_50_95() {
        for t in [49, 96, 0, 255] {
            assert!(
                Settings {
                    auto_compact_threshold: t,
                    ..Settings::default()
                }
                .validate()
                .is_err(),
                "{t}"
            );
        }
        for t in [50, 90, 95] {
            assert!(
                Settings {
                    auto_compact_threshold: t,
                    ..Settings::default()
                }
                .validate()
                .is_ok(),
                "{t}"
            );
        }
    }

    #[test]
    fn bad_threshold_in_file_falls_back_alone() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(
            &p,
            r#"{"autoCompactThreshold":3,"autoCompact":false,"sound":false}"#,
        )
        .unwrap();
        let s = Settings::load(&p);
        assert_eq!(s.auto_compact_threshold, 90);
        assert!(!s.auto_compact && !s.sound, "other fields kept");
    }

    #[test]
    fn remembered_effort_round_trips_and_blank_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        let s = Settings {
            claude_effort: Some("xhigh".into()),
            ..Settings::default()
        };
        s.save(&p).unwrap();
        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(raw.contains("\"claudeEffort\": \"xhigh\""), "{raw}");
        assert_eq!(Settings::load(&p), s);
        let blank = Settings {
            claude_effort: Some(String::new()),
            ..Settings::default()
        }
        .normalized()
        .unwrap();
        assert_eq!(blank.claude_effort, None);
        assert!(Settings {
            claude_effort: Some("x".repeat(101)),
            ..Settings::default()
        }
        .validate()
        .is_err());
        assert!(
            !serde_json::to_string(&Settings::default())
                .unwrap()
                .contains("claudeEffort"),
            "none is not written"
        );
    }

    #[test]
    fn context_window_is_auto_or_a_listed_size() {
        assert_eq!(Settings::default().context_window, None);
        for w in CONTEXT_WINDOWS {
            let s = Settings {
                context_window: Some(w),
                ..Settings::default()
            };
            assert!(s.validate().is_ok(), "{w}");
        }
        let bad = Settings {
            context_window: Some(300_000),
            ..Settings::default()
        };
        assert!(bad.validate().is_err());
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, r#"{"contextWindow": 123}"#).unwrap();
        assert_eq!(
            Settings::load(&p).context_window,
            None,
            "bad saved value falls back to Auto"
        );
        std::fs::write(&p, r#"{"contextWindow": 400000}"#).unwrap();
        assert_eq!(Settings::load(&p).context_window, Some(400_000));
    }

    fn load_text(text: &str) -> Settings {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.json");
        std::fs::write(&p, text).unwrap();
        Settings::load(&p)
    }

    #[test]
    fn agents_default_to_not_chosen() {
        assert_eq!(Settings::default().agents, None);
        let v = serde_json::to_value(Settings::default()).unwrap();
        assert!(v.get("agents").is_none());
    }

    #[test]
    fn load_keeps_known_agents_once_in_order() {
        let s = load_text(r#"{"agents":["local","grok","nope","claude","grok"]}"#);
        assert_eq!(
            s.agents,
            Some(vec!["claude".into(), "grok".into(), "local".into()])
        );
        assert_eq!(load_text(r#"{"agents":[]}"#).agents, Some(vec![]));
    }

    #[test]
    fn a_wrongly_typed_agents_list_resets_alone() {
        for bad in [r#""x""#, "3", r#"[1,2]"#, "null"] {
            let s = load_text(&format!(r#"{{"agents":{bad},"sound":false}}"#));
            assert_eq!(s.agents, None, "{bad}");
            assert!(!s.sound, "{bad}: the other settings stay");
        }
    }
}
