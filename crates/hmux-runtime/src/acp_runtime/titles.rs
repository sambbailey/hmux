//! Naming a chat tab after its session's title.
//!
//! The adapter sends the title. After `/clear` it is no help: Claude Code goes
//! on in a new session, but the adapter reads the old one's title again and
//! never asks for another. The new title is in the new session's file.

use std::time::SystemTime;

use super::*;
use crate::session_title;

/// A cleared conversation, until the adapter starts again.
pub(super) struct Cleared {
    since: SystemTime,
    /// The session Claude Code went on in, once found.
    session: Option<String>,
}

pub(super) fn is_clear(text: &str) -> bool {
    text.trim() == "/clear"
}

/// The answer to `/clear` in a `run_on` tab. Claude Code goes on in a new session
/// after it, which the app's Mac doesn't let a remote's tab do.
pub(super) const NO_CLEAR: &str =
    "/clear isn't available when Claude runs on another Mac. Open a new tab instead.";

impl AcpRuntime {
    /// Whether `text` is a `/clear` this tab can't have.
    pub(super) fn cannot_clear(&self, agent_id: &str, text: &str) -> bool {
        is_clear(text) && self.run_on(agent_id).is_some()
    }

    /// Whether `text`, sent to Claude, starts the conversation over.
    pub(super) fn clears(&self, agent_id: &str, text: &str) -> bool {
        is_clear(text) && self.run_on(agent_id).is_none()
    }

    /// Answer a `/clear` this tab can't have in the chat; false for any other message.
    /// Not while a turn runs: what Claude says next would join the answer.
    pub(super) fn answer_clear(&self, agent_id: &str, tab: &mut Tab, text: &str) -> bool {
        if !self.cannot_clear(agent_id, text) {
            return false;
        }
        let at = tab.conv.len();
        tab.conv.push_prompt(text.trim());
        tab.conv.apply(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": NO_CLEAR}}));
        self.0.sink.blocks_changed(agent_id, at);
        true
    }

    pub(super) fn title_changed(&self, agent_id: &str, tab: &Tab, title: &str) {
        if tab.cleared.is_none() {
            self.auto_name(agent_id, title);
        }
    }

    /// `/clear` reached Claude: the old conversation's title goes.
    pub(super) fn conversation_cleared(&self, agent_id: &str, tab: &mut Tab) {
        tab.cleared = Some(Cleared {
            since: tab.clear_sent.take().unwrap_or_else(SystemTime::now),
            session: None,
        });
        if let Some(name) = self.0.core.reset_auto_name(agent_id) {
            self.0.sink.agent_renamed(agent_id, &name);
        }
    }

    /// A turn ended: after a `/clear`, look for the new conversation's title.
    pub(super) fn name_after_clear(&self, agent_id: &str, tab: &mut Tab) {
        let (Some(cleared), Some(home)) = (tab.cleared.as_mut(), self.0.home.as_ref()) else {
            return;
        };
        let projects = home.join(".claude/projects");
        if cleared.session.is_none() {
            cleared.session = self
                .session_id(agent_id)
                .and_then(|s| session_title::cleared_session(&projects, &s, cleared.since));
        }
        let title = cleared
            .session
            .as_ref()
            .and_then(|s| session_title::read_title(&projects, s));
        if let Some(title) = title {
            self.auto_name(agent_id, &title);
        }
    }

    fn auto_name(&self, agent_id: &str, title: &str) {
        if let Some(name) = self.0.core.auto_name_agent(agent_id, title) {
            self.0.sink.agent_renamed(agent_id, &name);
        }
    }
}
