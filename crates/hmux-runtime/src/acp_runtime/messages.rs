//! Handling what the adapter sends: notifications and requests
//! (`on_message`) and replies to hmux's own requests (`on_response`).

use super::*;

impl AcpRuntime {
    /// A new session, or the stored one with the title it has.
    fn open_session(&self, agent_id: &str, tab: &mut Tab) {
        let load = tab.conn.as_ref().is_some_and(|c| c.load_supported);
        tab.cleared = None;
        let force_new = std::mem::take(&mut tab.force_new);
        match self.session_id(agent_id).filter(|_| load && !force_new) {
            Some(sid) => {
                tab.conv = Conversation::default();
                let cwd = self.cwd(agent_id);
                if let Some(conn) = tab.conn.as_mut() {
                    Self::request(
                        conn,
                        "session/load",
                        Pending::Load,
                        json!({
                            "sessionId": sid, "cwd": cwd, "mcpServers": self.mcp_servers(agent_id), "_meta": self.session_meta(agent_id),
                        }),
                    );
                }
            }
            None => self.new_session(agent_id, tab),
        }
    }

    /// Handle one message from the adapter; false once this connection is
    /// no longer the tab's (stopped or replaced).
    pub(super) fn on_message(&self, agent_id: &str, gen: u64, msg: &Value) -> bool {
        let mut hooks = Vec::new();
        let mut reload = false;
        let mut plan_usage = None;
        let quiet;
        {
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return false;
            };
            quiet = tab.quiet;
            let (msg, remote) = self.plain_names(agent_id, tab, msg);
            let msg: &Value = &msg;
            tab.heard = Some(std::time::Instant::now());
            let method = msg.get("method").and_then(Value::as_str);
            let id = msg.get("id");
            match (method, id) {
                (Some("session/update"), None) => {
                    if let Some(used) = msg
                        .pointer("/params/_meta/totalTokens")
                        .and_then(Value::as_f64)
                        .filter(|_| !self.is_claude(agent_id))
                    {
                        tab.tokens_used = Some(used);
                        self.own_context(agent_id, tab);
                    }
                    if let Some(u) = msg.pointer("/params/update") {
                        self.note_remote_call(agent_id, tab, u, remote);
                        self.note_own_turn(agent_id, tab, u);
                        plan_usage = self.note_plan_limit(agent_id, tab, u);
                        if u["sessionUpdate"] == "available_commands_update" {
                            tab.commands = u["availableCommands"]
                                .as_array()
                                .map(|a| a.iter().filter_map(AcpCommand::parse).collect())
                                .unwrap_or_default();
                            self.0.sink.commands_changed(agent_id, &tab.commands);
                        } else if u["sessionUpdate"] == "config_option_update" {
                            self.apply_config(agent_id, tab, &u["configOptions"]);
                        } else if u["sessionUpdate"] == "session_info_update" {
                            if let Some(title) = u["title"].as_str() {
                                self.title_changed(agent_id, tab, title);
                            }
                        } else if u["sessionUpdate"] == "usage_update" {
                            // The Claude adapter guesses 1M until Claude reports a window, and
                            // may report the model's maximum rather than the plan's: the
                            // window picked in Settings wins, then one a terminal tab saw
                            // for this model. Other agents report their own window.
                            let claude = self.is_claude(agent_id);
                            let picked = self.0.core.settings().context_window;
                            let learned = || {
                                u.pointer("/_meta/_claude~1model")
                                    .and_then(Value::as_str)
                                    .and_then(|m| self.0.core.context_window(m))
                            };
                            let size = picked
                                .or_else(learned)
                                .filter(|_| claude)
                                .map(|w| w as f64)
                                .or_else(|| u["size"].as_f64());
                            if let (Some(used), Some(size)) = (u["used"].as_f64(), size) {
                                self.context_used(agent_id, used, size);
                            }
                        } else {
                            if let Some(&first) = tab.conv.apply(u).iter().min() {
                                self.0.sink.blocks_changed(agent_id, first);
                            }
                            // A replay (reconnect or loaded session) tells of tasks
                            // that may be long over: the next liveness check decides.
                            let replay = tab.quiet
                                || tab.conn.as_ref().is_some_and(|c| {
                                    c.pending.values().any(|k| *k == Pending::Load)
                                });
                            if self.is_claude(agent_id) && tab.bg.observe(u, replay, now_ms()) {
                                self.0.sink.bg_tasks_changed(agent_id);
                            }
                        }
                    }
                }
                (Some(m), None) if m.ends_with("auth/status_update") => {
                    if let Some(label) = msg
                        .pointer("/params/authStatus/label")
                        .and_then(Value::as_str)
                    {
                        tab.chatgpt = label.starts_with("ChatGPT");
                    }
                    if msg.pointer("/params/state").and_then(Value::as_str)
                        == Some("unauthenticated")
                    {
                        self.set_state(agent_id, tab, AcpTabState::NotLoggedIn);
                    }
                }
                (Some("session/request_permission"), Some(rpc)) => {
                    let p = &msg["params"];
                    let options: Vec<PermissionOption> = p["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|o| PermissionOption {
                            id: o["optionId"].as_str().unwrap_or_default().to_string(),
                            label: o["name"].as_str().unwrap_or_default().to_string(),
                            kind: o["kind"].as_str().unwrap_or_default().to_string(),
                        })
                        .collect();
                    let call = p.pointer("/toolCall/toolCallId").and_then(Value::as_str);
                    let named = tab
                        .conv
                        .blocks_from(0)
                        .iter()
                        .rev()
                        .find_map(|b| match &b.block {
                            Block::ToolUse { id, name, .. } if Some(id.as_str()) == call => {
                                Some(name.clone())
                            }
                            _ => None,
                        });
                    let asked = remote_names::asked(tab, call, named.as_deref(), remote, &options);
                    let title = asked
                        .title
                        .or_else(|| p.pointer("/toolCall/title")?.as_str().map(str::to_string))
                        .or_else(|| asked.tool.map(str::to_string))
                        .unwrap_or_else(|| "Use a tool".to_string());
                    let request_id = match rpc {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    if let (Some(option), Some(conn)) = (asked.auto, tab.conn.as_mut()) {
                        if tab.quiet || tab.reattaching {
                            // A replayed request may have its answer further down the
                            // log, and one written while reattaching would be lost.
                            conn.held.push((rpc.clone(), option));
                        } else {
                            Self::give(conn, rpc.clone(), option, false);
                        }
                    } else {
                        let card = AcpTabState::Permission {
                            request_id,
                            title,
                            options,
                        };
                        let first = tab.permissions.is_empty();
                        let mut open = Card::new(rpc.clone(), card.clone());
                        open.about = call.map(str::to_string).zip(asked.tool);
                        open.sure = asked.sure;
                        tab.permissions.push_back(open);
                        if first {
                            self.set_state(agent_id, tab, card);
                            hooks.push(HookEvent::PermissionRequested {
                                tool_name: asked.name,
                            });
                        }
                    }
                }
                (Some("elicitation/create"), Some(rpc)) => match elicit::parse_form(&msg["params"])
                {
                    Some((message, fields)) => {
                        let request_id = match rpc {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        let card = AcpTabState::Question {
                            request_id,
                            message,
                            fields,
                        };
                        let first = tab.permissions.is_empty();
                        tab.permissions
                            .push_back(Card::new(rpc.clone(), card.clone()));
                        if first {
                            self.set_state(agent_id, tab, card);
                            // The terminal's signal for a question: Needs you, "Has a question for you".
                            hooks.push(HookEvent::ToolStarting {
                                tool_name: "AskUserQuestion".into(),
                            });
                        }
                    }
                    None => {
                        // A form hmux can't show whole (url mode, an unknown field): declined.
                        // Replayed, it was declined back then and the owner was told.
                        if let Some(conn) = tab.conn.as_mut().filter(|_| !tab.quiet) {
                            Self::write(
                                conn,
                                &json!({"jsonrpc": "2.0", "id": rpc, "result": {"action": "decline"}}),
                            );
                            self.0
                                .sink
                                .notice(agent_id, "Claude asked for input hmux can't show yet");
                        }
                    }
                },
                (Some(_), Some(rpc)) => {
                    // A client method we don't offer (a replayed one was answered back then).
                    if let Some(conn) = tab.conn.as_mut().filter(|_| !tab.quiet) {
                        Self::write(
                            conn,
                            &json!({"jsonrpc": "2.0", "id": rpc, "error": {"code": -32601, "message": "not supported by hmux"}}),
                        );
                    }
                }
                (None, Some(rpc)) => {
                    let kind = rpc
                        .as_u64()
                        .and_then(|n| tab.conn.as_mut().and_then(|c| c.pending.remove(&n)));
                    if let Some(kind) = kind {
                        self.on_response(agent_id, tab, kind, msg, &mut hooks);
                        // A reload asked for mid-turn runs once the tab is idle again.
                        let signed_out = tab.state() == AcpTabState::NotLoggedIn;
                        if tab.reload_after_turn
                            && (tab.conn.is_none()
                                || signed_out
                                || tab.state() == AcpTabState::Ready)
                        {
                            // The flag stays set until the reload really runs.
                            reload = tab.conn.is_some() || signed_out;
                            tab.reload_after_turn = reload;
                        }
                    }
                }
                _ => {}
            }
        }
        if quiet {
            // Replaying the host's log: no status alerts, wakes or tidy for the past.
            return true;
        }
        if let Some(usage) = plan_usage {
            self.0.sink.plan_usage(usage);
        }
        for h in hooks {
            self.hook(agent_id, h);
        }
        if reload {
            self.reload_if_idle(agent_id);
        }
        self.deliver_due();
        self.tidy_due();
        true
    }

    pub(super) fn on_response(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        kind: Pending,
        msg: &Value,
        hooks: &mut Vec<HookEvent>,
    ) {
        if tab.quiet {
            return self.on_replayed_response(agent_id, tab, kind, msg);
        }
        if let Pending::Steer(id) = kind {
            return self.steer_answered(agent_id, tab, id, msg);
        }
        let kind = match kind {
            Pending::Queued(id) if Self::ran_to_end(msg) => {
                self.earlier_answers_lost(agent_id, tab, id);
                Pending::Prompt
            }
            Pending::Queued(id) => return self.queued_answered(agent_id, tab, id, msg),
            kind => kind,
        };
        if kind == Pending::Prompt && Self::handed_off(tab, msg) {
            // Not the end: Claude took the next message in, and the turn goes on.
            return self.take_in_next(agent_id, tab);
        }
        if let Some(err) = msg.get("error") {
            if kind == Pending::ApplyConfig {
                // A remembered pick the adapter refused: not the user's doing, nothing to announce.
                eventlog::log(format!(
                    "acp {agent_id} ApplyConfig error: {}",
                    err.get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("error")
                ));
                self.apply_next(agent_id, tab);
                return;
            }
            if kind == Pending::SetConfig {
                // A refused pick (e.g. an unavailable model) is not a crash.
                let text = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                eventlog::log(format!("acp {agent_id} SetConfig error: {text}"));
                tab.picks.pop_front();
                self.0.sink.config_error(agent_id, text);
                return;
            }
            if kind == Pending::SetMode {
                // E.g. bypass is turned off by policy: stay in the adapter's mode,
                // unless that is an untrusted project's choice.
                let text = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                eventlog::log(format!("acp {agent_id} SetMode error: {text}"));
                if !self.is_claude(agent_id) || !self.leave_project_mode(agent_id, tab) {
                    self.mode_set(agent_id, tab);
                }
                return;
            }
            let code = err.get("code").and_then(Value::as_i64);
            eventlog::log(format!("acp {agent_id} {kind:?} error {code:?}"));
            if kind == Pending::Load {
                // The stored session is gone: start a fresh one.
                tab.conv = Conversation::default();
                self.new_session(agent_id, tab);
                return;
            }
            if code == Some(AUTH_REQUIRED) || kind == Pending::Authenticate {
                tab.queued = None;
                self.set_state(agent_id, tab, AcpTabState::NotLoggedIn);
                if kind == Pending::Prompt {
                    hooks.push(HookEvent::SessionEnded {
                        reason: "auth".into(),
                    });
                }
                return;
            }
            let lost = self.is_local(agent_id)
                && err.pointer("/data/errorName") == Some(&json!("provider.transport"));
            let text = if lost {
                AcpError::OllamaNotRunning.to_string()
            } else {
                err.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
                    .to_string()
            };
            if kind == Pending::Prompt {
                tab.conv.apply(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": format!("Error: {text}")}}));
                self.0
                    .sink
                    .blocks_changed(agent_id, tab.conv.len().saturating_sub(1));
                self.finish_turn(agent_id, tab, subagents::TurnEnd::Failed);
                self.set_state(agent_id, tab, AcpTabState::Ready);
                self.flush_held_picks(agent_id, tab);
                // Before the board hears of it: a nudge's turn starts after this one stops.
                self.hook(agent_id, HookEvent::Stopped { last_message: None });
                if tab.parent.is_none() {
                    self.effect(Effect::Ticket(TicketNote::TurnEnded {
                        agent_id: agent_id.to_string(),
                        cancelled: false,
                    }));
                }
            } else {
                Self::kill(agent_id, tab);
                self.set_state(agent_id, tab, AcpTabState::Crashed { stderr_tail: text });
            }
            return;
        }
        let result = &msg["result"];
        match kind {
            Pending::Initialize => {
                let load = result
                    .pointer("/agentCapabilities/loadSession")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let steering = result
                    .pointer("/_meta/steering/supported")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let queueing = result
                    .pointer("/agentCapabilities/_meta/claudeCode/promptQueueing")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(c) = tab.conn.as_mut() {
                    c.load_supported = load;
                    c.steering = steering;
                    c.prompt_queueing = queueing;
                }
                match grok::auth_method(result) {
                    Some(method) => {
                        if let Some(conn) = tab.conn.as_mut() {
                            Self::request(
                                conn,
                                "authenticate",
                                Pending::Authenticate,
                                json!({"methodId": method}),
                            );
                        }
                    }
                    None => self.open_session(agent_id, tab),
                }
            }
            Pending::Authenticate => self.open_session(agent_id, tab),
            Pending::ApplyConfig => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                self.apply_next(agent_id, tab);
            }
            Pending::SetConfig => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                if let Some((category, value, remember)) = tab.picks.pop_front().flatten() {
                    // The tab's own pick: a reload or restart starts it the same way.
                    let start = tab.start_picks.get_or_insert_with(Default::default);
                    match category.as_str() {
                        "mode" => start.mode = Some(value.clone()),
                        _ => start.effort = Some(value.clone()),
                    }
                    // A subagent's picks are its own, and Codex's or Grok's are not
                    // Claude's: neither becomes the saved Claude default.
                    if remember && tab.parent.is_none() && self.is_claude(agent_id) {
                        self.save_pick(&category, &value);
                    }
                }
                // Always answer the pick, even when nothing changed, so the UI settles.
                self.0.sink.config_changed(agent_id, &tab.config);
            }
            Pending::New => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                self.store_session_id(agent_id, result);
                tab.replace_model = codex::replacement_model(tab.chatgpt, result);
                tab.windows = grok::windows(result);
                self.own_context(agent_id, tab);
                self.set_mode(agent_id, tab, true);
            }
            Pending::Load => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                if !tab.conv.is_empty() {
                    self.0.sink.blocks_changed(agent_id, 0);
                }
                tab.replace_model = codex::replacement_model(tab.chatgpt, result);
                tab.windows = grok::windows(result);
                self.own_context(agent_id, tab);
                self.set_mode(agent_id, tab, false);
            }
            Pending::Steer(_) | Pending::Queued(_) => unreachable!("answered above"),
            Pending::SetMode => self.mode_set(agent_id, tab),
            Pending::Prompt => {
                tab.permissions.clear();
                if let Some(conn) = tab.conn.as_mut() {
                    conn.held.clear();
                    conn.given.clear();
                }
                // Record the turn (and queue any wake for the lead) before the tab turns Ready,
                // so the lead's roll-up sees the wake and doesn't announce Finished early.
                let end = if result["stopReason"] == "cancelled" {
                    subagents::TurnEnd::Cancelled
                } else {
                    subagents::TurnEnd::Done
                };
                self.finish_turn(agent_id, tab, end);
                self.name_after_clear(agent_id, tab);
                self.set_state(agent_id, tab, AcpTabState::Ready);
                self.flush_held_picks(agent_id, tab);
                if tab.parent.is_none() {
                    self.mark_due(agent_id);
                }
                // The next queued message continues the work: no Finished in between.
                let hold = std::mem::take(&mut tab.hold_queue);
                let skip_compact = std::mem::take(&mut tab.skip_auto_compact);
                if self.below_compact_threshold(agent_id) {
                    tab.auto_compact_blocked = false;
                }
                if !hold && !tab.reload_after_turn && self.send_next(agent_id, tab) {
                    return;
                }
                if !hold
                    && !tab.reload_after_turn
                    && !skip_compact
                    && !tab.auto_compact_blocked
                    && self.auto_compact_due(agent_id)
                {
                    tab.auto_compact_blocked = true;
                    self.send_prompt(agent_id, tab, "/compact".to_string(), Vec::new());
                    return;
                }
                if hold {
                    self.drop_asked(agent_id, tab, "it was stopped before it finished");
                } else if !tab.owner_stopped && self.chase_asked(agent_id, tab) {
                    return;
                }
                let last = own_turn::last_text(tab);
                // The turn ends here (nothing queued or owed continues it): tell the board.
                let top = tab.parent.is_none();
                let turn_over = |rt: &Self| {
                    if top {
                        rt.effect(Effect::Ticket(TicketNote::TurnEnded {
                            agent_id: agent_id.to_string(),
                            cancelled: end == subagents::TurnEnd::Cancelled,
                        }));
                    }
                };
                if tab.parent.is_none() && self.defer_stop(agent_id, last.clone()) {
                    turn_over(self);
                    return;
                }
                if tab.parent.is_none() && !tab.owner_stopped && self.wake_owed(agent_id) {
                    // Subagents reported during this turn: their wake turn goes out next
                    // (`deliver_due` below) and ends with the one Finished.
                    self.set_status(agent_id, Status::Idle, "turn done, wake owed", false);
                    return;
                }
                if self.wait_for_bg(agent_id, tab) {
                    // Its Finished comes when they (and Claude's turn about them) are over.
                    turn_over(self);
                    return;
                }
                // Queued here, under the tabs lock, and before the board hears of the end:
                // a nudge (or any next prompt) then always starts after this turn stops.
                self.hook(agent_id, HookEvent::Stopped { last_message: last });
                turn_over(self);
            }
        }
    }

    /// A turn's prompt answered while a prompt sent after it waits: Claude Code
    /// ended that turn to take the next one in (a stopped turn ends them all).
    pub(super) fn handed_off(tab: &Tab, msg: &Value) -> bool {
        !tab.waiting.is_empty()
            && msg.get("error").is_none()
            && msg.pointer("/result/stopReason").and_then(Value::as_str) != Some("cancelled")
    }

    /// A response replayed from a reconnected adapter's log: take in what the
    /// adapter said, never do what hmux did next. That (the next request, the
    /// queued message, auto-compact, the Finished alert) already happened and is
    /// in the log itself, or was hmux's to announce at the time.
    pub(super) fn on_replayed_response(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        kind: Pending,
        msg: &Value,
    ) {
        let kind = match kind {
            Pending::Queued(id) if Self::ran_to_end(msg) => {
                self.earlier_answers_lost(agent_id, tab, id);
                Pending::Prompt
            }
            Pending::Queued(id) => return self.queued_answered(agent_id, tab, id, msg),
            kind => kind,
        };
        if kind == Pending::Prompt && Self::handed_off(tab, msg) {
            return self.take_in_next(agent_id, tab);
        }
        if let Pending::Steer(id) = kind {
            // Joined the turn: show it. Otherwise the previous hmux sent or queued it itself.
            let joined = msg.pointer("/result/outcome").and_then(Value::as_str) == Some("injected");
            if !joined {
                // Had the previous hmux requeued it, its saved copy would name no request:
                // one that still does was never handled, so it is restored.
                tab.replayed.remove(&id);
            }
            if let Some((_, shown)) = tab.steers.remove(&id).filter(|_| joined) {
                let at = tab.conv.len();
                tab.conv.push_prompt(&shown);
                self.0.sink.blocks_changed(agent_id, at);
            }
            return;
        }
        if let Some(err) = msg.get("error") {
            if err.get("code").and_then(Value::as_i64) == Some(AUTH_REQUIRED) {
                self.set_state(agent_id, tab, AcpTabState::NotLoggedIn);
            } else if kind == Pending::Load {
                tab.conv = Conversation::default();
            } else if kind == Pending::Prompt {
                let text = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                tab.conv.apply(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": format!("Error: {text}")}}));
                self.0
                    .sink
                    .blocks_changed(agent_id, tab.conv.len().saturating_sub(1));
                self.finish_turn(agent_id, tab, subagents::TurnEnd::Failed);
                self.set_state(agent_id, tab, AcpTabState::Ready);
            }
            return;
        }
        let result = &msg["result"];
        match kind {
            Pending::Initialize => {
                let load = result
                    .pointer("/agentCapabilities/loadSession")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let steering = result
                    .pointer("/_meta/steering/supported")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let queueing = result
                    .pointer("/agentCapabilities/_meta/claudeCode/promptQueueing")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(c) = tab.conn.as_mut() {
                    c.load_supported = load;
                    c.steering = steering;
                    c.prompt_queueing = queueing;
                }
            }
            Pending::New => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                self.store_session_id(agent_id, result);
            }
            Pending::Load => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                if !tab.conv.is_empty() {
                    self.0.sink.blocks_changed(agent_id, 0);
                }
            }
            Pending::ApplyConfig | Pending::SetConfig => {
                self.apply_config(agent_id, tab, &result["configOptions"])
            }
            Pending::Authenticate | Pending::SetMode | Pending::Steer(_) | Pending::Queued(_) => {}
            Pending::Prompt => {
                tab.permissions.clear();
                if let Some(conn) = tab.conn.as_mut() {
                    conn.held.clear();
                    conn.given.clear();
                }
                let end = if result["stopReason"] == "cancelled" {
                    subagents::TurnEnd::Cancelled
                } else {
                    subagents::TurnEnd::Done
                };
                self.finish_turn(agent_id, tab, end);
                self.set_state(agent_id, tab, AcpTabState::Ready);
            }
        }
    }
}
