//! Starting, stopping, reloading and forgetting a tab's adapter.

use super::*;

impl AcpRuntime {
    /// Start a tab's adapter just to load its stored conversation (after an
    /// app relaunch), without sending anything to the model. A fresh Codex or Grok tab
    /// starts too, to report its models. False when there is nothing to start
    /// or the adapter already runs.
    pub fn resume(&self, agent_id: &str) -> bool {
        self.try_resume(agent_id).unwrap_or(false)
    }

    /// [`AcpRuntime::resume`] that says why a Local tab can't start, for the
    /// tab to show.
    pub fn try_resume(&self, agent_id: &str) -> Result<bool, AcpError> {
        // A Codex or Grok tab with no session yet still starts on open, like Zed's thread: its
        // model list comes from the adapter, so the picker needs it before a first message.
        // Claude tabs stay lazy: their adapter (and a session on disk) wait for a prompt.
        if self.session_id(agent_id).is_none() && self.is_claude(agent_id) {
            return Ok(false);
        }
        let Some(cwd) = self.agent_cwd(agent_id) else {
            return Ok(false);
        };
        // A Local OpenCode is set up from what Ollama says: not without it.
        if self.is_local(agent_id) {
            self.local_models()?;
        }
        let mut tabs = self.tabs();
        // Under the tabs lock: a stop of everything then finds what starts here.
        if self.0.core.quiet() {
            return Ok(false);
        }
        let tab = tabs.entry(agent_id.to_string()).or_default();
        self.adopt_parent(agent_id, tab);
        if tab.conn.is_some() || tab.state() != AcpTabState::NotStarted {
            return Ok(false);
        }
        let gen = self.start(agent_id, tab);
        drop(tabs);
        self.launch(agent_id, gen, &cwd);
        // A tab the owner stopped runs again once opened: it no longer shows Stopped.
        // One stopped with all others only shows its conversation until the owner writes.
        let stopped = !self.0.core.holds_agent(agent_id)
            && lock(&self.0.core.store)
                .agent(&AgentId(agent_id.to_string()))
                .is_some_and(|a| a.status == Status::Stopped);
        if stopped {
            self.set_status(agent_id, Status::Idle, "resumed", true);
        }
        Ok(true)
    }

    /// Get the tab ready for a fresh adapter, under the tabs lock: it shows
    /// Starting and expects the launch this returns. The caller then drops the
    /// lock and runs [`AcpRuntime::launch`] with it.
    #[must_use]
    pub(super) fn start(&self, agent_id: &str, tab: &mut Tab) -> u64 {
        // A connection can outlive its usefulness (not logged in): end it first.
        Self::kill(agent_id, tab);
        tab.turn_origin = None;
        // A fresh adapter runs no turn: a saved one from an adapter that is gone is moot.
        self.save_turn(agent_id, None);
        // What was in flight to the old adapter may never have reached it: owed again.
        self.restore_in_flight(agent_id);
        tab.owner_stopped = false;
        self.lose_work(agent_id, tab);
        // A new adapter: the old one's request ids mean nothing to it.
        self.drop_asked(agent_id, tab, "it stopped before it answered");
        self.with_info(agent_id, |i| i.asked.clear());
        self.restore_queue(agent_id, tab);
        for q in &mut tab.queue {
            q.request = None;
        }
        tab.reconnected = false;
        // A replay cut short (no live marker) must not leave a fresh adapter quiet.
        tab.quiet = false;
        tab.permissions.clear();
        tab.stderr.clear();
        tab.reattaches = 0;
        let gen = self.next_gen();
        tab.launching = Some(gen);
        self.set_state(agent_id, tab, AcpTabState::Starting);
        gen
    }

    /// Launch the adapter for the start that returned `gen` and send
    /// `initialize`; the reader takes it from there. A tmux host's launch runs
    /// tmux and waits on its socket, so it never holds the tabs lock. If the tab
    /// was stopped, removed or started again meanwhile, the new adapter is ended.
    pub(super) fn launch(&self, agent_id: &str, gen: u64, cwd: &Path) {
        let one = self.launch_lock(agent_id);
        let _one_at_a_time = self.held(&one);
        let acp_agent = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref().map(|i| i.agent.clone()))
            .unwrap_or_else(|| "claude".to_string());
        // A Local tab's OpenCode is configured for the tab's model.
        let local = acp_agent == "local";
        let acp_agent = if local {
            self.local_launch(agent_id)
        } else {
            acp_agent
        };
        let run_on = self.run_on(agent_id).is_some();
        let launched = if run_on {
            // A fresh token for the Mac that joins this bridge.
            self.issue_token(agent_id);
            self.launch_bridge(agent_id, cwd)
        } else {
            (self.0.launcher)(agent_id, cwd, &acp_agent)
        };
        let mut tabs = self.tabs();
        let Some(tab) = tabs.get_mut(agent_id).filter(|t| t.launching == Some(gen)) else {
            // Nobody wants this adapter any more. The lock above keeps any newer
            // launch for the agent from starting until it is gone.
            if let Ok(mut sp) = launched {
                (sp.kill)();
            }
            eventlog::log(format!(
                "acp {agent_id} launch gen {gen} dropped (stopped meanwhile)"
            ));
            return;
        };
        tab.launching = None;
        tab.local_launched = local.then(|| acp_agent.clone());
        match launched {
            Ok(sp) => {
                let mut conn = Conn {
                    gen,
                    stdin: sp.stdin,
                    kill: sp.kill,
                    next_id: 0,
                    pending: HashMap::new(),
                    load_supported: false,
                    steering: false,
                    prompt_queueing: false,
                    stopping: false,
                    persistent: sp.persistent,
                    host_pid: sp.host_pid,
                    plan: Default::default(),
                    held: Vec::new(),
                    given: Vec::new(),
                };
                Self::request(
                    &mut conn,
                    "initialize",
                    Pending::Initialize,
                    json!({
                        "protocolVersion": 1,
                        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false, "elicitation": {"form": {}}},
                        "clientInfo": {"name": "hmux", "version": env!("CARGO_PKG_VERSION")},
                    }),
                );
                tab.conn = Some(conn);
                tab.never_joined = false;
                tab.bridge_run = gen;
                if run_on {
                    self.watch_for_join(agent_id, gen);
                }
                eventlog::log(format!("acp {agent_id} start gen {gen}"));
                self.spawn_readers(agent_id, gen, sp.stdout, sp.stderr, Resume::Fresh);
            }
            Err(e) => {
                eventlog::log(format!("acp {agent_id} launch failed: {e}"));
                tab.queued = None;
                let state = match e {
                    LaunchError::ClaudeNotInstalled => AcpTabState::ClaudeNotInstalled,
                    LaunchError::CodexNotInstalled => AcpTabState::CodexNotInstalled,
                    LaunchError::GrokNotInstalled => AcpTabState::GrokNotInstalled,
                    LaunchError::OpenCodeNotInstalled => AcpTabState::OpenCodeNotInstalled,
                    LaunchError::AdapterMissing(_) => AcpTabState::Crashed {
                        stderr_tail: e.to_string(),
                    },
                };
                self.set_state(agent_id, tab, state);
            }
        }
    }

    /// The process of a tab's adapter; `None` while none runs.
    pub fn host_pid(&self, agent_id: &str) -> Option<u32> {
        let tabs = self.tabs();
        let pid = tabs.get(agent_id)?.conn.as_ref()?.host_pid;
        (pid > 0).then_some(pid)
    }

    /// End the adapter (Stop, Restart); the conversation stays until the
    /// next start replays or replaces it.
    pub fn stop(&self, agent_id: &str) {
        self.stop_then(agent_id, || {});
    }

    /// [`Self::stop`], running `after` while the tabs lock is still held.
    pub(super) fn stop_then(&self, agent_id: &str, after: impl FnOnce()) {
        self.0.core.forget_revival(agent_id);
        // Stopping a lead blocked in a foreground call ends that subagent turn too.
        self.cancel_foreground_subs(agent_id);
        {
            let mut tabs = self.tabs();
            match tabs.get_mut(agent_id) {
                Some(tab) => {
                    self.stop_tab(agent_id, tab);
                    // A stopped lead stays stopped: only the owner starts it again.
                    tab.owner_stopped = tab.parent.is_none();
                    // A quit stops plain adapters too: that is not the owner's Stop.
                    if !self
                        .0
                        .subs
                        .detached
                        .load(std::sync::atomic::Ordering::SeqCst)
                    {
                        self.drop_work(agent_id, tab);
                    }
                }
                // Never opened since hmux started: a host may still run for it.
                None => self.kill_unconnected(agent_id),
            }
            after();
        }
        // A subagent stopped mid-turn may owe its lead a report.
        self.deliver_due();
    }

    /// End the tab's adapter under the tabs lock the caller already holds.
    pub(super) fn stop_tab(&self, agent_id: &str, tab: &mut Tab) {
        self.end_turn_stopped(agent_id, tab);
        self.end_host(agent_id, tab);
        tab.launching = None;
        tab.queued = None;
        self.restore_queue(agent_id, tab);
        tab.parked.extend(tab.queue.iter().map(|q| q.id));
        if !tab.held_picks.is_empty() {
            // The view shows those picks dimmed: settle it back to what the adapter has.
            tab.held_picks.clear();
            self.0.sink.config_changed(agent_id, &tab.config);
        }
        tab.picks.clear();
        tab.permissions.clear();
        tab.reload_after_turn = false;
        self.set_state(agent_id, tab, AcpTabState::NotStarted);
    }

    /// Start the tab over: end the adapter, clear the conversation and load
    /// the stored session again (no stored session leaves it not started).
    pub fn reload(&self, agent_id: &str) {
        self.reload_when(agent_id, |_| true);
    }

    /// Reload only if the tab is idle right now (checked under the lock), so a
    /// prompt that slipped in since the caller decided isn't killed.
    pub(super) fn reload_if_idle(&self, agent_id: &str) {
        self.reload_when(agent_id, |tab| {
            // The turn may have left a background command: that is waited for too.
            if restart_wait::at_work(tab) {
                tab.reload_after_turn = false;
                self.wait_to_restart(agent_id, tab);
                // What was held back for this reload must not wait for a command
                // that may never end.
                if tab.state() == AcpTabState::Ready && !tab.after.stopped {
                    self.send_next(agent_id, tab);
                }
                return false;
            }
            matches!(
                tab.state(),
                AcpTabState::Ready | AcpTabState::NotStarted | AcpTabState::NotLoggedIn
            )
        });
    }

    /// Reload the tab if `due` says so, asked under the lock that ends the adapter.
    fn reload_when(&self, agent_id: &str, due: impl FnOnce(&mut Tab) -> bool) {
        {
            let mut tabs = self.tabs();
            let Some(tab) = tabs.get_mut(agent_id) else {
                // A lead that restarts can no longer receive its foreground results: they come as wake-ups.
                self.release_foreground(agent_id);
                return;
            };
            if !due(tab) {
                return;
            }
            let was_at_work = restart_wait::at_work(tab);
            self.release_foreground(agent_id);
            self.end_turn_stopped(agent_id, tab);
            self.end_host(agent_id, tab);
            tab.launching = None;
            tab.reconnected = false;
            tab.queued = None;
            tab.permissions.clear();
            tab.reload_after_turn = false;
            tab.conv = Conversation::default();
            self.set_state(agent_id, tab, AcpTabState::NotStarted);
            if was_at_work {
                // Its work ended with the adapter: no Finished will follow.
                self.set_status(agent_id, Status::Idle, "restart", true);
            }
        }
        self.0.sink.blocks_changed(agent_id, 0);
        // `resume` takes the tabs lock itself.
        self.resume(agent_id);
        if self.record_has_lost(agent_id) {
            self.effect(Effect::Ticket(TicketNote::WorkLost(agent_id.to_string())));
        }
    }

    /// After an account change here: reload every live tab that uses this
    /// machine's account. A tab at work is reloaded when its turn and its
    /// background commands are over, not killed under the user.
    pub fn reload_all(&self) {
        self.reload_account_tabs(None);
    }

    /// The same after an account change on the Mac of the app `app_id`, for the
    /// tabs whose Claude runs there. Every window of the app asks, so asking
    /// again changes nothing.
    pub fn claude_here_reload(&self, app_id: &str) {
        crate::eventlog::log("reloading an app's Claude tabs: its account changed");
        // Held until the new bridges are up, so two requests cannot both reload a tab.
        let _one_at_a_time = self.held(&self.0.here_reload);
        self.reload_account_tabs(Some(app_id));
    }

    /// Reload the tabs that use one account: this machine's (`None`), or that
    /// of the app whose Mac runs their Claude.
    fn reload_account_tabs(&self, app_id: Option<&str>) {
        let mut now = Vec::new();
        for (id, tab) in self.tabs().iter_mut() {
            if self.account_reload_due(id, tab, app_id) {
                now.push(id.clone());
            }
        }
        for id in now {
            // Asked again: the reloads before it took a while, and it may be at work by now.
            self.reload_when(&id, |tab| self.account_reload_due(&id, tab, app_id));
        }
    }

    /// Whether a tab is to reload now for a change of the account `app_id`
    /// stands for (see [`Self::reload_account_tabs`]). One at work is marked to
    /// reload when its turn ends.
    fn account_reload_due(&self, id: &str, tab: &mut Tab, app_id: Option<&str>) -> bool {
        // Codex and Grok tabs have their own login: a Claude account change leaves them be.
        if !self.is_claude(id) || self.run_on(id).as_ref().map(|r| r.app_id.as_str()) != app_id {
            return false;
        }
        // A bridge nobody has joined has no Claude yet: the one that comes has
        // the new account.
        if app_id.is_some() && (tab.launching.is_some() || self.awaiting_join(id, tab).is_some()) {
            return false;
        }
        let live = tab.conn.is_some() || tab.launching.is_some();
        if live && restart_wait::at_work(tab) && tab.state() == AcpTabState::Ready {
            // Only background commands (or what follows them), which may never
            // end: the tab says it waits, and the owner can restart it now.
            self.wait_for_new_account(id, tab);
            return false;
        }
        let busy = matches!(
            tab.state(),
            AcpTabState::Starting
                | AcpTabState::Running
                | AcpTabState::Permission { .. }
                | AcpTabState::Question { .. }
        );
        if live && busy {
            tab.reload_after_turn = true;
            self.set_account_due(id, true);
            return false;
        }
        tab.conn.is_some() || tab.state() == AcpTabState::NotLoggedIn
    }

    fn wait_for_new_account(&self, agent_id: &str, tab: &mut Tab) {
        if !tab.restart_waiting {
            self.0.sink.notice(
                agent_id,
                "The Claude account changed. This tab stays on the old one until its work ends.",
            );
        }
        self.set_account_due(agent_id, true);
        self.wait_to_restart(agent_id, tab);
    }

    /// End every adapter (tmux hosts too).
    pub fn stop_all(&self) {
        // App exit: no lead may be woken (started) by a subagent stopping before it.
        for tab in self.tabs().values_mut().filter(|t| t.parent.is_none()) {
            tab.owner_stopped = true;
        }
        let ids: Vec<String> = self.tabs().keys().cloned().collect();
        for id in ids {
            self.stop(&id);
        }
    }

    /// The agent is gone: end the adapter and forget the tab.
    pub fn forget(&self, agent_id: &str) {
        let mut tabs = self.tabs();
        let subs: Vec<String> = tabs
            .iter()
            .filter(|(_, t)| t.parent.as_deref() == Some(agent_id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in subs
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(agent_id))
        {
            match tabs.remove(id) {
                Some(mut tab) => self.end_host(id, &mut tab),
                None => self.kill_unconnected(id),
            }
            self.drop_roll(id);
        }
    }

    pub(super) fn kill(agent_id: &str, tab: &mut Tab) {
        tab.reattaching = false;
        if let Some(mut conn) = tab.conn.take() {
            conn.stopping = true;
            (conn.kill)();
            eventlog::log(format!("acp {agent_id} stop gen {}", conn.gen));
        }
    }

    /// End the tab's adapter for good (Stop, Remove, tidy, restart): through its
    /// connection, or, with none, its tmux host if one still runs. A launch in
    /// flight is not killed here: it ends itself once it sees it is unwanted.
    pub(super) fn end_host(&self, agent_id: &str, tab: &mut Tab) {
        tab.bg.cut_off();
        let connected = tab.conn.is_some();
        Self::kill(agent_id, tab);
        if !connected && tab.launching.is_none() {
            self.kill_unconnected(agent_id);
        }
    }

    /// End the agent's tmux host, if one runs, that hmux has no connection to.
    pub(super) fn kill_unconnected(&self, agent_id: &str) {
        if let Some(k) = lock(&self.0.killer).clone() {
            k(agent_id);
        }
    }
}
