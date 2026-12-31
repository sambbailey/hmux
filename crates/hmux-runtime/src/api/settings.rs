//! Settings, usage and hook-install commands.

use hmux_core::full_run::{self, RunsSetting};
use hmux_core::machine_conf;
use serde::Deserialize;

use crate::agent_limits::AgentLimitsDto;
use crate::app_state::now_ms;
use crate::dto::{SettingsDto, UsageDto};
use crate::hooks_setup::{self, HooksStatus};
use crate::host::Host;
use crate::usage_history::analysis::UsageHistoryDto;
use crate::usage_poller::UsageStatusDto;

use super::NoArgs;

/// Latest plan usage, or `null` when none was ever observed.
pub fn get_usage<H: Host>(host: &H, _: NoArgs) -> Result<Option<UsageDto>, String> {
    Ok(host.state().usage().as_ref().map(UsageDto::from))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageHistoryArgs {
    pub day_bounds_ms: Vec<i64>,
}

/// Usage history for the History view: this/last week, burn per local day
/// (`day_bounds_ms` = local midnights computed by the UI) and the verdict.
pub fn get_usage_history<H: Host>(
    host: &H,
    a: UsageHistoryArgs,
) -> Result<UsageHistoryDto, String> {
    Ok(host.state().usage_history_view(&a.day_bounds_ms, now_ms()))
}

/// Poll state for the usage card ("next check in 4m").
pub fn get_usage_status<H: Host>(host: &H, _: NoArgs) -> Result<UsageStatusDto, String> {
    Ok(host.poller().status(now_ms()))
}

/// ↻ Refresh: ask for a usage check now. `Err("next check in Ns")` inside
/// the 30 s floor or during backoff.
pub fn refresh_usage<H: Host>(host: &H, _: NoArgs) -> Result<(), String> {
    host.poller().request_refresh(now_ms())
}

/// What the Codex and Grok Build accounts have left, as far as known.
pub fn get_agent_limits<H: Host>(host: &H, _: NoArgs) -> Result<Vec<AgentLimitsDto>, String> {
    Ok(host.state().agent_limits.current())
}

/// How busy this machine is and which tab makes it so; `null` where it
/// cannot be read.
pub fn machine_stats<H: Host>(
    host: &H,
    _: NoArgs,
) -> Result<Option<crate::machine::MachineStatsDto>, String> {
    Ok(crate::machine::machine_stats(host.state()))
}

#[derive(Debug, Deserialize)]
pub struct AgentLimitsArgs {
    pub agent: String,
}

/// ↻ Refresh in a Codex or Grok Build tab.
pub fn refresh_agent_limits<H: Host>(host: &H, a: AgentLimitsArgs) -> Result<(), String> {
    host.state()
        .agent_limits
        .request_refresh(&a.agent, now_ms())
}

#[derive(Debug, Deserialize)]
pub struct CardOpenArgs {
    pub open: bool,
}

/// The usage card opened/closed; open counts as foreground for polling.
pub fn set_usage_card_open<H: Host>(host: &H, a: CardOpenArgs) -> Result<(), String> {
    host.poller().set_card_open(a.open);
    Ok(())
}

/// Context windows terminal Claude tabs reported, by model id (date
/// suffix dropped): what Settings › Context window's Auto uses.
pub fn get_context_windows<H: Host>(
    host: &H,
    _: NoArgs,
) -> Result<std::collections::BTreeMap<String, u64>, String> {
    Ok(crate::app_state::lock(&host.state().context_windows)
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .collect())
}

/// This machine's number of full test runs at once (`HMUX_FULL_RUNS`).
pub fn get_full_runs<H: Host>(_: &H, _: NoArgs) -> Result<RunsSetting, String> {
    Ok(full_run::setting())
}

#[derive(Debug, Deserialize)]
pub struct FullRunsArgs {
    pub runs: usize,
}

/// Save the number of full runs at once in machine.conf, keeping the rest of
/// the file. Refused while hmux's own environment sets it.
pub fn set_full_runs<H: Host>(_: &H, a: FullRunsArgs) -> Result<RunsSetting, String> {
    if !(1..=full_run::MAX_RUNS).contains(&a.runs) {
        return Err(format!(
            "full runs at once must be 1 to {}",
            full_run::MAX_RUNS
        ));
    }
    if machine_conf::env_value(full_run::RUNS_ENV).is_some() {
        return Err(format!(
            "{} is set in hmux's environment",
            full_run::RUNS_ENV
        ));
    }
    let path = machine_conf::path().ok_or("no home folder for machine.conf")?;
    full_run::save_limit(&path, a.runs).map_err(|e| format!("{e:#}"))?;
    Ok(full_run::setting())
}

pub fn get_settings<H: Host>(host: &H, _: NoArgs) -> Result<SettingsDto, String> {
    Ok(host.state().settings())
}

#[derive(Debug, Deserialize)]
pub struct UpdateSettingsArgs {
    pub settings: SettingsDto,
}

/// Validate (font 10–20, flags ≤500 chars on one line; flags trimmed), save
/// atomically, apply, and emit `settings-changed` with the saved settings.
/// Toggling `hmuxStatusline` installs/uninstalls hmux's Claude Code
/// statusLine first (refused in dev builds; then nothing is saved).
/// Invalid input → `Err(message)`, nothing saved. Running agents are never
/// restarted; new flags apply to the next spawn/restart.
pub fn update_settings<H: Host>(host: &H, a: UpdateSettingsArgs) -> Result<SettingsDto, String> {
    let state = host.state();
    let settings = a.settings;
    let backup = state.paths.statusline_backup.clone();
    // The opt-in Claude skill is installed first and put back if saving fails.
    let skill_was = state.settings().hmux_skill;
    let skill_toggled = skill_was != settings.hmux_skill;
    if skill_toggled {
        crate::claude_skill_setup::apply_for(crate::FLAVOR, settings.hmux_skill)
            .map_err(|e| format!("{e:#}"))?;
    }
    let saved = state
        .update_settings_with(settings, |enabled| {
            crate::statusline_setup::apply_for(crate::FLAVOR, &backup, enabled).map(|_| ())
        })
        .map_err(|e| {
            if skill_toggled {
                let _ = crate::claude_skill_setup::apply_for(crate::FLAVOR, skill_was);
            }
            format!("{e:#}")
        })?;
    host.emit(
        "settings-changed",
        serde_json::to_value(&saved).map_err(|e| e.to_string())?,
    );
    Ok(saved)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionArgs {
    /// The app's install id, as in its tabs' `run_on`.
    pub app_id: String,
    pub auto_compact: bool,
    pub auto_compact_threshold: u8,
    pub context_window: Option<u64>,
}

/// An app tells a server it uses when its Claude compacts (see
/// [`CoreState::set_compaction`](crate::app_state::CoreState::set_compaction)).
pub fn set_compaction<H: Host>(host: &H, a: CompactionArgs) -> Result<(), String> {
    let said = crate::app_state::Compaction {
        auto_compact: a.auto_compact,
        auto_compact_threshold: a.auto_compact_threshold,
        context_window: a.context_window,
    };
    let saved = host
        .state()
        .set_compaction(&a.app_id, said)
        .map_err(|e| format!("{e:#}"))?;
    if let Some(saved) = saved {
        let saved = serde_json::to_value(saved).map_err(|e| e.to_string())?;
        host.emit("settings-changed", saved);
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct DarkArgs {
    pub dark: bool,
}

/// The UI reports whether the OS appearance is dark. Used when the theme
/// setting is `system`, so new Claude Code tabs launch with a matching theme.
pub fn set_system_dark<H: Host>(host: &H, a: DarkArgs) -> Result<(), String> {
    host.state().set_system_dark(a.dark);
    Ok(())
}

pub fn hooks_status<H: Host>(_: &H, _: NoArgs) -> Result<HooksStatus, String> {
    Ok(hooks_setup::status_for(crate::FLAVOR))
}

/// Re-run the hook installer (forced), then report the status. Refused in
/// dev builds, which never touch Claude Code's settings.
pub fn reinstall_hooks<H: Host>(_: &H, _: NoArgs) -> Result<HooksStatus, String> {
    hooks_setup::install_for(crate::FLAVOR, true).map_err(|e| format!("{e:#}"))?;
    Ok(hooks_setup::status_for(crate::FLAVOR))
}
