//! Session config: the model, effort and mode a tab starts with, the
//! owner's saved picks, and setting them on a live session.

use hmux_core::{claude_window, trust};

use super::*;
use crate::app_state::Compaction;

fn model_option(tab: &Tab) -> Option<&AcpConfigOption> {
    tab.config
        .iter()
        .find(|o| o.category.as_deref() == Some("model"))
}

/// The model option's id and its value for `model` (an id or family alias).
fn offered_model(tab: &Tab, model: &str) -> Result<(String, String), AcpError> {
    let unavailable = || AcpError::ModelUnavailable(model.to_string());
    let o = model_option(tab).ok_or_else(unavailable)?;
    let offered = |v: &str| o.options.iter().any(|c| c.value == v);
    let value = if offered(model) {
        model.to_string()
    } else {
        hmux_core::models::alias_for(model)
            .filter(|a| offered(a))
            .map(String::from)
            .ok_or_else(unavailable)?
    };
    Ok((o.id.clone(), value))
}

impl AcpRuntime {
    /// The mode, model and effort the tab's next session starts with (a ticket's
    /// config), in place of Settings' saved ones. Does not start the adapter.
    pub fn set_start_picks(&self, agent_id: &str, picks: subagents::StartPicks) {
        self.tabs()
            .entry(agent_id.to_string())
            .or_default()
            .start_picks = Some(picks);
    }

    /// After a restart, fill the start picks the tab has lost. A pick already
    /// made stays. Starts and sends nothing.
    pub fn restore_start_picks(&self, agent_id: &str, picks: subagents::StartPicks) {
        if !self.in_store(agent_id) {
            return;
        }
        let mut tabs = self.tabs();
        let tab = tabs.entry(agent_id.to_string()).or_default();
        let kept = tab.start_picks.get_or_insert_with(Default::default);
        kept.mode = kept.mode.take().or(picks.mode);
        kept.model = kept.model.take().or(picks.model);
        kept.effort = kept.effort.take().or(picks.effort);
    }

    fn in_store(&self, agent_id: &str) -> bool {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .is_some()
    }

    /// One start pick (`model`, `thought_level` or `mode`) made in a tab's
    /// footer before its adapter has started; the others stay as they were.
    pub fn set_start_pick(
        &self,
        agent_id: &str,
        category: &str,
        value: &str,
    ) -> Result<(), AcpError> {
        let mut tabs = self.tabs();
        let tab = tabs.entry(agent_id.to_string()).or_default();
        if tab.conn.is_some() {
            return Err(AcpError::Busy);
        }
        let picks = tab.start_picks.get_or_insert_with(Default::default);
        let slot = match category {
            "model" => &mut picks.model,
            "thought_level" => &mut picks.effort,
            "mode" => &mut picks.mode,
            _ => return Err(AcpError::UnknownAgent),
        };
        *slot = Some(value.to_string());
        if category == "mode" {
            tab.allowed.forget();
        }
        Ok(())
    }

    /// Ask the adapter to set a config option (model, effort). The new list
    /// arrives with the response and as a `config_option_update`. `remember`:
    /// an accepted mode or effort also becomes the saved default (a keyboard
    /// cycle passes false so stepping through values doesn't rewrite it).
    pub fn set_config(
        &self,
        agent_id: &str,
        config_id: &str,
        value: &str,
        remember: bool,
    ) -> Result<(), AcpError> {
        if config_id == "mode" && self.is_local(agent_id) {
            // hmux's mode, not OpenCode's Build/Plan.
            return self.pick_local_mode(agent_id, value);
        }
        if config_id == "model" && self.is_local(agent_id) {
            return self.pick_local(agent_id, value);
        }
        let sid = self.session_id(agent_id).ok_or(AcpError::UnknownAgent)?;
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id).ok_or(AcpError::UnknownAgent)?;
        if tab.state() == AcpTabState::Starting || tab.quiet || tab.reattaching {
            return Err(AcpError::Busy);
        }
        let of = |c: &AcpConfigOption| c.id == config_id && c.category.as_deref() == Some("mode");
        if tab.config.iter().any(of) {
            // Also while the pick waits for the turn to end.
            tab.allowed.forget();
        }
        match tab.state() {
            AcpTabState::Running
            | AcpTabState::Permission { .. }
            | AcpTabState::Question { .. } => {
                // Mid-turn: the pick waits (the latest per option) and goes out when the turn ends.
                tab.held_picks.retain(|(id, _, _)| id != config_id);
                tab.held_picks
                    .push((config_id.to_string(), value.to_string(), remember));
                return Ok(());
            }
            _ => {}
        }
        self.send_pick(tab, &sid, config_id, value, remember);
        Ok(())
    }

    /// Switch the tab to `model` (an id or family alias, resolved against what
    /// the adapter offers like the start pick is) and make it the tab's start
    /// pick so a restart keeps it. Held until the turn ends if one is running.
    /// A Claude tab with no adapter only stores the start pick, for its next
    /// session; a model an earlier adapter didn't offer is still refused.
    pub fn set_model(&self, agent_id: &str, model: &str) -> Result<(), AcpError> {
        // Both read the store, so before the tabs lock.
        let can_wait = self.in_store(agent_id) && self.is_claude(agent_id);
        let (id, value) = {
            let mut tabs = self.tabs();
            let connected = tabs.get(agent_id).is_some_and(|t| t.conn.is_some());
            if can_wait && !connected {
                let tab = tabs.entry(agent_id.to_string()).or_default();
                if model_option(tab).is_some() {
                    offered_model(tab, model)?;
                }
                tab.start_picks.get_or_insert_with(Default::default).model =
                    Some(model.to_string());
                return Ok(());
            }
            let tab = tabs.get(agent_id).ok_or(AcpError::UnknownAgent)?;
            offered_model(tab, model)?
        };
        self.set_config(agent_id, &id, &value, true)?;
        // Only a pick the adapter accepted becomes the start pick a restart reuses.
        if let Some(tab) = self.tabs().get_mut(agent_id) {
            tab.start_picks.get_or_insert_with(Default::default).model = Some(model.to_string());
        }
        Ok(())
    }

    /// Send one pick to the adapter (the tab is idle and connected).
    pub(super) fn send_pick(
        &self,
        tab: &mut Tab,
        sid: &str,
        config_id: &str,
        value: &str,
        remember: bool,
    ) {
        let category = tab
            .config
            .iter()
            .find(|o| o.id == config_id)
            .and_then(|o| o.category.clone());
        let Some(conn) = tab.conn.as_mut() else {
            return;
        };
        tab.picks.push_back(
            category
                .filter(|c| matches!(c.as_str(), "mode" | "thought_level"))
                .map(|c| (c, value.to_string(), remember)),
        );
        Self::request(
            conn,
            "session/set_config_option",
            Pending::SetConfig,
            json!({"sessionId": sid, "configId": config_id, "value": value}),
        );
    }

    /// Send the picks made during the turn that just ended.
    pub(super) fn flush_held_picks(&self, agent_id: &str, tab: &mut Tab) {
        let held = std::mem::take(&mut tab.held_picks);
        if held.is_empty() {
            return;
        }
        let Some(sid) = self.session_id(agent_id) else {
            return;
        };
        for (id, value, remember) in held {
            self.send_pick(tab, &sid, &id, &value, remember);
        }
    }

    pub(super) fn apply_config(&self, agent_id: &str, tab: &mut Tab, v: &Value) {
        if let Some(opts) = AcpConfigOption::parse_all(v) {
            if opts != tab.config {
                let before = remote_names::mode(tab).to_string();
                tab.config = opts;
                // A session that starts goes through its own mode to the tab's.
                if tab.state() != AcpTabState::Starting && remote_names::mode(tab) != before {
                    tab.allowed.forget();
                }
                self.0.sink.config_changed(agent_id, &tab.config);
            }
        }
    }

    pub(super) fn new_session(&self, agent_id: &str, tab: &mut Tab) {
        if let Some(conn) = tab.conn.as_mut() {
            Self::request(
                conn,
                "session/new",
                Pending::New,
                self.session_params(agent_id, true),
            );
        }
    }

    /// The params of `session/new` (`new`) or `session/load`, without the
    /// latter's `sessionId`. A Codex or Grok chat that is told to queue full
    /// test runs gets the rule through its own system-prompt addition: Codex's
    /// `systemPrompt` in append mode, Grok's `_meta.rules` (new sessions only).
    pub(super) fn session_params(&self, agent_id: &str, new: bool) -> Value {
        let mut params = json!({
            "cwd": self.cwd(agent_id),
            "mcpServers": self.mcp_servers(agent_id),
            "_meta": self.session_meta(agent_id),
        });
        if !self.told_to_queue(agent_id) {
            return params;
        }
        let agent = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref().map(|i| i.agent.clone()))
            .unwrap_or_default();
        let rule = hmux_core::full_run::chat_rule();
        match agent.as_str() {
            "codex" => {
                params["systemPrompt"] =
                    json!({"mode": "append", "content": [{"type": "text", "text": rule}]});
            }
            "grok" if new => {
                if !params["_meta"].is_object() {
                    params["_meta"] = json!({});
                }
                params["_meta"]["rules"] = json!(rule);
            }
            _ => {}
        }
        params
    }

    /// Which Claude Code settings the agent's session loads: none with "Use
    /// default settings" off, else the owner's, and the project's own only when
    /// the owner trusts it (its hooks run commands; its rules allow tools).
    pub(super) fn setting_sources(&self, agent_id: &str) -> &'static [&'static str] {
        if !self.0.core.settings().use_default_settings {
            &[]
        } else if self.project_trusted(agent_id) {
            &["user", "project", "local"]
        } else {
            &["user"]
        }
    }

    pub(super) fn project_trusted(&self, agent_id: &str) -> bool {
        // The owner's answer for the project covers the worktrees hmux makes of it.
        let by_owner = {
            let store = lock(&self.0.core.store);
            store
                .agent(&AgentId(agent_id.to_string()))
                .and_then(|a| store.workspace(&a.workspace_id))
                .is_some_and(|w| w.trusted)
        };
        by_owner
            || self
                .agent_cwd(agent_id)
                .is_some_and(|cwd| trust::is_trusted(self.0.home.as_deref(), &cwd))
    }

    /// Switch the starting session to Manual when it may be in a mode an
    /// untrusted project chose: the adapter follows the project's own
    /// `permissions.defaultMode` whatever setting sources it is given. Manual
    /// and Plan stay as they are, so this never loosens a session. True when
    /// the switch was sent.
    pub(super) fn leave_project_mode(&self, agent_id: &str, tab: &mut Tab) -> bool {
        let current = tab
            .config
            .iter()
            .find(|o| o.category.as_deref() == Some("mode"))
            .map(|o| o.current.as_str());
        if tab.left_project_mode || matches!(current, Some("default" | "plan")) {
            return false;
        }
        let sets_mode = self
            .agent_cwd(agent_id)
            .is_some_and(|cwd| trust::project_sets_mode(&cwd));
        if !sets_mode || self.project_trusted(agent_id) {
            return false;
        }
        let (Some(sid), Some(conn)) = (self.session_id(agent_id), tab.conn.as_mut()) else {
            return false;
        };
        tab.left_project_mode = true;
        Self::request(
            conn,
            "session/set_mode",
            Pending::SetMode,
            json!({"sessionId": sid, "modeId": "default"}),
        );
        true
    }

    /// Start the session in the saved mode: Claude's for a Claude tab; for a
    /// Codex or Grok tab, that agent's saved mode, on a brand-new session only (`fresh`).
    pub(super) fn set_mode(&self, agent_id: &str, tab: &mut Tab, fresh: bool) {
        if !self.is_claude(agent_id) {
            tab.fresh_defaults = fresh;
            return self.set_own_mode(agent_id, tab, fresh);
        }
        let Some(sid) = self.session_id(agent_id) else {
            return;
        };
        tab.left_project_mode = false;
        let picked = tab.start_picks.as_ref().and_then(|p| p.mode.clone());
        let mode = match picked {
            Some(m) => m,
            // Claude Code's own default mode stands, unless an untrusted project chose it.
            None if self.0.core.settings().use_default_settings => {
                if !self.leave_project_mode(agent_id, tab) {
                    self.mode_set(agent_id, tab);
                }
                return;
            }
            None => self.0.core.settings().claude_mode,
        };
        if let Some(conn) = tab.conn.as_mut() {
            Self::request(
                conn,
                "session/set_mode",
                Pending::SetMode,
                json!({"sessionId": sid, "modeId": mode}),
            );
        }
    }

    /// The saved model and mode of a Codex or Grok tab's agent.
    fn own_defaults(&self, agent_id: &str) -> (Option<String>, String) {
        let s = self.0.core.settings();
        let agent = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref().map(|i| i.agent.clone()));
        match agent.as_deref() {
            Some("codex") => (s.codex_model, s.codex_mode),
            Some("grok") => (s.grok_model, s.grok_mode),
            _ => (None, String::new()),
        }
    }

    /// Put a new Codex or Grok session in its agent's saved mode when the adapter
    /// offers it and the session isn't in it already; otherwise nothing is sent.
    /// Never touches a resumed session, and never reads Claude's mode.
    pub(super) fn set_own_mode(&self, agent_id: &str, tab: &mut Tab, fresh: bool) {
        let (_, want) = self.own_defaults(agent_id);
        let differs = fresh
            && tab
                .config
                .iter()
                .find(|o| o.category.as_deref() == Some("mode"))
                .is_some_and(|o| o.current != want && o.options.iter().any(|c| c.value == want));
        let (Some(sid), true) = (self.session_id(agent_id), differs) else {
            return self.mode_set(agent_id, tab);
        };
        let Some(conn) = tab.conn.as_mut() else {
            return self.mode_set(agent_id, tab);
        };
        Self::request(
            conn,
            "session/set_mode",
            Pending::SetMode,
            json!({"sessionId": sid, "modeId": want}),
        );
    }

    /// The session's mode is settled: ready, and send what was typed meanwhile.
    pub(super) fn mode_set(&self, agent_id: &str, tab: &mut Tab) {
        tab.apply_model_tried = false;
        tab.apply_effort_tried = false;
        self.apply_next(agent_id, tab);
    }

    /// Set the next remembered pick (model, then effort) or, when none is left,
    /// finish starting. One at a time: the effort list depends on the model.
    pub(super) fn apply_next(&self, agent_id: &str, tab: &mut Tab) {
        if let (Some(sid), Some((id, value))) = (
            self.session_id(agent_id),
            self.next_saved_set(agent_id, tab),
        ) {
            if let Some(conn) = tab.conn.as_mut() {
                Self::request(
                    conn,
                    "session/set_config_option",
                    Pending::ApplyConfig,
                    json!({"sessionId": sid, "configId": id, "value": value}),
                );
                return;
            }
        }
        self.start_ready(agent_id, tab);
    }

    pub(super) fn start_ready(&self, agent_id: &str, tab: &mut Tab) {
        self.set_state(agent_id, tab, AcpTabState::Ready);
        if tab.parent.is_none() {
            // Wake-ups held while this lead was stopped or starting are due now.
            self.mark_due(agent_id);
        }
        if !self.send_queued(agent_id, tab) && !tab.hold_queue {
            self.send_next(agent_id, tab);
        }
    }

    /// A mode, model or effort picked in a tab becomes what new, restarted and
    /// rolled-over tabs start with.
    pub(super) fn save_pick(&self, category: &str, value: &str) {
        let cur = self.0.core.settings();
        if cur.use_default_settings {
            return;
        }
        let mut next = cur.clone();
        match category {
            "mode" => next.claude_mode = value.to_string(),
            "thought_level" => next.claude_effort = Some(value.to_string()),
            _ => return,
        }
        if next == cur {
            return;
        }
        match self.0.core.update_settings(next) {
            Ok(saved) => self.0.sink.settings_changed(&saved),
            Err(e) => eventlog::log(format!("saving claude {category} {value} failed: {e:#}")),
        }
    }

    /// Grok reports the tokens in its context, not the share: work that out from
    /// the current model's window.
    pub(super) fn own_context(&self, agent_id: &str, tab: &Tab) {
        let model = tab
            .config
            .iter()
            .find(|o| o.category.as_deref() == Some("model"));
        let size = model.and_then(|o| tab.windows.get(&o.current));
        if let (Some(used), Some(&size)) = (tab.tokens_used, size) {
            self.context_used(agent_id, used, size);
        }
    }

    /// What a `usage_update`'s tokens are a share of. Other agents report their
    /// own window. The Claude adapter reports the model's (1M until Claude says
    /// otherwise), and may report the maximum rather than the plan's, so one a
    /// terminal tab saw for the model wins; Claude compacts in a window of that.
    pub(super) fn context_size(&self, agent_id: &str, u: &Value) -> Option<f64> {
        let reported = u["size"].as_f64();
        if !self.is_claude(agent_id) {
            return reported;
        }
        let model = u.pointer("/_meta/_claude~1model").and_then(Value::as_str);
        let picked = self.compaction(agent_id).context_window;
        let window = model
            .and_then(|m| self.0.core.context_window(m))
            .or(reported.map(|s| s as u64))
            .or(picked)
            .filter(|w| *w > 0)?;
        let used = u["used"].as_f64().unwrap_or_default() as u64;
        let files = self.claude_settings_files(agent_id);
        let size = claude_window::in_use(&files, model, window, used, picked);
        Some(size as f64)
    }

    /// The settings files the tab's Claude session loads, lowest first.
    fn claude_settings_files(&self, agent_id: &str) -> Vec<PathBuf> {
        let user = lock(&self.0.core.claude_dir).clone();
        let project = self.agent_cwd(agent_id);
        self.setting_sources(agent_id)
            .iter()
            .filter_map(|source| match *source {
                "user" => user.as_ref().map(|d| d.join("settings.json")),
                "project" => project.as_ref().map(|d| d.join(".claude/settings.json")),
                "local" => project
                    .as_ref()
                    .map(|d| d.join(".claude/settings.local.json")),
                _ => None,
            })
            .collect()
    }

    /// Tell the app how full the tab's context is.
    pub(super) fn context_used(&self, agent_id: &str, used: f64, size: f64) {
        if size > 0.0 && used.is_finite() {
            let pct = used / size * 100.0;
            if let Some(ev) = crate::agent_model::apply_context(&self.0.core, agent_id, pct) {
                self.0.sink.context_changed(ev);
            }
        }
    }

    /// When the tab's Claude compacts: as the Mac that runs it is set.
    fn compaction(&self, agent_id: &str) -> Compaction {
        let app = self.run_on(agent_id).map(|r| r.app_id);
        self.0.core.compaction_for(app.as_deref())
    }

    /// The tab's context is known and below the auto-compact threshold again.
    pub(super) fn below_compact_threshold(&self, agent_id: &str) -> bool {
        let t = self.compaction(agent_id).auto_compact_threshold;
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.context_pct)
            .is_some_and(|p| p < t)
    }

    /// The auto-compact setting is on and the tab's context has reached its threshold.
    pub(super) fn auto_compact_due(&self, agent_id: &str) -> bool {
        let s = self.compaction(agent_id);
        // `/compact` is a Claude command: never sent to Codex or Grok.
        if !s.auto_compact || !self.is_claude(agent_id) {
            return false;
        }
        let pct = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.context_pct);
        pct.is_some_and(|p| p >= s.auto_compact_threshold)
    }

    /// The next remembered model/effort to set: offered by the adapter (as of
    /// now) and not already current.
    pub(super) fn next_saved_set(&self, agent_id: &str, tab: &mut Tab) -> Option<(String, String)> {
        let s = self.0.core.settings();
        if self.is_local(agent_id) {
            // The tab's own model, also on a resumed session: OpenCode may have moved.
            if std::mem::replace(&mut tab.apply_model_tried, true) {
                return None;
            }
            let want = format!("{}{}", super::local::PROVIDER, self.local_model(agent_id)?);
            let o = tab
                .config
                .iter()
                .find(|o| o.category.as_deref() == Some("model"))?;
            return (o.current != want).then(|| (o.id.clone(), want));
        }
        if !self.is_claude(agent_id) {
            return Self::next_own_model(self.own_defaults(agent_id).0, tab);
        }
        // With the owner's Claude Code setup in use, its own effort stands.
        let remembered_effort = if s.use_default_settings {
            None
        } else {
            s.claude_effort
        };
        let (saved_model, saved_effort) = match &tab.start_picks {
            Some(p) => (
                p.model.clone().or(s.default_model),
                p.effort.clone().or(remembered_effort),
            ),
            None => (s.default_model, remembered_effort),
        };
        let pick =
            |tried: &mut bool, category: &str, saved: Option<String>| -> Option<(String, String)> {
                if std::mem::replace(tried, true) {
                    return None;
                }
                let want = saved?;
                let o = tab
                    .config
                    .iter()
                    .find(|o| o.category.as_deref() == Some(category))?;
                let offered = |v: &str| o.options.iter().any(|c| c.value == v);
                // The default model is a terminal-style id or alias; the adapter lists its own
                // values, so fall back from the exact id to its family alias (`claude-sonnet-5-5` -> `sonnet`).
                let want = if offered(&want) {
                    want
                } else {
                    hmux_core::models::alias_for(&want)
                        .filter(|a| offered(a))
                        .map(String::from)?
                };
                (o.current != want).then(|| (o.id.clone(), want))
            };
        let mut model_tried = tab.apply_model_tried;
        let mut effort_tried = tab.apply_effort_tried;
        let found = pick(&mut model_tried, "model", saved_model)
            .or_else(|| pick(&mut effort_tried, "thought_level", saved_effort));
        tab.apply_model_tried = model_tried;
        tab.apply_effort_tried = effort_tried;
        found
    }

    /// A new Codex or Grok session's saved model, once: offered by the adapter and
    /// not already current. These tabs never read Claude's `default_model`, and a
    /// resumed session keeps its own model, unless its account can't use it.
    pub(super) fn next_own_model(saved: Option<String>, tab: &mut Tab) -> Option<(String, String)> {
        if std::mem::replace(&mut tab.apply_model_tried, true) {
            return None;
        }
        let replacement = tab.replace_model.take();
        let o = tab
            .config
            .iter()
            .find(|o| o.category.as_deref() == Some("model"))?;
        let want = saved
            .filter(|w| tab.fresh_defaults && o.options.iter().any(|c| c.value == *w))
            .filter(|w| replacement.is_none() || *w != o.current)
            .or(replacement)?;
        (o.current != want).then(|| (o.id.clone(), want))
    }
}
