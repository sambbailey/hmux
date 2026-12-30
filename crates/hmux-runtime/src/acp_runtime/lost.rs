//! What a tab would lose if its adapter ended now (a turn, background
//! commands), and what it did lose. An adapter ended by anything but the
//! owner's Stop takes that work with it, and nothing inside Claude brings it
//! up again: the ticket board is told ([`AcpSink::work_lost`]) and words it
//! into its next prompt.
//!
//! Both live in the store, so an hmux restart forgets neither.

use hmux_core::store::{AcpAgentInfo, Unfinished};

use super::*;

/// The most commands named, and characters kept of each.
const MAX_COMMANDS: usize = 5;
const MAX_COMMAND_CHARS: usize = 120;

fn label(t: &bg_tasks::BgTask) -> String {
    let text = t.description.as_deref().unwrap_or(&t.command);
    let line = text.lines().next().unwrap_or_default();
    line.chars().take(MAX_COMMAND_CHARS).collect()
}

/// What the tab's live adapter has unfinished. `None` while that cannot be
/// told (no adapter, starting, replaying).
fn unfinished(tab: &Tab) -> Option<Unfinished> {
    if tab.conn.is_none() || tab.quiet || tab.reattaching || tab.parent.is_some() {
        return None;
    }
    let turn = match tab.state() {
        AcpTabState::Running | AcpTabState::Permission { .. } | AcpTabState::Question { .. } => {
            true
        }
        AcpTabState::Ready => tab.after.own_turn(),
        _ => return None,
    };
    // Stopped by the owner: nothing of it is to be picked up again, though a
    // command may run on. The next prompt records anew.
    if tab.after.stopped {
        return Some(Unfinished::default());
    }
    let commands: Vec<String> = tab
        .bg
        .list()
        .iter()
        .filter(|t| !t.unconfirmed && t.state == bg_tasks::BgState::Running)
        .take(MAX_COMMANDS)
        .map(label)
        .collect();
    Some(Unfinished {
        turn,
        // A command ended and Claude has yet to read its result.
        waiting: tab.after.waiting() && commands.is_empty(),
        commands,
    })
}

fn merge(into: &mut Unfinished, from: Unfinished) {
    into.turn |= from.turn;
    into.waiting |= from.waiting;
    for c in from.commands {
        if !into.commands.contains(&c) && into.commands.len() < MAX_COMMANDS {
            into.commands.push(c);
        }
    }
}

/// The note that goes under the next prompt.
fn describe(lost: &Unfinished) -> Option<String> {
    let mut parts = Vec::new();
    if lost.turn {
        parts.push("the turn you were in".to_string());
    }
    for c in &lost.commands {
        parts.push(format!("the background command `{c}`"));
    }
    if lost.waiting {
        parts.push("the result of a background command that had just ended".to_string());
    }
    (!parts.is_empty()).then(|| {
        format!(
            "Your tab was restarted, which cut off {}. Nothing more will come from it. \
             Check where things stand, run again what you still need, and carry on.",
            parts.join(", ")
        )
    })
}

impl AcpRuntime {
    /// Change the tab's stored record; saved only when it changed.
    fn with_record(&self, agent_id: &str, f: impl FnOnce(&mut AcpAgentInfo)) {
        let mut store = lock(&self.0.core.store);
        let Some(info) = store
            .agent_mut(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_mut())
        else {
            return;
        };
        let before = (info.work.clone(), info.lost.clone(), info.account_due);
        f(info);
        if before != (info.work.clone(), info.lost.clone(), info.account_due) {
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
    }

    fn record(&self, agent_id: &str) -> Option<AcpAgentInfo> {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.clone())
    }

    /// Keep the stored record in step with the tab (run as the tabs lock is let go).
    pub(super) fn note_work(&self, agent_id: &str, tab: &mut Tab) {
        let Some(now) = unfinished(tab) else { return };
        if tab.work_noted.as_ref() != Some(&now) {
            tab.work_noted = Some(now.clone());
            self.with_record(agent_id, |i| i.work = now);
        }
    }

    /// A new adapter is coming: what the old one had unfinished is lost.
    pub(super) fn lose_work(&self, agent_id: &str, tab: &mut Tab) {
        tab.work_noted = None;
        self.with_record(agent_id, |i| {
            let work = std::mem::take(&mut i.work);
            merge(&mut i.lost, work);
            // A new adapter is on the current account.
            i.account_due = false;
        });
    }

    /// The owner stopped the tab, or a new prompt takes it from here.
    pub(super) fn forget_lost(&self, agent_id: &str) {
        self.with_record(agent_id, |i| i.lost = Unfinished::default());
    }

    /// The owner stopped the tab: nothing of it is to be picked up again.
    pub(super) fn drop_work(&self, agent_id: &str, tab: &mut Tab) {
        tab.work_noted = None;
        self.with_record(agent_id, |i| {
            i.work = Unfinished::default();
            i.lost = Unfinished::default();
            i.account_due = false;
        });
    }

    /// Remember that the tab is to move to a new account once its work ends.
    pub(super) fn set_account_due(&self, agent_id: &str, due: bool) {
        self.with_record(agent_id, |i| i.account_due = due);
    }

    /// Reconnected to an adapter that outlived hmux: what was waited for is
    /// waited for again, so that its end is not missed.
    pub(super) fn pick_up_work(&self, agent_id: &str, tab: &mut Tab) {
        let Some(info) = self.record(agent_id) else {
            return;
        };
        if tab.parent.is_some() || tab.state() != AcpTabState::Ready {
            return;
        }
        if info.work.waiting || !info.work.commands.is_empty() {
            tab.after.wait();
        }
        if info.account_due && !tab.restart_waiting {
            tab.restart_waiting = true;
            self.0.sink.restart_wait_changed(agent_id);
        }
    }

    fn pending_lost(&self, agent_id: &str, connected: bool) -> Unfinished {
        let Some(info) = self.record(agent_id) else {
            return Unfinished::default();
        };
        let mut lost = info.lost;
        // Without an adapter, what was being done is lost too.
        if !connected {
            merge(&mut lost, info.work);
        }
        lost
    }

    /// Whether a new adapter started over unfinished work.
    pub(super) fn record_has_lost(&self, agent_id: &str) -> bool {
        self.record(agent_id).is_some_and(|i| !i.lost.is_empty())
    }

    /// Whether the tab lost work it has not been told about.
    pub fn has_lost(&self, agent_id: &str) -> bool {
        let connected = self.connected(agent_id);
        describe(&self.pending_lost(agent_id, connected)).is_some()
    }

    /// What to tell the agent it lost, once.
    pub fn take_lost(&self, agent_id: &str) -> Option<String> {
        let connected = self.connected(agent_id);
        let note = describe(&self.pending_lost(agent_id, connected))?;
        self.with_record(agent_id, |i| {
            i.lost = Unfinished::default();
            if !connected {
                i.work = Unfinished::default();
            }
        });
        Some(note)
    }
}
