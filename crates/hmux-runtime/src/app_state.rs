//! AppState: Store, Tmux, PtyRegistry, ViewState.
//!
//! `CoreState` holds everything the hook runtime needs (store, paths, view,
//! notifier) so it can be unit-tested without a Tauri runtime or tmux.
//! `AppState` adds tmux and the PTY registry and derefs to `CoreState`, so
//! `state.store`, `state.view`, `state.notifier`, `state.paths` all work.

use std::collections::HashMap;
use std::ffi::OsString;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context};
use hmux_core::control::{self, ControlSession};
use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::paths::{login_path, Paths};
use hmux_core::pty::{self, PtySession};
use hmux_core::settings::Settings;
use hmux_core::status::{on_viewed, Status};
use hmux_core::store::{
    validate_workspace_name, AgentKind, CommandRun, Group, RunEnd, RunOn, ServerTab, Store,
    TermLink, WorkspaceLink, MAX_WORKSPACE_NAME,
};
use hmux_core::tmux::{agent_command, agent_command_with, shell_command, SessionSpec, Tmux};
use hmux_core::usage::{self, Usage};

use crate::eventlog;
use crate::hooks_runtime::EventSink;
use crate::notify::Notifier;

/// Says whether a tab id belongs to a ticket.
pub type TicketTabFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// Which pane the user is looking at and whether the app window is focused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewState {
    pub focused_agent: Option<String>,
    pub app_active: bool,
    /// The board or Settings covers the tabs; the pane under it stays
    /// mounted (and `focused_agent` set) but the user cannot see it.
    pub overlay_open: bool,
}

impl ViewState {
    /// Whether `agent_id` is the pane the user is looking at: the focused
    /// one, with no board or Settings covering it.
    pub fn pane_focused(&self, agent_id: &str) -> bool {
        !self.overlay_open && self.focused_agent.as_deref() == Some(agent_id)
    }
}

/// Lock a mutex, recovering from poisoning (a panicked holder must not take
/// the whole app down).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Status name as serialized for the UI / events.log (`needs_you`, ...).
pub fn status_name(s: Status) -> String {
    serde_json::to_value(s)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| format!("{s:?}"))
}

/// How long one sighting of Claude working on usage credits counts.
const CREDITS_FRESH_MS: u64 = 10 * 60 * 1000;

/// A Claude account hmux switched away from.
pub struct LeftAccount {
    /// Its last known usage, which other programs may go on reporting.
    usage: Option<Usage>,
    at_ms: u64,
}

/// The settings that say when Claude compacts.
#[derive(Debug, Clone, Copy)]
pub struct Compaction {
    pub auto_compact: bool,
    pub auto_compact_threshold: u8,
    pub context_window: Option<u64>,
}

/// State shared by commands and the hook runtime.
pub struct CoreState {
    pub store: Mutex<Store>,
    pub paths: Paths,
    pub view: Mutex<ViewState>,
    pub notifier: Box<dyn Notifier>,
    /// User settings (`paths.settings`). Read at use time, so a change
    /// applies to the next spawn/restart/banner, never to running agents.
    pub settings: Mutex<Settings>,
    /// Latest Claude plan usage (`paths.usage`), if any was ever observed.
    pub usage: Mutex<Option<Usage>>,
    /// What the Codex and Grok Build accounts have left.
    pub agent_limits: crate::agent_limits::AgentLimits,
    /// When Claude was last seen working on usage credits, past the plan's limit
    /// (Unix ms; 0: it isn't). Trusted for [`CREDITS_FRESH_MS`]: they can run out
    /// while every agent is silent.
    pub credits_ms: std::sync::atomic::AtomicU64,
    /// When the plan limit that last refused a request lifts (Unix seconds; 0: none).
    pub refused_until: std::sync::atomic::AtomicU64,
    /// The account hmux last switched away from. Taken after the `usage` lock.
    pub left_account: Mutex<Option<LeftAccount>>,
    /// Claude tabs waiting for the usage limit, and when it lifts (Unix seconds).
    /// Kept by the ACP runtime's `limit_poll`.
    pub limit_waits: Mutex<std::collections::HashMap<String, u64>>,
    /// Each linked workspace's Bring in (see [`crate::link`]); runtime only.
    pub links: Mutex<std::collections::HashMap<String, crate::link::state::LinkRuntime>>,
    /// On a remote: which linked Macs are here, and what they were asked.
    pub mac: Mutex<crate::link::remote_side::MacWatch>,
    /// How long each working agent has been silent, as of the last look (see `heat`).
    pub heats: Mutex<std::collections::HashMap<crate::heat::HeatKey, u64>>,
    /// When each terminal lead's own Claude Code last sent a hook (Unix ms).
    pub lead_heard: Mutex<std::collections::HashMap<String, u64>>,
    /// Usage samples over time (`hmux.db`); unset until [`CoreState::start_usage_history`]
    /// succeeds. Fed from [`CoreState::apply_usage`], never under the `usage` lock.
    pub history: std::sync::OnceLock<crate::usage_history::UsageHistory>,
    /// Agent-team teammates per lead agent id (runtime only, see `teams_runtime`).
    pub teammates: Mutex<std::collections::HashMap<String, Vec<crate::teams_runtime::Teammate>>>,
    /// Background subagents per lead agent id (runtime only, see `subagents_runtime`).
    pub subagents: Mutex<std::collections::HashMap<String, crate::subagents_runtime::LeadSubs>>,
    /// Pid of each agent's lead Claude Code process, as last seen in its
    /// hooks (runtime only, see `hooks_runtime::claim_lead`).
    pub lead_claude: Mutex<std::collections::HashMap<String, u32>>,
    /// One alert sound per burst (see `notify::SoundGate`).
    pub sound_gate: crate::notify::SoundGate,
    /// Held while the saved red-usage alerts are read and updated.
    pub usage_alert_lock: Mutex<()>,
    /// When the forecast was last checked for a run-out (Unix ms; 0: never).
    pub run_out_checked_ms: std::sync::atomic::AtomicU64,
    /// The `hmux-hook` sidecar terminal Claude tabs run as their MCP server
    /// (board tools); unset: they launch without one.
    pub board_hook: Mutex<Option<PathBuf>>,
    /// Says whether a tab is a ticket's (it ever worked one). Such a tab raises
    /// no "Finished" alert: moving the ticket to review already notified.
    pub is_ticket_tab: Mutex<Option<TicketTabFn>>,
    /// The OS appearance is dark (reported by the UI; seeded from the window).
    /// Only matters while the theme setting is `system`.
    pub system_dark: std::sync::atomic::AtomicBool,
    /// Rules about the user (see `about_you`). Unset: this machine does not
    /// have the feature (the remote daemon never sets it).
    pub about_you: std::sync::OnceLock<crate::about_you::AboutYou>,
    /// Saved servers and their connections. Unset: this machine does not have
    /// them (the remote daemon never sets it).
    pub servers: std::sync::OnceLock<crate::servers::Servers>,
    /// Settings › Agents: how agents are found, and their installs.
    pub agent_setup: crate::agent_setup::AgentSetup,
    /// Whether this machine can have simulators now. Unset: agents never get
    /// them (a remote server never sets it).
    pub sim_probe: std::sync::OnceLock<Box<dyn Fn() -> bool + Send + Sync>>,
    /// Context window per model ([`hmux_core::models::window_key`]), as
    /// terminal Claude tabs' statuslines report it: the account's real
    /// window, which the ACP adapter may not know (runtime only).
    pub context_windows: Mutex<std::collections::HashMap<String, u64>>,
    /// The user's `~/.claude`, only ever read. None in this crate's tests.
    pub claude_dir: Mutex<Option<PathBuf>>,
    /// Who to bring back after the tmux server died (see `tmux_recovery`). Taken after
    /// the store lock when both are held.
    pub recovery: Mutex<crate::tmux_recovery::Recovery>,
    /// Held by the one session check running.
    pub recovery_tick: Mutex<()>,
    /// This Mac's own server, the only one that can be stopped with all its agents.
    pub(crate) local_server: bool,
    /// What each app said of its compaction, by install id. Not saved: an app
    /// says it again on every connect.
    app_compaction: Mutex<std::collections::HashMap<String, Compaction>>,
    /// Everything was stopped (see `stop_all`). No other lock is taken under it.
    pub(crate) stopped: Mutex<Option<crate::stop_all::Mark>>,
    /// Held by the one stop of everything running.
    pub(crate) stopping: Mutex<()>,
    /// The iPhones to alert. Takes no other lock under its own.
    pub phone_alerts: crate::phone_alerts::PhoneAlerts,
    /// What `store-saved` last told: the store is unsaved (see `unsaved`).
    pub(crate) told_unsaved: std::sync::atomic::AtomicBool,
}

impl CoreState {
    pub fn new(store: Store, paths: Paths, notifier: Box<dyn Notifier>) -> CoreState {
        CoreState {
            store: Mutex::new(store),
            view: Mutex::new(ViewState::default()),
            notifier,
            settings: Mutex::new(Settings::default()),
            usage: Mutex::new(usage::load(&paths.usage)),
            agent_limits: Default::default(),
            credits_ms: Default::default(),
            refused_until: Default::default(),
            left_account: Default::default(),
            limit_waits: Default::default(),
            links: Default::default(),
            mac: Default::default(),
            heats: Default::default(),
            lead_heard: Default::default(),
            history: std::sync::OnceLock::new(),
            teammates: Mutex::new(Default::default()),
            subagents: Mutex::new(Default::default()),
            lead_claude: Mutex::new(Default::default()),
            sound_gate: Default::default(),
            usage_alert_lock: Mutex::new(()),
            run_out_checked_ms: Default::default(),
            board_hook: Mutex::new(None),
            is_ticket_tab: Mutex::new(None),
            system_dark: std::sync::atomic::AtomicBool::new(true),
            about_you: std::sync::OnceLock::new(),
            servers: std::sync::OnceLock::new(),
            agent_setup: Default::default(),
            sim_probe: std::sync::OnceLock::new(),
            context_windows: Mutex::new(Default::default()),
            claude_dir: Mutex::new(
                dirs::home_dir()
                    .filter(|_| !cfg!(test))
                    .map(|h| h.join(".claude")),
            ),
            recovery: Mutex::new(Default::default()),
            recovery_tick: Mutex::new(()),
            local_server: false,
            told_unsaved: Default::default(),
            app_compaction: Default::default(),
            stopped: Mutex::new(None),
            stopping: Mutex::new(()),
            phone_alerts: crate::phone_alerts::PhoneAlerts::load(
                paths.data_dir.join("phones.json"),
            ),
            paths,
        }
    }

    /// The `claude` flags of terminal Claude tab `id`'s next launch, before
    /// `args` (the user's flags): `--mcp-config` naming hmux's board tools
    /// server, with a fresh token, and the flag that lets `suggest_rule` and
    /// the `sim_*` and `term_*` tools, where offered, run without a permission prompt. Just `args`
    /// when the sidecar is unknown or the config cannot be written.
    pub fn with_board_mcp(&self, id: &AgentId, args: &str) -> String {
        let Some(hook) = lock(&self.board_hook).clone() else {
            return args.to_string();
        };
        let dir = crate::tab_mcp::config_dir(&self.paths.data_dir);
        let rules = self.learns_rules();
        let sims = self.agents_get_simulators();
        let mut features = vec!["board"];
        if rules {
            features.push("rules");
        }
        if sims {
            features.push("sims");
        }
        let terms = self.settings().agent_terminals;
        if terms {
            features.push("terms");
        }
        let features = features.join(",");
        let queue = self.settings().queue_full_runs;
        match crate::tab_mcp::write_config(&dir, &hook, &self.paths.socket, &id.0, &features, queue)
        {
            Ok(path) => {
                let mut flags = crate::tab_mcp::launch_flag(&path);
                if let Some(allow) = crate::tab_mcp::allow_flag(rules, sims, terms) {
                    flags = crate::tab_mcp::with_flag(&flags, &allow);
                }
                crate::tab_mcp::with_flag(&flags, args)
            }
            Err(e) => {
                eventlog::log(format!("mcp config for {id} not written: {e}"));
                args.to_string()
            }
        }
    }

    /// This is the owner's own Mac, with Xcode.
    pub fn has_simulators(&self) -> bool {
        self.sim_probe.get().is_some_and(|can| can())
    }

    /// Agents that lead a tab may open simulators here.
    pub fn agents_get_simulators(&self) -> bool {
        let s = self.settings();
        s.show_simulators && s.agent_simulators && self.has_simulators()
    }

    /// This machine has About you and learning is on.
    pub fn learns_rules(&self) -> bool {
        self.about_you.get().is_some_and(|a| a.enabled())
    }

    /// The latest usage, if any.
    pub fn usage(&self) -> Option<Usage> {
        lock(&self.usage).clone()
    }

    /// Unix seconds when the usage limit that stops agents now lifts, if one does.
    pub fn limited_until(&self, now_ms: u64) -> Option<u64> {
        use std::sync::atomic::Ordering::Relaxed;
        if now_ms.saturating_sub(self.credits_ms.load(Relaxed)) < CREDITS_FRESH_MS {
            return None;
        }
        let refused = Some(self.refused_until.load(Relaxed)).filter(|&at| at > now_ms / 1000);
        refused.max(self.usage().and_then(|u| u.limited_until(now_ms)))
    }

    /// The Claude account changed: what was known about the old one's limits is void.
    pub fn forget_account(&self, now_ms: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        self.credits_ms.store(0, Relaxed);
        self.refused_until.store(0, Relaxed);
        let mut cur = lock(&self.usage);
        {
            let mut left = lock(&self.left_account);
            // Logging out and then in is two changes: with no reading in between, the
            // account to keep out is still the first one.
            let usage = cur.take().or_else(|| left.take().and_then(|l| l.usage));
            *left = Some(LeftAccount {
                usage,
                at_ms: now_ms,
            });
        }
        if let Err(e) = std::fs::remove_file(&self.paths.usage) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eventlog::log(format!("old account's usage not removed: {e}"));
            }
        }
        // Under the lock: a reading applied after this is not the old account's.
        if let Some(h) = self.history.get() {
            h.forget_account();
        }
        drop(cur);
        // The new account's windows have raised no alert yet.
        crate::hooks_runtime::forget_red_usage(self);
    }

    /// Who is logged in now (`None`: not known), for the usage history.
    pub fn set_usage_account(&self, account: Option<&str>) {
        if let Some(h) = self.history.get() {
            h.set_account(account);
        }
    }

    /// Whether `u` tells of the account hmux switched away from: read before the
    /// switch, or repeated by a program that hasn't noticed it. Claude Code itself
    /// naming the same windows means the same account is back.
    fn is_left_account(&self, u: &Usage) -> bool {
        let mut left = lock(&self.left_account);
        let Some(l) = left.as_ref() else {
            return false;
        };
        if u.observed_ms <= l.at_ms {
            return true;
        }
        if !l.usage.as_ref().is_some_and(|old| u.shares_window(old)) {
            return false;
        }
        if u.source == usage::UsageSource::ClaudeCode {
            *left = None;
            return false;
        }
        true
    }

    /// Make `u` current and persist it, unless it is not newer than the
    /// current observation. Returns whether it was applied.
    pub fn apply_usage(&self, u: Usage) -> bool {
        let merged = {
            let mut cur = lock(&self.usage);
            if !u.is_newer_than(cur.as_ref()) || self.is_left_account(&u) {
                return false;
            }
            let u = u.merged_onto(cur.as_ref());
            if let Err(e) = usage::save(&self.paths.usage, &u) {
                eventlog::log(format!("usage save failed: {e:#}"));
            }
            *cur = Some(u.clone());
            u
        };
        // After the lock is released: history never delays or fails usage.
        self.record_usage_sample(&merged, merged.observed_ms);
        true
    }

    fn record_usage_sample(&self, u: &Usage, t_ms: u64) {
        if !self.settings().usage_meter {
            return;
        }
        if let Some(h) = self.history.get() {
            h.record(u, t_ms);
        }
    }

    /// Open the usage history db (`<data_dir>/hmux.db`) and record the loaded
    /// `usage.json` reading when it is newer than the last stored row (readings
    /// taken while hmux was closed). A failure is logged and history stays off.
    pub fn start_usage_history(&self) {
        // `usage.json` was read for the account last seen.
        let account = crate::account_watch::saved_account(&self.paths.data_dir);
        let path = self.paths.data_dir.join("hmux.db");
        match crate::usage_history::UsageHistory::start(&path, account) {
            Ok(h) => {
                let _ = self.history.set(h);
                if let Some(u) = self.usage() {
                    self.record_usage_sample(&u, u.observed_ms);
                }
            }
            Err(e) => eventlog::log(format!("usage history unavailable: {e:#}")),
        }
    }

    /// The usage history view model: this and last week, burn per local day
    /// (`day_bounds_ms`: ascending local midnights from the UI) and the verdict.
    /// Empty and `recording: false` when history is off or unreadable.
    pub fn usage_history_view(
        &self,
        day_bounds_ms: &[i64],
        now_ms: u64,
    ) -> crate::usage_history::analysis::UsageHistoryDto {
        use crate::usage_history::analysis::{build, UsageHistoryDto};
        let Some(h) = self.history.get().filter(|_| self.settings().usage_meter) else {
            return UsageHistoryDto::empty(now_ms, false);
        };
        let from = now_ms.saturating_sub(crate::usage_history::RETENTION_MS);
        match h.read(from, now_ms.saturating_add(86_400_000)) {
            Ok((samples, first)) => {
                let mut view = build(&samples, first, day_bounds_ms, now_ms);
                if let Some(u) = self.usage() {
                    view.drop_stale_session(u.observed_ms, now_ms);
                    if u.no_session {
                        view.drop_session();
                    }
                }
                view
            }
            Err(e) => {
                eventlog::log(format!("usage history read failed: {e:#}"));
                UsageHistoryDto::empty(now_ms, false)
            }
        }
    }

    /// Heartbeat sample (the poller calls it about once a minute; the recorder
    /// stores one per 10 minutes), so "open and idle" differs from "closed".
    pub fn usage_heartbeat(&self, now_ms: u64) {
        if let Some(u) = self.usage() {
            self.record_usage_sample(&u, now_ms);
        }
    }

    /// Replace the in-memory settings (startup: the loaded file).
    pub fn with_settings(self, settings: Settings) -> CoreState {
        crate::notify::set_alert_sound(&settings.alert_sound);
        *lock(&self.settings) = settings;
        self
    }

    /// Whether this is this Mac's own server. Only that one can be opened again
    /// after a stop, so any other ignores the mark of one.
    pub fn with_local_server(mut self, local: bool) -> CoreState {
        self.local_server = local;
        if local {
            self.stopped = Mutex::new(crate::stop_all::load(&self.paths.data_dir));
        }
        self
    }

    /// A copy of the current settings.
    /// Remember `window` tokens as `model_id`'s context window.
    pub fn learn_context_window(&self, model_id: &str, window: u64) {
        if window > 0 {
            lock(&self.context_windows).insert(hmux_core::models::window_key(model_id), window);
        }
    }

    /// `model_id`'s context window as a terminal tab last reported it.
    pub fn context_window(&self, model_id: &str) -> Option<u64> {
        lock(&self.context_windows)
            .get(&hmux_core::models::window_key(model_id))
            .copied()
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    /// Whether any workspace has a chat tab that runs `agent` (`"codex"`, …).
    pub fn has_acp_agent(&self, agent: &str) -> bool {
        lock(&self.store)
            .workspaces
            .iter()
            .flat_map(|w| &w.agents)
            .any(|a| a.acp.as_ref().is_some_and(|i| i.agent == agent))
    }

    /// Trim + validate `new`, save it atomically to `paths.settings`, then
    /// make it current. Invalid input (or a failed save) changes nothing.
    /// Running agents are never touched.
    pub fn update_settings(&self, new: Settings) -> anyhow::Result<Settings> {
        self.update_settings_with(new, |_| Ok(()))
    }

    /// [`CoreState::update_settings`], calling `statusline(enabled)` first
    /// when `hmuxStatusline` changes (install/uninstall in Claude Code's
    /// settings). If that fails nothing is saved; if the save then fails
    /// the change is undone (best effort).
    pub fn update_settings_with(
        &self,
        new: Settings,
        mut statusline: impl FnMut(bool) -> anyhow::Result<()>,
    ) -> anyhow::Result<Settings> {
        let mut new = new.normalized()?;
        let mut cur = lock(&self.settings);
        // The sender's copy may be older than an install that just finished.
        new.agents = cur.agents.clone();
        let toggled = cur.hmux_statusline != new.hmux_statusline;
        if toggled {
            statusline(new.hmux_statusline)?;
        }
        if let Err(e) = new.save(&self.paths.settings) {
            if toggled {
                let _ = statusline(cur.hmux_statusline);
            }
            return Err(e);
        }
        eventlog::log(format!("settings updated {new:?}"));
        crate::notify::set_alert_sound(&new.alert_sound);
        *cur = new.clone();
        Ok(new)
    }

    /// The app `app_id` says when its Claude compacts: kept for the tabs it runs
    /// (`run_on`). A headless server, which has no Settings page, saves it as its
    /// own too and returns the settings if they changed. A Mac's own server never
    /// does: that file is its owner's Settings.
    pub fn set_compaction(&self, app_id: &str, c: Compaction) -> anyhow::Result<Option<Settings>> {
        let mut cur = lock(&self.settings);
        let new = Settings {
            auto_compact: c.auto_compact,
            auto_compact_threshold: c.auto_compact_threshold,
            context_window: c.context_window,
            ..cur.clone()
        }
        .normalized()?;
        lock(&self.app_compaction).insert(app_id.to_string(), c);
        if self.local_server || new == *cur {
            return Ok(None);
        }
        new.save(&self.paths.settings)?;
        eventlog::log(format!("compaction from an app: {c:?}"));
        *cur = new.clone();
        Ok(Some(new))
    }

    /// When Claude compacts in a tab whose Claude runs on app `app_id`'s Mac, or
    /// here without one. An app that has said nothing gets this server's own.
    pub fn compaction_for(&self, app_id: Option<&str>) -> Compaction {
        if let Some(c) = app_id.and_then(|a| lock(&self.app_compaction).get(a).copied()) {
            return c;
        }
        let s = lock(&self.settings);
        Compaction {
            auto_compact: s.auto_compact,
            auto_compact_threshold: s.auto_compact_threshold,
            context_window: s.context_window,
        }
    }

    /// Add an agent to (or remove it from) the ones offered for new tabs.
    pub fn set_agent_added(&self, id: &str, added: bool) -> anyhow::Result<Settings> {
        let mut cur = lock(&self.settings);
        let mut new = cur.clone();
        new.set_agent_added(id, added)?;
        if new != *cur {
            new.save(&self.paths.settings)?;
            eventlog::log(format!("agents {:?}", new.agents));
            *cur = new.clone();
        }
        Ok(new)
    }

    /// The first choice of agents, `found` on this Mac. `None` when the user
    /// already has a list.
    pub fn fill_agents(&self, found: &[&str]) -> anyhow::Result<Option<Settings>> {
        let mut cur = lock(&self.settings);
        if cur.agents.is_some() {
            return Ok(None);
        }
        let mut new = cur.clone();
        new.agents = Some(vec![]);
        for id in found {
            new.set_agent_added(id, true)?;
        }
        new.save(&self.paths.settings)?;
        eventlog::log(format!("agents filled {:?}", new.agents));
        *cur = new.clone();
        Ok(Some(new))
    }

    /// The command a new Claude agent runs: `claude` plus the configured
    /// extra flags (and `--model <default>` unless they pick a model), in
    /// the user's login shell.
    pub fn default_agent_command(&self) -> Vec<String> {
        agent_command_with(&default_shell(), &self.launch_args(None))
    }

    /// The `claude` flags to launch with: Settings' extra flags plus a
    /// `--model` for the agent's last known model (restart), else the
    /// default model; see [`hmux_core::models::launch_args`].
    pub fn launch_args(&self, last_model_id: Option<&str>) -> String {
        let s = lock(&self.settings);
        let args = hmux_core::models::launch_args(
            &s.claude_args,
            s.default_model.as_deref(),
            last_model_id,
        );
        let args = if s.agent_teams {
            hmux_core::models::with_teammate_mode(&args)
        } else {
            args
        };
        // Claude Code draws its own colours: tell it which theme (this process only).
        let system_dark = self.system_dark.load(std::sync::atomic::Ordering::Relaxed);
        let dark =
            hmux_core::settings::theme_info(s.resolved_theme(system_dark)).is_none_or(|t| t.dark);
        hmux_core::models::with_claude_theme(&args, dark)
    }

    /// Record the OS appearance reported by the UI (for `system` theme launches).
    pub fn set_system_dark(&self, dark: bool) {
        self.system_dark
            .store(dark, std::sync::atomic::Ordering::Relaxed);
    }

    /// Extra environment for a new Claude Code tab: agent teams on (Settings →
    /// Agents) and when to compact. Terminal tabs get none.
    pub fn claude_env(&self, kind: AgentKind) -> Vec<(String, String)> {
        if kind != AgentKind::Claude {
            return vec![];
        }
        let s = lock(&self.settings);
        let mut env = hmux_core::claude_window::launch_env(&s);
        if s.agent_teams {
            env.push((
                "CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS".to_string(),
                "1".to_string(),
            ));
        }
        env
    }

    /// The model choice a new Claude agent records: the model
    /// [`CoreState::default_agent_command`] passes explicitly, or `None`
    /// (Claude Code's default). See [`hmux_core::models::initial_choice`].
    pub fn new_agent_choice(&self) -> Option<String> {
        let s = lock(&self.settings);
        hmux_core::models::initial_choice(&s.claude_args, s.default_model.as_deref())
    }

    /// [`CoreState::launch_args`] for restarting `agent_id`: the model the
    /// user chose for it, else (choice = Default) Settings' default model /
    /// Claude Code's own default. The last *reported* model is deliberately
    /// not reused, so an agent on Default keeps following the default.
    pub fn restart_args(&self, agent_id: &str) -> String {
        let (choice, effort) = lock(&self.store)
            .agent(&AgentId(agent_id.to_string()))
            .map(|a| (a.model_choice.clone(), a.effort.clone()))
            .unwrap_or_default();
        hmux_core::models::with_effort(&self.launch_args(choice.as_deref()), effort.as_deref())
    }

    /// Set (or clear) the focused agent; if the app window is active and
    /// that agent is Done it becomes Idle (viewed), is saved and emitted. A
    /// pane focused in a hidden window is marked viewed later, by
    /// [`CoreState::set_app_active`].
    ///
    /// A focused agent is also remembered (and persisted) as its workspace's
    /// last agent; clearing the focus keeps the remembered one.
    pub fn set_focused_agent(&self, agent_id: Option<String>, sink: &mut impl EventSink) {
        if let Some(id) = &agent_id {
            self.record_last_agent(&AgentId(id.clone()));
        }
        let (active, seen) = {
            let mut v = lock(&self.view);
            v.focused_agent = agent_id.clone();
            (v.app_active, v.app_active && !v.overlay_open)
        };
        eventlog::log(format!(
            "view focused_agent={agent_id:?} app_active={active}"
        ));
        if let (true, Some(id)) = (seen, agent_id) {
            self.mark_viewed(&id, sink);
        }
    }

    /// Record whether the board, Settings or a full view (Git, Files) covers
    /// the tabs, so alerts treat the pane under it as unfocused. Uncovering
    /// the focused pane in the active window counts as viewing it.
    pub fn set_overlay_open(&self, open: bool, sink: &mut impl EventSink) {
        let seen = {
            let mut v = lock(&self.view);
            v.overlay_open = open;
            v.focused_agent.clone().filter(|_| v.app_active && !open)
        };
        eventlog::log(format!("view overlay_open={open}"));
        if let Some(id) = seen {
            self.mark_viewed(&id, sink);
        }
    }

    /// Record whether the main window is focused. Gaining focus while an
    /// agent pane is focused counts as viewing it.
    pub fn set_app_active(&self, active: bool, sink: &mut impl EventSink) {
        let (focused, covered) = {
            let mut v = lock(&self.view);
            v.app_active = active;
            (v.focused_agent.clone(), v.overlay_open)
        };
        eventlog::log(format!(
            "view app_active={active} focused_agent={focused:?}"
        ));
        if let (true, false, Some(id)) = (active, covered, focused) {
            self.mark_viewed(&id, sink);
        }
    }

    /// Mark agents whose tmux session has no live pane as Stopped, and Stopped
    /// ones whose session is live Idle; persist, and emit each change (which also refreshes the tray/dock count).
    /// `live` must have been captured at or after `as_of_ms`; agents whose
    /// status changed after that (e.g. just spawned) are left alone.
    pub fn reconcile_live(&self, live: &[String], as_of_ms: u64, sink: &mut impl EventSink) {
        let mut changed = Vec::new();
        {
            let mut store = lock(&self.store);
            let now = now_ms();
            for a in store
                .workspaces
                .iter_mut()
                .flat_map(|w| w.agents.iter_mut())
            {
                if !a.has_tmux() || a.status_changed_ms > as_of_ms {
                    continue;
                }
                let is_live = live.contains(&a.session);
                // Stopped by a snapshot that raced the session's creation: it is alive after all.
                let to = match (a.status, is_live) {
                    (Status::Stopped, true) => Status::Idle,
                    (Status::Stopped, false) | (_, true) => continue,
                    (_, false) => Status::Stopped,
                };
                let why = if to == Status::Stopped {
                    "session gone"
                } else {
                    "session live"
                };
                eventlog::log(format!(
                    "transition {} {} → {} ({why})",
                    a.id,
                    status_name(a.status),
                    status_name(to)
                ));
                a.status = to;
                a.status_changed_ms = now;
                a.claude_active = false;
                changed.push((a.id.0.clone(), to));
            }
            if !changed.is_empty() {
                if let Err(e) = store.save() {
                    eventlog::log(format!("store save failed: {e:#}"));
                }
            }
        }
        for (id, to) in changed {
            sink.agent_status(&id, to, false);
        }
    }

    /// Mark an agent `to`, persist and emit, without tmux (ACP agents, which
    /// have no tmux session).
    pub fn set_status_direct(
        &self,
        agent_id: &str,
        to: Status,
        why: &str,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        let mut store = lock(&self.store);
        if let Some(a) = store.agent_mut(&AgentId(agent_id.to_string())) {
            eventlog::log(format!(
                "transition {agent_id} {} → {} ({why})",
                status_name(a.status),
                status_name(to)
            ));
            // Setting the status it already has (a tab reconnecting after an hmux
            // restart) keeps the timer running from when the status really began.
            if a.status != to {
                a.status_changed_ms = now_ms();
            }
            a.status = to;
            a.claude_active = false;
        }
        store.save()?;
        drop(store);
        sink.agent_status(agent_id, to, false);
        Ok(())
    }

    /// Rename an agent (trimmed, 1–40 chars), persist and emit
    /// `agent-updated`. Returns the stored name.
    pub fn rename_agent(
        &self,
        agent_id: &str,
        name: &str,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<String> {
        let name = {
            let mut store = lock(&self.store);
            let name = store.rename_agent(&AgentId(agent_id.to_string()), name)?;
            store.save()?;
            name
        };
        eventlog::log(format!("agent renamed {agent_id} {name:?}"));
        sink.agent_renamed(agent_id, &name);
        Ok(name)
    }

    /// Name a tab after its Claude session's title, unless its name is the
    /// owner's. Returns the new name when it changed: the caller announces it.
    pub fn auto_name_agent(&self, agent_id: &str, title: &str) -> Option<String> {
        self.change_auto_name(agent_id, |s, id| s.auto_name_agent(id, title))
    }

    /// `/clear`: an auto-named tab gets its default name back. Returns it when
    /// the name changed: the caller announces it.
    pub fn reset_auto_name(&self, agent_id: &str) -> Option<String> {
        self.change_auto_name(agent_id, Store::reset_auto_name)
    }

    fn change_auto_name(
        &self,
        agent_id: &str,
        change: impl FnOnce(&mut Store, &AgentId) -> Option<String>,
    ) -> Option<String> {
        let mut store = lock(&self.store);
        let name = change(&mut store, &AgentId(agent_id.to_string()))?;
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
        // Never the name itself: it can quote the owner's message.
        eventlog::log(format!("agent auto-named {agent_id}"));
        Some(name)
    }

    /// Set `agent` as its workspace's last agent; saves only on change.
    fn record_last_agent(&self, agent: &AgentId) {
        let mut store = lock(&self.store);
        let Some(ws) = store.agent(agent).map(|a| a.workspace_id.clone()) else {
            return;
        };
        if store.workspace(&ws).and_then(|w| w.last_agent_id.as_ref()) == Some(agent) {
            return;
        }
        store.set_last_agent(&ws, Some(agent));
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
    }

    /// Select a workspace (persisted), focus its resolved last agent through
    /// [`CoreState::set_focused_agent`] (so a Done agent is marked viewed
    /// when the app is active; none clears the focus), then emit
    /// `workspaces-changed`.
    pub fn select_workspace(
        &self,
        workspace_id: &str,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        let agent = {
            let mut store = lock(&self.store);
            store.select_workspace(&WorkspaceId(workspace_id.to_string()))?;
            store.save()?;
            store.resolve_selection().1
        };
        eventlog::log(format!("workspace selected {workspace_id} agent {agent:?}"));
        self.set_focused_agent(agent.map(|a| a.0), sink);
        sink.workspaces_changed();
        Ok(())
    }

    /// Add a workspace for `path` and select it. An empty `name` uses the
    /// folder's base name (cut to 40 characters); a given name is trimmed
    /// and must be 1–40 characters. If the folder (canonically) already is a
    /// workspace, that one is selected and returned unchanged.
    pub fn create_workspace(
        &self,
        name: &str,
        path: &Path,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<WorkspaceId> {
        let id = self.add_workspace(name, path)?;
        self.select_workspace(&id.0, sink)?;
        Ok(id)
    }

    /// [`CoreState::create_workspace`] without selecting it.
    pub fn add_workspace(&self, name: &str, path: &Path) -> anyhow::Result<WorkspaceId> {
        let name = if name.trim().is_empty() {
            let canon = std::fs::canonicalize(path)
                .with_context(|| format!("{} is not an existing directory", path.display()))?;
            let base = canon
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| canon.to_string_lossy().into_owned());
            base.chars().take(MAX_WORKSPACE_NAME).collect()
        } else {
            validate_workspace_name(name)?
        };
        let (id, created) = {
            let mut store = lock(&self.store);
            let r = store.add_workspace(&name, path)?;
            store.save()?;
            r
        };
        if created {
            eventlog::log(format!(
                "workspace created {id} {name:?} {}",
                path.display()
            ));
        } else {
            eventlog::log(format!("workspace exists {id} for {}", path.display()));
        }
        Ok(id)
    }

    /// Rename (trimmed, 1–40 chars), persist and emit `workspaces-changed`.
    pub fn rename_workspace(
        &self,
        workspace_id: &str,
        name: &str,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        {
            let mut store = lock(&self.store);
            store.rename_workspace(&WorkspaceId(workspace_id.to_string()), name)?;
            store.save()?;
        }
        eventlog::log(format!(
            "workspace renamed {workspace_id} {:?}",
            name.trim()
        ));
        sink.workspaces_changed();
        Ok(())
    }

    /// Record that the owner trusts the folder, persist and emit
    /// `workspaces-changed`.
    pub fn trust_workspace(
        &self,
        workspace_id: &str,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        {
            let mut store = lock(&self.store);
            store.trust_workspace(&WorkspaceId(workspace_id.to_string()))?;
            store.save()?;
        }
        eventlog::log(format!("workspace trusted {workspace_id}"));
        sink.workspaces_changed();
        Ok(())
    }

    /// Add to or take out of the favorites, persist and emit
    /// `workspaces-changed`.
    pub fn set_favorite(
        &self,
        workspace_id: &str,
        favorite: bool,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        {
            let mut store = lock(&self.store);
            store.set_favorite(&WorkspaceId(workspace_id.to_string()), favorite)?;
            store.save()?;
        }
        eventlog::log(format!("workspace favorite={favorite} {workspace_id}"));
        sink.workspaces_changed();
        Ok(())
    }

    /// Change the workspace's link with `f`, persist and emit
    /// `workspaces-changed`.
    pub fn update_link(
        &self,
        workspace_id: &str,
        f: impl FnOnce(&mut Option<WorkspaceLink>) -> anyhow::Result<()>,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        {
            let mut store = lock(&self.store);
            let id = WorkspaceId(workspace_id.to_string());
            let mut link = store
                .workspace(&id)
                .ok_or_else(|| anyhow::anyhow!("unknown workspace {workspace_id}"))?
                .link
                .clone();
            f(&mut link)?;
            store.set_link(&id, link)?;
            store.save()?;
        }
        sink.workspaces_changed();
        Ok(())
    }

    /// Forget an unlinked pair (see [`Store::forget_unlinked`]), persist and
    /// emit `workspaces-changed`.
    pub fn forget_unlinked(
        &self,
        workspace_id: &str,
        remote_id: &str,
        remote_workspace_id: &str,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        {
            let mut store = lock(&self.store);
            let id = WorkspaceId(workspace_id.to_string());
            store.forget_unlinked(&id, remote_id, remote_workspace_id)?;
            store.save()?;
        }
        sink.workspaces_changed();
        Ok(())
    }

    /// Reorder to `ids` (a permutation of all workspace ids), persist and
    /// emit `workspaces-changed`.
    pub fn reorder_workspaces(
        &self,
        ids: &[String],
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        let ids: Vec<WorkspaceId> = ids.iter().cloned().map(WorkspaceId).collect();
        {
            let mut store = lock(&self.store);
            store.reorder_workspaces(&ids)?;
            store.save()?;
        }
        eventlog::log(format!("workspaces reordered {ids:?}"));
        sink.workspaces_changed();
        Ok(())
    }

    /// Replace workspace `workspace_id`'s split groups (validated by
    /// `Store::set_groups`), persist and emit `workspaces-changed`.
    pub fn set_groups(
        &self,
        workspace_id: &str,
        groups: Vec<Group>,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        {
            let mut store = lock(&self.store);
            store.set_groups(&WorkspaceId(workspace_id.to_string()), groups)?;
            store.save()?;
        }
        eventlog::log(format!("workspace groups set {workspace_id}"));
        sink.workspaces_changed();
        Ok(())
    }

    /// Done → Idle for a viewed agent; persists and emits on change.
    fn mark_viewed(&self, agent_id: &str, sink: &mut impl EventSink) {
        let mut store = lock(&self.store);
        let Some(a) = store.agent_mut(&AgentId(agent_id.to_string())) else {
            return;
        };
        let new = on_viewed(a.status);
        if new == a.status {
            return;
        }
        eventlog::log(format!(
            "transition {agent_id} {} → {} (viewed)",
            status_name(a.status),
            status_name(new)
        ));
        a.status = new;
        a.status_changed_ms = now_ms();
        let claude_active = a.claude_active;
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
        drop(store);
        sink.agent_status(agent_id, new, claude_active);
    }
}

/// An attached pane. `closed` is set before a deliberate close so the
/// reader's `on_exit` does not report the session as ended. `gen` identifies
/// this attach: a detach carrying an older generation (a pane being
/// replaced on restart) must not close a newer attach for the same agent.
/// How a pane is attached.
pub enum PaneConn {
    /// `tmux attach` on a PTY: tmux draws the screen and keeps the history.
    Classic(PtySession),
    /// tmux control mode: the terminal keeps its own history.
    Native(ControlSession),
}

impl PaneConn {
    pub fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        match self {
            PaneConn::Classic(p) => p.write(data),
            PaneConn::Native(c) => c.write(data),
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        match self {
            PaneConn::Classic(p) => p.resize(cols, rows),
            PaneConn::Native(c) => c.resize(cols, rows),
        }
    }
}

pub struct PaneEntry {
    pub pty: PaneConn,
    pub closed: Arc<AtomicBool>,
    pub gen: u64,
    /// The agent this attach shows. The map key is the agent id itself for
    /// the desktop's single pane, or one key per client for the daemon.
    pub agent: String,
}

type PaneMap = HashMap<String, PaneEntry>;

impl PaneEntry {
    /// Kill the attach client only (the tmux session keeps running).
    pub fn close(self) {
        self.closed.store(true, Ordering::SeqCst);
        drop(self.pty);
    }
}

/// A terminal's text and background colours, as RGB.
type PaneColors = ([u8; 3], [u8; 3]);

pub struct AppState {
    pub core: Arc<CoreState>,
    pub tmux: Tmux,
    /// Shared with each pane's exit callback so it can drop its own entry.
    pub ptys: Arc<Mutex<PaneMap>>,
    next_gen: AtomicU64,
    /// Terminal colours (text, background) last told per agent, for the next
    /// native attach: a client that reconnects does not repeat them.
    colors: Mutex<HashMap<String, PaneColors>>,
    /// Claude (ACP) tabs' adapters; set once at app setup.
    pub acp: std::sync::OnceLock<crate::acp_runtime::AcpRuntime>,
    /// CPU and memory readings for the title bar.
    pub machine: crate::machine::Sampler,
    pub sims: crate::simulators::Simulators,
    pub sim_control: crate::sim_control::SimControl,
    pub term_control: crate::term_control::TermControl,
}

impl Deref for AppState {
    type Target = CoreState;
    fn deref(&self) -> &CoreState {
        &self.core
    }
}

impl AppState {
    pub fn new(core: Arc<CoreState>, tmux: Tmux) -> AppState {
        crate::chat_copy::prune(&core.paths.data_dir, std::time::SystemTime::now());
        AppState {
            core,
            tmux,
            ptys: Arc::new(Mutex::new(HashMap::new())),
            next_gen: AtomicU64::new(1),
            colors: Mutex::default(),
            acp: std::sync::OnceLock::new(),
            machine: Default::default(),
            sims: Default::default(),
            sim_control: Default::default(),
            term_control: Default::default(),
        }
    }

    /// Attach a PTY running `argv` (normally `tmux attach`) as the pane for
    /// `agent_id`, replacing (and closing) any previous attach. Returns the
    /// attach generation for [`AppState::detach_gen`].
    ///
    /// When the client exits on its own (session ended, not a deliberate
    /// close), the entry is removed if it is still this attach, then
    /// `on_exited` runs.
    pub fn attach_pane_with(
        &self,
        agent_id: &str,
        argv: &[String],
        cols: u16,
        rows: u16,
        on_data: impl FnMut(&[u8]) + Send + 'static,
        on_exited: impl FnOnce() + Send + 'static,
    ) -> anyhow::Result<u64> {
        // Close the old client first so tmux never sizes the window for two.
        self.detach(agent_id);
        self.attach_pane_keyed(
            agent_id, agent_id, argv, cols, rows, None, on_data, on_exited,
        )
    }

    /// Like [`AppState::attach_pane_with`], but the attach lives under `key`
    /// and replaces only an attach with that same key. The daemon gives each
    /// client stream its own key, so several clients can watch one agent
    /// (tmux fans the session out to each of its clients). With `native`,
    /// `argv` (a tmux attach) runs in control mode; it tells how many bytes
    /// the viewer still has queued.
    #[allow(clippy::too_many_arguments)]
    pub fn attach_pane_keyed(
        &self,
        key: &str,
        agent_id: &str,
        argv: &[String],
        cols: u16,
        rows: u16,
        native: Option<Box<dyn Fn() -> usize + Send>>,
        on_data: impl FnMut(&[u8]) + Send + 'static,
        on_exited: impl FnOnce() + Send + 'static,
    ) -> anyhow::Result<u64> {
        let gen = self.next_gen.fetch_add(1, Ordering::SeqCst);
        let closed = Arc::new(AtomicBool::new(false));
        let exit_closed = closed.clone();
        let ptys = self.ptys.clone();
        let exit_key = key.to_string();
        let on_exit = move || {
            if exit_closed.load(Ordering::SeqCst) {
                return;
            }
            // Drop the dead entry so write/resize fail cleanly, unless a
            // newer attach already replaced it.
            let stale = {
                let mut map = lock(&ptys);
                match map.get(&exit_key) {
                    Some(e) if e.gen == gen => map.remove(&exit_key),
                    _ => None,
                }
            };
            drop(stale);
            on_exited();
        };
        let (cols, rows) = (cols.max(1), rows.max(1));
        let pty = match native {
            Some(backlog) => {
                let c = control::spawn(argv, cols, rows, on_data, backlog, on_exit)?;
                if let Some((fg, bg)) = lock(&self.colors).get(agent_id) {
                    let _ = c.set_colors(*fg, *bg);
                }
                PaneConn::Native(c)
            }
            None => PaneConn::Classic(pty::spawn(argv, &[], cols, rows, on_data, on_exit)?),
        };
        let old = lock(&self.ptys).insert(
            key.to_string(),
            PaneEntry {
                pty,
                closed,
                gen,
                agent: agent_id.to_string(),
            },
        );
        if let Some(old) = old {
            old.close();
        }
        Ok(gen)
    }

    /// Tell every native attach of this agent the terminal's colours, so
    /// programs that ask see the theme.
    pub fn pane_colors(&self, agent_id: &str, fg: [u8; 3], bg: [u8; 3]) {
        lock(&self.colors).insert(agent_id.to_string(), (fg, bg));
        for e in lock(&self.ptys).values().filter(|e| e.agent == agent_id) {
            if let PaneConn::Native(c) = &e.pty {
                let _ = c.set_colors(fg, bg);
            }
        }
    }

    /// Close the attach for `agent_id` only if it is generation `gen`. A
    /// stale detach (from a pane already replaced) is ignored.
    pub fn detach_gen(&self, agent_id: &str, gen: u64) -> bool {
        let p = {
            let mut map = lock(&self.ptys);
            match map.get(agent_id) {
                Some(e) if e.gen == gen => map.remove(agent_id),
                _ => None,
            }
        };
        match p {
            Some(p) => {
                p.close();
                true
            }
            None => false,
        }
    }

    /// Generation of the current attach for `agent_id`, if any.
    pub fn pane_gen(&self, agent_id: &str) -> Option<u64> {
        lock(&self.ptys).get(agent_id).map(|e| e.gen)
    }

    /// Detach every attached pane (app quit). tmux sessions are untouched.
    pub fn detach_all(&self) {
        let panes: Vec<(String, PaneEntry)> = lock(&self.ptys).drain().collect();
        for (id, p) in panes {
            eventlog::log(format!("detach {id}"));
            p.close();
        }
    }

    /// Close every attach of one agent (the desktop's pane, or each daemon
    /// client's), if any.
    pub fn detach(&self, agent_id: &str) -> bool {
        let closing: Vec<PaneEntry> = {
            let mut map = lock(&self.ptys);
            let keys: Vec<String> = map
                .iter()
                .filter(|(k, e)| k.as_str() == agent_id || e.agent == agent_id)
                .map(|(k, _)| k.clone())
                .collect();
            keys.iter().filter_map(|k| map.remove(k)).collect()
        };
        let any = !closing.is_empty();
        for p in closing {
            p.close();
        }
        any
    }

    /// The tmux session of a terminal tab; an error naming "not a terminal
    /// tab" for an ACP agent, which has none.
    pub fn tmux_session_of(&self, agent_id: &str) -> anyhow::Result<String> {
        let store = lock(&self.store);
        let a = store
            .agent(&AgentId(agent_id.to_string()))
            .ok_or_else(|| anyhow!("unknown agent {agent_id}"))?;
        if !a.has_tmux() {
            anyhow::bail!("{agent_id} is not a terminal tab");
        }
        Ok(a.session.clone())
    }

    /// Whether the agent is an ACP agent (no tmux session).
    fn is_acp(&self, agent_id: &str) -> bool {
        lock(&self.store)
            .agent(&AgentId(agent_id.to_string()))
            .is_some_and(|a| !a.has_tmux())
    }

    /// End an ACP agent's adapter process, if one runs.
    pub fn acp_stop(&self, agent_id: &str) {
        if let Some(rt) = self.acp.get() {
            rt.stop(agent_id);
        }
    }

    /// End an ACP agent's adapter and forget its conversation (removed).
    /// Never call with the store locked: the runtime locks tabs → store.
    pub fn acp_forget(&self, agent_id: &str) {
        debug_assert!(
            self.store.try_lock().is_ok(),
            "acp_forget with the store locked {agent_id}"
        );
        if let Some(rt) = self.acp.get() {
            rt.forget(agent_id);
        }
    }

    /// Worktrees of these ACP agents (and their subagents), read before they are removed.
    /// Never call with the store locked (it runs git).
    fn acp_worktrees_for(&self, ids: &[String]) -> Vec<(PathBuf, hmux_core::store::AgentWorktree)> {
        self.acp
            .get()
            .map(|rt| rt.worktrees_for(ids))
            .unwrap_or_default()
    }

    /// The agent's tmux session name, read under a short store lock.
    fn session_of(&self, agent_id: &str) -> anyhow::Result<String> {
        lock(&self.store)
            .agent(&AgentId(agent_id.to_string()))
            .map(|a| a.session.clone())
            .ok_or_else(|| anyhow!("unknown agent {agent_id}"))
    }

    /// Close a teammate's tab: stop it, keep it ended until it is spoken to.
    /// Errors, stopping nothing, for anyone else.
    pub fn close_teammate(&self, agent_id: &str, sink: &mut impl EventSink) -> anyhow::Result<()> {
        let rt = self
            .acp
            .get()
            .ok_or_else(|| anyhow::anyhow!("Claude tabs are unavailable"))?;
        rt.close_teammate(agent_id)?;
        self.set_status_direct(agent_id, Status::Stopped, "close", sink)
    }

    /// Kill the agent's tmux session (if any), mark it Stopped, persist and
    /// emit. An attached pane is not detached first: its tmux client exits
    /// with the session, so the UI gets `pane-exited` and shows the pane as
    /// ended (and the exit callback drops the dead entry). The store is not
    /// locked while tmux runs, so hooks and get_state are not blocked.
    pub fn stop_agent(&self, agent_id: &str, sink: &mut impl EventSink) -> anyhow::Result<()> {
        self.forget_revival(agent_id);
        if self.is_acp(agent_id) {
            self.acp_stop(agent_id);
            return self.set_status_direct(agent_id, Status::Stopped, "stop", sink);
        }
        let id = AgentId(agent_id.to_string());
        let session = self.session_of(agent_id)?;
        self.tmux.kill_session_if_exists(&session)?;
        let mut store = lock(&self.store);
        if let Some(a) = store.agent_mut(&id) {
            eventlog::log(format!(
                "transition {agent_id} {} → {} (stop)",
                status_name(a.status),
                status_name(Status::Stopped)
            ));
            a.status = Status::Stopped;
            a.status_changed_ms = now_ms();
            a.claude_active = false;
        }
        store.save()?;
        drop(store);
        sink.agent_status(agent_id, Status::Stopped, false);
        Ok(())
    }

    /// Detach the pane, kill the tmux session (a missing one is fine),
    /// delete the agent from the store, persist and emit `agent-removed`.
    /// If the kill fails the agent stays in the store. tmux runs without
    /// the store lock held.
    pub fn remove_agent(&self, agent_id: &str, sink: &mut impl EventSink) -> anyhow::Result<()> {
        self.forget_revival(agent_id);
        let id = AgentId(agent_id.to_string());
        let session = self.session_of(agent_id)?;
        let worktrees = self.acp_worktrees_for(&[agent_id.to_string()]);
        if self.is_acp(agent_id) {
            self.acp_forget(agent_id);
        } else {
            self.detach(agent_id);
            self.tmux.kill_session_if_exists(&session)?;
        }
        crate::tab_mcp::remove_config(&crate::tab_mcp::config_dir(&self.paths.data_dir), agent_id);
        let mut store = lock(&self.store);
        store.remove_agent(&id);
        let saved = store.save();
        drop(store);
        self.drop_rule_cards(agent_id);
        crate::acp_runtime::AcpRuntime::release_worktrees(worktrees);
        saved?;
        {
            let mut v = lock(&self.view);
            if v.focused_agent.as_deref() == Some(agent_id) {
                v.focused_agent = None;
            }
        }
        self.release_agent(agent_id);
        eventlog::log(format!("agent removed {agent_id} session {session}"));
        sink.agent_removed(agent_id);
        Ok(())
    }

    /// A closed tab's waiting rule cards go with it, however it was closed.
    fn drop_rule_cards(&self, agent_id: &str) {
        if let Some(about) = self.about_you.get() {
            about.drop_agent(agent_id);
        }
    }

    /// Remove a workspace and all its agents. Under one store lock, each
    /// agent's pane is detached and its tmux session killed (a failed kill is
    /// logged and does not block removal); then the workspace is deleted
    /// from the store (selection moves to the next one) and persisted. Files
    /// on disk are never touched. Events go out after the lock is released
    /// (Rust-side listeners such as the tray count lock the store):
    /// `agent-removed` per agent, `workspace-removed`, `workspaces-changed`.
    pub fn remove_workspace(
        &self,
        workspace_id: &str,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        let ws = WorkspaceId(workspace_id.to_string());
        let ids: Vec<String> = lock(&self.store)
            .workspace(&ws)
            .map(|w| w.agents.iter().map(|a| a.id.0.clone()).collect())
            .unwrap_or_default();
        let worktrees = self.acp_worktrees_for(&ids);
        let agents: Vec<(String, String, bool)> = {
            let mut store = lock(&self.store);
            if store.home_id().as_ref() == Some(&ws) {
                return Err(anyhow!("the Home workspace can't be removed"));
            }
            let agents: Vec<(String, String, bool)> = store
                .workspace(&ws)
                .ok_or_else(|| anyhow!("unknown workspace {workspace_id}"))?
                .agents
                .iter()
                .map(|a| (a.id.0.clone(), a.session.clone(), a.has_tmux()))
                .collect();
            for (id, session, has_tmux) in &agents {
                if !has_tmux {
                    // Forgotten below, once the store is unlocked (lock order).
                    eventlog::log(format!("agent removed {id} (acp)"));
                    continue;
                }
                self.detach(id);
                match self.tmux.kill_session_if_exists(session) {
                    Ok(_) => eventlog::log(format!("agent removed {id} session {session}")),
                    Err(e) => eventlog::log(format!(
                        "agent removed {id}; kill of session {session} failed: {e:#}"
                    )),
                }
            }
            store.remove_workspace(&ws);
            store.save()?;
            agents
        };
        for (id, _, has_tmux) in &agents {
            if !has_tmux {
                self.acp_forget(id);
            }
            self.drop_rule_cards(id);
        }
        crate::acp_runtime::AcpRuntime::release_worktrees(worktrees);
        let agents: Vec<String> = agents.into_iter().map(|(id, _, _)| id).collect();
        {
            let mut v = lock(&self.view);
            if v.focused_agent.as_ref().is_some_and(|f| agents.contains(f)) {
                v.focused_agent = None;
            }
        }
        eventlog::log(format!(
            "workspace removed {workspace_id} ({} agents)",
            agents.len()
        ));
        for id in &agents {
            self.release_agent(id);
            sink.agent_removed(id);
        }
        self.release_project(workspace_id);
        sink.workspace_removed(workspace_id);
        sink.workspaces_changed();
        Ok(())
    }

    /// Detach the pane, kill the session if it is still there, and start a
    /// new one in the workspace folder with the same env, running
    /// `command(kind, claude_session_id)`. Status becomes Idle; persisted and
    /// emitted. The store stays locked throughout so the session watch
    /// cannot see the gap between kill and start (tmux calls are bounded by
    /// the Tmux timeout). If the old session was killed but the new one
    /// fails to start, the agent is marked Stopped (and emitted) before the
    /// error is returned, rather than keeping a stale status until the next
    /// reconcile.
    pub fn restart_agent(
        &self,
        agent_id: &str,
        command: impl FnOnce(AgentKind, Option<&str>) -> Vec<String>,
        sink: &mut impl EventSink,
    ) -> anyhow::Result<()> {
        self.may_start()?;
        self.forget_revival(agent_id);
        self.release_agent(agent_id);
        if self.is_acp(agent_id) {
            // The adapter starts again on the tab's next prompt (lazy start).
            self.acp_stop(agent_id);
            return self.set_status_direct(agent_id, Status::Idle, "restart", sink);
        }
        self.detach(agent_id);
        self.term_control.restarted(agent_id);
        // Again at the end, whatever that is, with the store unlocked.
        let _again = Again(|| self.term_control.restarted(agent_id));
        let id = AgentId(agent_id.to_string());
        let mut store = lock(&self.store);
        self.may_start()?;
        let a = store
            .agent(&id)
            .ok_or_else(|| anyhow!("unknown agent {agent_id}"))?;
        let cwd = store
            .workspace(&a.workspace_id)
            .ok_or_else(|| anyhow!("unknown workspace {}", a.workspace_id))?
            .path
            .clone();
        // A saved project command reruns as saved: same folder, same env.
        // A tab on a server opens a new shell there, by its address as it is now.
        let server = a.server.as_ref().map(|s| s.id.clone());
        let on_server = server
            .as_deref()
            .map(|id| self.shell_on_server(id))
            .transpose()?;
        let (cwd, run_env, command) = match (on_server, &a.run) {
            (Some(ssh), _) => (cwd, vec![], ssh),
            (None, Some(r)) => (
                r.cwd.clone(),
                r.env.clone(),
                crate::term_ops::run_argv(&r.line),
            ),
            (None, None) => (cwd, vec![], command(a.kind, a.claude_session_id.as_deref())),
        };
        let spec = SessionSpec {
            name: a.session.clone(),
            cwd,
            env: [
                agent_env(&self.paths, &id),
                self.claude_env(a.kind),
                run_env,
            ]
            .concat(),
            command,
        };
        self.tmux.kill_session_if_exists(&spec.name)?;
        if let (Some(id), Some(servers)) = (&server, self.servers.get()) {
            servers.used(id);
        }
        let pane = self.tmux.new_session(&spec);
        if let Ok(p) = &pane {
            store.agent_mut(&id).expect("checked above").lead_pane =
                Some(p.clone()).filter(|p| !p.is_empty());
        }
        if let Err(e) = pane {
            let a = store.agent_mut(&id).expect("checked above");
            let was = a.status;
            if was != Status::Stopped {
                eventlog::log(format!(
                    "transition {agent_id} {} → {} (restart failed)",
                    status_name(was),
                    status_name(Status::Stopped)
                ));
                a.status = Status::Stopped;
                a.status_changed_ms = now_ms();
                a.claude_active = false;
                if let Err(se) = store.save() {
                    eventlog::log(format!("store save failed: {se:#}"));
                }
                drop(store);
                sink.agent_status(agent_id, Status::Stopped, false);
            }
            return Err(e).context("restarting agent tmux session");
        }
        let a = store.agent_mut(&id).expect("checked above");
        eventlog::log(format!(
            "transition {agent_id} {} → {} (restart) cmd {:?}",
            status_name(a.status),
            status_name(Status::Idle),
            spec.command
        ));
        a.status = Status::Idle;
        a.status_changed_ms = now_ms();
        a.claude_active = false;
        if let Some(r) = &mut a.run {
            r.started_ms = now_ms();
            r.ended = None;
            self.hide_dead_line(&spec.name);
        }
        if let Some(s) = &mut a.server {
            s.exit = None;
            self.hide_dead_line(&spec.name);
        }
        store.save()?;
        drop(store);
        sink.agent_status(agent_id, Status::Idle, false);
        Ok(())
    }

    /// Run the project command `name` (from `.hmux/commands.json`,
    /// `.zed/tasks.json` or `.vscode/tasks.json`) in a Terminal tab named after
    /// it, in its folder with its env. If a Shell tab of the project already runs that command,
    /// returns it unchanged: `(tab, false)`; otherwise `(new tab, true)`.
    pub fn run_project_command(
        &self,
        ws: &WorkspaceId,
        name: &str,
    ) -> anyhow::Result<(AgentId, bool)> {
        let root = {
            let store = lock(&self.store);
            let w = store
                .workspace(ws)
                .ok_or_else(|| anyhow!("unknown workspace {ws}"))?;
            if let Some(a) = w.agents.iter().find(|a| {
                a.kind == AgentKind::Shell && a.run.as_ref().is_some_and(|r| r.name == name)
            }) {
                return Ok((a.id.clone(), false));
            }
            w.path.clone()
        };
        let cmd = crate::project_commands::find(&root, name)
            .ok_or_else(|| anyhow!("no command {name}"))?;
        let cwd = match &cmd.cwd {
            Some(c) => crate::term_ops::project_cwd(&root, c).map_err(|(_, m)| anyhow!(m))?,
            None => root,
        };
        let id = self.spawn_agent_full(
            ws,
            Some(name),
            AgentKind::Shell,
            Some(crate::term_ops::run_argv(&cmd.line)),
            Some(cwd.clone()),
            None,
            cmd.env.clone(),
        )?;
        let mut store = lock(&self.store);
        if let Some(a) = store.agent_mut(&id) {
            a.run = Some(CommandRun {
                name: name.to_string(),
                line: cmd.line,
                cwd,
                env: cmd.env,
                started_ms: now_ms(),
                ended: None,
            });
            self.hide_dead_line(&a.session);
        }
        store.save()?;
        Ok((id, true))
    }

    /// The command of a shell on saved server `id`.
    fn shell_on_server(&self, id: &str) -> anyhow::Result<Vec<String>> {
        let servers = self
            .servers
            .get()
            .ok_or_else(|| anyhow!("servers are not available here"))?;
        servers.shell_command(id).map_err(|e| anyhow!(e))
    }

    /// Open a shell on saved server `server` in a new Terminal tab named after
    /// it: `web-1`, then `web-1 2`.
    pub fn open_server(&self, ws: &WorkspaceId, server: &str) -> anyhow::Result<AgentId> {
        let command = self.shell_on_server(server)?;
        let servers = self.servers.get().expect("just used");
        let base = servers
            .list()
            .get(server)
            .ok_or_else(|| anyhow!("this server is not saved any more"))?
            .name;
        let name = {
            let store = lock(&self.store);
            let w = store
                .workspace(ws)
                .ok_or_else(|| anyhow!("unknown workspace {ws}"))?;
            let taken = |n: &String| w.agents.iter().any(|a| a.name == *n);
            std::iter::once(base.clone())
                .chain((2..).map(|n| format!("{base} {n}")))
                .find(|n| !taken(n))
                .expect("endless")
        };
        self.may_start()?;
        servers.used(server);
        let id = self.spawn_agent_kind(ws, Some(&name), AgentKind::Shell, Some(command))?;
        let mut store = lock(&self.store);
        if let Some(a) = store.agent_mut(&id) {
            a.server = Some(ServerTab {
                id: server.to_string(),
                exit: None,
            });
            self.hide_dead_line(&a.session);
        }
        store.save()?;
        Ok(id)
    }

    /// The pane of a finished command says how it ended below the terminal, so
    /// tmux's own line is left out. Cosmetic: a failure is only logged.
    fn hide_dead_line(&self, session: &str) {
        if let Err(e) = self.tmux.hide_dead_line(session) {
            eventlog::log(format!("remain-on-exit-format for {session}: {e:#}"));
        }
    }

    /// Whether the tab's command has finished (or was stopped), so that running
    /// it again starts it rather than going to its tab. Then takes over the
    /// command as it now stands in the project's file, for the restart.
    pub fn refresh_ended_command(&self, id: &AgentId) -> anyhow::Result<bool> {
        let (name, root) = {
            let store = lock(&self.store);
            let Some(a) = store.agent(id).filter(|a| a.status == Status::Stopped) else {
                return Ok(false);
            };
            let (Some(r), Some(w)) = (&a.run, store.workspace(&a.workspace_id)) else {
                return Ok(false);
            };
            (r.name.clone(), w.path.clone())
        };
        let cmd = crate::project_commands::find(&root, &name)
            .ok_or_else(|| anyhow!("no command {name}"))?;
        let cwd = match &cmd.cwd {
            Some(c) => crate::term_ops::project_cwd(&root, c).map_err(|(_, m)| anyhow!(m))?,
            None => root,
        };
        let mut store = lock(&self.store);
        if let Some(r) = store.agent_mut(id).and_then(|a| a.run.as_mut()) {
            r.line = cmd.line;
            r.cwd = cwd;
            r.env = cmd.env;
        }
        Ok(true)
    }

    /// Record how each saved command that is no longer running ended. Called
    /// before its tab is marked Stopped; the store stays locked so a restart
    /// cannot swap the session in between.
    pub fn note_run_ends(&self, live: &[String]) -> Vec<EndedCommand> {
        let (ended, lost) = {
            let mut store = lock(&self.store);
            let open = server_exits(&store);
            let ended = note_run_ends(&mut store, &self.tmux, live);
            let lost = server_exits(&store).into_iter().zip(open);
            let lost = lost.filter(|((_, now), (_, was))| *now == Some(255) && was.is_none());
            let lost: Vec<String> = lost.map(|((id, _), _)| id).collect();
            (ended, lost)
        };
        // Before the tabs are told: their line goes by the connection's state.
        if let Some(servers) = self.servers.get() {
            lost.iter().for_each(|id| servers.lost(id));
        }
        ended
    }

    /// Open a Terminal tab named "Claude login" running `claude`, for a
    /// Claude tab whose adapter reports it isn't logged in. hmux never sees
    /// the login itself.
    pub fn open_claude_login(&self, ws: &WorkspaceId, claude: &Path) -> anyhow::Result<AgentId> {
        let command = claude_login_command(&default_shell(), claude);
        self.spawn_agent_full(
            ws,
            Some("Claude login"),
            AgentKind::Shell,
            Some(command),
            None,
            None,
            vec![],
        )
    }

    /// Open a Terminal tab named `name` running `<bin> login`, for a Codex
    /// or Grok tab that isn't logged in. hmux never sees the login.
    pub fn open_agent_login(
        &self,
        ws: &WorkspaceId,
        name: &str,
        bin: &Path,
    ) -> anyhow::Result<AgentId> {
        let command = agent_login_command(&default_shell(), bin);
        self.spawn_agent_full(
            ws,
            Some(name),
            AgentKind::Shell,
            Some(command),
            None,
            None,
            vec![],
        )
    }

    /// Add an agent to the store and start its tmux session running
    /// `command` (default: [`CoreState::default_agent_command`]). On tmux failure the
    /// agent is removed again.
    pub fn spawn_agent(
        &self,
        ws: &WorkspaceId,
        name: Option<&str>,
        command: Option<Vec<String>>,
    ) -> anyhow::Result<AgentId> {
        self.spawn_agent_kind(ws, name, AgentKind::Claude, command)
    }

    /// [`CoreState::spawn_agent`] for either kind. A Shell agent runs a login
    /// shell in the workspace folder and is named after it (`zsh`) unless
    /// `name` is given; `command` overrides either default.
    pub fn spawn_agent_kind(
        &self,
        ws: &WorkspaceId,
        name: Option<&str>,
        kind: AgentKind,
        command: Option<Vec<String>>,
    ) -> anyhow::Result<AgentId> {
        self.spawn_agent_full(ws, name, kind, command, None, None, vec![])
    }

    /// Add an ACP chat tab running `acp_agent` (`"claude"`, `"codex"`, `"grok"` or `"local"`).
    /// No tmux session: the adapter starts lazily (AcpRuntime).
    pub fn spawn_acp_agent(
        &self,
        ws: &WorkspaceId,
        name: Option<&str>,
        acp_agent: &str,
    ) -> anyhow::Result<AgentId> {
        self.spawn_acp_agent_on(ws, name, acp_agent, None)
    }

    /// [`AppState::spawn_acp_agent`], its Claude on the app's Mac when `run_on` says so.
    pub fn spawn_acp_agent_on(
        &self,
        ws: &WorkspaceId,
        name: Option<&str>,
        acp_agent: &str,
        run_on: Option<RunOn>,
    ) -> anyhow::Result<AgentId> {
        anyhow::ensure!(
            matches!(acp_agent, "claude" | "codex" | "grok" | "local"),
            "unknown ACP agent {acp_agent}"
        );
        // A Local tab starts on the defaults, and keeps them as its own.
        let local = (acp_agent == "local").then(|| self.settings());
        let mut store = lock(&self.store);
        self.may_start()?;
        let id = store.add_acp_agent(ws, name, acp_agent)?;
        if let Some(info) = store.agent_mut(&id).and_then(|a| a.acp.as_mut()) {
            info.run_on = run_on;
            if let Some(s) = local {
                info.model = s.local_model;
                info.mode = Some(s.local_mode);
            }
        }
        store.save()?;
        eventlog::log(format!("agent created {id} (acp {acp_agent})"));
        Ok(id)
    }

    /// [`AppState::spawn_agent_kind`] with an optional start directory
    /// (default: the workspace folder) and the agent that opens the tab for
    /// itself (`hmux term new`, `term_open`), by id and name: a terminal is
    /// linked to it.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_agent_full(
        &self,
        ws: &WorkspaceId,
        name: Option<&str>,
        kind: AgentKind,
        command: Option<Vec<String>>,
        cwd: Option<PathBuf>,
        opened_by: Option<(AgentId, String)>,
        extra_env: Vec<(String, String)>,
    ) -> anyhow::Result<AgentId> {
        if kind == AgentKind::Acp {
            return self.spawn_acp_agent(ws, name, "claude");
        }
        let shell_name = shell_display_name(&default_shell());
        let name = match (kind, name) {
            (AgentKind::Shell, None) => Some(shell_name.as_str()),
            (_, n) => n,
        };
        // A Claude agent on the default command starts on Settings' model
        // (or the user's own `--model`): that is its initial choice.
        let choice = match (kind, &command) {
            (AgentKind::Claude, None) => self.new_agent_choice(),
            _ => None,
        };
        let mut store = lock(&self.store);
        // Under the store lock: a stop of everything then finds the new agent.
        self.may_start()?;
        let ws_path = store
            .workspace(ws)
            .ok_or_else(|| anyhow!("unknown workspace {ws}"))?
            .path
            .clone();
        let cwd = cwd.unwrap_or(ws_path);
        let id = store.add_agent(ws, name, kind)?;
        store.agent_mut(&id).expect("just added").model_choice = choice;
        if let Some((by, by_name)) = opened_by {
            let a = store.agent_mut(&id).expect("just added");
            a.created_by = Some(by_name);
            a.link = (kind == AgentKind::Shell).then(|| TermLink::new(by, true));
        }
        let session = store.agent(&id).expect("just added").session.clone();
        // A Claude tab on the default command gets hmux's board tools.
        let command = command.unwrap_or_else(|| match kind {
            AgentKind::Claude => agent_command_with(
                &default_shell(),
                &self.with_board_mcp(&id, &self.launch_args(None)),
            ),
            AgentKind::Shell => shell_command(&default_shell()),
            AgentKind::Acp => Vec::new(), // returned above
        });
        let spec = SessionSpec {
            name: session.clone(),
            cwd,
            env: [
                agent_env(&self.paths, &id),
                self.claude_env(kind),
                extra_env,
            ]
            .concat(),
            command,
        };
        match self.tmux.new_session(&spec) {
            Ok(pane) => {
                store.agent_mut(&id).expect("just added").lead_pane =
                    Some(pane).filter(|p| !p.is_empty());
            }
            Err(e) => {
                store.remove_agent(&id);
                return Err(e).context("starting agent tmux session");
            }
        }
        store.save()?;
        eventlog::log(format!(
            "agent created {id} session {session} cmd {:?}",
            spec.command
        ));
        Ok(id)
    }
}

/// Runs its function when it goes.
struct Again<F: Fn()>(F);

impl<F: Fn()> Drop for Again<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}

/// Tab name for a shell agent: the shell's file name (`/bin/zsh` → `zsh`).
pub fn shell_display_name(shell: &str) -> String {
    std::path::Path::new(shell)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "shell".into())
}

/// A saved command whose end was just recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndedCommand {
    pub agent_id: String,
    pub end: RunEnd,
}

/// Each server tab's server and how its shell ended, in the store's order.
fn server_exits(store: &Store) -> Vec<(String, Option<i32>)> {
    let agents = store.workspaces.iter().flat_map(|w| &w.agents);
    let on = agents.filter_map(|a| a.server.as_ref());
    on.map(|s| (s.id.clone(), s.exit)).collect()
}

/// See [`AppState::note_run_ends`]. Not saved: the caller marks the tabs Stopped
/// and saves then.
pub fn note_run_ends(store: &mut Store, tmux: &Tmux, live: &[String]) -> Vec<EndedCommand> {
    let mut ended = vec![];
    for a in store.workspaces.iter_mut().flat_map(|w| &mut w.agents) {
        if a.status == Status::Stopped || live.contains(&a.session) {
            continue;
        }
        // A shell on a server ends without an alert: the owner typed `exit`, or
        // the line under it says that the connection was lost.
        if let Some(s) = a.server.as_mut().filter(|s| s.exit.is_none()) {
            match tmux.exit_status(&a.session) {
                Ok(end) => s.exit = end.map(|(code, _)| code),
                Err(e) => eventlog::log(format!("exit status of {}: {e:#}", a.id)),
            }
            continue;
        }
        let Some(r) = a.run.as_mut().filter(|r| r.ended.is_none()) else {
            continue;
        };
        match tmux.exit_status(&a.session) {
            Ok(Some((code, at))) => {
                let end = RunEnd {
                    code,
                    took_ms: (at * 1000).saturating_sub(r.started_ms),
                };
                r.ended = Some(end);
                ended.push(EndedCommand {
                    agent_id: a.id.0.clone(),
                    end,
                });
                eventlog::log(format!("command {} in {} ended: {code}", r.name, a.id));
            }
            Ok(None) => {}
            Err(e) => eventlog::log(format!("exit status of {}: {e:#}", a.id)),
        }
    }
    ended
}

/// `$SHELL`, else `/bin/zsh`. Tests always get `/bin/sh`: the developer's
/// own shell setup (oh-my-zsh update prompts, themes) must not reach tests
/// that type into a real shell.
pub fn default_shell() -> String {
    if cfg!(test) {
        return "/bin/sh".to_string();
    }
    std::env::var("SHELL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/zsh".to_string())
}

/// `login` with `bin_dir` (where `hmux` lives) in front, once.
pub fn session_path(login: &str, bin_dir: Option<&Path>) -> String {
    let Some(dir) = bin_dir.map(|d| d.to_string_lossy().into_owned()) else {
        return login.to_string();
    };
    if login.split(':').next() == Some(dir.as_str()) {
        return login.to_string();
    }
    if login.is_empty() {
        dir
    } else {
        format!("{dir}:{login}")
    }
}

/// `path` with the home folders [`find_claude`] also looks in at the end, so
/// a tab's `exec claude` finds a Claude whose installer left `PATH` alone.
///
/// [`find_claude`]: crate::acp_runtime::launch::find_claude
fn with_claude_dirs(path: &str, home: Option<&Path>) -> String {
    let mut dirs: Vec<PathBuf> = std::env::split_paths(path)
        .filter(|d| !d.as_os_str().is_empty())
        .collect();
    for dir in [".local/bin", ".claude/local"] {
        let Some(dir) = home.map(|h| h.join(dir)) else {
            break;
        };
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    std::env::join_paths(dirs)
        .map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned())
}

/// Env injected into every agent session.
pub fn agent_env(paths: &Paths, id: &AgentId) -> Vec<(String, String)> {
    vec![
        ("HMUX_AGENT_ID".into(), id.0.clone()),
        (crate::machine::SIM_ENV.into(), id.0.clone()),
        (
            "HMUX_SOCKET".into(),
            paths.socket.to_string_lossy().into_owned(),
        ),
        (
            "HMUX_SPOOL".into(),
            paths.spool.to_string_lossy().into_owned(),
        ),
        // The hook's relaunch target, so a dev agent never relaunches prod.
        ("HMUX_APP_ID".into(), crate::FLAVOR.app_id().into()),
        (
            "PATH".into(),
            session_path(
                &with_claude_dirs(&login_path(), dirs::home_dir().as_deref()),
                Some(&crate::cli_link::bin_dir(&paths.data_dir)),
            ),
        ),
    ]
}

/// Claude Code user settings: `HMUX_CLAUDE_SETTINGS` if set and non-empty,
/// else `~/.claude/settings.json`.
pub fn settings_path() -> Option<PathBuf> {
    settings_path_from(std::env::var_os("HMUX_CLAUDE_SETTINGS"), dirs::home_dir())
}

pub fn settings_path_from(over: Option<OsString>, home: Option<PathBuf>) -> Option<PathBuf> {
    match over.filter(|v| !v.is_empty()) {
        Some(p) => Some(PathBuf::from(p)),
        None => home.map(|h| h.join(".claude").join("settings.json")),
    }
}

static OWN_EXE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Look for the sidecars beside `exe`: a local server started through a link
/// has them beside the real file. Unset (the app, remote daemons), they are
/// beside the path this process was started by. Later calls are ignored.
pub fn set_own_exe(exe: PathBuf) {
    let _ = OWN_EXE.set(exe);
}

/// The executable the sidecars are beside.
pub fn own_exe() -> std::io::Result<PathBuf> {
    OWN_EXE
        .get()
        .cloned()
        .map_or_else(std::env::current_exe, Ok)
}

/// The bundled hook sidecar next to the running executable.
pub fn sidecar_path() -> Option<PathBuf> {
    let exe = own_exe().ok()?;
    Some(exe.parent()?.join("hmux-hook"))
}

/// `s` as one single-quoted shell word.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// A Terminal tab that runs the user's Claude Code (so they can `/login`),
/// then stays open as a login shell.
pub fn claude_login_command(shell: &str, claude: &Path) -> Vec<String> {
    let line = format!(
        "{}; exec {} -l",
        sh_quote(&claude.to_string_lossy()),
        sh_quote(shell)
    );
    vec![shell.into(), "-l".into(), "-c".into(), line]
}

/// A Terminal tab that runs `<bin> login`, then stays open as a login
/// shell.
pub fn agent_login_command(shell: &str, bin: &Path) -> Vec<String> {
    let line = format!(
        "{} login; exec {} -l",
        sh_quote(&bin.to_string_lossy()),
        sh_quote(shell)
    );
    vec![shell.into(), "-l".into(), "-c".into(), line]
}

/// Command for the autotest agent: `HMUX_AUTOTEST_AGENT_CMD` run through
/// the login shell, else the default (real claude).
pub fn autotest_command(cmd: Option<String>) -> Vec<String> {
    match cmd.filter(|c| !c.trim().is_empty()) {
        Some(c) => vec![default_shell(), "-l".into(), "-c".into(), c],
        None => agent_command(&default_shell()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn overlay_open_means_no_pane_is_focused() {
        let mut v = super::ViewState {
            focused_agent: Some("a1".into()),
            ..Default::default()
        };
        assert!(v.pane_focused("a1"));
        assert!(!v.pane_focused("a2"));
        v.overlay_open = true;
        assert!(
            !v.pane_focused("a1"),
            "a pane under the board or settings is not focused"
        );
        assert!(!v.pane_focused("a2"));
    }

    #[test]
    fn session_path_prepends_bin_dir() {
        assert_eq!(
            session_path("/usr/bin:/bin", Some(Path::new("/d/bin"))),
            "/d/bin:/usr/bin:/bin"
        );
        assert_eq!(session_path("", Some(Path::new("/d/bin"))), "/d/bin");
    }

    #[test]
    fn agent_login_command_runs_login_then_a_shell() {
        let c = agent_login_command(
            "/bin/zsh",
            std::path::Path::new("/Users/x/.local/bin/codex"),
        );
        assert_eq!(c[..3], ["/bin/zsh", "-l", "-c"]);
        assert_eq!(
            c[3],
            "'/Users/x/.local/bin/codex' login; exec '/bin/zsh' -l"
        );
    }

    #[test]
    fn claude_login_command_runs_claude_then_a_shell() {
        let c = claude_login_command("/bin/zsh", std::path::Path::new("/Users/x/my apps/claude"));
        assert_eq!(c[..3], ["/bin/zsh", "-l", "-c"]);
        assert_eq!(c[3], "'/Users/x/my apps/claude'; exec '/bin/zsh' -l");
        let q = claude_login_command("/bin/sh", std::path::Path::new("/a/it's/claude"));
        assert_eq!(q[3], "'/a/it'\\''s/claude'; exec '/bin/sh' -l");
    }

    /// Claude's installer puts it in `~/.local/bin` and leaves `PATH` alone:
    /// `exec claude` must find what Settings › Agents calls Ready.
    #[test]
    fn session_path_reaches_a_claude_that_is_only_in_the_home_folder() {
        let home = Some(Path::new("/Users/x"));
        assert_eq!(
            with_claude_dirs("/usr/bin:/bin", home),
            "/usr/bin:/bin:/Users/x/.local/bin:/Users/x/.claude/local"
        );
        assert_eq!(
            with_claude_dirs("/Users/x/.local/bin:/bin", home),
            "/Users/x/.local/bin:/bin:/Users/x/.claude/local"
        );
        assert_eq!(with_claude_dirs("/bin", None), "/bin");
    }

    /// The same folders, in the environment a tab really gets.
    #[test]
    fn a_tabs_path_has_the_folders_find_claude_looks_in() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::at(d.path());
        let env = agent_env(&paths, &AgentId("a1".into()));
        let path = &env.iter().find(|(k, _)| k == "PATH").unwrap().1;
        let local = dirs::home_dir().unwrap().join(".local/bin");
        assert!(std::env::split_paths(path).any(|p| p == local), "{path}");
    }

    #[test]
    fn session_path_no_duplicate() {
        assert_eq!(
            session_path("/d/bin:/usr/bin", Some(Path::new("/d/bin"))),
            "/d/bin:/usr/bin"
        );
    }

    #[test]
    fn session_path_without_bin_dir_is_login_path() {
        assert_eq!(session_path("/usr/bin", None), "/usr/bin");
    }

    use super::*;

    #[test]
    fn settings_path_override() {
        let home = Some(PathBuf::from("/Users/x"));
        assert_eq!(
            settings_path_from(Some("/tmp/s.json".into()), home.clone()),
            Some(PathBuf::from("/tmp/s.json"))
        );
        assert_eq!(
            settings_path_from(Some("".into()), home.clone()),
            Some(PathBuf::from("/Users/x/.claude/settings.json"))
        );
        assert_eq!(
            settings_path_from(None, home),
            Some(PathBuf::from("/Users/x/.claude/settings.json"))
        );
    }

    #[test]
    fn autotest_command_override() {
        let c = autotest_command(Some("/x/fake-claude.sh /y/hmux-hook".into()));
        assert_eq!(c[1..], ["-l", "-c", "/x/fake-claude.sh /y/hmux-hook"]);
        let d = autotest_command(None);
        assert_eq!(d.last().unwrap(), "exec claude");
    }

    mod reconcile {
        const DARK: &str = "--settings '{\"theme\":\"dark\"}'";
        const LIGHT: &str = "--settings '{\"theme\":\"light\"}'";
        use super::*;
        use crate::notify::{Banner, Notifier};

        struct NoNotify;
        impl Notifier for NoNotify {
            fn request_permission(&self) {}
            fn notify(&self, _b: Banner) {}
        }

        #[derive(Default)]
        struct RecSink(Vec<(String, Status)>);
        impl EventSink for RecSink {
            fn agent_status(&mut self, agent_id: &str, status: Status, _claude_active: bool) {
                self.0.push((agent_id.to_string(), status));
            }
        }

        fn core(dir: &tempfile::TempDir) -> (CoreState, AgentId, AgentId) {
            let paths = Paths::at(dir.path());
            let mut store = Store::load(&paths.store).unwrap();
            let ws = store.add_workspace("p", dir.path()).unwrap().0;
            let a = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
            let b = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
            store.agent_mut(&a).unwrap().status = Status::NeedsYou;
            store.agent_mut(&b).unwrap().status = Status::Running;
            (CoreState::new(store, paths, Box::new(NoNotify)), a, b)
        }

        #[test]
        fn set_status_direct_keeps_the_timer_when_the_status_is_unchanged() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, b) = core(&dir);
            lock(&core.store).agent_mut(&b).unwrap().status_changed_ms = 42;
            let mut sink = RecSink::default();
            // A tab reconnecting after an hmux restart sets the status it already has.
            core.set_status_direct(&b.0, Status::Running, "reconnected", &mut sink)
                .unwrap();
            assert_eq!(lock(&core.store).agent(&b).unwrap().status_changed_ms, 42);
            core.set_status_direct(&b.0, Status::Idle, "done", &mut sink)
                .unwrap();
            assert!(lock(&core.store).agent(&b).unwrap().status_changed_ms > 42);
        }

        #[test]
        fn reconcile_live_leaves_acp_agents_alone() {
            let dir = tempfile::tempdir().unwrap();
            let paths = Paths::at(dir.path());
            let mut store = Store::load(&paths.store).unwrap();
            let ws = store.add_workspace("p", dir.path()).unwrap().0;
            let a = store.add_acp_agent(&ws, None, "claude").unwrap();
            let core = CoreState::new(store, paths, Box::new(NoNotify));
            let mut sink = RecSink::default();
            core.reconcile_live(&[], now_ms() + 1000, &mut sink);
            assert!(sink.0.is_empty(), "{:?}", sink.0);
            assert_eq!(lock(&core.store).agent(&a).unwrap().status, Status::Idle);
        }

        #[test]
        fn update_settings_trims_saves_and_applies() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            let s = core
                .update_settings(Settings {
                    claude_args: "  --verbose  ".into(),
                    sound: false,
                    ..Settings::default()
                })
                .unwrap();
            assert_eq!(s.claude_args, "--verbose");
            assert_eq!(core.settings(), s);
            assert_eq!(Settings::load(&core.paths.settings), s);
            assert_eq!(
                core.default_agent_command().last().unwrap(),
                "exec claude --verbose --settings '{\"theme\":\"dark\"}'"
            );
        }

        fn agents_of(s: &Settings) -> Vec<&str> {
            s.agents.iter().flatten().map(String::as_str).collect()
        }

        #[test]
        fn saving_settings_keeps_the_added_agents() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            core.set_agent_added("codex", true).unwrap();
            let s = core.update_settings(Settings::default()).unwrap();
            assert_eq!(agents_of(&s), ["codex"], "a stale copy changes nothing");
            assert_eq!(agents_of(&Settings::load(&core.paths.settings)), ["codex"]);
        }

        #[test]
        fn adding_and_removing_agents() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            core.set_agent_added("grok", true).unwrap();
            core.set_agent_added("claude", true).unwrap();
            let s = core.set_agent_added("claude", true).unwrap();
            assert_eq!(agents_of(&s), ["claude", "grok"]);
            core.set_agent_added("claude", false).unwrap();
            let s = core.set_agent_added("grok", false).unwrap();
            assert_eq!(s.agents, Some(vec![]), "none added is a choice");
            assert_eq!(Settings::load(&core.paths.settings).agents, Some(vec![]));
            assert!(core.set_agent_added("cursor", true).is_err());
        }

        #[test]
        fn agents_are_filled_once() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            let s = core.fill_agents(&["codex"]).unwrap().unwrap();
            assert_eq!(agents_of(&s), ["codex"]);
            assert_eq!(agents_of(&Settings::load(&core.paths.settings)), ["codex"]);
            assert_eq!(core.fill_agents(&["claude"]).unwrap(), None);
            assert_eq!(agents_of(&core.settings()), ["codex"]);
        }

        #[test]
        fn statusline_toggle_calls_hook_only_on_change() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            let mut calls = vec![];
            let on = Settings {
                hmux_statusline: true,
                ..Settings::default()
            };
            core.update_settings_with(on.clone(), |e| {
                calls.push(e);
                Ok(())
            })
            .unwrap();
            assert!(core.settings().hmux_statusline);
            assert!(Settings::load(&core.paths.settings).hmux_statusline);
            // Other changes don't touch the statusline.
            core.update_settings_with(Settings { sound: false, ..on }, |e| {
                calls.push(e);
                Ok(())
            })
            .unwrap();
            core.update_settings_with(Settings::default(), |e| {
                calls.push(e);
                Ok(())
            })
            .unwrap();
            assert_eq!(calls, vec![true, false]);
            assert!(!core.settings().hmux_statusline);
        }

        #[test]
        fn statusline_failure_saves_nothing() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            let on = Settings {
                hmux_statusline: true,
                sound: false,
                ..Settings::default()
            };
            let err = core
                .update_settings_with(on, |_| Err(anyhow::anyhow!("Dev build: nope")))
                .unwrap_err();
            assert!(format!("{err}").contains("Dev build"));
            assert!(!core.paths.settings.exists());
            assert_eq!(core.settings(), Settings::default());
        }

        #[test]
        fn invalid_settings_are_rejected_unsaved() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            for bad in [
                Settings {
                    font_size: 9,
                    ..Settings::default()
                },
                Settings {
                    font_size: 21,
                    ..Settings::default()
                },
                Settings {
                    claude_args: "a\nb".into(),
                    ..Settings::default()
                },
                Settings {
                    claude_args: "x".repeat(501),
                    ..Settings::default()
                },
                Settings {
                    theme: "bogus".into(),
                    ..Settings::default()
                },
            ] {
                assert!(core.update_settings(bad).is_err());
            }
            assert!(!core.paths.settings.exists());
            assert_eq!(core.settings(), Settings::default());
        }

        #[test]
        fn terminal_claude_launch_gets_board_mcp_config_first() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, _) = core(&dir);
            // No sidecar known: the user's flags only.
            assert_eq!(core.with_board_mcp(&a, "--model opus"), "--model opus");
            *lock(&core.board_hook) = Some(PathBuf::from("/app/hmux-hook"));
            lock(&core.settings).agent_terminals = false;
            let args = core.with_board_mcp(&a, "--model opus");
            let file =
                crate::tab_mcp::config_dir(&core.paths.data_dir).join(format!("{}.json", a.0));
            assert_eq!(
                args,
                format!("--mcp-config '{}' --model opus", file.display())
            );
            let v: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            let env = &v["mcpServers"]["hmux"]["env"];
            assert_eq!(v["mcpServers"]["hmux"]["command"], "/app/hmux-hook");
            assert_eq!(env["HMUX_AGENT_ID"], a.0.as_str());
            assert_eq!(
                env["HMUX_SOCKET"],
                core.paths.socket.to_string_lossy().as_ref()
            );
            let token = env["HMUX_MCP_TOKEN"].as_str().unwrap().to_string();
            assert!(crate::tab_mcp::token_ok(
                &crate::tab_mcp::config_dir(&core.paths.data_dir),
                &a.0,
                &token
            ));
            // The flag sits in the shell line as one word, path spaces and all.
            assert_eq!(
                agent_command_with("/bin/zsh", &args).last().unwrap(),
                &format!("exec claude --mcp-config '{}' --model opus", file.display())
            );
        }

        #[test]
        fn terminal_claude_launch_allows_suggest_rule_when_learning() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, _) = core(&dir);
            *lock(&core.board_hook) = Some(PathBuf::from("/app/hmux-hook"));
            lock(&core.settings).agent_terminals = false;
            let file =
                crate::tab_mcp::config_dir(&core.paths.data_dir).join(format!("{}.json", a.0));
            let plain = format!("--mcp-config '{}' --model opus", file.display());
            let features = || {
                let v: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
                v["mcpServers"]["hmux"]["env"]["HMUX_MCP_FEATURES"]
                    .as_str()
                    .unwrap()
                    .to_string()
            };
            let about = crate::about_you::AboutYou::new(dir.path(), None, Box::new(|_| {}));
            assert!(core.about_you.set(about).is_ok());
            assert_eq!(
                core.with_board_mcp(&a, "--model opus"),
                format!(
                    "--mcp-config '{}' --allowedTools=mcp__hmux__suggest_rule --model opus",
                    file.display()
                )
            );
            assert_eq!(features(), "board,rules");
            core.about_you.get().unwrap().set_enabled(false).unwrap();
            assert_eq!(core.with_board_mcp(&a, "--model opus"), plain);
            assert_eq!(features(), "board");
        }

        #[test]
        fn terminal_claude_launch_allows_sim_open() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, _) = core(&dir);
            *lock(&core.board_hook) = Some(PathBuf::from("/app/hmux-hook"));
            lock(&core.settings).agent_terminals = false;
            assert!(core.sim_probe.set(Box::new(|| true)).is_ok());
            let file =
                crate::tab_mcp::config_dir(&core.paths.data_dir).join(format!("{}.json", a.0));
            let launch = |allowed: &str, features: &str| {
                assert_eq!(
                    core.with_board_mcp(&a, "--model opus"),
                    format!(
                        "--mcp-config '{}' --allowedTools={allowed} --model opus",
                        file.display()
                    )
                );
                let v: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
                assert_eq!(
                    v["mcpServers"]["hmux"]["env"]["HMUX_MCP_FEATURES"],
                    features
                );
            };
            let sims =
                "mcp__hmux__sim_open,mcp__hmux__sim_close,mcp__hmux__sim_look,mcp__hmux__sim_tap,\
                        mcp__hmux__sim_swipe,mcp__hmux__sim_type,mcp__hmux__sim_press,\
                        mcp__hmux__sim_steps";
            launch(sims, "board,sims");
            let about = crate::about_you::AboutYou::new(dir.path(), None, Box::new(|_| {}));
            assert!(core.about_you.set(about).is_ok());
            launch(
                &format!("mcp__hmux__suggest_rule,{sims}"),
                "board,rules,sims",
            );
        }

        #[test]
        fn terminal_claude_is_told_to_queue_unless_switched_off() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, _) = core(&dir);
            *lock(&core.board_hook) = Some(PathBuf::from("/app/hmux-hook"));
            let file =
                crate::tab_mcp::config_dir(&core.paths.data_dir).join(format!("{}.json", a.0));
            let queue = |core: &CoreState| {
                core.with_board_mcp(&a, "");
                let v: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
                v["mcpServers"]["hmux"]["env"]["HMUX_MCP_QUEUE"].clone()
            };
            assert_eq!(queue(&core), "1");
            let core = core.with_settings(Settings {
                queue_full_runs: false,
                ..Settings::default()
            });
            assert!(queue(&core).is_null());
        }

        #[test]
        fn terminal_claude_launch_allows_the_terminal_tools() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, _) = core(&dir);
            *lock(&core.board_hook) = Some(PathBuf::from("/app/hmux-hook"));
            let args = core.with_board_mcp(&a, "--model opus");
            let allowed = " --allowedTools=mcp__hmux__term_open,mcp__hmux__term_look,\
                           mcp__hmux__term_type,mcp__hmux__term_press,mcp__hmux__term_wait --model opus";
            assert!(args.ends_with(allowed), "{args}");
            let file =
                crate::tab_mcp::config_dir(&core.paths.data_dir).join(format!("{}.json", a.0));
            let v: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            let features = &v["mcpServers"]["hmux"]["env"]["HMUX_MCP_FEATURES"];
            assert_eq!(features, "board,terms");
        }

        #[test]
        fn agent_teams_adds_teammate_mode_and_env_only_when_enabled() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            assert_eq!(core.launch_args(None), DARK);
            assert!(core.claude_env(AgentKind::Claude).is_empty());
            let core = core.with_settings(Settings {
                agent_teams: true,
                claude_args: "--verbose".into(),
                ..Settings::default()
            });
            assert_eq!(
                core.launch_args(None),
                format!("--verbose --teammate-mode tmux {DARK}")
            );
            assert_eq!(
                core.restart_args("gone"),
                format!("--verbose --teammate-mode tmux {DARK}")
            );
            assert_eq!(
                core.claude_env(AgentKind::Claude),
                vec![(
                    "CLAUDE_CODE_EXPERIMENTAL_AGENT_TEAMS".to_string(),
                    "1".to_string()
                )]
            );
            assert!(
                core.claude_env(AgentKind::Shell).is_empty(),
                "Terminal tabs are not Claude launches"
            );
            core.update_settings(Settings {
                agent_teams: false,
                context_window: Some(400_000),
                ..core.settings()
            })
            .unwrap();
            assert_eq!(
                core.claude_env(AgentKind::Claude),
                vec![
                    ("CLAUDE_CODE_AUTO_COMPACT_WINDOW".into(), "400000".into()),
                    ("CLAUDE_AUTOCOMPACT_PCT_OVERRIDE".into(), "90".into()),
                ]
            );
            assert!(core.claude_env(AgentKind::Shell).is_empty());
        }

        #[test]
        fn default_agent_command_without_args_is_plain_claude() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            assert_eq!(
                core.default_agent_command(),
                agent_command_with(&default_shell(), DARK)
            );
            let core = core.with_settings(Settings {
                claude_args: "--model opus".into(),
                ..Settings::default()
            });
            assert_eq!(
                core.default_agent_command().last().unwrap(),
                "exec claude --model opus --settings '{\"theme\":\"dark\"}'"
            );
        }

        #[test]
        fn default_model_flag_and_claude_args_precedence() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            let core = core.with_settings(Settings {
                claude_args: "--verbose".into(),
                default_model: Some("sonnet".into()),
                ..Settings::default()
            });
            assert_eq!(
                core.default_agent_command().last().unwrap(),
                "exec claude --verbose --model sonnet --settings '{\"theme\":\"dark\"}'"
            );
            let core = core.with_settings(Settings {
                claude_args: "--model=haiku".into(),
                default_model: Some("sonnet".into()),
                ..Settings::default()
            });
            assert_eq!(
                core.default_agent_command().last().unwrap(),
                "exec claude --model=haiku --settings '{\"theme\":\"dark\"}'"
            );
        }

        #[test]
        fn restart_args_follow_the_choice_not_the_reported_model() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, b) = core(&dir);
            let core = core.with_settings(Settings {
                default_model: Some("opus".into()),
                ..Settings::default()
            });
            // On Default: the reported model is not pinned; Settings' default applies.
            lock(&core.store).set_agent_model(&a, Some("claude-haiku-4-5"), Some("Haiku 4.5"));
            assert_eq!(core.restart_args(&a.0), format!("--model opus {DARK}"));
            assert_eq!(
                core.restart_args(&b.0),
                format!("--model opus {DARK}"),
                "no choice: default"
            );
            assert_eq!(core.restart_args("gone"), format!("--model opus {DARK}"));
            let core = core.with_settings(Settings::default());
            assert_eq!(core.restart_args(&b.0), DARK);
            lock(&core.store)
                .set_model_choice(&b, Some("claude-sonnet-5"))
                .unwrap();
            assert_eq!(
                core.restart_args(&b.0),
                format!("--model claude-sonnet-5 {DARK}"),
                "explicit choice wins"
            );
            lock(&core.store).set_agent_model(&a, Some("claude-opus-5-5"), Some("Opus 5.5"));
            assert_eq!(
                core.restart_args(&a.0),
                DARK,
                "Default + no Settings default: no --model at all"
            );
        }

        #[test]
        fn restart_args_adds_last_effort() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, b) = core(&dir);
            lock(&core.store).set_agent_effort(&a, "high");
            assert_eq!(core.restart_args(&a.0), format!("{DARK} --effort high"));
            assert_eq!(core.restart_args(&b.0), DARK, "no reported effort: no flag");
            let core = core.with_settings(Settings {
                default_model: Some("opus".into()),
                ..Settings::default()
            });
            assert_eq!(
                core.restart_args(&a.0),
                format!("--model opus {DARK} --effort high")
            );
        }

        #[test]
        fn restart_args_user_effort_flag_wins() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, _) = core(&dir);
            let core = core.with_settings(Settings {
                claude_args: "--effort=low".into(),
                ..Settings::default()
            });
            lock(&core.store).set_agent_effort(&a, "high");
            assert_eq!(core.restart_args(&a.0), format!("--effort=low {DARK}"));
        }

        #[test]
        fn claude_code_theme_follows_the_resolved_hmux_theme() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            let with = |theme: &str| Settings {
                theme: theme.into(),
                ..Settings::default()
            };
            let core = core.with_settings(with("light"));
            assert_eq!(core.launch_args(None), LIGHT);
            let core = core.with_settings(with("nord"));
            assert_eq!(core.launch_args(None), DARK, "Nord is dark");
            let core = core.with_settings(with("system"));
            core.set_system_dark(false);
            assert_eq!(core.launch_args(None), LIGHT, "system follows the OS");
            core.set_system_dark(true);
            assert_eq!(core.launch_args(None), DARK);
            let core = core.with_settings(with("latte"));
            assert_eq!(core.launch_args(None), LIGHT, "Latte is light");
            let core = core.with_settings(with("gruvbox"));
            assert_eq!(core.launch_args(None), DARK, "Gruvbox is dark");
            let core = core.with_settings(Settings {
                theme: "system".into(),
                theme_dark: "mocha".into(),
                theme_light: "latte".into(),
                ..Settings::default()
            });
            core.set_system_dark(false);
            assert_eq!(core.launch_args(None), LIGHT, "system uses the light pair");
            let core = core.with_settings(Settings {
                theme: "light".into(),
                claude_args: "--settings mine.json".into(),
                ..Settings::default()
            });
            assert_eq!(
                core.launch_args(None),
                "--settings mine.json",
                "the user's own --settings wins"
            );
        }

        #[test]
        fn new_agent_choice_follows_settings() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _, _) = core(&dir);
            assert_eq!(core.new_agent_choice(), None, "no default model: Default");
            let core = core.with_settings(Settings {
                default_model: Some("claude-opus-5-5".into()),
                ..Settings::default()
            });
            assert_eq!(core.new_agent_choice().as_deref(), Some("claude-opus-5-5"));
            let core = core.with_settings(Settings {
                claude_args: "--model haiku".into(),
                default_model: Some("claude-opus-5-5".into()),
                ..Settings::default()
            });
            assert_eq!(
                core.new_agent_choice().as_deref(),
                Some("haiku"),
                "the user's flag wins"
            );
        }

        #[test]
        fn dead_session_marked_stopped_saved_and_emitted() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, b) = core(&dir);
            lock(&core.store).agent_mut(&a).unwrap().claude_active = true;
            let live = vec![lock(&core.store).agent(&b).unwrap().session.clone()];
            let mut sink = RecSink::default();
            core.reconcile_live(&live, now_ms() + 1, &mut sink);
            assert_eq!(sink.0, vec![(a.0.clone(), Status::Stopped)]);
            let reloaded = Store::load(&core.paths.store).unwrap();
            assert_eq!(reloaded.agent(&a).unwrap().status, Status::Stopped);
            assert!(!reloaded.agent(&a).unwrap().claude_active);
            assert_eq!(reloaded.agent(&b).unwrap().status, Status::Running);
            // Idempotent: nothing more to emit.
            let mut sink2 = RecSink::default();
            core.reconcile_live(&live, now_ms() + 1, &mut sink2);
            assert!(sink2.0.is_empty());
        }

        #[test]
        fn stopped_agent_whose_session_is_live_goes_idle() {
            let dir = tempfile::tempdir().unwrap();
            let (core, a, _b) = core(&dir);
            lock(&core.store).agent_mut(&a).unwrap().status = Status::Stopped;
            let live = vec![lock(&core.store).agent(&a).unwrap().session.clone()];
            let mut sink = RecSink::default();
            core.reconcile_live(&live, now_ms() + 1, &mut sink);
            assert!(sink.0.contains(&(a.0.clone(), Status::Idle)));
            assert_eq!(
                Store::load(&core.paths.store)
                    .unwrap()
                    .agent(&a)
                    .unwrap()
                    .status,
                Status::Idle
            );
        }

        #[test]
        fn agents_changed_after_snapshot_are_left_alone() {
            let dir = tempfile::tempdir().unwrap();
            let (core, _a, _b) = core(&dir);
            let mut sink = RecSink::default();
            // Snapshot taken before the agents were created/changed.
            core.reconcile_live(&[], 0, &mut sink);
            assert!(sink.0.is_empty());
        }
    }

    mod actions {
        use super::*;
        use crate::notify::{Banner, Notifier};
        use std::sync::atomic::AtomicUsize;

        struct NoNotify;
        impl Notifier for NoNotify {
            fn request_permission(&self) {}
            fn notify(&self, _b: Banner) {}
        }

        #[derive(Debug, PartialEq)]
        enum Ev {
            Status(String, Status),
            Removed(String),
            Renamed(String, String),
            WorkspaceRemoved(String),
            WorkspacesChanged,
        }

        #[derive(Default)]
        struct RecSink(Vec<Ev>);
        impl EventSink for RecSink {
            fn agent_status(&mut self, agent_id: &str, status: Status, _claude_active: bool) {
                self.0.push(Ev::Status(agent_id.into(), status));
            }
            fn agent_removed(&mut self, agent_id: &str) {
                self.0.push(Ev::Removed(agent_id.into()));
            }
            fn agent_renamed(&mut self, agent_id: &str, name: &str) {
                self.0.push(Ev::Renamed(agent_id.into(), name.into()));
            }
            fn workspace_removed(&mut self, id: &str) {
                self.0.push(Ev::WorkspaceRemoved(id.into()));
            }
            fn workspaces_changed(&mut self) {
                self.0.push(Ev::WorkspacesChanged);
            }
        }

        /// AppState on a private tmux socket (never the default server or
        /// `hmux`); the server is killed on drop.
        struct Fx {
            state: AppState,
            ws: WorkspaceId,
            _dir: tempfile::TempDir,
        }
        impl Drop for Fx {
            fn drop(&mut self) {
                let _ = self.state.tmux.kill_server();
            }
        }

        #[test]
        fn spawn_shell_agent_is_shell_kind_named_after_shell() {
            let f = fx();
            let id = f
                .state
                .spawn_agent_kind(&f.ws, None, AgentKind::Shell, Some(sleep_cmd(None)))
                .unwrap();
            let store = lock(&f.state.store);
            let a = store.agent(&id).unwrap();
            assert_eq!(a.kind, AgentKind::Shell);
            assert_eq!(a.name, shell_display_name(&default_shell()));
        }

        #[test]
        fn shell_display_name_is_file_name() {
            assert_eq!(shell_display_name("/bin/zsh"), "zsh");
            assert_eq!(shell_display_name("/opt/homebrew/bin/fish"), "fish");
            assert_eq!(shell_display_name(""), "shell");
        }

        fn sleep_cmd(_resume: Option<&str>) -> Vec<String> {
            vec!["sleep".into(), "30".into()]
        }

        fn fx() -> Fx {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = tempfile::tempdir().unwrap();
            let paths = Paths::at(dir.path());
            paths.ensure().unwrap();
            hmux_core::tmux::sweep_dead_test_servers();
            let socket = format!(
                "hmux-test-actions-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::SeqCst)
            );
            let tmux = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
            let mut store = Store::load(&paths.store).unwrap();
            let ws = store.add_workspace("p", dir.path()).unwrap().0;
            let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
            Fx {
                state: AppState::new(core, tmux),
                ws,
                _dir: dir,
            }
        }

        fn spawn(f: &Fx) -> (AgentId, String) {
            let id = f
                .state
                .spawn_agent(&f.ws, None, Some(sleep_cmd(None)))
                .unwrap();
            let session = lock(&f.state.store).agent(&id).unwrap().session.clone();
            (id, session)
        }

        fn reload(f: &Fx) -> Store {
            Store::load(&f.state.paths.store).unwrap()
        }

        #[test]
        fn remove_kills_session_deletes_saves_and_emits() {
            let f = fx();
            let (a, sa) = spawn(&f);
            let (b, sb) = spawn(&f);
            lock(&f.state.view).focused_agent = Some(a.0.clone());
            let mut sink = RecSink::default();
            f.state.remove_agent(&a.0, &mut sink).unwrap();
            assert_eq!(sink.0, vec![Ev::Removed(a.0.clone())]);
            assert!(!f.state.tmux.has_session(&sa).unwrap());
            assert!(
                f.state.tmux.has_session(&sb).unwrap(),
                "other agents untouched"
            );
            assert!(reload(&f).agent(&a).is_none());
            assert!(reload(&f).agent(&b).is_some());
            assert_eq!(lock(&f.state.view).focused_agent, None);
        }

        #[test]
        fn remove_ignores_missing_session() {
            let f = fx();
            let (a, sa) = spawn(&f);
            f.state.tmux.kill_session(&sa).unwrap();
            let mut sink = RecSink::default();
            f.state.remove_agent(&a.0, &mut sink).unwrap();
            assert_eq!(sink.0, vec![Ev::Removed(a.0.clone())]);
            assert!(reload(&f).agent(&a).is_none());
        }

        #[test]
        fn remove_unknown_agent_errors_without_emitting() {
            let f = fx();
            let mut sink = RecSink::default();
            assert!(f.state.remove_agent("anope00", &mut sink).is_err());
            assert!(sink.0.is_empty());
        }

        #[test]
        fn rename_trims_saves_and_emits() {
            let f = fx();
            let (a, _) = spawn(&f);
            let mut sink = RecSink::default();
            let name = f.state.rename_agent(&a.0, "  builder ", &mut sink).unwrap();
            assert_eq!(name, "builder");
            assert_eq!(sink.0, vec![Ev::Renamed(a.0.clone(), "builder".into())]);
            assert_eq!(reload(&f).agent(&a).unwrap().name, "builder");
            assert!(f.state.rename_agent(&a.0, " ", &mut sink).is_err());
            assert!(f
                .state
                .rename_agent(&a.0, &"x".repeat(81), &mut sink)
                .is_err());
            assert_eq!(sink.0.len(), 1, "invalid names emit nothing");
            assert_eq!(reload(&f).agent(&a).unwrap().name, "builder");
        }

        #[test]
        fn stop_kills_session_marks_stopped_and_emits() {
            let f = fx();
            let (a, sa) = spawn(&f);
            lock(&f.state.store).agent_mut(&a).unwrap().claude_active = true;
            let mut sink = RecSink::default();
            f.state.stop_agent(&a.0, &mut sink).unwrap();
            assert_eq!(sink.0, vec![Ev::Status(a.0.clone(), Status::Stopped)]);
            assert!(!f.state.tmux.has_session(&sa).unwrap());
            assert_eq!(reload(&f).agent(&a).unwrap().status, Status::Stopped);
            assert!(!reload(&f).agent(&a).unwrap().claude_active);
            // Stopping again (no session) still succeeds and emits.
            f.state.stop_agent(&a.0, &mut sink).unwrap();
            assert_eq!(sink.0.len(), 2);
        }

        fn write_commands(f: &Fx, json: &str) {
            let p = f._dir.path().join(".hmux/commands.json");
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, json).unwrap();
        }

        #[test]
        fn run_project_command_opens_named_tab_with_cwd_and_env() {
            let f = fx();
            std::fs::create_dir(f._dir.path().join("sub")).unwrap();
            let out = f._dir.path().join("probe");
            write_commands(
                &f,
                &format!(
                    r#"[{{"name":"api","command":"pwd > {0}; echo $FOO >> {0}; sleep 30","cwd":"sub","env":{{"FOO":"bar"}}}}]"#,
                    out.display()
                ),
            );
            let (id, created) = f.state.run_project_command(&f.ws, "api").unwrap();
            assert!(created);
            {
                let store = lock(&f.state.store);
                let a = store.agent(&id).unwrap();
                assert_eq!(a.name, "api");
                assert_eq!(a.kind, AgentKind::Shell);
                let run = a.run.as_ref().unwrap();
                assert_eq!(run.name, "api");
                assert_eq!(run.env, vec![("FOO".to_string(), "bar".to_string())]);
                assert_eq!(
                    run.cwd,
                    std::fs::canonicalize(f._dir.path().join("sub")).unwrap()
                );
            }
            wait_for(|| {
                std::fs::read_to_string(&out)
                    .unwrap_or_default()
                    .lines()
                    .count()
                    >= 2
            });
            let text = std::fs::read_to_string(&out).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(
                std::fs::canonicalize(lines[0]).unwrap(),
                std::fs::canonicalize(f._dir.path().join("sub")).unwrap()
            );
            assert_eq!(lines[1], "bar");
            assert_eq!(
                reload(&f).agent(&id).unwrap().run.as_ref().unwrap().name,
                "api"
            );
        }

        #[test]
        fn run_project_command_twice_focuses_existing() {
            let f = fx();
            write_commands(&f, r#"[{"name":"api","command":"sleep 30"}]"#);
            let (a, first) = f.state.run_project_command(&f.ws, "api").unwrap();
            let (b, second) = f.state.run_project_command(&f.ws, "api").unwrap();
            assert!(first);
            assert!(!second);
            assert_eq!(a, b);
            let n = lock(&f.state.store).workspace(&f.ws).unwrap().agents.len();
            assert_eq!(n, 1);
            assert!(f
                .state
                .run_project_command(&f.ws, "missing")
                .unwrap_err()
                .to_string()
                .contains("no command missing"));
        }

        #[test]
        fn restart_reruns_saved_command() {
            let f = fx();
            std::fs::create_dir(f._dir.path().join("sub")).unwrap();
            let out = f._dir.path().join("probe");
            write_commands(
                &f,
                &format!(
                    r#"[{{"name":"api","command":"pwd >> {0}; echo $FOO >> {0}; sleep 30","cwd":"sub","env":{{"FOO":"bar"}}}}]"#,
                    out.display()
                ),
            );
            let (id, _) = f.state.run_project_command(&f.ws, "api").unwrap();
            wait_for(|| {
                out.exists() && std::fs::read_to_string(&out).unwrap().lines().count() >= 2
            });
            let mut sink = RecSink::default();
            f.state
                .restart_agent(
                    &id.0,
                    |_, _| vec!["/bin/sh".into(), "-c".into(), "exit 1".into()],
                    &mut sink,
                )
                .unwrap();
            wait_for(|| std::fs::read_to_string(&out).unwrap().lines().count() >= 4);
            let text = std::fs::read_to_string(&out).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            let sub = std::fs::canonicalize(f._dir.path().join("sub")).unwrap();
            assert_eq!(std::fs::canonicalize(lines[2]).unwrap(), sub);
            assert_eq!(lines[3], "bar");
            let line = reload(&f).agent(&id).unwrap().run.clone().unwrap().line;
            assert!(crate::term_ops::run_argv(&line).ends_with(std::slice::from_ref(&line)));
        }

        #[test]
        fn finished_command_ends_without_a_shell_and_keeps_its_exit_code() {
            let f = fx();
            write_commands(&f, r#"[{"name":"bad","command":"echo out; exit 3"}]"#);
            let (id, _) = f.state.run_project_command(&f.ws, "bad").unwrap();
            let session = lock(&f.state.store).agent(&id).unwrap().session.clone();
            wait_for(|| f.state.tmux.exit_status(&session).unwrap().is_some());
            let live = f.state.tmux.live_sessions().unwrap();
            assert!(!live.contains(&session), "no shell follows the command");
            assert!(f
                .state
                .tmux
                .capture_pane(&session, 50)
                .unwrap()
                .contains("out"));

            let mut sink = RecSink::default();
            f.state.note_run_ends(&live);
            f.state.reconcile_live(&live, now_ms(), &mut sink);
            assert_eq!(sink.0, vec![Ev::Status(id.0.clone(), Status::Stopped)]);
            let run = reload(&f).agent(&id).unwrap().run.clone().unwrap();
            assert_eq!(run.ended.unwrap().code, 3);

            // Running it again takes the edited command and forgets the old end.
            write_commands(&f, r#"[{"name":"bad","command":"sleep 30"}]"#);
            assert!(f.state.refresh_ended_command(&id).unwrap());
            f.state
                .restart_agent(&id.0, |_, _| vec![], &mut sink)
                .unwrap();
            let run = reload(&f).agent(&id).unwrap().run.clone().unwrap();
            assert_eq!((run.line.as_str(), run.ended), ("sleep 30", None));
            assert!(f.state.tmux.live_sessions().unwrap().contains(&session));
            assert!(!f.state.refresh_ended_command(&id).unwrap(), "still runs");
        }

        /// Saved servers whose terminals run a script: it writes its arguments
        /// to `args` and stays, or ends with 255 once there is a file `end`.
        /// No connection is made. Returns the id of the one server, web-1.
        fn with_server(f: &Fx) -> String {
            use crate::servers::{Servers, Ssh, Timing};
            use std::os::unix::fs::PermissionsExt;
            let dir = f._dir.path();
            let script = dir.join("fake-ssh");
            let text = format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}/args'\n[ -f '{0}/end' ] && exit 255\nsleep 30\n",
                dir.display()
            );
            std::fs::write(&script, text).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            let ssh = Ssh {
                program: script.to_string_lossy().into_owned(),
                run: Arc::new(|_, _| Ok((255, String::new()))),
            };
            let s = Servers::start(&f.state.paths.data_dir, ssh, Timing::default(), true, || {});
            let id = s.add(server_input("web")).unwrap().id;
            assert!(f.state.servers.set(s).is_ok());
            id
        }

        fn server_input(address: &str) -> crate::servers::ServerInput {
            crate::servers::ServerInput {
                name: "web-1".into(),
                address: address.into(),
                folder: None,
                stay_connected: crate::servers::StayConnected::AfterFirstUse,
            }
        }

        fn args_seen(f: &Fx) -> Vec<String> {
            let text = std::fs::read_to_string(f._dir.path().join("args")).unwrap_or_default();
            text.lines().map(str::to_string).collect()
        }

        #[test]
        fn a_server_tab_is_a_shell_named_after_it() {
            let f = fx();
            let server = with_server(&f);
            let a = f.state.open_server(&f.ws, &server).unwrap();
            let b = f.state.open_server(&f.ws, &server).unwrap();
            let store = reload(&f);
            let (a, b) = (store.agent(&a).unwrap(), store.agent(&b).unwrap());
            assert_eq!((a.name.as_str(), b.name.as_str()), ("web-1", "web-1 2"));
            assert_eq!(a.kind, AgentKind::Shell);
            let tab = a.server.as_ref().unwrap();
            assert_eq!((tab.id.as_str(), tab.exit), (server.as_str(), None));
            let command = f.state.servers.get().unwrap().shell_command(&server);
            let want = command.unwrap()[1..].to_vec();
            wait_for(|| args_seen(&f) == want);
            assert!(f.state.open_server(&f.ws, "gone").is_err());
        }

        #[test]
        fn restart_opens_a_new_shell_there() {
            let f = fx();
            let server = with_server(&f);
            let id = f.state.open_server(&f.ws, &server).unwrap();
            wait_for(|| args_seen(&f).last().is_some_and(|a| a == "web"));
            let servers = f.state.servers.get().unwrap();
            servers.edit(&server, server_input("other")).unwrap();
            // As after a relaunch: the tab as it was saved.
            *lock(&f.state.store) = reload(&f);
            lock(&f.state.store)
                .agent_mut(&id)
                .unwrap()
                .server
                .as_mut()
                .unwrap()
                .exit = Some(255);
            let mut sink = RecSink::default();
            f.state
                .restart_agent(&id.0, |_, _| vec!["false".into()], &mut sink)
                .unwrap();
            wait_for(|| args_seen(&f).last().is_some_and(|a| a == "other"));
            let tab = reload(&f).agent(&id).unwrap().server.clone().unwrap();
            assert_eq!((tab.id, tab.exit), (server, None));
        }

        #[test]
        fn the_exit_code_of_a_server_tab_is_kept() {
            let f = fx();
            let server = with_server(&f);
            std::fs::write(f._dir.path().join("end"), "").unwrap();
            let id = f.state.open_server(&f.ws, &server).unwrap();
            let session = lock(&f.state.store).agent(&id).unwrap().session.clone();
            wait_for(|| f.state.tmux.exit_status(&session).unwrap().is_some());
            let live = f.state.tmux.live_sessions().unwrap();
            assert!(f.state.note_run_ends(&live).is_empty(), "no alert");
            let mut sink = RecSink::default();
            f.state.reconcile_live(&live, now_ms(), &mut sink);
            let store = reload(&f);
            let a = store.agent(&id).unwrap();
            assert_eq!(a.status, Status::Stopped);
            assert_eq!(a.server.as_ref().unwrap().exit, Some(255));
        }

        #[test]
        fn a_store_without_servers_has_no_server_key() {
            let f = fx();
            spawn(&f);
            let text = std::fs::read_to_string(&f.state.paths.store).unwrap();
            assert!(!text.contains("\"server\""), "{text}");
        }

        #[test]
        fn run_project_command_refuses_cwd_outside_project() {
            let f = fx();
            write_commands(&f, r#"[{"name":"bad","command":"ls","cwd":"/"}]"#);
            let e = f.state.run_project_command(&f.ws, "bad").unwrap_err();
            assert!(e
                .to_string()
                .contains("not a directory inside the workspace"));
            assert!(lock(&f.state.store)
                .workspace(&f.ws)
                .unwrap()
                .agents
                .is_empty());
        }

        #[test]
        fn restart_replaces_session_with_resume_id_and_sets_idle() {
            let f = fx();
            let (a, sa) = spawn(&f);
            {
                let mut store = lock(&f.state.store);
                let ag = store.agent_mut(&a).unwrap();
                ag.claude_session_id = Some("sid-1".into());
                ag.status = Status::NeedsYou;
                ag.claude_active = true;
                ag.model_choice = Some("claude-haiku-4-5".into());
            }
            let marker = f._dir.path().join("restarted");
            let probe = format!("touch {}; sleep 30", marker.display());
            let mut seen = None;
            let mut sink = RecSink::default();
            f.state
                .restart_agent(
                    &a.0,
                    |_, r| {
                        seen = r.map(str::to_string);
                        vec!["/bin/sh".into(), "-c".into(), probe]
                    },
                    &mut sink,
                )
                .unwrap();
            assert_eq!(seen.as_deref(), Some("sid-1"));
            assert_eq!(sink.0, vec![Ev::Status(a.0.clone(), Status::Idle)]);
            assert!(f.state.tmux.live_sessions().unwrap().contains(&sa));
            // new-session would have failed on a duplicate name had the old
            // session not been killed; the marker proves the new one runs.
            wait_for(|| marker.exists());
            assert_eq!(reload(&f).agent(&a).unwrap().status, Status::Idle);
            assert!(!reload(&f).agent(&a).unwrap().claude_active);
            assert_eq!(
                reload(&f).agent(&a).unwrap().model_choice.as_deref(),
                Some("claude-haiku-4-5"),
                "restart keeps the model choice"
            );
        }

        #[test]
        fn restart_starts_stopped_agent_in_workspace_with_env() {
            let f = fx();
            let (a, sa) = spawn(&f);
            let mut sink = RecSink::default();
            f.state.stop_agent(&a.0, &mut sink).unwrap();
            let out = f._dir.path().join("probe");
            let probe = format!(
                "pwd > {0}; echo $HMUX_AGENT_ID >> {0}; sleep 30",
                out.display()
            );
            let mut seen = Some("unset".to_string());
            f.state
                .restart_agent(
                    &a.0,
                    |_, r| {
                        seen = r.map(str::to_string);
                        vec!["/bin/sh".into(), "-c".into(), probe]
                    },
                    &mut sink,
                )
                .unwrap();
            assert_eq!(seen, None, "no Claude session id known yet");
            assert!(f.state.tmux.live_sessions().unwrap().contains(&sa));
            wait_for(|| {
                std::fs::read_to_string(&out)
                    .unwrap_or_default()
                    .lines()
                    .count()
                    >= 2
            });
            let text = std::fs::read_to_string(&out).unwrap();
            let cwd = std::fs::canonicalize(f._dir.path()).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(std::fs::canonicalize(lines[0]).unwrap(), cwd);
            assert_eq!(lines[1], a.0);
            assert_eq!(reload(&f).agent(&a).unwrap().status, Status::Idle);
        }

        /// Attach a real `tmux attach` client (private socket) to agent `id`,
        /// as attach_pane does. Returns the generation and a flag set when
        /// the exit callback reports the pane as ended.
        fn attach(f: &Fx, id: &AgentId) -> (u64, Arc<AtomicBool>) {
            let session = lock(&f.state.store).agent(id).unwrap().session.clone();
            let argv = f.state.tmux.attach_argv(&session);
            let exited = Arc::new(AtomicBool::new(false));
            let e = exited.clone();
            let gen = f
                .state
                .attach_pane_with(
                    &id.0,
                    &argv,
                    80,
                    24,
                    |_| {},
                    move || e.store(true, Ordering::SeqCst),
                )
                .unwrap();
            (gen, exited)
        }

        /// A second client's attach of the same agent, under its own key.
        fn attach_keyed(f: &Fx, key: &str, id: &AgentId) -> (u64, Arc<AtomicBool>) {
            let session = lock(&f.state.store).agent(id).unwrap().session.clone();
            let argv = f.state.tmux.attach_argv(&session);
            let exited = Arc::new(AtomicBool::new(false));
            let e = exited.clone();
            let gen = f
                .state
                .attach_pane_keyed(
                    key,
                    &id.0,
                    &argv,
                    80,
                    24,
                    None,
                    |_| {},
                    move || e.store(true, Ordering::SeqCst),
                )
                .unwrap();
            (gen, exited)
        }

        fn settle() {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }

        #[test]
        fn two_clients_attach_one_agent_without_closing_each_other() {
            let f = fx();
            let (a, _) = spawn(&f);
            let (g1, ex1) = attach_keyed(&f, "c1:1", &a);
            let (g2, ex2) = attach_keyed(&f, "c2:1", &a);
            settle();
            assert_ne!(g1, g2);
            assert_eq!(
                f.state.pane_gen("c1:1"),
                Some(g1),
                "first client's attach survives"
            );
            assert_eq!(f.state.pane_gen("c2:1"), Some(g2));
            assert!(!ex1.load(Ordering::SeqCst) && !ex2.load(Ordering::SeqCst));
            // Re-attaching under the same key replaces only that client's attach.
            let (g3, _) = attach_keyed(&f, "c1:1", &a);
            assert_eq!(f.state.pane_gen("c1:1"), Some(g3));
            assert_eq!(f.state.pane_gen("c2:1"), Some(g2));
            assert!(f.state.detach_gen("c2:1", g2));
            assert_eq!(
                f.state.pane_gen("c1:1"),
                Some(g3),
                "closing one leaves the other"
            );
        }

        #[test]
        fn detaching_an_agent_closes_every_clients_attach_of_it() {
            let f = fx();
            let (a, _) = spawn(&f);
            let (b, _) = spawn(&f);
            attach_keyed(&f, "c1:1", &a);
            attach_keyed(&f, "c2:1", &a);
            attach_keyed(&f, "c1:2", &b);
            assert!(f.state.detach(&a.0));
            assert_eq!(f.state.pane_gen("c1:1"), None);
            assert_eq!(f.state.pane_gen("c2:1"), None);
            assert!(
                f.state.pane_gen("c1:2").is_some(),
                "another agent's attach is untouched"
            );
        }

        #[test]
        fn stale_detach_does_not_close_newer_attach() {
            let f = fx();
            let (a, _) = spawn(&f);
            let (g1, ex1) = attach(&f, &a);
            let (g2, ex2) = attach(&f, &a);
            assert_ne!(g1, g2);
            // The replaced pane's late detach (restart remount) is ignored.
            assert!(!f.state.detach_gen(&a.0, g1));
            assert_eq!(f.state.pane_gen(&a.0), Some(g2));
            settle();
            assert!(
                !ex1.load(Ordering::SeqCst),
                "deliberately replaced: no pane-exited"
            );
            assert!(!ex2.load(Ordering::SeqCst));
            assert!(f.state.detach_gen(&a.0, g2));
            assert_eq!(f.state.pane_gen(&a.0), None);
        }

        #[test]
        fn remove_with_attached_pane_drops_entry_without_exit_event() {
            let f = fx();
            let (a, _) = spawn(&f);
            let (_, exited) = attach(&f, &a);
            f.state.remove_agent(&a.0, &mut RecSink::default()).unwrap();
            assert!(lock(&f.state.ptys).is_empty());
            settle();
            assert!(!exited.load(Ordering::SeqCst), "pane was detached first");
        }

        #[test]
        fn restart_with_attached_pane_drops_entry_without_exit_event() {
            let f = fx();
            let (a, _) = spawn(&f);
            let (_, exited) = attach(&f, &a);
            f.state
                .restart_agent(&a.0, |_, r| sleep_cmd(r), &mut RecSink::default())
                .unwrap();
            assert!(lock(&f.state.ptys).is_empty());
            settle();
            assert!(!exited.load(Ordering::SeqCst), "pane was detached first");
        }

        #[test]
        fn stop_leaves_pane_attached_then_exit_drops_the_dead_entry() {
            let f = fx();
            let (a, _) = spawn(&f);
            let (g, exited) = attach(&f, &a);
            f.state.stop_agent(&a.0, &mut RecSink::default()).unwrap();
            // stop does not detach: the client exits with the session...
            wait_for(|| exited.load(Ordering::SeqCst));
            // ...and the exit callback removes the now-dead entry.
            wait_for(|| f.state.pane_gen(&a.0).is_none());
            assert!(!f.state.detach_gen(&a.0, g));
        }

        #[test]
        fn exit_of_replaced_attach_keeps_newer_entry() {
            let f = fx();
            let (a, _) = spawn(&f);
            // A client that exits on its own right away (not a deliberate close).
            let (sh, ex1) = {
                let e = Arc::new(AtomicBool::new(false));
                let e2 = e.clone();
                let g = f
                    .state
                    .attach_pane_with(
                        &a.0,
                        &["/bin/sh".into(), "-c".into(), "sleep 0.3".into()],
                        80,
                        24,
                        |_| {},
                        move || e2.store(true, Ordering::SeqCst),
                    )
                    .unwrap();
                (g, e)
            };
            // Take its entry out without closing it, then attach anew, as if
            // the old client's exit raced a newer attach.
            let old = lock(&f.state.ptys).remove(&a.0).unwrap();
            assert_eq!(old.gen, sh);
            let (newer, _) = attach(&f, &a);
            wait_for(|| ex1.load(Ordering::SeqCst));
            assert_eq!(f.state.pane_gen(&a.0), Some(newer), "newer attach survives");
            drop(old);
        }

        #[test]
        fn stop_already_stopped_agent_still_emits() {
            let f = fx();
            let (a, _) = spawn(&f);
            let mut sink = RecSink::default();
            f.state.stop_agent(&a.0, &mut sink).unwrap();
            f.state.stop_agent(&a.0, &mut sink).unwrap();
            // Documented behaviour: the second stop re-emits Stopped.
            assert_eq!(
                sink.0,
                vec![
                    Ev::Status(a.0.clone(), Status::Stopped),
                    Ev::Status(a.0.clone(), Status::Stopped)
                ]
            );
        }

        /// Swap in a tmux stand-in that always fails, run `f`, restore.
        fn with_failing_tmux(fx: &mut Fx, f: impl FnOnce(&Fx)) {
            let bin = fx._dir.path().join("broken-tmux");
            hmux_test_util::write_executable(
                &bin,
                "#!/bin/sh\necho 'server exploded' >&2\nexit 1\n",
            );
            let fake = Tmux::with_bin("hmux-test-broken", fx._dir.path().join("conf"), bin);
            let real = std::mem::replace(&mut fx.state.tmux, fake);
            f(fx);
            fx.state.tmux = real;
        }

        fn spawn_acp(f: &Fx) -> AgentId {
            f.state
                .spawn_agent_kind(&f.ws, None, AgentKind::Acp, None)
                .unwrap()
        }

        #[test]
        fn create_agent_codex_kind_makes_acp_codex() {
            let f = fx();
            let id = f.state.spawn_acp_agent(&f.ws, None, "codex").unwrap();
            {
                let st = lock(&f.state.store);
                let ag = st.agent(&id).unwrap();
                assert_eq!(ag.kind, AgentKind::Acp);
                assert_eq!(ag.acp.as_ref().unwrap().agent, "codex");
                assert_eq!(ag.name, "Codex");
                assert!(ag.session.is_empty(), "no tmux session");
            }
            let back = reload(&f);
            assert_eq!(
                back.agent(&id).unwrap().acp.as_ref().unwrap().agent,
                "codex"
            );
            assert!(f.state.spawn_acp_agent(&f.ws, None, "local").is_ok());
            assert!(f.state.spawn_acp_agent(&f.ws, None, "cursor").is_err());
            let c = spawn_acp(&f);
            assert_eq!(
                lock(&f.state.store)
                    .agent(&c)
                    .unwrap()
                    .acp
                    .as_ref()
                    .unwrap()
                    .agent,
                "claude"
            );
        }

        #[test]
        fn spawning_acp_creates_no_tmux_session() {
            let mut f = fx();
            with_failing_tmux(&mut f, |f| {
                let a = spawn_acp(f);
                let st = lock(&f.state.store);
                let ag = st.agent(&a).unwrap();
                assert_eq!(ag.kind, AgentKind::Acp);
                assert_eq!(ag.status, Status::Idle);
                assert_eq!(ag.name, "Claude");
                assert!(reload(f).agent(&a).is_some(), "persisted");
            });
        }

        #[test]
        fn removing_acp_agent_touches_no_tmux() {
            let mut f = fx();
            with_failing_tmux(&mut f, |f| {
                let a = spawn_acp(f);
                let mut sink = RecSink::default();
                f.state.remove_agent(&a.0, &mut sink).unwrap();
                assert_eq!(sink.0, vec![Ev::Removed(a.0.clone())]);
                assert!(reload(f).agent(&a).is_none());
            });
        }

        #[test]
        fn stopping_acp_marks_stopped_without_tmux() {
            let mut f = fx();
            with_failing_tmux(&mut f, |f| {
                let a = spawn_acp(f);
                let mut sink = RecSink::default();
                f.state.stop_agent(&a.0, &mut sink).unwrap();
                assert_eq!(sink.0, vec![Ev::Status(a.0.clone(), Status::Stopped)]);
            });
        }

        #[test]
        fn restarting_acp_goes_idle_without_tmux() {
            let mut f = fx();
            with_failing_tmux(&mut f, |f| {
                let a = spawn_acp(f);
                lock(&f.state.store).agent_mut(&a).unwrap().status = Status::Stopped;
                let mut sink = RecSink::default();
                f.state
                    .restart_agent(&a.0, |_, _| vec!["never".into()], &mut sink)
                    .unwrap();
                assert_eq!(sink.0, vec![Ev::Status(a.0.clone(), Status::Idle)]);
            });
        }

        #[test]
        fn tmux_session_of_rejects_acp() {
            let f = fx();
            let a = spawn_acp(&f);
            let e = f.state.tmux_session_of(&a.0).unwrap_err();
            assert!(format!("{e:#}").contains("not a terminal tab"), "{e:#}");
            let (c, sc) = spawn(&f);
            assert_eq!(f.state.tmux_session_of(&c.0).unwrap(), sc);
        }

        #[test]
        fn open_claude_login_makes_a_terminal_tab() {
            let f = fx();
            let id = f
                .state
                .open_claude_login(&f.ws, std::path::Path::new("/bin/true"))
                .unwrap();
            let st = lock(&f.state.store);
            let a = st.agent(&id).unwrap();
            assert_eq!(
                (a.kind, a.name.as_str()),
                (AgentKind::Shell, "Claude login")
            );
        }

        struct NoAcpSink;
        impl crate::acp_runtime::AcpSink for NoAcpSink {
            fn blocks_changed(&self, _: &str, _: usize) {}
            fn state_changed(&self, _: &str, _: &crate::acp_runtime::AcpTabState) {}
            fn commands_changed(&self, _: &str, _: &[crate::acp_runtime::AcpCommand]) {}
            fn config_changed(&self, _: &str, _: &[crate::acp_runtime::AcpConfigOption]) {}
            fn config_error(&self, _: &str, _: &str) {}
            fn context_changed(&self, _: crate::agent_model::AgentModelEvent) {}
            fn agent_status(&self, _: &str, _: Status) {}
            fn settings_changed(&self, _: &Settings) {}
            fn queue_changed(&self, _: &str, _: &[crate::acp_runtime::AcpQueued]) {}
            fn subagents_changed(&self, _: &str) {}
        }

        /// The ACP runtime locks tabs → store, so hmux must never call into it
        /// with the store locked (`acp_forget` asserts that).
        #[test]
        fn removing_a_workspace_forgets_claude_tabs_without_the_store_locked() {
            let f = fx();
            let l: crate::acp_runtime::Launcher = Arc::new(|_: &str, _: &Path, _: &str| {
                Err(crate::acp_runtime::LaunchError::ClaudeNotInstalled)
            });
            let _ = f.state.acp.set(crate::acp_runtime::AcpRuntime::new(
                f.state.core.clone(),
                Arc::new(NoAcpSink),
                l,
            ));
            spawn_acp(&f);
            let mut sink = RecSink::default();
            f.state.remove_workspace(&f.ws.0, &mut sink).unwrap();
            assert!(reload(&f).workspace(&f.ws).is_none());
        }

        #[test]
        fn remove_keeps_agent_when_kill_fails() {
            let mut f = fx();
            let (a, _) = spawn(&f);
            with_failing_tmux(&mut f, |f| {
                let mut sink = RecSink::default();
                let e = f.state.remove_agent(&a.0, &mut sink).unwrap_err();
                assert!(format!("{e:#}").contains("server exploded"), "{e:#}");
                assert!(sink.0.is_empty());
                assert!(reload(f).agent(&a).is_some());
                assert!(lock(&f.state.store).agent(&a).is_some());
            });
        }

        #[test]
        fn stop_keeps_status_when_kill_fails() {
            let mut f = fx();
            let (a, _) = spawn(&f);
            lock(&f.state.store).agent_mut(&a).unwrap().status = Status::Running;
            with_failing_tmux(&mut f, |f| {
                let mut sink = RecSink::default();
                assert!(f.state.stop_agent(&a.0, &mut sink).is_err());
                assert!(sink.0.is_empty());
                assert_eq!(
                    lock(&f.state.store).agent(&a).unwrap().status,
                    Status::Running
                );
            });
        }

        #[test]
        fn restart_failing_new_session_propagates_and_marks_stopped() {
            let f = fx();
            let (a, sa) = spawn(&f);
            lock(&f.state.store).agent_mut(&a).unwrap().status = Status::NeedsYou;
            // new-session refuses a missing workspace folder.
            let gone = f._dir.path().join("gone");
            lock(&f.state.store).workspaces[0].path = gone;
            let mut sink = RecSink::default();
            let e = f
                .state
                .restart_agent(&a.0, |_, r| sleep_cmd(r), &mut sink)
                .unwrap_err();
            assert!(format!("{e:#}").contains("does not exist"), "{e:#}");
            assert!(
                !f.state.tmux.has_session(&sa).unwrap(),
                "old session was killed"
            );
            // No stale NeedsYou until the next reconcile: Stopped now.
            assert_eq!(sink.0, vec![Ev::Status(a.0.clone(), Status::Stopped)]);
            assert_eq!(reload(&f).agent(&a).unwrap().status, Status::Stopped);
        }

        #[test]
        fn removing_a_tab_deletes_its_mcp_config() {
            let f = fx();
            let (a, _) = spawn(&f);
            *lock(&f.state.board_hook) = Some(PathBuf::from("/app/hmux-hook"));
            f.state.with_board_mcp(&a, "");
            let file =
                crate::tab_mcp::config_dir(&f.state.paths.data_dir).join(format!("{}.json", a.0));
            assert!(file.exists());
            f.state.remove_agent(&a.0, &mut RecSink::default()).unwrap();
            assert!(!file.exists());
        }

        #[test]
        fn restart_passes_agent_kind_to_command() {
            let f = fx();
            let (a, _) = spawn(&f);
            lock(&f.state.store).agent_mut(&a).unwrap().kind = AgentKind::Shell;
            let mut kind = None;
            f.state
                .restart_agent(
                    &a.0,
                    |k, r| {
                        kind = Some(k);
                        sleep_cmd(r)
                    },
                    &mut RecSink::default(),
                )
                .unwrap();
            assert_eq!(kind, Some(AgentKind::Shell));
        }

        /// A second workspace (its own folder) in the fixture's store.
        fn add_ws(f: &Fx, name: &str) -> WorkspaceId {
            let dir = f._dir.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let mut store = lock(&f.state.store);
            let id = store.add_workspace(name, &dir).unwrap().0;
            store.save().unwrap();
            id
        }

        /// A store-only agent (no tmux session) in `ws`, with `status`.
        fn add_agent_with(f: &Fx, ws: &WorkspaceId, status: Status) -> AgentId {
            let mut store = lock(&f.state.store);
            let id = store.add_agent(ws, None, AgentKind::Claude).unwrap();
            store.agent_mut(&id).unwrap().status = status;
            id
        }

        #[test]
        fn remove_workspace_kills_sessions_and_emits() {
            let f = fx();
            let (a1, s1) = spawn(&f);
            let (a2, s2) = spawn(&f);
            let other = add_ws(&f, "other");
            let keep = f
                .state
                .spawn_agent(&other, None, Some(sleep_cmd(None)))
                .unwrap();
            let keep_s = lock(&f.state.store).agent(&keep).unwrap().session.clone();
            let (_, exited) = attach(&f, &a1);
            let mut sink = RecSink::default();
            f.state.remove_workspace(&f.ws.0, &mut sink).unwrap();
            assert_eq!(
                sink.0,
                vec![
                    Ev::Removed(a1.0.clone()),
                    Ev::Removed(a2.0.clone()),
                    Ev::WorkspaceRemoved(f.ws.0.clone()),
                    Ev::WorkspacesChanged,
                ]
            );
            assert!(!f.state.tmux.has_session(&s1).unwrap());
            assert!(!f.state.tmux.has_session(&s2).unwrap());
            assert!(
                f.state.tmux.has_session(&keep_s).unwrap(),
                "other workspace untouched"
            );
            assert!(lock(&f.state.ptys).is_empty(), "pane detached");
            settle();
            assert!(
                !exited.load(Ordering::SeqCst),
                "deliberate detach: no pane-exited"
            );
            let r = reload(&f);
            assert!(r.workspace(&f.ws).is_none());
            assert!(r.agent(&a1).is_none() && r.agent(&a2).is_none());
            assert!(r.agent(&keep).is_some());
            assert!(f._dir.path().exists(), "files on disk untouched");
        }

        #[test]
        fn remove_selected_workspace_selects_next() {
            let f = fx();
            let w2 = add_ws(&f, "two");
            let w3 = add_ws(&f, "three");
            let a = spawn(&f).0;
            lock(&f.state.view).app_active = true;
            f.state
                .select_workspace(&f.ws.0, &mut RecSink::default())
                .unwrap();
            assert_eq!(
                lock(&f.state.view).focused_agent.as_deref(),
                Some(a.0.as_str())
            );
            f.state
                .remove_workspace(&f.ws.0, &mut RecSink::default())
                .unwrap();
            assert_eq!(reload(&f).selected_workspace_id, Some(w2.clone()));
            assert_eq!(
                lock(&f.state.view).focused_agent,
                None,
                "removed agent unfocused"
            );
            let dto = crate::dto::state_dto(&lock(&f.state.store));
            assert_eq!(dto.selected_workspace_id.as_deref(), Some(w2.0.as_str()));
            f.state
                .remove_workspace(&w3.0, &mut RecSink::default())
                .unwrap();
            f.state
                .remove_workspace(&w2.0, &mut RecSink::default())
                .unwrap();
            assert_eq!(reload(&f).selected_workspace_id, None);
            let dto = crate::dto::state_dto(&lock(&f.state.store));
            assert_eq!(dto.selected_workspace_id, None);
            assert!(dto.workspaces.is_empty());
        }

        #[test]
        fn remove_workspace_survives_kill_failure() {
            let f = fx();
            let (a, sa) = spawn(&f);
            f.state.tmux.kill_session(&sa).unwrap();
            let mut sink = RecSink::default();
            f.state.remove_workspace(&f.ws.0, &mut sink).unwrap();
            assert_eq!(sink.0[0], Ev::Removed(a.0.clone()));
            assert!(reload(&f).workspace(&f.ws).is_none());

            // tmux itself failing is logged and does not block removal.
            let mut f = fx();
            let (b, _) = spawn(&f);
            with_failing_tmux(&mut f, |f| {
                let mut sink = RecSink::default();
                f.state.remove_workspace(&f.ws.0, &mut sink).unwrap();
                assert_eq!(sink.0[0], Ev::Removed(b.0.clone()));
                assert!(reload(f).workspace(&f.ws).is_none());
            });
        }

        #[test]
        fn remove_home_refused_keeps_agents() {
            let f = fx();
            lock(&f.state.store).ensure_home(f._dir.path()).unwrap();
            let (a, sa) = spawn(&f);
            let mut sink = RecSink::default();
            let e = f.state.remove_workspace(&f.ws.0, &mut sink).unwrap_err();
            assert!(e.to_string().contains("can't be removed"), "{e}");
            assert!(sink.0.is_empty(), "no events: {:?}", sink.0);
            assert!(f.state.tmux.has_session(&sa).unwrap(), "session untouched");
            let store = lock(&f.state.store);
            assert!(store.workspace(&f.ws).is_some());
            assert!(store.agent(&a).is_some());
        }

        #[test]
        fn remove_unknown_workspace_errors_without_emitting() {
            let f = fx();
            let mut sink = RecSink::default();
            assert!(f.state.remove_workspace("wnope00", &mut sink).is_err());
            assert!(sink.0.is_empty());
        }

        #[test]
        fn select_workspace_focuses_last_agent() {
            let f = fx();
            let w2 = add_ws(&f, "two");
            let first = add_agent_with(&f, &w2, Status::Done);
            let last = add_agent_with(&f, &w2, Status::Done);
            lock(&f.state.store).set_last_agent(&w2, Some(&last));
            lock(&f.state.view).app_active = true;
            let mut sink = RecSink::default();
            f.state.select_workspace(&w2.0, &mut sink).unwrap();
            assert_eq!(
                sink.0,
                vec![
                    Ev::Status(last.0.clone(), Status::Idle),
                    Ev::WorkspacesChanged
                ]
            );
            assert_eq!(
                lock(&f.state.view).focused_agent.as_deref(),
                Some(last.0.as_str())
            );
            let r = reload(&f);
            assert_eq!(r.selected_workspace_id, Some(w2.clone()));
            assert_eq!(r.agent(&last).unwrap().status, Status::Idle);
            assert_eq!(
                r.agent(&first).unwrap().status,
                Status::Done,
                "only last agent viewed"
            );

            // A workspace without agents clears the focus.
            let mut sink = RecSink::default();
            f.state.select_workspace(&f.ws.0, &mut sink).unwrap();
            assert_eq!(sink.0, vec![Ev::WorkspacesChanged]);
            assert_eq!(lock(&f.state.view).focused_agent, None);

            assert!(f
                .state
                .select_workspace("wnope00", &mut RecSink::default())
                .is_err());
            assert_eq!(reload(&f).selected_workspace_id, Some(f.ws.clone()));
        }

        #[test]
        fn set_focused_agent_records_last_agent() {
            let f = fx();
            let w2 = add_ws(&f, "two");
            let a = add_agent_with(&f, &w2, Status::Idle);
            let b = add_agent_with(&f, &w2, Status::Idle);
            let mut sink = RecSink::default();
            f.state.set_focused_agent(Some(b.0.clone()), &mut sink);
            assert!(
                sink.0.is_empty(),
                "no workspaces-changed churn on agent clicks"
            );
            assert_eq!(
                reload(&f).workspace(&w2).unwrap().last_agent_id,
                Some(b.clone())
            );
            f.state.set_focused_agent(Some(a.0.clone()), &mut sink);
            assert_eq!(
                reload(&f).workspace(&w2).unwrap().last_agent_id,
                Some(a.clone())
            );
            // Clearing focus keeps the remembered agent.
            f.state.set_focused_agent(None, &mut sink);
            assert_eq!(reload(&f).workspace(&w2).unwrap().last_agent_id, Some(a));
            f.state.set_focused_agent(Some("anope00".into()), &mut sink);
        }

        #[test]
        fn done_under_an_overlay_stays_done_until_the_overlay_closes() {
            let f = fx();
            let a = add_agent_with(&f, &f.ws, Status::Done);
            let mut sink = RecSink::default();
            f.state.set_overlay_open(true, &mut sink);
            f.state.set_focused_agent(Some(a.0.clone()), &mut sink);
            f.state.set_app_active(true, &mut sink);
            assert_eq!(
                reload(&f).agent(&a).unwrap().status,
                Status::Done,
                "a tab under the board or Files view is not being looked at"
            );
            f.state.set_overlay_open(false, &mut sink);
            assert_eq!(reload(&f).agent(&a).unwrap().status, Status::Idle);
        }

        #[test]
        fn create_workspace_dedupe_returns_existing() {
            let f = fx();
            let dir = f._dir.path().join("Scran");
            std::fs::create_dir(&dir).unwrap();
            let mut sink = RecSink::default();
            let id = f.state.create_workspace("", &dir, &mut sink).unwrap();
            assert_eq!(sink.0, vec![Ev::WorkspacesChanged]);
            let r = reload(&f);
            assert_eq!(
                r.workspace(&id).unwrap().name,
                "Scran",
                "empty name -> base name"
            );
            assert_eq!(
                r.selected_workspace_id,
                Some(id.clone()),
                "new workspace selected"
            );

            f.state
                .select_workspace(&f.ws.0, &mut RecSink::default())
                .unwrap();
            let mut slash = dir.as_os_str().to_owned();
            slash.push("/");
            let mut sink = RecSink::default();
            let again = f
                .state
                .create_workspace("Other", std::path::Path::new(&slash), &mut sink)
                .unwrap();
            assert_eq!(again, id);
            assert_eq!(sink.0, vec![Ev::WorkspacesChanged]);
            let r = reload(&f);
            assert_eq!(r.workspaces.len(), 2, "no duplicate");
            assert_eq!(
                r.workspace(&id).unwrap().name,
                "Scran",
                "existing name kept"
            );
            assert_eq!(r.selected_workspace_id, Some(id), "existing one selected");

            let named = f._dir.path().join("x");
            std::fs::create_dir(&named).unwrap();
            let n = f
                .state
                .create_workspace("  Mine ", &named, &mut sink)
                .unwrap();
            assert_eq!(reload(&f).workspace(&n).unwrap().name, "Mine");
            let long = f._dir.path().join("y");
            std::fs::create_dir(&long).unwrap();
            assert!(f
                .state
                .create_workspace(&"x".repeat(41), &long, &mut sink)
                .is_err());
            assert!(f
                .state
                .create_workspace("", &f._dir.path().join("missing"), &mut sink)
                .is_err());
        }

        #[test]
        fn rename_and_reorder_workspaces_persist_and_emit() {
            let f = fx();
            let w2 = add_ws(&f, "two");
            let mut sink = RecSink::default();
            f.state
                .rename_workspace(&w2.0, "  Deux ", &mut sink)
                .unwrap();
            assert_eq!(reload(&f).workspace(&w2).unwrap().name, "Deux");
            assert!(f.state.rename_workspace(&w2.0, " ", &mut sink).is_err());
            f.state
                .reorder_workspaces(&[w2.0.clone(), f.ws.0.clone()], &mut sink)
                .unwrap();
            assert_eq!(reload(&f).workspaces[0].id, w2);
            assert!(f
                .state
                .reorder_workspaces(std::slice::from_ref(&w2.0), &mut sink)
                .is_err());
            assert_eq!(sink.0, vec![Ev::WorkspacesChanged, Ev::WorkspacesChanged]);
        }

        #[test]
        fn set_favorite_persists_and_emits() {
            let f = fx();
            let mut sink = RecSink::default();
            f.state.set_favorite(&f.ws.0, true, &mut sink).unwrap();
            assert!(reload(&f).workspace(&f.ws).unwrap().favorite);
            assert!(f.state.set_favorite("wnope00", true, &mut sink).is_err());
            assert_eq!(sink.0, vec![Ev::WorkspacesChanged]);
        }

        #[test]
        fn set_groups_persists_and_emits_workspaces_changed() {
            use hmux_core::store::{Group, LayoutNode, SplitDir};
            let f = fx();
            let a = add_agent_with(&f, &f.ws, Status::Idle);
            let b = add_agent_with(&f, &f.ws, Status::Idle);
            let group = Group {
                id: "g1".into(),
                tree: LayoutNode::Split {
                    dir: SplitDir::Row,
                    ratio: 0.5,
                    a: Box::new(LayoutNode::Leaf {
                        agent_id: a.clone(),
                    }),
                    b: Box::new(LayoutNode::Leaf {
                        agent_id: b.clone(),
                    }),
                },
            };
            let mut sink = RecSink::default();
            f.state
                .set_groups(&f.ws.0, vec![group.clone()], &mut sink)
                .unwrap();
            assert_eq!(reload(&f).workspace(&f.ws).unwrap().groups, vec![group]);
            assert_eq!(sink.0, vec![Ev::WorkspacesChanged]);
            // Invalid (one leaf) is rejected and nothing is emitted or changed.
            let bad = Group {
                id: "g2".into(),
                tree: LayoutNode::Leaf { agent_id: a },
            };
            let mut sink = RecSink::default();
            assert!(f.state.set_groups(&f.ws.0, vec![bad], &mut sink).is_err());
            assert!(sink.0.is_empty());
            assert_eq!(reload(&f).workspace(&f.ws).unwrap().groups.len(), 1);
        }

        #[test]
        fn state_dto_has_valid_selection() {
            let f = fx();
            let w2 = add_ws(&f, "two");
            let a = add_agent_with(&f, &w2, Status::Idle);
            {
                let mut store = lock(&f.state.store);
                // Hand-edited / stale ids.
                store.selected_workspace_id = Some(WorkspaceId("wgone00".into()));
                store.workspaces[1].last_agent_id = Some(AgentId("agone00".into()));
            }
            let dto = crate::dto::state_dto(&lock(&f.state.store));
            assert_eq!(dto.selected_workspace_id.as_deref(), Some(f.ws.0.as_str()));
            assert_eq!(dto.workspaces[0].last_agent_id, None, "no agents");
            assert_eq!(
                dto.workspaces[1].last_agent_id.as_deref(),
                Some(a.0.as_str())
            );
            let v = serde_json::to_value(&dto).unwrap();
            assert!(v.get("selectedWorkspaceId").is_some());
            assert!(v["workspaces"][1].get("lastAgentId").is_some());
        }

        fn wait_for(cond: impl Fn() -> bool) {
            let start = std::time::Instant::now();
            while !cond() {
                assert!(start.elapsed().as_secs() < 3, "timed out");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }

    #[test]
    fn status_names_are_snake_case() {
        assert_eq!(status_name(Status::NeedsYou), "needs_you");
        assert_eq!(status_name(Status::Idle), "idle");
    }

    mod usage_history_tests {
        use super::*;
        use hmux_core::usage::{UsageSource, UsageWindow};

        const T: u64 = 1_800_000_000_000;

        struct NoNotify;
        impl Notifier for NoNotify {
            fn request_permission(&self) {}
            fn notify(&self, _b: crate::notify::Banner) {}
        }

        fn core_at(dir: &Path) -> CoreState {
            let paths = Paths::at(dir);
            let store = Store::load(&paths.store).unwrap();
            CoreState::new(store, paths, Box::new(NoNotify))
        }

        fn reading(t: u64, pct: f64) -> Usage {
            Usage {
                five_hour: None,
                seven_day: Some(UsageWindow {
                    poll_only: false,
                    pct,
                    resets_at: Some(T / 1000 + 86_400),
                }),
                observed_ms: t,
                source: UsageSource::Statusline,
                no_session: false,
            }
        }

        fn rows(core: &CoreState) -> Vec<crate::usage_history::recorder::Sample> {
            core.history.get().unwrap().read(0, u64::MAX / 4).unwrap().0
        }

        #[test]
        fn apply_usage_records_a_sample() {
            let dir = tempfile::tempdir().unwrap();
            let core = core_at(dir.path());
            core.start_usage_history();
            assert!(core.apply_usage(reading(T, 12.0)));
            let r = rows(&core);
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].t_ms, T, "t_ms is the reading's observed_ms");
            assert_eq!(r[0].seven_day_pct, Some(12.0));
        }

        #[test]
        fn meter_off_records_nothing() {
            let dir = tempfile::tempdir().unwrap();
            let core = core_at(dir.path());
            core.start_usage_history();
            let mut s = core.settings();
            s.usage_meter = false;
            *lock(&core.settings) = s;
            assert!(core.apply_usage(reading(T, 12.0)));
            core.usage_heartbeat(T + 1);
            assert!(rows(&core).is_empty());
        }

        #[test]
        fn broken_db_does_not_affect_apply_usage() {
            let dir = tempfile::tempdir().unwrap();
            // hmux.db is a directory: it cannot be opened as a database.
            std::fs::create_dir(dir.path().join("hmux.db")).unwrap();
            let core = core_at(dir.path());
            core.start_usage_history();
            assert!(core.history.get().is_none());
            assert!(core.apply_usage(reading(T, 12.0)));
            assert_eq!(
                usage::load(&core.paths.usage)
                    .unwrap()
                    .seven_day
                    .unwrap()
                    .pct,
                12.0
            );
        }

        #[test]
        fn startup_records_usage_json_newer_than_last_row() {
            let dir = tempfile::tempdir().unwrap();
            {
                let core = core_at(dir.path());
                core.start_usage_history();
                core.apply_usage(reading(T, 12.0));
                core.history.get().unwrap().flush();
            }
            // hmux closed: the hook updates usage.json only.
            usage::save(&Paths::at(dir.path()).usage, &reading(T + 5_000, 20.0)).unwrap();
            let core = core_at(dir.path());
            core.start_usage_history();
            let r = rows(&core);
            assert_eq!(r.len(), 2);
            assert_eq!(r[1].t_ms, T + 5_000);
            assert_eq!(r[1].seven_day_pct, Some(20.0));
        }

        #[test]
        fn get_usage_history_is_empty_when_history_never_started() {
            let dir = tempfile::tempdir().unwrap();
            let core = core_at(dir.path());
            let v = core.usage_history_view(&[], T);
            assert!(!v.recording);
            assert!(v.this_week.is_none() && v.last_week.is_none());
        }

        #[test]
        fn history_view_reports_recorded_week() {
            let dir = tempfile::tempdir().unwrap();
            let core = core_at(dir.path());
            core.start_usage_history();
            core.apply_usage(reading(T, 12.0));
            let v = core.usage_history_view(&[], T + 1000);
            assert!(v.recording);
            assert_eq!(v.recording_since_ms, Some(T));
            assert_eq!(v.this_week.unwrap().points.len(), 1);
        }

        /// The new account's week resets before the old one's, whose session is full.
        #[test]
        fn another_account_has_its_own_history_and_forecast() {
            use crate::usage_history::analysis::VerdictDto;
            const H: u64 = 3600;
            let at = |t: u64, five: (f64, u64), seven: (f64, u64)| {
                let win = |(pct, hours): (f64, u64)| {
                    Some(UsageWindow {
                        poll_only: false,
                        pct,
                        resets_at: Some(T / 1000 + hours * H),
                    })
                };
                Usage {
                    five_hour: win(five),
                    seven_day: win(seven),
                    observed_ms: t,
                    source: UsageSource::ClaudeCode,
                    no_session: false,
                }
            };
            let dir = tempfile::tempdir().unwrap();
            let core = core_at(dir.path());
            core.start_usage_history();
            core.set_usage_account(Some("old"));
            core.apply_usage(at(T, (100.0, 2), (11.0, 100)));
            let full = |v: &VerdictDto| matches!(v, VerdictDto::Reached { .. });
            assert!(full(&core.usage_history_view(&[], T).session_verdict));

            core.forget_account(T + 1_000);
            let v = core.usage_history_view(&[], T + 1_000);
            assert!(!full(&v.session_verdict) && v.this_week.is_none());
            // Whose reading this is is not known yet.
            core.apply_usage(at(T + 2_000, (6.0, 3), (32.0, 26)));
            assert!(rows(&core).is_empty());

            core.set_usage_account(Some("new"));
            core.apply_usage(at(T + 3_000, (7.0, 3), (32.0, 26)));
            let r = rows(&core);
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].five_hour_pct, Some(7.0));
            let v = core.usage_history_view(&[], T + 4_000);
            assert!(!full(&v.session_verdict));
            assert_eq!(v.this_week.unwrap().points[0].pct, 32.0);

            // Back to the first one: its history is still there.
            core.forget_account(T + 5_000);
            core.set_usage_account(Some("old"));
            assert_eq!(rows(&core)[0].five_hour_pct, Some(100.0));
        }

        #[test]
        fn no_session_limit_drops_its_forecast() {
            use crate::usage_history::analysis::VerdictDto;
            const H: u64 = 3600;
            let win = |pct: f64, hours: u64| {
                Some(UsageWindow {
                    poll_only: false,
                    pct,
                    resets_at: Some(T / 1000 + hours * H),
                })
            };
            let at = |t: u64, five: Option<UsageWindow>| Usage {
                no_session: five.is_none(),
                five_hour: five,
                seven_day: win(32.0, 100),
                observed_ms: t,
                source: UsageSource::ClaudeCode,
            };
            let dir = tempfile::tempdir().unwrap();
            let core = core_at(dir.path());
            core.start_usage_history();
            core.apply_usage(at(T, win(100.0, 2)));
            let v = core.usage_history_view(&[], T);
            assert!(matches!(v.session_verdict, VerdictDto::Reached { .. }));
            assert_eq!(v.five_hour_pct, Some(100.0));

            core.apply_usage(at(T + 60_000, None));
            let v = core.usage_history_view(&[], T + 60_000);
            assert_eq!(v.session_verdict, VerdictDto::NotEnoughData);
            assert_eq!(v.five_hour_pct, None);
            assert!(v.this_week.is_some());
        }

        #[test]
        fn heartbeat_records_when_idle() {
            let dir = tempfile::tempdir().unwrap();
            let core = core_at(dir.path());
            core.start_usage_history();
            core.apply_usage(reading(T, 12.0));
            core.usage_heartbeat(T + 60_000);
            assert_eq!(rows(&core).len(), 1, "nothing changed inside 10 minutes");
            core.usage_heartbeat(T + 600_000);
            let r = rows(&core);
            assert_eq!(r.len(), 2);
            assert_eq!(r[1].t_ms, T + 600_000, "heartbeat uses its own time");
        }
    }
}
