//! Queued messages on disk, so they survive an hmux restart. A message that never
//! left hmux goes out by itself afterwards; one that may have been sent, or that the
//! owner stopped, is held for them.
//!
//! The file is written whenever the tabs lock is released, and once more before a
//! message is written to an adapter. Message text is never logged.

use std::sync::atomic::Ordering::SeqCst;

use hmux_core::store::SavedMessage;

use super::*;

pub(super) fn saved(q: &AcpQueued, held: bool, sent: bool) -> SavedMessage {
    SavedMessage {
        text: q.text.clone(),
        files: q.files.clone(),
        origin: q.origin.saved(),
        held,
        sent,
        request: q.request,
    }
}

impl AcpRuntime {
    /// Run as the tabs lock is released.
    pub(super) fn persist_queues(&self, tabs: &mut HashMap<String, Tab>) {
        for (id, tab) in tabs {
            // Nothing is written to an adapter here.
            let _ = self.persist_queue(id, tab);
            if !self.0.subs.detached.load(SeqCst) {
                self.note_work(id, tab);
            }
        }
    }

    /// False when the file does not say what the tab holds: a waiting message must
    /// then not be written to an adapter, or a restart would send it again.
    #[must_use]
    pub(super) fn persist_queue(&self, agent_id: &str, tab: &mut Tab) -> bool {
        // At quit the file stays as the owner left things (see `detach_all`).
        if self.0.subs.detached.load(SeqCst) {
            return false;
        }
        if !tab.restored {
            return true;
        }
        // Stopped or crashed: what waits now is not to go out on its own later.
        if tab.hold_queue || tab.owner_stopped || matches!(tab.state(), AcpTabState::Crashed { .. })
        {
            tab.parked.extend(tab.queue.iter().map(|q| q.id));
        }
        let queued = tab.queued.as_ref().map(|(text, files)| SavedMessage {
            text: text.clone(),
            files: files.clone(),
            origin: tab.queued_origin.saved(),
            held: false,
            sent: false,
            request: None,
        });
        let now: Vec<SavedMessage> = tab
            .waiting
            .iter()
            .map(|(_, q)| saved(q, false, true))
            .chain(tab.steers.values().map(|(q, _)| saved(q, false, true)))
            .chain(tab.sending.clone())
            .chain(queued)
            .chain(tab.unrestored.iter().cloned())
            .chain(tab.queue.iter().map(|q| {
                let held = tab.held.contains(&q.id)
                    || tab.parked.contains(&q.id)
                    || tab.editing == Some(q.id);
                saved(q, held, false)
            }))
            .collect();
        if now == tab.on_disk {
            return true;
        }
        let mut store = lock(&self.0.core.store);
        let Some(info) = store
            .agent_mut(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_mut())
        else {
            return true;
        };
        info.queue.clone_from(&now);
        match store.save() {
            Ok(()) => {
                tab.on_disk = now;
                true
            }
            Err(e) => {
                eventlog::log(format!("store save failed: {e:#}"));
                false
            }
        }
    }

    /// Read what the last run left queued, once per tab. It stays aside until
    /// [`Self::restore_queue`], so a replayed log can't be mistaken for it.
    pub(super) fn load_queue(&self, agent_id: &str, tab: &mut Tab) {
        if std::mem::replace(&mut tab.restored, true) {
            return;
        }
        let left = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .map(|i| i.queue.clone())
            .unwrap_or_default();
        tab.unrestored.clone_from(&left);
        tab.on_disk = left;
    }

    /// Put the last run's messages back in the queue, first and in order. One the
    /// host's log has (`tab.replayed`) is left to what the log rebuilt.
    pub(super) fn restore_queue(&self, agent_id: &str, tab: &mut Tab) {
        let left = std::mem::take(&mut tab.unrestored);
        let replayed = std::mem::take(&mut tab.replayed);
        let mut at = 0;
        let mut sends = false;
        for s in left {
            if s.request.is_some_and(|n| replayed.contains(&n)) {
                continue;
            }
            if let Some(Origin::Agent(n)) = Origin::parse(&s.origin) {
                // Answered meanwhile: it must not reach the agent again.
                if self.open_ask(agent_id, n).is_none() && s.sent {
                    continue;
                }
            }
            tab.next_queued_id += 1;
            let id = tab.next_queued_id;
            if s.held || s.sent {
                tab.held.insert(id);
            } else {
                sends = true;
            }
            tab.queue.insert(
                at,
                AcpQueued {
                    id,
                    text: s.text,
                    files: s.files,
                    origin: Origin::parse(&s.origin).unwrap_or_default(),
                    sent: false,
                    request: s.request,
                    why: None,
                },
            );
            at += 1;
        }
        if at == 0 {
            return;
        }
        // Typed since hmux started: behind what was already waiting.
        if sends {
            if let Some((text, files)) = tab.queued.take() {
                tab.next_queued_id += 1;
                tab.queue.push_back(AcpQueued {
                    id: tab.next_queued_id,
                    text,
                    files,
                    origin: std::mem::take(&mut tab.queued_origin),
                    sent: false,
                    request: None,
                    why: None,
                });
            }
        }
        self.announce_queue(agent_id, tab);
    }

    /// At startup, after [`Self::reconnect_all`]: bring back the queues of tabs with
    /// no adapter left, and start the ones with a message that never left hmux.
    pub fn resume_queues(&self) {
        let ids: Vec<String> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                .filter(|a| a.acp.as_ref().is_some_and(|i| !i.queue.is_empty()))
                .map(|a| a.id.0.clone())
                .collect()
        };
        for id in ids {
            let Some(cwd) = self.agent_cwd(&id) else {
                continue;
            };
            // A Local OpenCode can't be set up without Ollama: its messages wait.
            let ready = !self.is_local(&id) || self.local_models().is_ok();
            let mut tabs = self.tabs();
            let tab = tabs.entry(id.clone()).or_default();
            self.adopt_parent(&id, tab);
            if tab.conn.is_some() || tab.launching.is_some() {
                // Reconnected: its replay restores them.
                continue;
            }
            self.restore_queue(&id, tab);
            if !ready
                || self.0.core.quiet()
                || self.0.core.holds_agent(&id)
                // Its revival starts it, and the queue goes after.
                || self.0.core.is_reviving(&id)
                || tab.next_in_queue().is_none()
                || tab.state() != AcpTabState::NotStarted
            {
                continue;
            }
            let gen = self.start(&id, tab);
            drop(tabs);
            self.launch(&id, gen, &cwd);
        }
    }
}
