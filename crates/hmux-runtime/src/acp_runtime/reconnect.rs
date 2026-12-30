//! Adapters in tmux hosts outlive hmux: reconnecting to them at startup,
//! detaching at quit, reattaching a dropped connection, and what
//! happens when an adapter really exits.

use super::*;

impl AcpRuntime {
    /// How to reconnect to adapters that outlived the last run (see [`AcpRuntime::reconnect_all`]).
    pub fn set_attacher(&self, a: Attacher) {
        *lock(&self.0.attacher) = Some(a);
    }

    /// How to end an agent's tmux host that hmux has no connection to (Stop,
    /// Remove, tidy of a tab that was never reconnected).
    pub fn set_killer(&self, k: Killer) {
        *lock(&self.0.killer) = Some(k);
    }

    /// How to tell that the tmux server hosting the adapters died.
    pub fn set_server_died(&self, f: Arc<dyn Fn() -> bool + Send + Sync>) {
        *lock(&self.0.server_died) = Some(f);
    }

    /// The tabs hmux is connected to an adapter of.
    pub fn connected_ids(&self) -> std::collections::HashSet<String> {
        let tabs = self.tabs();
        tabs.iter()
            .filter(|(_, t)| t.conn.is_some())
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Start a tab again whose adapter went down with the tmux server, from its saved
    /// conversation. `cut_off` is what to tell an agent that was mid-turn, as the one
    /// who started that turn, so a subagent's report still reaches its lead. What the
    /// tab has on record as lost is said instead, when there is any: it names the
    /// background commands.
    pub fn revive(&self, agent_id: &str, cut_off: Option<(&str, Origin)>) -> anyhow::Result<()> {
        if let Some((text, origin)) = cut_off {
            // With no conversation to go on with, the message would mean nothing.
            anyhow::ensure!(
                self.session_id(agent_id).is_some(),
                "it has no saved conversation"
            );
            // Taken before the prompt goes, which would forget it.
            let lost = self.take_lost(agent_id);
            return self
                .prompt_from(agent_id, lost.as_deref().unwrap_or(text), &[], origin)
                .map_err(|e| anyhow::anyhow!("{e}"));
        }
        // Not started is fine too: the tab starts with its next prompt.
        self.resume(agent_id);
        self.set_status(agent_id, Status::Idle, "revived", true);
        Ok(())
    }

    /// The tab's adapter went down with the tmux server and is not coming back: report
    /// it like any adapter that exited.
    pub fn give_up(&self, agent_id: &str, why: &str) {
        let top_level = {
            let mut tabs = self.tabs();
            let Some(tab) = tabs.get_mut(agent_id).filter(|t| t.conn.is_none()) else {
                return;
            };
            let stderr_tail = why.to_string();
            // Nothing its subagents still owe it starts it again.
            tab.owner_stopped = tab.parent.is_none();
            self.set_state(agent_id, tab, AcpTabState::Crashed { stderr_tail });
            tab.parent.is_none()
        };
        self.set_status(agent_id, Status::Stopped, "not revived", false);
        // A subagent's lead hears that its turn is over.
        self.report_lost_turns();
        self.deliver_due();
        if top_level {
            self.effect(Effect::Ticket(TicketNote::TabExited {
                agent_id: agent_id.to_string(),
                error: Some(why.to_string()),
            }));
        }
    }

    /// Whether hmux is connected to the agent's adapter.
    pub fn connected(&self, agent_id: &str) -> bool {
        self.tabs().get(agent_id).is_some_and(|t| t.conn.is_some())
    }

    /// Reconnect every Claude tab whose adapter is still running; the number reconnected.
    pub fn reconnect_all(&self) -> usize {
        let Some(attacher) = lock(&self.0.attacher).clone() else {
            return 0;
        };
        // Until every tab is reached, a subagent not reconnected yet may be running:
        // no lead's run counts as over (see `chips_to_remove`).
        use std::sync::atomic::Ordering::SeqCst;
        self.0.subs.reconnecting.fetch_add(1, SeqCst);
        struct Done<'a>(&'a std::sync::atomic::AtomicUsize);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, SeqCst);
            }
        }
        let done = Done(&self.0.subs.reconnecting);
        let ids: Vec<String> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                .filter(|a| a.acp.is_some())
                .map(|a| a.id.0.clone())
                .collect()
        };
        let mut n = 0;
        for id in ids {
            if self.tabs().get(&id).is_some_and(|t| t.conn.is_some()) {
                continue;
            }
            // Socket I/O: no tabs lock held.
            let one = self.launch_lock(&id);
            let _one_at_a_time = self.held(&one);
            let Some(sp) = attacher(&id) else { continue };
            let mut tabs = self.tabs();
            let tab = tabs.entry(id.clone()).or_default();
            self.adopt_parent(&id, tab);
            if tab.conn.is_some() || tab.launching.is_some() {
                continue;
            }
            let gen = self.next_gen();
            // The log is the adapter's whole lifetime: the tab is rebuilt from it.
            tab.conv = Conversation::default();
            tab.permissions.clear();
            tab.stderr.clear();
            tab.turn_origin = None;
            tab.conn = Some(Conn {
                gen,
                stdin: sp.stdin,
                kill: sp.kill,
                next_id: 0,
                pending: HashMap::new(),
                load_supported: false,
                steering: false,
                prompt_queueing: false,
                stopping: false,
                persistent: true,
                host_pid: sp.host_pid,
                plan: Default::default(),
                held: Vec::new(),
                given: Vec::new(),
            });
            tab.quiet = true;
            tab.reconnected = true;
            self.set_state(&id, tab, AcpTabState::Starting);
            eventlog::log(format!("acp {id} reconnect gen {gen}"));
            tab.bridge_run = gen;
            self.spawn_readers(&id, gen, sp.stdout, sp.stderr, Resume::Fresh);
            self.watch_for_join(&id, gen);
            n += 1;
        }
        drop(done);
        // Reports of tabs that came up meanwhile waited for this.
        self.deliver_due();
        n
    }

    /// After `reconnect_all` at startup: a Claude tab with no adapter that was saved busy
    /// (its host died while hmux was closed) is not running anything; show it idle.
    pub fn idle_unreconnected(&self) {
        let ids: Vec<String> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                .filter(|a| {
                    a.acp.is_some() && matches!(a.status, Status::Running | Status::NeedsYou)
                })
                .map(|a| a.id.0.clone())
                .collect()
        };
        for id in ids {
            if self.tabs().get(&id).is_some_and(|t| t.conn.is_some()) {
                continue;
            }
            self.set_status(&id, Status::Idle, "host gone", false);
        }
        self.report_lost_turns();
        // A lead (or teammate) not reconnected: what was in flight to its gone adapter is owed again.
        let flying: Vec<String> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                .filter(|a| a.acp.as_ref().is_some_and(|i| !i.in_flight.is_empty()))
                .map(|a| a.id.0.clone())
                .collect()
        };
        for id in flying {
            if !self.tabs().get(&id).is_some_and(|t| t.conn.is_some()) {
                self.restore_in_flight(&id);
            }
        }
    }

    /// App exit: adapters that outlive hmux (tmux hosts) are let go, still running;
    /// plain child adapters end. Nothing hmux is not connected to is touched.
    pub fn detach_all(&self) {
        // Questions between agents go on without hmux too.
        self.0
            .subs
            .detached
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.0
            .subs
            .asks_swept
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let plain: Vec<String> = {
            let mut tabs = self.tabs();
            // App exit: no lead may be woken (started) by a subagent stopping before it.
            for tab in tabs.values_mut().filter(|t| t.parent.is_none()) {
                tab.owner_stopped = true;
            }
            for (id, tab) in tabs
                .iter_mut()
                .filter(|(_, t)| t.conn.as_ref().is_some_and(|c| c.persistent))
            {
                if let Some(mut conn) = tab.conn.take() {
                    conn.stopping = true;
                    eventlog::log(format!("acp {id} detach gen {}", conn.gen));
                    // Dropped, not killed: the adapter keeps running in its host.
                }
                // Its turn goes on without hmux: nobody is told it stopped.
                tab.turn_origin = None;
                tab.queued = None;
                tab.permissions.clear();
                tab.reload_after_turn = false;
                // Straight to the view, not through the roll-up: nothing is announced at quit.
                tab.state = Some(AcpTabState::NotStarted);
                self.0.sink.state_changed(id, &AcpTabState::NotStarted);
            }
            tabs.iter()
                .filter(|(_, t)| t.conn.is_some())
                .map(|(id, _)| id.clone())
                .collect()
        };
        // Plain adapters end as at any exit. Hosts hmux has no connection to (never
        // reconnected, launching) are left alone: quitting never ends a host.
        for id in plain {
            self.stop(&id);
        }
    }

    /// Whether a dropped host connection may be reconnected once more (see
    /// [`MAX_REATTACHES`]); counts the attempt.
    pub(super) fn may_reattach(&self, tab: &mut Tab) -> bool {
        if lock(&self.0.attacher).is_none() {
            return false;
        }
        let now = std::time::Instant::now();
        if tab
            .last_reattach
            .is_none_or(|t| now.duration_since(t) > REATTACH_WINDOW)
        {
            tab.reattaches = 0;
        }
        if tab.reattaches >= MAX_REATTACHES {
            return false;
        }
        tab.reattaches += 1;
        tab.last_reattach = Some(now);
        true
    }

    /// The host dropped this connection (e.g. a slow read stalled its writes)
    /// but may still run: connect again, keeping the tab as it is and handling
    /// only what the host's log holds beyond what was already `seen`.
    /// False when there is no host to reconnect to (the caller reports the crash).
    pub(super) fn reattach(&self, agent_id: &str, gen: u64, host_pid: u32, seen: Seen) -> bool {
        let Some(attacher) = lock(&self.0.attacher).clone() else {
            return false;
        };
        let one = self.launch_lock(agent_id);
        let _one_at_a_time = self.held(&one);
        // Socket I/O: no tabs lock held. `None` when the session (or its relay) is gone.
        let Some(sp) = attacher(agent_id) else {
            return false;
        };
        let mut tabs = self.tabs();
        let Some(tab) = tabs
            .get_mut(agent_id)
            .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
        else {
            // Stopped or started again meanwhile: that already ended this host,
            // so the new connection is just let go (never killed: the session
            // name may already be a new launch's).
            return true;
        };
        if sp.host_pid != host_pid {
            eventlog::log(format!("acp {agent_id} reattach found another adapter"));
            return false;
        }
        // A tab still rebuilding from the log goes on rebuilding; a live one goes on live.
        let resume = if tab.quiet {
            Resume::Replay { seen }
        } else {
            Resume::Live { out: seen.out }
        };
        let new_gen = self.next_gen();
        let conn = tab.conn.as_mut().expect("matched above");
        conn.gen = new_gen;
        conn.stdin = sp.stdin;
        conn.kill = sp.kill;
        eventlog::log(format!("acp {agent_id} reattach gen {gen} -> {new_gen}"));
        self.spawn_readers(agent_id, new_gen, sp.stdout, sp.stderr, resume);
        true
    }

    /// The adapter's stdout closed: `exited` is its exit code when its host said
    /// it ended; `seen` is how much of the host's log was handled.
    pub(super) fn on_exit(&self, agent_id: &str, gen: u64, exited: Option<i64>, seen: Seen) {
        let (crashed, last_words, top_level) = {
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return;
            };
            if tab.conn.as_ref().is_some_and(|c| c.stopping) {
                return;
            }
            // A host connection lost without `exited` is no crash while the
            // session lives: reconnect (a crash only when the host is gone).
            let host_pid = tab
                .conn
                .as_ref()
                .filter(|c| c.persistent && exited.is_none())
                .map(|c| c.host_pid);
            if let Some(host_pid) = host_pid.filter(|_| self.may_reattach(tab)) {
                tab.reattaching = true;
                drop(tabs);
                if self.reattach(agent_id, gen, host_pid, seen) {
                    return;
                }
            } else {
                drop(tabs);
            }
            // Give the stderr reader a moment to collect the last words.
            std::thread::sleep(std::time::Duration::from_millis(50));
            let server_died = lock(&self.0.server_died).clone();
            let server_died = server_died.is_some_and(|f| f());
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return;
            };
            self.restore_queue(agent_id, tab);
            // Reap the exited child (kill on an exited process is harmless, and waits);
            // for a tmux host, end its session and remove its files.
            tab.reattaching = false;
            // A bridge that ends any other way is the app gone, not a failure.
            // 1 and 2 are a bridge that could not run.
            if !matches!(exited, Some(1 | 2)) {
                if let Some(run_on) = self.run_on(agent_id) {
                    self.wait_for_app(agent_id, tab, run_on.name);
                    drop(tabs);
                    self.notify_waiters();
                    self.deliver_due();
                    self.set_status(agent_id, Status::Idle, "waiting for app", false);
                    return;
                }
            }
            if let Some(mut conn) = tab.conn.take() {
                (conn.kill)();
            }
            tab.queued = None;
            tab.permissions.clear();
            tab.reload_after_turn = false;
            tab.quiet = false;
            if server_died {
                // Every agent went at once, and all are brought back: this is no crash
                // to report to the lead or the board. The saved turn stays owed.
                tab.turn_origin = None;
                tab.server_lost = Some(std::time::Instant::now());
                if let Some(lead) = tab.parent.clone() {
                    self.release_foreground(&lead);
                }
                self.set_state(agent_id, tab, AcpTabState::NotStarted);
                drop(tabs);
                self.0.core.note_lost(agent_id);
                eventlog::log(format!("acp {agent_id} went down with tmux gen {gen}"));
                self.notify_waiters();
                return;
            }
            self.report_crash(agent_id, tab);
            let tail = String::from_utf8_lossy(&tab.stderr.iter().copied().collect::<Vec<_>>())
                .into_owned();
            let last_words = tail
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(String::from);
            let crashed = if matches!(
                tab.state(),
                AcpTabState::NotLoggedIn
                    | AcpTabState::ClaudeNotInstalled
                    | AcpTabState::CodexNotInstalled
                    | AcpTabState::GrokNotInstalled
                    | AcpTabState::OpenCodeNotInstalled
            ) {
                false
            } else {
                self.set_state(agent_id, tab, AcpTabState::Crashed { stderr_tail: tail });
                true
            };
            (crashed, last_words, tab.parent.is_none())
        };
        eventlog::log(format!(
            "acp {agent_id} adapter exited gen {gen} crashed {crashed}"
        ));
        self.notify_waiters();
        self.deliver_due();
        if crashed {
            self.set_status(agent_id, Status::Stopped, "adapter exited", false);
        }
        if top_level {
            self.effect(Effect::Ticket(TicketNote::TabExited {
                agent_id: agent_id.to_string(),
                error: last_words,
            }));
        }
    }
}
