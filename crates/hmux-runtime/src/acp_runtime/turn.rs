//! Acting on a turn in progress: cancel, answer a permission or question
//! card, and roll a conversation over into a fresh session.

use super::*;

impl AcpRuntime {
    /// Cancel the running turn; an open permission request is answered as
    /// cancelled.
    /// Queued messages stay queued.
    pub fn cancel(&self, agent_id: &str) {
        self.cancel_turn(agent_id, true);
    }

    pub(super) fn cancel_turn(&self, agent_id: &str, hold_queue: bool) {
        // A lead blocked in spawn_agent / wait_agent: its foreground subagent
        // turns end with it (background ones keep running).
        self.cancel_foreground_subs(agent_id);
        let mut tabs = self.tabs();
        let Some(tab) = tabs.get_mut(agent_id) else {
            return;
        };
        tab.hold_queue = hold_queue;
        if tab.state() == AcpTabState::Starting && tab.queued.is_some() {
            // Cancelled before its task went out: the task must not go out after all.
            tab.queued = None;
            tab.turn_origin = None;
        }
        let sid = self.session_id(agent_id);
        let Some(conn) = tab.conn.as_mut() else {
            return;
        };
        let had_cards = !tab.permissions.is_empty();
        for (rpc, card) in tab.permissions.drain(..) {
            Self::write(
                conn,
                &json!({"jsonrpc": "2.0", "id": rpc, "result": cancelled_result(&card)}),
            );
        }
        if let Some(sid) = sid {
            Self::write(
                conn,
                &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}),
            );
        }
        if had_cards {
            // Leave Needs you now, not when the cancelled turn finally ends.
            self.hook(agent_id, HookEvent::ToolFinished);
            self.set_state(agent_id, tab, AcpTabState::Running);
        }
        self.own_turn_cancelled(agent_id, tab);
        eventlog::log(format!("acp {agent_id} cancel"));
    }

    /// Answer the open permission request with one of its options.
    pub fn answer_permission(
        &self,
        agent_id: &str,
        request_id: &str,
        option_id: &str,
    ) -> Result<(), AcpError> {
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id).ok_or(AcpError::NoSuchPermission)?;
        let open = matches!(&tab.state, Some(AcpTabState::Permission { request_id: r, options, .. })
            if r == request_id && options.iter().any(|o| o.id == option_id));
        if !open {
            return Err(AcpError::NoSuchPermission);
        }
        if tab.conn.is_none() {
            return Err(AcpError::NoSuchPermission);
        }
        if tab.reattaching {
            // The answer would be lost on the dropped connection; the card stays.
            return Err(AcpError::Busy);
        }
        let (rpc, _) = tab
            .permissions
            .pop_front()
            .ok_or(AcpError::NoSuchPermission)?;
        let next = tab.permissions.front().map(|(_, card)| card.clone());
        if next.is_none() {
            // Status first: the reply that follows the answer must land after it.
            self.hook(agent_id, HookEvent::ToolFinished);
        }
        let conn = tab.conn.as_mut().expect("checked above");
        Self::write(
            conn,
            &json!({"jsonrpc": "2.0", "id": rpc, "result": {"outcome": {"outcome": "selected", "optionId": option_id}}}),
        );
        self.set_state(agent_id, tab, next.unwrap_or(AcpTabState::Running));
        Ok(())
    }

    /// Answer the open question card (the oldest open card, like a permission).
    pub fn answer_question(
        &self,
        agent_id: &str,
        request_id: &str,
        answer: QuestionAnswer,
    ) -> Result<(), AcpError> {
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id).ok_or(AcpError::NoSuchPermission)?;
        let Some(AcpTabState::Question {
            request_id: r,
            fields,
            ..
        }) = &tab.state
        else {
            return Err(AcpError::NoSuchPermission);
        };
        if r != request_id || tab.conn.is_none() {
            return Err(AcpError::NoSuchPermission);
        }
        let result = match answer {
            QuestionAnswer::Accept(content) => {
                json!({"action": "accept", "content": elicit::answer_content(fields, &content).map_err(AcpError::BadAnswer)?})
            }
            QuestionAnswer::Decline => json!({"action": "decline"}),
        };
        if tab.reattaching {
            // The answer would be lost on the dropped connection; the card stays.
            return Err(AcpError::Busy);
        }
        let (rpc, _) = tab
            .permissions
            .pop_front()
            .ok_or(AcpError::NoSuchPermission)?;
        let next = tab.permissions.front().map(|(_, card)| card.clone());
        if next.is_none() {
            // Status first: the reply that follows the answer must land after it.
            self.hook(agent_id, HookEvent::ToolFinished);
        }
        let conn = tab.conn.as_mut().expect("checked above");
        Self::write(
            conn,
            &json!({"jsonrpc": "2.0", "id": rpc, "result": result}),
        );
        self.set_state(agent_id, tab, next.unwrap_or(AcpTabState::Running));
        Ok(())
    }

    /// Don't auto-compact after the next turn ends (a handoff brief is being written).
    pub fn hold_auto_compact(&self, agent_id: &str) {
        self.tabs()
            .entry(agent_id.to_string())
            .or_default()
            .skip_auto_compact = true;
    }

    /// What the assistant wrote in the tab's latest turn (top-level text), if anything.
    pub fn last_reply(&self, agent_id: &str) -> Option<String> {
        let tabs = self.tabs();
        reply_since_last_prompt(tabs.get(agent_id)?.conv.blocks_from(0))
    }

    /// Replace the tab's session with a fresh one seeded with `brief`: the
    /// stored session id is dropped (Claude keeps the old session on disk),
    /// the conversation is cleared and the seed prompt starts the new session.
    /// Only an idle tab with nothing queued; the tab itself stays.
    pub fn rollover(&self, agent_id: &str, brief: &str) -> Result<(), AcpError> {
        {
            let store = lock(&self.0.core.store);
            store
                .agent(&AgentId(agent_id.to_string()))
                .filter(|a| a.acp.is_some())
                .ok_or(AcpError::UnknownAgent)?;
        }
        if brief.trim().is_empty() {
            return Err(AcpError::Empty);
        }
        {
            let mut tabs = self.tabs();
            let tab = tabs.entry(agent_id.to_string()).or_default();
            let idle = matches!(tab.state(), AcpTabState::Ready | AcpTabState::NotStarted);
            if !idle || !tab.queue.is_empty() || tab.queued.is_some() {
                return Err(AcpError::Busy);
            }
            self.release_foreground(agent_id);
            self.end_host(agent_id, tab);
            tab.launching = None;
            tab.permissions.clear();
            tab.reload_after_turn = false;
            tab.conv = Conversation::default();
            self.set_state(agent_id, tab, AcpTabState::NotStarted);

            tab.force_new = true;
            tab.next_kind = Some(TurnKind::Rollover);
        }
        // What the lead hasn't been told yet travels in the brief.
        let pending = self
            .with_info(agent_id, |i| std::mem::take(&mut i.pending_notes))
            .unwrap_or_default();
        let brief = notes::rollover_brief(brief, &pending);
        self.0.sink.blocks_changed(agent_id, 0);
        self.prompt(agent_id, &seed_prompt(&brief))
    }
}
