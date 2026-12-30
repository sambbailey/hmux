//! Restarting a tab that is at work waits until it has finished, so a restart
//! never ends a turn or a background command the owner did not mean to lose.
//! The wait lives in memory only: closing the server forgets it.

use super::*;

/// The tab has a turn going, a first message on its way, or background
/// commands (or Claude's turn about them) to wait for.
pub(super) fn at_work(tab: &Tab) -> bool {
    match tab.state() {
        AcpTabState::Running | AcpTabState::Permission { .. } | AcpTabState::Question { .. } => {
            true
        }
        AcpTabState::Starting => tab.queued.is_some(),
        AcpTabState::Ready => tab.after.pending() || tab.bg.running() > 0,
        _ => false,
    }
}

impl AcpRuntime {
    /// Restart the tab once its work is over. False when it has none: nothing
    /// is kept then, and the caller restarts it right away.
    pub fn restart_when_done(&self, agent_id: &str) -> bool {
        let mut tabs = self.tabs();
        let Some(tab) = tabs.get_mut(agent_id).filter(|t| at_work(t)) else {
            return false;
        };
        self.wait_to_restart(agent_id, tab);
        true
    }

    pub(super) fn wait_to_restart(&self, agent_id: &str, tab: &mut Tab) {
        if !tab.restart_waiting {
            tab.restart_waiting = true;
            eventlog::log(format!("acp {agent_id} restart waits for its work"));
            self.0.sink.restart_wait_changed(agent_id);
        }
    }

    /// The owner changed their mind: the tab just goes on.
    pub fn cancel_restart(&self, agent_id: &str) {
        if let Some(tab) = self.tabs().get_mut(agent_id) {
            self.end_restart_wait(agent_id, tab);
            self.set_account_due(agent_id, false);
        }
    }

    /// Whether a restart waits for the tab's work to end.
    pub fn restart_waits(&self, agent_id: &str) -> bool {
        self.tabs().get(agent_id).is_some_and(|t| t.restart_waiting)
    }

    pub(super) fn end_restart_wait(&self, agent_id: &str, tab: &mut Tab) {
        if std::mem::take(&mut tab.restart_waiting) {
            self.0.sink.restart_wait_changed(agent_id);
        }
    }

    /// Restart the tabs whose work is over.
    pub(super) fn restart_due(&self) {
        let due: Vec<String> = self
            .tabs()
            .iter()
            .filter(|(_, t)| t.restart_waiting && !at_work(t))
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            // A prompt that slipped in keeps the tab busy: it waits on.
            self.reload_if_idle(&id);
        }
    }
}
