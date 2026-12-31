//! Sending prompts: the per-tab queue, steering a running turn and
//! sending queued messages ahead.

use super::*;

/// Hand the owner's mid-turn messages to Claude Code's own queue, so Claude takes
/// them in at its next step instead of after the whole turn. Once there they can't
/// be edited or removed (the adapter can only cancel the whole turn): send now or a
/// stop takes them back.
const QUEUE_AHEAD: bool = true;

impl AcpRuntime {
    /// Send a prompt, starting the adapter first if needed.
    pub fn prompt(&self, agent_id: &str, text: &str) -> Result<(), AcpError> {
        self.prompt_with_files(agent_id, text, &[])
    }

    /// [`AcpRuntime::prompt`] with files attached (absolute paths), sent as
    /// ACP `resource_link`s after the text.
    pub fn prompt_with_files(
        &self,
        agent_id: &str,
        text: &str,
        files: &[String],
    ) -> Result<(), AcpError> {
        // Not in `prompt_from`: hmux's own wake-ups go through it as the owner too.
        self.mark_subs_read(agent_id);
        self.prompt_from(agent_id, text, files, Origin::Owner)
    }

    /// [`AcpRuntime::prompt_with_files`] for a prompt started by `origin`.
    pub(crate) fn prompt_from(
        &self,
        agent_id: &str,
        text: &str,
        files: &[String],
        origin: Origin,
    ) -> Result<(), AcpError> {
        let cwd = self.agent_cwd(agent_id).ok_or(AcpError::UnknownAgent)?;
        // Before the tabs lock: it asks Ollama.
        if self.is_local(agent_id) {
            self.check_local(agent_id, files)?;
        }
        let mut tabs = self.tabs();
        // Under the tabs lock: a stop of everything then finds what starts here.
        if self.0.core.quiet() {
            return Err(AcpError::Stopped);
        }
        let no_clear = self.cannot_clear(agent_id, text);
        if no_clear && origin != Origin::Owner {
            // Whoever sent it would wait for a turn that never runs.
            return Err(AcpError::NoClear);
        }
        self.0.core.release_agent(agent_id);
        let tab = tabs.entry(agent_id.to_string()).or_default();
        self.adopt_parent(agent_id, tab);
        if self.is_local(agent_id) {
            self.end_stale_local(agent_id, tab);
        }
        // The owner typing to a lead that is blocked in one of hmux's wait tools frees it
        // (nothing is cancelled); its short turn then ends and this message goes out.
        if tab.parent.is_none()
            && origin == Origin::Owner
            && !no_clear
            && matches!(
                tab.state(),
                AcpTabState::Running
                    | AcpTabState::Permission { .. }
                    | AcpTabState::Question { .. }
            )
        {
            self.release_waits(agent_id);
        }
        if tab.parent.is_some() && origin == Origin::Owner {
            self.mark_owner_touched(agent_id, tab);
        }
        if matches!(origin, Origin::Lead | Origin::Owner) {
            // Someone above the team spoke: peers may talk freely again.
            self.reset_storm_guard(tab.parent.as_deref().unwrap_or(agent_id));
        }
        if let (Some(lead), Origin::Lead | Origin::Owner) = (tab.parent.clone(), origin) {
            // Talking to a stopped member starts it again.
            if self.with_info(agent_id, |i| i.ended || i.tidied) == Some(true) {
                self.with_info(agent_id, |i| {
                    i.ended = false;
                    i.tidied = false;
                });
                self.0.sink.subagents_changed(&lead);
            }
        }
        if let (Some(lead), Origin::Owner, false) = (tab.parent.clone(), origin, no_clear) {
            // The lead always knows what the owner told its subagent.
            self.note_owner_message(agent_id, &lead, text);
        }
        // A tab replaying its host's log (or reconnecting to it) takes input like one
        // starting: it goes out once live.
        let state = if tab.quiet || tab.reattaching {
            AcpTabState::Starting
        } else {
            tab.state()
        };
        match state {
            AcpTabState::Starting if tab.queued.is_none() => {
                // Loading a stored session: the prompt goes out once it's ready.
                tab.queued = Some((text.to_string(), files.to_vec()));
                tab.queued_origin = origin;
                return Ok(());
            }
            AcpTabState::Running
            | AcpTabState::Permission { .. }
            | AcpTabState::Question { .. }
                if !no_clear
                    && (origin == Origin::Owner && Self::can_queue_ahead(tab)
                        || matches!(origin, Origin::Agent(_))
                            && self.can_take_question(agent_id, tab)) =>
            {
                // As in Claude Code: it waits in Claude Code's own queue, and Claude takes
                // it in at its next step without stopping what it's doing.
                tab.next_queued_id += 1;
                let q = AcpQueued {
                    id: tab.next_queued_id,
                    text: text.to_string(),
                    files: files.to_vec(),
                    origin,
                    sent: false,
                    request: None,
                    why: None,
                };
                self.send_ahead(agent_id, tab, q);
                return Ok(());
            }
            AcpTabState::Starting
            | AcpTabState::Running
            | AcpTabState::Permission { .. }
            | AcpTabState::Question { .. } => {
                tab.next_queued_id += 1;
                tab.queue.push_back(AcpQueued {
                    id: tab.next_queued_id,
                    text: text.to_string(),
                    files: files.to_vec(),
                    origin,
                    sent: false,
                    request: None,
                    why: None,
                });
                self.announce_queue(agent_id, tab);
                return Ok(());
            }
            _ if no_clear => {
                self.answer_clear(agent_id, tab, text);
                return Ok(());
            }
            AcpTabState::Ready if tab.conn.is_some() => {
                tab.next_origin = Some(origin);
                self.send_prompt(agent_id, tab, text.to_string(), files.to_vec());
                return Ok(());
            }
            _ => {}
        }
        // Not running: start the adapter; the prompt goes out once it's ready.
        tab.queued = Some((text.to_string(), files.to_vec()));
        tab.queued_origin = origin;
        let gen = self.start(agent_id, tab);
        drop(tabs);
        self.launch(agent_id, gen, &cwd);
        Ok(())
    }

    /// Deliver a message the owner typed, once the board has heard of it. It
    /// starts the adapter if needed and lifts a stop's hold on the tab.
    pub(crate) fn send_typed(
        &self,
        agent_id: &str,
        text: &str,
        files: &[String],
        mentions: &[String],
    ) -> Result<(), AcpError> {
        // The owner wrote here (only typed messages come this way, never a wake).
        self.owner_wrote(agent_id);
        // Before the prompt, which carries the note saying who may be asked.
        self.grant_asks(agent_id, mentions);
        self.prompt_with_files(agent_id, text, files)
    }

    /// Whether an owner's message waits here, not yet taken in.
    pub(crate) fn owner_message_waits(&self, agent_id: &str) -> bool {
        self.tabs().get(agent_id).is_some_and(|t| {
            t.queued.is_some() && t.queued_origin == Origin::Owner
                || t.queue.iter().any(|q| q.origin == Origin::Owner)
        })
    }

    /// Messages waiting for the turn to end, oldest first.
    pub fn queue(&self, agent_id: &str) -> Vec<AcpQueued> {
        self.tabs()
            .get(agent_id)
            .map(|t| self.queue_view(agent_id, t))
            .unwrap_or_default()
    }

    /// Take a message out of the queue (to edit or drop it).
    pub fn unqueue(&self, agent_id: &str, id: u64) -> Option<AcpQueued> {
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id)?;
        let at = tab.queue.iter().position(|q| q.id == id)?;
        let q = tab.queue.remove(at);
        tab.held.remove(&id);
        if tab.editing == Some(id) {
            tab.editing = None;
        }
        self.announce_queue(agent_id, tab);
        q
    }

    /// Start editing a queued message in place: it keeps its place, and the queue
    /// won't send it until the edit ends. False if it already went.
    pub fn begin_edit(&self, agent_id: &str, id: u64) -> bool {
        let mut tabs = self.tabs();
        let Some(tab) = tabs.get_mut(agent_id) else {
            return false;
        };
        let queued = tab.queue.iter().any(|q| q.id == id);
        if queued {
            tab.editing = Some(id);
        }
        queued
    }

    /// End an edit: `Some(text)` replaces the message's text where it stands (empty
    /// text removes it), `None` leaves it as it was. If the turn ended meanwhile,
    /// the queue goes on now. False if the message is no longer queued.
    pub fn end_edit(&self, agent_id: &str, id: u64, text: Option<String>) -> bool {
        let mut tabs = self.tabs();
        let Some(tab) = tabs.get_mut(agent_id) else {
            return false;
        };
        if tab.editing == Some(id) {
            tab.editing = None;
        }
        let Some(at) = tab.queue.iter().position(|q| q.id == id) else {
            return false;
        };
        if let Some(text) = text {
            if text.trim().is_empty() && tab.queue[at].files.is_empty() {
                tab.queue.remove(at);
                tab.held.remove(&id);
            } else {
                tab.queue[at].text = text;
            }
            self.announce_queue(agent_id, tab);
        }
        let idle = !(tab.quiet || tab.reattaching) && tab.state() == AcpTabState::Ready;
        if idle && tab.conn.is_some() && !tab.hold_queue {
            self.send_next(agent_id, tab);
        }
        true
    }

    /// Send a queued message next: a running turn is stopped first, and the
    /// message goes out as soon as it has ended.
    pub fn send_now(&self, agent_id: &str, id: u64) -> Result<(), AcpError> {
        let busy = {
            let mut tabs = self.tabs();
            // Before the message is taken out of the queue: it would be lost.
            if self.0.core.quiet() {
                return Err(AcpError::Stopped);
            }
            let tab = tabs.get_mut(agent_id).ok_or(AcpError::NotQueued)?;
            if let Some(at) = tab.waiting.iter().position(|(_, q)| q.id == id) {
                // Claude Code already holds it for its next step: take it back, first in
                // hmux's queue, and stop the turn (which ends what Claude Code held too);
                // the stopped turn's end sends it.
                let (_, mut q) = tab.waiting.remove(at).expect("found above");
                q.sent = false;
                tab.queue.push_front(q);
                self.announce_queue(agent_id, tab);
                tab.hold_queue = false;
                // Before the wait returns: its result goes down with the turn, so the
                // notes it would carry stay owed (see `mcp::text`).
                tab.after.stopped = true;
                drop(tabs);
                self.release_waits(agent_id);
                self.cancel_turn(agent_id, false);
                return Ok(());
            }
            let at = tab
                .queue
                .iter()
                .position(|q| q.id == id)
                .ok_or(AcpError::NotQueued)?;
            let running = matches!(
                tab.state(),
                AcpTabState::Running
                    | AcpTabState::Permission { .. }
                    | AcpTabState::Question { .. }
            );
            if running && self.cannot_clear(agent_id, &tab.queue[at].text) {
                // Not worth stopping the turn for: it is answered when the turn ends.
                return Err(AcpError::NoClear);
            }
            // The owner's click starts an agent stopped with all others.
            self.0.core.release_agent(agent_id);
            let q = tab.queue.remove(at).expect("found above");
            tab.held.remove(&id);
            tab.hold_queue = false;
            if tab.editing == Some(id) {
                tab.editing = None;
            }
            if q.origin == Origin::Owner && Self::can_steer(tab) {
                // Into the running turn at once: Claude stops what it's generating
                // (a running tool goes on in the background) and reads it.
                self.announce_queue(agent_id, tab);
                self.steer(agent_id, tab, q);
                return Ok(());
            }
            tab.queue.push_front(q);
            self.announce_queue(agent_id, tab);
            match if tab.quiet || tab.reattaching {
                AcpTabState::Starting
            } else {
                tab.state()
            } {
                AcpTabState::Running
                | AcpTabState::Permission { .. }
                | AcpTabState::Question { .. } => {
                    tab.after.stopped = true;
                    true
                }
                AcpTabState::Starting => return Ok(()),
                AcpTabState::Ready if tab.conn.is_some() => {
                    self.send_next(agent_id, tab);
                    return Ok(());
                }
                _ => false,
            }
        };
        if busy {
            // A lead blocked in a wait is released, not allowed to cancel its subagent's work.
            self.release_waits(agent_id);
            self.cancel_turn(agent_id, false);
            return Ok(());
        }
        // Not running (stopped, crashed): start it; the queue goes once it's ready.
        let Some(q) = self.unqueue(agent_id, id) else {
            return Ok(());
        };
        if matches!(q.origin, Origin::Agent(_)) {
            // Another agent still waits for the answer.
            return self.prompt_from(agent_id, &q.text, &q.files, q.origin);
        }
        self.prompt_with_files(agent_id, &q.text, &q.files)
    }

    /// Another agent asked for the running turn: a message that joined it would
    /// change, or replace, the answer sent back.
    fn answers_an_agent(tab: &Tab) -> bool {
        matches!(tab.turn_origin, Some(Origin::Agent(_)))
    }

    /// A turn is running that a message can join: the adapter takes steering,
    /// the turn's prompt is in flight and the user hasn't stopped it.
    pub(super) fn can_steer(tab: &Tab) -> bool {
        !tab.hold_queue
            && !Self::answers_an_agent(tab)
            && tab
                .conn
                .as_ref()
                .is_some_and(|c| c.steering && c.pending.values().any(|k| *k == Pending::Prompt))
    }

    /// A turn is running that Claude Code's own queue can take a message for: it
    /// folds the message in at Claude's next step. Only a top-level tab's (a
    /// subagent's turns report to its lead one prompt at a time).
    pub(super) fn can_queue_ahead(tab: &Tab) -> bool {
        QUEUE_AHEAD
            && !tab.hold_queue
            && tab.parent.is_none()
            && !Self::answers_an_agent(tab)
            && tab.conn.as_ref().is_some_and(|c| {
                c.prompt_queueing && c.pending.values().any(|k| *k == Pending::Prompt)
            })
    }

    /// Send a message mid-turn into Claude Code's queue. It stays in hmux's queue
    /// (as sent) until Claude takes it in (see [`Self::take_in_next`]).
    pub(super) fn send_ahead(&self, agent_id: &str, tab: &mut Tab, mut q: AcpQueued) {
        let (Some(sid), Some(conn)) = (self.session_id(agent_id), tab.conn.as_mut()) else {
            tab.queue.push_back(q);
            return self.announce_queue(agent_id, tab);
        };
        let id = conn.next_id + 1;
        if self.clears(agent_id, &q.text) {
            tab.clear_sent = Some(std::time::SystemTime::now());
        }
        // Told once Claude takes it in (see `take_in_next`): until then it can come back.
        let text = if q.text.trim_start().starts_with('/') {
            q.text.clone()
        } else if let Origin::Agent(n) = q.origin {
            self.note_asked(agent_id, n, id);
            with_notes(
                self.mention_notes(agent_id).as_deref(),
                &notes::mid_turn(&q.text, n),
            )
        } else {
            with_notes(self.mention_notes(agent_id).as_deref(), &q.text)
        };
        let params = json!({"sessionId": sid, "prompt": prompt_content(&text, &q.files)});
        q.sent = true;
        q.request = Some(id);
        tab.waiting.push_back((id, q));
        let saved = self.persist_queue(agent_id, tab);
        let conn = tab.conn.as_mut().expect("checked above");
        if !saved || !Self::request(conn, "session/prompt", Pending::Queued(id), params) {
            conn.pending.remove(&id);
            if let Some((_, mut q)) = tab.waiting.pop_back() {
                q.sent = false;
                q.request = None;
                tab.queue.push_back(q);
            }
        }
        self.announce_queue(agent_id, tab);
    }

    /// The owner's messages and other agents' questions waiting in hmux's queue go
    /// to Claude Code's (oldest first) when a running turn can take them; the rest
    /// wait for it to end.
    pub(super) fn send_queue_ahead(&self, agent_id: &str, tab: &mut Tab) {
        if !Self::can_queue_ahead(tab) {
            return;
        }
        let questions = self.can_take_question(agent_id, tab);
        let held = &tab.held;
        let (owner, rest): (Vec<_>, Vec<_>) = tab.queue.drain(..).partition(|q| {
            (q.origin == Origin::Owner || questions && matches!(q.origin, Origin::Agent(_)))
                && !held.contains(&q.id)
                && !self.cannot_clear(agent_id, &q.text)
        });
        tab.queue.extend(rest);
        for q in owner {
            self.send_ahead(agent_id, tab, q);
        }
    }

    /// The running turn handed off to the oldest waiting prompt: Claude took it in.
    /// It shows in the transcript, and the turn goes on under it.
    pub(super) fn take_in_next(&self, agent_id: &str, tab: &mut Tab) {
        let Some((id, q)) = tab.waiting.pop_front() else {
            return;
        };
        if let Some(conn) = tab.conn.as_mut() {
            conn.pending.insert(id, Pending::Prompt);
        }
        if self.clears(agent_id, &q.text) {
            self.conversation_cleared(agent_id, tab);
        }
        if let Origin::Agent(n) = q.origin {
            if !tab.asked.contains(&n) && self.open_ask(agent_id, n).is_some() {
                tab.asked.push(n);
            }
        }
        let at = tab.conv.len();
        tab.conv.push_prompt(&shown_prompt(&q.text, &q.files));
        tab.conv.split_notes_in_last_prompt();
        if !tab.quiet && !q.text.trim_start().starts_with('/') {
            self.mentions_told(agent_id);
        }
        self.0.sink.blocks_changed(agent_id, at);
        self.announce_queue(agent_id, tab);
    }

    /// A waiting prompt answered before Claude took it in (the turn was stopped, or
    /// the adapter refused it): back in hmux's queue, to go when a turn ends. Replayed,
    /// the log can't say whether the owner removed it since: held.
    pub(super) fn queued_answered(&self, agent_id: &str, tab: &mut Tab, id: u64, msg: &Value) {
        let Some(at) = tab.waiting.iter().position(|(i, _)| *i == id) else {
            return;
        };
        let (_, mut q) = tab.waiting.remove(at).expect("found above");
        if let Some(err) = msg.get("error") {
            eventlog::log(format!(
                "acp {agent_id} queued prompt error: {}",
                err.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
            ));
        }
        if matches!(q.origin, Origin::Agent(n) if self.open_ask(agent_id, n).is_none()) {
            // Answered already: it is not owed again.
        } else if tab.quiet {
            tab.hold(q);
        } else {
            q.sent = false;
            tab.queue.push_back(q);
        }
        self.announce_queue(agent_id, tab);
    }

    /// Whether a prompt's answer says its turn ran to its end.
    pub(super) fn ran_to_end(msg: &Value) -> bool {
        msg.get("error").is_none()
            && msg
                .pointer("/result/stopReason")
                .and_then(Value::as_str)
                .is_some_and(|r| r != "cancelled")
    }

    /// Waiting prompt `id` ran to its end while an earlier one still looks unanswered.
    /// Prompts are answered in order, so the earlier answers were lost (the host's log
    /// misses lines when the disk is full): those turns are over, and `id` was the
    /// running one. The caller handles its answer as any turn's.
    pub(super) fn earlier_answers_lost(&self, agent_id: &str, tab: &mut Tab, id: u64) {
        eventlog::log(format!(
            "acp {agent_id} missed an answer before prompt {id}"
        ));
        while tab.waiting.front().is_some_and(|(n, _)| *n <= id) {
            self.take_in_next(agent_id, tab);
        }
        if let Some(conn) = tab.conn.as_mut() {
            conn.pending.retain(|n, k| *k != Pending::Prompt || *n > id);
        }
    }

    /// The host's log misses lines here: whether the running turn ended, or a card was
    /// answered, is unknown. Nothing is left running or open, and what waited is held.
    pub(super) fn on_gap(&self, agent_id: &str, gen: u64) -> bool {
        let mut tabs = self.tabs();
        let Some(tab) = tabs
            .get_mut(agent_id)
            .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
        else {
            return false;
        };
        if !tab.quiet {
            return true;
        }
        eventlog::log(format!("acp {agent_id} host log has a gap"));
        tab.permissions.clear();
        // A Stop may be among the lost lines: ask until a prompt says otherwise.
        tab.after.stopped = true;
        while let Some((_, q)) = tab.waiting.pop_front() {
            tab.hold(q);
        }
        self.announce_queue(agent_id, tab);
        let Some(conn) = tab.conn.as_mut() else {
            return true;
        };
        let before = conn.pending.len();
        conn.pending
            .retain(|_, k| !matches!(k, Pending::Prompt | Pending::Queued(_)));
        if conn.pending.len() != before {
            self.finish_turn(agent_id, tab, subagents::TurnEnd::Failed);
            self.set_state(agent_id, tab, AcpTabState::Ready);
        }
        true
    }

    /// What the queue shows: the prompts Claude Code holds, then hmux's own.
    pub(super) fn queue_view(&self, agent_id: &str, tab: &Tab) -> Vec<AcpQueued> {
        let waiting = tab.waiting.iter().map(|(_, q)| q.clone());
        waiting
            .chain(tab.queue.iter().map(|q| {
                let mut q = q.clone();
                if matches!(q.origin, Origin::Agent(_)) {
                    q.why = Some(self.why_it_waits(agent_id, tab, q.id));
                }
                q
            }))
            .collect()
    }

    /// The queue row's line for another agent's message that has not gone in.
    fn why_it_waits(&self, agent_id: &str, tab: &Tab, id: u64) -> String {
        let name = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .map_or_else(|| "this agent".to_string(), |a| a.name.clone());
        if tab.held.contains(&id) {
            return "Waits for you to send it".to_string();
        }
        match tab.state() {
            AcpTabState::Starting
            | AcpTabState::Running
            | AcpTabState::Permission { .. }
            | AcpTabState::Question { .. }
                if !tab.hold_queue =>
            {
                format!("Sends when {name} finishes this turn")
            }
            _ => format!("Sends after {name}'s next turn"),
        }
    }

    pub(super) fn announce_queue(&self, agent_id: &str, tab: &Tab) {
        self.0
            .sink
            .queue_changed(agent_id, &self.queue_view(agent_id, tab));
    }

    /// Send a message into the running turn. It shows in the transcript once the
    /// adapter takes it; if it can't, it goes back to the queue (see [`Self::steer_answered`]).
    pub(super) fn steer(&self, agent_id: &str, tab: &mut Tab, mut q: AcpQueued) {
        let (Some(sid), Some(conn)) = (self.session_id(agent_id), tab.conn.as_mut()) else {
            return self.requeue(agent_id, tab, q);
        };
        let id = conn.next_id + 1;
        let shown = shown_prompt(&q.text, &q.files);
        let params = json!({
            "sessionId": sid,
            "prompt": prompt_content(&q.text, &q.files),
            // When the turn has already ended, hmux sends it as a prompt itself.
            "_meta": {"steering": {"idleBehavior": "promptRequired"}},
        });
        q.request = Some(id);
        tab.steers.insert(id, (q, shown));
        if !self.persist_queue(agent_id, tab) {
            if let Some((mut q, _)) = tab.steers.remove(&id) {
                q.request = None;
                tab.queue.push_front(q);
                self.announce_queue(agent_id, tab);
            }
            return;
        }
        let conn = tab.conn.as_mut().expect("checked above");
        if !Self::request(conn, "_session/steering", Pending::Steer(id), params) {
            conn.pending.remove(&id);
            if let Some((q, _)) = tab.steers.remove(&id) {
                self.requeue(agent_id, tab, q);
            }
        }
    }

    /// The adapter answered a steer: shown in the transcript when it joined the
    /// turn; otherwise sent as a prompt (the turn has ended) or queued.
    pub(super) fn steer_answered(&self, agent_id: &str, tab: &mut Tab, id: u64, msg: &Value) {
        let Some((q, shown)) = tab.steers.remove(&id) else {
            return;
        };
        if let Some(err) = msg.get("error") {
            eventlog::log(format!(
                "acp {agent_id} steer error: {}",
                err.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
            ));
            return self.requeue(agent_id, tab, q);
        }
        if msg.pointer("/result/outcome").and_then(Value::as_str) == Some("promptRequired") {
            return self.requeue(agent_id, tab, q);
        }
        let at = tab.conv.len();
        tab.conv.push_prompt(&shown);
        self.0.sink.blocks_changed(agent_id, at);
    }

    /// A message that couldn't join the turn: sent now if the tab is ready,
    /// else it waits in the queue like any other.
    pub(super) fn requeue(&self, agent_id: &str, tab: &mut Tab, mut q: AcpQueued) {
        // The adapter did not take it: it never left.
        q.request = None;
        if tab.state() == AcpTabState::Ready
            && tab.conn.is_some()
            && tab.next_in_queue().is_none()
            && !tab.hold_queue
        {
            tab.next_origin = Some(q.origin);
            match self.send_saved(agent_id, tab, q) {
                Ok(()) => return,
                Err(back) => q = back,
            }
        }
        tab.queue.push_back(q);
        self.announce_queue(agent_id, tab);
    }

    /// Send the next queued message (the tab is ready).
    pub(super) fn send_next(&self, agent_id: &str, tab: &mut Tab) -> bool {
        if self.0.core.holds_agent(agent_id) {
            // Stopped with all others: it goes once the owner writes to the agent.
            return false;
        }
        while let Some(at) = tab.next_in_queue() {
            if tab.editing == Some(tab.queue[at].id) {
                // First in line is being edited: the queue waits for the edit (see `end_edit`).
                return false;
            }
            let q = tab.queue.remove(at).expect("found above");
            self.announce_queue(agent_id, tab);
            if self.answer_clear(agent_id, tab, &q.text) {
                continue;
            }
            tab.next_origin = Some(q.origin);
            return match self.send_saved(agent_id, tab, q) {
                Ok(()) => true,
                Err(q) => {
                    tab.queue.insert(at, q);
                    self.announce_queue(agent_id, tab);
                    false
                }
            };
        }
        false
    }

    /// [`Self::send_prompt`] for a message that waited: on disk as sent before it is
    /// written, so a restart in between holds it rather than losing or repeating it.
    /// Where that can't be saved (hmux is quitting), the message is handed back.
    fn send_saved(&self, agent_id: &str, tab: &mut Tab, mut q: AcpQueued) -> Result<(), AcpQueued> {
        let before = q.request;
        q.request = tab.conn.as_ref().map(|c| c.next_id + 1);
        tab.sending = Some(saved_queue::saved(&q, false, true));
        if !self.persist_queue(agent_id, tab) {
            tab.sending = None;
            tab.next_origin = None;
            q.request = before;
            return Err(q);
        }
        self.send_prompt(agent_id, tab, q.text, q.files);
        tab.sending = None;
        Ok(())
    }

    pub(super) fn send_prompt(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        text: String,
        files: Vec<String>,
    ) {
        let Some(sid) = self.session_id(agent_id) else {
            return;
        };
        if tab.conn.is_none() {
            return;
        }
        // Whatever this asks for, the agent goes on from here.
        self.forget_lost(agent_id);
        if self.is_local(agent_id) && self.hold_for_model(agent_id, tab, &text, &files) {
            return;
        }
        if self.clears(agent_id, &text) {
            tab.clear_sent = Some(std::time::SystemTime::now());
            self.conversation_cleared(agent_id, tab);
        }
        // A new turn: what waits goes after it, as usual.
        if !tab.hold_queue {
            tab.parked.clear();
        }
        tab.turn_origin = Some(tab.next_origin.take().unwrap_or_default());
        self.new_turn_for_sub(agent_id, tab);
        let carries = tab.parent.is_none() || tab.teammate;
        // The id `request` gives the prompt below: what it carries is in flight under it.
        let prompt_id = tab.conn.as_ref().map_or(0, |c| c.next_id + 1);
        let mut mentions = None;
        let text = if carries {
            let kind = match tab.next_kind.take() {
                Some(k) => k,
                None if tab.skip_auto_compact => TurnKind::Handoff,
                None => TurnKind::Ordinary,
            };
            if kind == TurnKind::Ordinary && !text.trim_start().starts_with('/') {
                mentions = self.mention_notes(agent_id);
            }
            let text = self.take_for_prompt(agent_id, kind, text, prompt_id);
            with_notes(mentions.as_deref(), &text)
        } else {
            text
        };
        // This turn's end decides what the tab waits for from here.
        tab.after = Default::default();
        // Status first: the turn's end must land after its start.
        self.hook(agent_id, HookEvent::PromptSubmitted);
        let conn = tab.conn.as_mut().expect("checked above");
        let content = prompt_content(&text, &files);
        let written = Self::request(
            conn,
            "session/prompt",
            Pending::Prompt,
            json!({"sessionId": sid, "prompt": content}),
        );
        if carries {
            // Only now are the reports and notes it carries delivered (a prompt that never
            // got written leaves them owed; a crash before this leaves them in flight).
            self.prompt_written(agent_id, prompt_id, written);
            if written && mentions.is_some() {
                self.mentions_told(agent_id);
            }
        }
        if tab.parent.is_some() || matches!(tab.turn_origin, Some(Origin::Agent(_))) {
            // Saved so the turn still reaches the lead (or who asked) the same way if hmux restarts before it ends.
            let prompt_id = conn.next_id;
            self.save_turn(agent_id, tab.turn_origin.map(|o| (o, prompt_id)));
        }
        let shown = shown_prompt(&text, &files);
        let at = tab.conv.len();
        tab.turn_from = at;
        tab.heard = Some(std::time::Instant::now());
        tab.conv.push_prompt(&shown);
        tab.conv.split_notes_in_last_prompt();
        self.set_state(agent_id, tab, AcpTabState::Running);
        self.0.sink.blocks_changed(agent_id, at);
    }

    /// Send the prompt that waited for the tab to be ready; true if one went.
    pub(super) fn send_queued(&self, agent_id: &str, tab: &mut Tab) -> bool {
        let Some((text, files)) = tab.queued.take() else {
            return false;
        };
        let origin = std::mem::take(&mut tab.queued_origin);
        if self.answer_clear(agent_id, tab, &text) {
            return false;
        }
        tab.next_origin = Some(origin);
        let q = AcpQueued {
            id: 0,
            text,
            files,
            origin,
            sent: false,
            request: None,
            why: None,
        };
        match self.send_saved(agent_id, tab, q) {
            Ok(()) => true,
            Err(q) => {
                tab.queued = Some((q.text, q.files));
                tab.queued_origin = q.origin;
                false
            }
        }
    }

    /// Input that arrived while the tab replayed or reconnected (typed, or a lead's
    /// wake) goes out now, as `start_ready` would send it; true if a prompt went.
    pub(super) fn send_held_input(&self, agent_id: &str, tab: &mut Tab) -> bool {
        self.restore_queue(agent_id, tab);
        let sent = tab.state() == AcpTabState::Ready
            && !self.0.core.quiet()
            && (self.send_queued(agent_id, tab)
                || !tab.hold_queue && self.send_next(agent_id, tab));
        if !matches!(tab.state(), AcpTabState::Ready | AcpTabState::Starting) {
            // Live mid-turn (or with a card open): the prompt held for start-up waits
            // in the queue instead, shown there, and goes when the turn ends.
            if let Some((text, files)) = tab.queued.take() {
                tab.next_queued_id += 1;
                let origin = std::mem::take(&mut tab.queued_origin);
                tab.queue.push_front(AcpQueued {
                    id: tab.next_queued_id,
                    text,
                    files,
                    origin,
                    sent: false,
                    request: None,
                    why: None,
                });
                self.announce_queue(agent_id, tab);
            }
        }
        // Live mid-turn: what waits and can join goes to Claude Code's queue.
        self.send_queue_ahead(agent_id, tab);
        // Live and idle: a turn that ended unseen may still owe a reply.
        if !sent && tab.state() == AcpTabState::Ready {
            self.chase_asked(agent_id, tab);
        }
        sent
    }
}

fn with_notes(notes: Option<&str>, text: &str) -> String {
    notes.map_or_else(|| text.to_string(), |n| format!("{n}\n\n{text}"))
}
