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

impl AcpRuntime {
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
