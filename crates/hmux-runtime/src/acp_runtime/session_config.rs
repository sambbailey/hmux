//! Session config: the model, effort and mode a tab starts with, the
//! owner's saved picks, and setting them on a live session.

use hmux_core::trust;

use super::*;

impl AcpRuntime {
    /// The mode, model and effort the tab's next session starts with (a ticket's
    /// config), in place of Settings' saved ones. Does not start the adapter.
    pub fn set_start_picks(&self, agent_id: &str, picks: subagents::StartPicks) {
        self.tabs()
            .entry(agent_id.to_string())
            .or_default()
            .start_picks = Some(picks);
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
        let sid = self.session_id(agent_id).ok_or(AcpError::UnknownAgent)?;
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id).ok_or(AcpError::UnknownAgent)?;
        match tab.state() {
            AcpTabState::Starting => return Err(AcpError::Busy),
            _ if tab.quiet || tab.reattaching => return Err(AcpError::Busy),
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
    pub fn set_model(&self, agent_id: &str, model: &str) -> Result<(), AcpError> {
        let (id, value) = {
            let tabs = self.tabs();
            let tab = tabs.get(agent_id).ok_or(AcpError::UnknownAgent)?;
            let unavailable = || AcpError::ModelUnavailable(model.to_string());
            let o = tab
                .config
                .iter()
                .find(|o| o.category.as_deref() == Some("model"))
                .ok_or_else(unavailable)?;
            let offered = |v: &str| o.options.iter().any(|c| c.value == v);
            let value = if offered(model) {
                model.to_string()
            } else {
                hmux_core::models::alias_for(model)
                    .filter(|a| offered(a))
                    .map(String::from)
                    .ok_or_else(unavailable)?
            };
            (o.id.clone(), value)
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
                tab.config = opts;
                self.0.sink.config_changed(agent_id, &tab.config);
            }
        }
    }

    pub(super) fn new_session(&self, agent_id: &str, tab: &mut Tab) {
        let cwd = self.cwd(agent_id);
        if let Some(conn) = tab.conn.as_mut() {
            Self::request(
                conn,
                "session/new",
                Pending::New,
                json!({"cwd": cwd, "mcpServers": self.mcp_servers(agent_id), "_meta": self.session_meta(agent_id)}),
            );
        }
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

    fn project_trusted(&self, agent_id: &str) -> bool {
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
    /// Cursor tab, the saved Cursor mode, on a brand-new session only (`fresh`).
    pub(super) fn set_mode(&self, agent_id: &str, tab: &mut Tab, fresh: bool) {
        if !self.is_claude(agent_id) {
            tab.cursor_defaults = fresh;
            return self.set_cursor_mode(agent_id, tab, fresh);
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

    /// Put a new Cursor session in the saved Cursor mode when the adapter
    /// offers it and the session isn't in it already; otherwise nothing is sent.
    /// Never touches a resumed session, and never reads Claude's mode.
    pub(super) fn set_cursor_mode(&self, agent_id: &str, tab: &mut Tab, fresh: bool) {
        let want = self.0.core.settings().cursor_mode;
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
        if let Some((text, files)) = tab.queued.take() {
            tab.next_origin = Some(std::mem::take(&mut tab.queued_origin));
            self.send_prompt(agent_id, tab, text, files);
        } else if !tab.hold_queue {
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

    /// The tab's context is known and below the auto-compact threshold again.
    pub(super) fn below_compact_threshold(&self, agent_id: &str) -> bool {
        let t = self.0.core.settings().auto_compact_threshold;
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.context_pct)
            .is_some_and(|p| p < t)
    }

    /// The auto-compact setting is on and the tab's context has reached its threshold.
    pub(super) fn auto_compact_due(&self, agent_id: &str) -> bool {
        let s = self.0.core.settings();
        // `/compact` is a Claude command: never sent to Cursor.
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
        if !self.is_claude(agent_id) {
            return Self::next_cursor_model(&s, tab);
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

    /// A new Cursor session's saved model, once: offered by the adapter and not
    /// already current. Cursor tabs never read Claude's `default_model`, and a
    /// resumed session keeps its own model.
    pub(super) fn next_cursor_model(
        s: &hmux_core::settings::Settings,
        tab: &mut Tab,
    ) -> Option<(String, String)> {
        if std::mem::replace(&mut tab.apply_model_tried, true) || !tab.cursor_defaults {
            return None;
        }
        let want = s.cursor_model.clone()?;
        let o = tab
            .config
            .iter()
            .find(|o| o.category.as_deref() == Some("model"))?;
        (o.current != want && o.options.iter().any(|c| c.value == want))
            .then(|| (o.id.clone(), want))
    }
}
