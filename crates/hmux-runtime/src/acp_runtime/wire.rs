//! The adapter's pipes: writing requests, the reader threads, and the
//! replay of a tmux host's log on reconnect.

use super::*;

impl AcpRuntime {
    /// Write one message to the adapter; false when it could not be written.
    pub(super) fn write(conn: &mut Conn, v: &Value) -> bool {
        match conn
            .stdin
            .write_all(line(v).as_bytes())
            .and_then(|_| conn.stdin.flush())
        {
            Ok(()) => true,
            Err(e) => {
                eventlog::log(format!("acp write failed: {e}"));
                false
            }
        }
    }

    pub(super) fn request(conn: &mut Conn, method: &str, kind: Pending, params: Value) -> bool {
        conn.next_id += 1;
        let id = conn.next_id;
        conn.pending.insert(id, kind);
        Self::write(
            conn,
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )
    }

    /// Read the connection's stderr and stdout. For a reconnect after a dropped
    /// connection (`resume`), the host's replay starts with what this tab already
    /// handled, which is skipped (see [`Resume`]).
    pub(super) fn spawn_readers(
        &self,
        agent_id: &str,
        gen: u64,
        stdout: Box<dyn Read + Send>,
        stderr: Box<dyn Read + Send>,
        resume: Resume,
    ) {
        let rt = self.clone();
        let id = agent_id.to_string();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut stderr = stderr;
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 || !rt.on_stderr(&id, gen, &buf[..n]) {
                    break;
                }
            }
        });
        let rt = self.clone();
        let id = agent_id.to_string();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut raw = Vec::new();
            // Lines of the host's log seen so far (it holds the adapter's whole lifetime).
            let mut seen = Seen::default();
            // What earlier connections handled: never less is reported, even if this
            // one drops before its replay gets that far.
            let before = match resume {
                Resume::Fresh => Seen::default(),
                Resume::Live { out } => Seen { out, log: 0 },
                Resume::Replay { seen } => seen,
            };
            let mut replaying = true;
            // The adapter's exit code, when its host says it ended.
            let mut exited = None;
            loop {
                raw.clear();
                match r.read_until(b'\n', &mut raw) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let complete = raw.last() == Some(&b'\n');
                if complete {
                    raw.pop();
                }
                let l = String::from_utf8_lossy(&raw);
                // A tmux host's relay prefixes each line with where it came from (see
                // `hmux-hook acp-host`); a plain adapter's lines are bare JSON-RPC.
                let json = |s: &str| serde_json::from_str::<Value>(s).ok();
                let keep = match l.as_bytes().first() {
                    // Cut off mid-line by a dropped connection: the log has it whole.
                    Some(b'>' | b'<') if !complete => break,
                    Some(b'>') => {
                        seen.out += 1;
                        seen.log += u64::from(replaying);
                        let handled = replaying
                            && match resume {
                                Resume::Fresh => false,
                                Resume::Live { out } => seen.out <= out,
                                Resume::Replay { seen: s } => seen.log <= s.log,
                            };
                        handled || json(&l[1..]).is_none_or(|m| rt.on_message(&id, gen, &m))
                    }
                    Some(b'<') => {
                        seen.log += u64::from(replaying);
                        let handled = match resume {
                            Resume::Fresh => false,
                            // A live tab's own lines: it sent them.
                            Resume::Live { .. } => {
                                if !json(&l[1..]).is_none_or(|m| rt.answer_seen(&id, gen, &m)) {
                                    return;
                                }
                                true
                            }
                            Resume::Replay { seen: s } => seen.log <= s.log,
                        };
                        handled || json(&l[1..]).is_none_or(|m| rt.on_sent(&id, gen, &m))
                    }
                    Some(b'!') => serde_json::from_str::<String>(&l[1..])
                        .map_or(true, |e| rt.on_stderr(&id, gen, e.as_bytes())),
                    _ => match json(&l) {
                        None => true,
                        Some(m)
                            if m.get("jsonrpc").is_none()
                                && m.get("live") == Some(&Value::Bool(true)) =>
                        {
                            replaying = false;
                            match resume {
                                Resume::Live { .. } => rt.on_reattached(&id, gen),
                                Resume::Fresh | Resume::Replay { .. } => rt.on_live(&id, gen),
                            }
                        }
                        Some(m)
                            if m.get("jsonrpc").is_none()
                                && m.get("gap") == Some(&Value::Bool(true)) =>
                        {
                            rt.on_gap(&id, gen)
                        }
                        Some(m) if m.get("jsonrpc").is_none() && m.get("exited").is_some() => {
                            eventlog::log(format!("acp {id} host reports exit {}", m["exited"]));
                            exited = Some(m["exited"].as_i64().unwrap_or(-1));
                            break;
                        }
                        Some(m) => rt.on_message(&id, gen, &m),
                    },
                };
                if !keep {
                    return;
                }
            }
            let seen = Seen {
                out: seen.out.max(before.out),
                log: seen.log.max(before.log),
            };
            rt.on_exit(&id, gen, exited, seen);
        });
    }

    /// Keep the tail of the adapter's stderr (for a crash report); false once
    /// this connection is no longer the tab's.
    pub(super) fn on_stderr(&self, agent_id: &str, gen: u64, bytes: &[u8]) -> bool {
        let mut tabs = self.tabs();
        let Some(tab) = tabs
            .get_mut(agent_id)
            .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
        else {
            return false;
        };
        tab.stderr.extend(bytes);
        while tab.stderr.len() > STDERR_TAIL {
            tab.stderr.pop_front();
        }
        true
    }

    /// A line hmux wrote to the adapter before it reconnected (a `<` line of the
    /// host's log): rebuild what it means for the tab. Nothing is sent again.
    pub(super) fn on_sent(&self, agent_id: &str, gen: u64, msg: &Value) -> bool {
        let mut tabs = self.tabs();
        let Some(tab) = tabs
            .get_mut(agent_id)
            .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
        else {
            return false;
        };
        let id = msg.get("id");
        if matches!(
            msg.get("method").and_then(Value::as_str),
            Some("session/prompt" | "_session/steering")
        ) {
            if let Some(n) = id.and_then(Value::as_u64) {
                tab.replayed.insert(n);
            }
        }
        let prompting = tab
            .conn
            .as_ref()
            .is_some_and(|c| c.pending.values().any(|k| *k == Pending::Prompt));
        if let (Some("session/prompt"), Some(n), true) = (
            msg.get("method").and_then(Value::as_str),
            id.and_then(Value::as_u64),
            prompting,
        ) {
            // Sent mid-turn into Claude Code's queue: waiting until the turn hands off to it.
            let text = shown_content(&msg["params"]["prompt"]);
            let conn = tab.conn.as_mut().expect("checked above");
            conn.pending.insert(n, Pending::Queued(n));
            conn.next_id = conn.next_id.max(n);
            tab.next_queued_id += 1;
            let (text, origin) = match self.question_of(agent_id, n) {
                Some(a) => (notes::between_turns(&text, a), Origin::Agent(a)),
                None => (text, Origin::Owner),
            };
            let q = AcpQueued {
                id: tab.next_queued_id,
                text,
                files: Vec::new(),
                origin,
                sent: true,
                request: Some(n),
                why: None,
            };
            tab.waiting.push_back((n, q));
            self.announce_queue(agent_id, tab);
            return true;
        }
        match msg.get("method").and_then(Value::as_str) {
            Some(method) => {
                let kind = match method {
                    "initialize" => Pending::Initialize,
                    "authenticate" => Pending::Authenticate,
                    "session/new" => Pending::New,
                    "session/load" => Pending::Load,
                    "session/set_mode" => Pending::SetMode,
                    // A pick made mid-turn was the user's: answered live, it must not run the
                    // start-up chain (`apply_next` / `start_ready`) under the running turn.
                    "session/set_config_option"
                        if tab
                            .conn
                            .as_ref()
                            .is_some_and(|c| c.pending.values().any(|k| *k == Pending::Prompt)) =>
                    {
                        Pending::SetConfig
                    }
                    "session/set_config_option" => Pending::ApplyConfig,
                    "session/prompt" => Pending::Prompt,
                    "_session/steering" => match id.and_then(Value::as_u64) {
                        Some(n) => {
                            let shown = shown_content(&msg["params"]["prompt"]);
                            let q = AcpQueued {
                                id: 0,
                                text: shown.clone(),
                                files: Vec::new(),
                                origin: Origin::Owner,
                                sent: false,
                                request: None,
                                why: None,
                            };
                            tab.steers.insert(n, (q, shown));
                            Pending::Steer(n)
                        }
                        None => return true,
                    },
                    "session/cancel" => {
                        tab.after.stopped = true;
                        return true;
                    }
                    // Anything else: nothing to rebuild.
                    _ => return true,
                };
                if matches!(kind, Pending::New | Pending::Load) && tab.quiet {
                    // The MCP server this session got still runs: its token works again.
                    self.recover_token(agent_id, &msg["params"]);
                }
                let Some(n) = id.and_then(Value::as_u64) else {
                    return true;
                };
                let conn = tab.conn.as_mut().expect("checked above");
                conn.pending.insert(n, kind);
                conn.next_id = conn.next_id.max(n);
                if kind == Pending::Prompt && tab.quiet {
                    // The turn the previous hmux saved and never saw end: its origin is back, so
                    // its end (live or later in this replay) reaches the lead as it would have.
                    tab.turn_origin = self
                        .saved_turn_origin(agent_id, n)
                        .filter(|o| tab.parent.is_some() || matches!(o, Origin::Agent(_)));
                    if tab.turn_origin == Some(Origin::Owner) {
                        // The owner typed to it before the restart (a store from before
                        // `owner_touched` was kept may not say so): it stays open.
                        self.mark_owner_touched(agent_id, tab);
                    }
                }
                if kind == Pending::Prompt {
                    tab.after.stopped = false;
                    let text: Vec<&str> = msg
                        .pointer("/params/prompt")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|c| c["type"] == "text")
                        .filter_map(|c| c["text"].as_str())
                        .collect();
                    let text = text.join("\n");
                    if tab.quiet {
                        // A cancelled message was put back in the queue when its cancel was
                        // replayed; this prompt is hmux sending it from there, so it is not
                        // owed again. Older ones may still stand before it.
                        let shown = shown_content(&msg["params"]["prompt"]);
                        let it_is = |q: &AcpQueued| {
                            q.text == text || shown_prompt(&q.text, &q.files) == shown
                        };
                        if let Some(at) = tab.queue.iter().position(it_is) {
                            if let Some(q) = tab.queue.remove(at) {
                                tab.held.remove(&q.id);
                            }
                            self.announce_queue(agent_id, tab);
                        }
                    }
                    if tab.quiet && (tab.parent.is_none() || tab.teammate) {
                        // The previous hmux wrote this prompt: what it carried was delivered,
                        // even if it died before it saved that (matched by id, not text).
                        self.prompt_written(agent_id, n, true);
                    }
                    let at = tab.conv.len();
                    tab.turn_from = at;
                    tab.conv.push_prompt(&text);
                    tab.conv.split_notes_in_last_prompt();
                    self.set_state(agent_id, tab, AcpTabState::Running);
                    self.0.sink.blocks_changed(agent_id, at);
                }
            }
            None => {
                // Our answer to one of the adapter's requests: a permission card was settled.
                let Some(rpc) = id else { return true };
                if let Some(conn) = tab.conn.as_mut() {
                    conn.held.retain(|(asked, _)| asked != rpc);
                    conn.given.retain(|(asked, _)| asked != rpc);
                }
                let before = tab.permissions.len();
                tab.permissions.retain(|c| &c.rpc != rpc);
                if tab.permissions.len() != before {
                    let next = tab
                        .permissions
                        .front()
                        .map(|c| c.card.clone())
                        .unwrap_or(AcpTabState::Running);
                    self.set_state(agent_id, tab, next);
                }
            }
        }
        true
    }

    /// The host's log has been replayed (`{"live":true}`): from here on the tab is
    /// live again, and its status is what the rebuilt tab says.
    pub(super) fn on_live(&self, agent_id: &str, gen: u64) -> bool {
        let status = {
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return false;
            };
            if !tab.quiet {
                // A fresh launch's empty log: nothing was rebuilt, nothing to restore.
                return true;
            }
            tab.quiet = false;
            tab.reattaching = false;
            Self::answer_held(tab);
            if tab.turn_origin.is_none() {
                // The replay did not find the saved turn's prompt still running (it ended in
                // the log, or never got there): nothing is left to wait for.
                self.save_turn(agent_id, None);
            }
            let pending: Vec<Pending> = tab
                .conn
                .as_ref()
                .map(|c| c.pending.values().copied().collect())
                .unwrap_or_default();
            let prompt = pending.contains(&Pending::Prompt);
            let (state, status) = if let Some(c) = tab.permissions.front() {
                (c.card.clone(), Status::NeedsYou)
            } else if prompt {
                (AcpTabState::Running, Status::Running)
            } else if !pending.is_empty() && matches!(tab.state(), AcpTabState::Starting) {
                // Reconnected mid-start: the rest of the start follows live.
                (AcpTabState::Starting, Status::Idle)
            } else if matches!(tab.state(), AcpTabState::Starting | AcpTabState::Running) {
                (AcpTabState::Ready, Status::Idle)
            } else {
                // Not logged in, or Ready already.
                (tab.state(), Status::Idle)
            };
            let card_open = matches!(state, AcpTabState::Permission { .. });
            self.set_state(agent_id, tab, state);
            self.pick_up_work(agent_id, tab);
            if card_open && tab.parent.is_none() {
                // The replay stayed quiet about it: it is still open, and news now.
                self.effect(Effect::Ticket(TicketNote::PermissionOpened(
                    agent_id.to_string(),
                )));
            }
            // What a prompt that is not in the log carried never reached the adapter: owed
            // again. Under the tabs lock, so no prompt can go out (and carry it) in between.
            self.restore_in_flight(agent_id);
            // Its PromptSubmitted then sets the status.
            let sent = self.send_held_input(agent_id, tab);
            (!sent).then_some(status)
        };
        eventlog::log(format!("acp {agent_id} live gen {gen}"));
        if let Some(status) = status {
            self.set_status(agent_id, status, "reconnected", false);
        }
        // A lead whose subagents reconnected busy shows their roll-up, not just its own state.
        self.reeval_roll(agent_id);
        // Reports of turns that ended while hmux was closed (queued during the replay) go
        // out now, and a lead that comes up idle takes the wakes waiting for it.
        self.mark_due(agent_id);
        self.deliver_due();
        self.tidy_due();
        true
    }

    /// A reconnect after a dropped connection is live again (see
    /// [`AcpRuntime::reattach`]): input held meanwhile goes out.
    pub(super) fn on_reattached(&self, agent_id: &str, gen: u64) -> bool {
        {
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return false;
            };
            tab.reattaching = false;
            Self::answer_held(tab);
            self.send_held_input(agent_id, tab);
        }
        eventlog::log(format!("acp {agent_id} live again gen {gen}"));
        // Wakes held back while it reconnected (see `deliver_to`) go out now.
        self.mark_due(agent_id);
        self.deliver_due();
        true
    }
}
