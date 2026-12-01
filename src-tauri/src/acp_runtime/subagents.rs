//! Subagents of a Claude tab: hmux-owned ACP sessions the lead starts through
//! its `spawn_agent` / `message_agent` / `wait_agent` tools and the owner can
//! type to directly. Each subagent is its own agent (kind `Acp`, `parent_id`
//! = the lead) with its own adapter process. Conversation text is never logged.

use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use hmux_core::ids::AgentId;
use serde::Serialize;
use serde_json::{json, Value};

use super::notes::{clip, Origin};
use super::{isolation_meta, reply_since_last_prompt, AcpError, AcpRuntime, AcpTabState, Tab};
use crate::app_state::lock;
use crate::eventlog;

/// Tools a subagent must not have: Claude's own subagent and team tools (no
/// nesting, and hmux owns subagents).
pub const DISALLOWED_TOOLS: [&str; 5] = ["Agent", "Task", "SendMessage", "TeamCreate", "TeamDelete"];

/// Mode, model and effort copied from the lead when a subagent is spawned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartPicks {
    pub mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// A subagent just created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnedSub {
    pub id: String,
    pub name: String,
}

/// A subagent as the lead's view lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubagentInfo {
    pub id: String,
    pub name: String,
    pub state: AcpTabState,
    /// Who started the turn in progress, when one is.
    pub origin_running: Option<Origin>,
}

/// The last turn a subagent finished.
#[derive(Debug, Clone, Default)]
struct TurnDone {
    seq: u64,
    final_msg: String,
}

/// What waiters and cancellers share. Lock order: tabs, then these.
#[derive(Default)]
pub struct Shared {
    turns: Mutex<HashMap<String, TurnDone>>,
    cv: Condvar,
    /// Lead id -> subagents it is blocked on right now.
    foreground: Mutex<HashMap<String, Vec<String>>>,
    /// Subagents whose wait was cancelled with their lead's turn.
    cancelled: Mutex<HashSet<String>>,
}

/// `_meta` for a subagent's `session/new` and `session/load`.
fn subagent_meta() -> Value {
    let mut m = isolation_meta();
    m["claudeCode"]["options"]["disallowedTools"] = json!(DISALLOWED_TOOLS);
    m
}

impl AcpRuntime {
    /// `_meta` for the agent's `session/new` / `session/load`: isolation, plus
    /// the disabled subagent tools for a subagent.
    pub(super) fn session_meta(&self, agent_id: &str) -> Value {
        if self.parent_of(agent_id).is_some() {
            subagent_meta()
        } else {
            isolation_meta()
        }
    }

    fn parent_of(&self, agent_id: &str) -> Option<String> {
        lock(&self.0.core.store).agent(&AgentId(agent_id.to_string())).and_then(|a| a.acp.as_ref()).and_then(|i| i.parent_id.clone())
    }

    /// Learn from the store that this tab is a subagent (restored tabs).
    pub(super) fn adopt_parent(&self, agent_id: &str, tab: &mut Tab) {
        if tab.parent.is_none() {
            tab.parent = self.parent_of(agent_id);
        }
    }

    /// Record how the tab's turn ended and wake anyone waiting on it.
    pub(super) fn finish_turn(&self, agent_id: &str, tab: &mut Tab) {
        tab.turn_origin = None;
        if tab.parent.is_none() {
            return;
        }
        let msg = reply_since_last_prompt(tab.conv.blocks_from(0)).map(|t| clip(&t)).unwrap_or_default();
        let mut turns = lock(&self.0.subs.turns);
        let e = turns.entry(agent_id.to_string()).or_default();
        e.seq += 1;
        e.final_msg = msg;
        drop(turns);
        self.0.subs.cv.notify_all();
    }

    pub(super) fn notify_waiters(&self) {
        self.0.subs.cv.notify_all();
    }

    /// The subagents `lead` is blocked on, now cancelled: their waits end
    /// with [`AcpError::Cancelled`].
    pub(super) fn take_foreground(&self, lead: &str) -> Vec<String> {
        let subs = lock(&self.0.subs.foreground).remove(lead).unwrap_or_default();
        if !subs.is_empty() {
            lock(&self.0.subs.cancelled).extend(subs.iter().cloned());
            self.0.subs.cv.notify_all();
        }
        subs
    }

    #[cfg(test)]
    pub(super) fn foreground_waits(&self, lead: &str) -> usize {
        lock(&self.0.subs.foreground).get(lead).map_or(0, Vec::len)
    }

    /// The lead's subagent named by id or name: an exact id, an exact name,
    /// else one case-insensitive name.
    fn resolve_sub(&self, lead: &str, who: &str) -> Result<String, AcpError> {
        let store = lock(&self.0.core.store);
        store.agent(&AgentId(lead.to_string())).filter(|a| a.acp.is_some()).ok_or(AcpError::UnknownAgent)?;
        let subs = store.subagents_of(&AgentId(lead.to_string()));
        if let Some(a) = subs.iter().find(|a| a.id.0 == who).or_else(|| subs.iter().find(|a| a.name == who)) {
            return Ok(a.id.0.clone());
        }
        let loose: Vec<_> = subs.iter().filter(|a| a.name.eq_ignore_ascii_case(who)).collect();
        match loose.len() {
            0 => Err(AcpError::UnknownAgent),
            1 => Ok(loose[0].id.0.clone()),
            _ => Err(AcpError::AmbiguousSubagent),
        }
    }

    /// Create a subagent of the Claude tab `lead` and start it on `prompt`
    /// (a lead-started turn). Mode, model and effort are copied from the
    /// lead's tab (`model` overrides the model).
    pub fn spawn_subagent(&self, lead: &str, name: Option<&str>, prompt: &str, model: Option<&str>) -> Result<SpawnedSub, AcpError> {
        let lead_id = AgentId(lead.to_string());
        let (id, name) = {
            let mut store = lock(&self.0.core.store);
            let ws = store.agent(&lead_id).filter(|a| a.acp.is_some()).ok_or(AcpError::UnknownAgent)?.workspace_id.clone();
            let id = store.add_acp_subagent(&ws, &lead_id, name.filter(|n| !n.trim().is_empty()).unwrap_or("subagent")).map_err(|e| AcpError::Io(e.to_string()))?;
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
            let name = store.agent(&id).map(|a| a.name.clone()).unwrap_or_default();
            (id.0, name)
        };
        {
            let mut tabs = lock(&self.0.tabs);
            let picks = tabs.get(lead).map(|t| {
                let cur = |cat: &str| t.config.iter().find(|o| o.category.as_deref() == Some(cat)).map(|o| o.current.clone());
                StartPicks { mode: cur("mode"), model: cur("model"), effort: cur("thought_level") }
            });
            let mut picks = picks.unwrap_or_default();
            if let Some(m) = model.filter(|m| !m.trim().is_empty()) {
                picks.model = Some(m.to_string());
            }
            let tab = tabs.entry(id.clone()).or_default();
            tab.parent = Some(lead.to_string());
            tab.start_picks = Some(picks);
        }
        self.0.sink.subagents_changed(lead);
        eventlog::log(format!("acp {lead} spawn subagent {id}"));
        self.prompt_from(&id, prompt, &[], Origin::Lead)?;
        Ok(SpawnedSub { id, name })
    }

    /// Send `text` to one of the lead's subagents as a lead-started turn
    /// (queued when it is running; starts a stopped one).
    pub fn message_subagent(&self, lead: &str, who: &str, text: &str) -> Result<(), AcpError> {
        let sub = self.resolve_sub(lead, who)?;
        self.prompt_from(&sub, text, &[], Origin::Lead)
    }

    /// Block until the subagent's current turn ends and return its final
    /// message (clipped); at once when it is idle. Ends early with
    /// [`AcpError::SubagentCrashed`] or, when the lead's turn is cancelled,
    /// [`AcpError::Cancelled`].
    pub fn wait_subagent(&self, lead: &str, who: &str) -> Result<String, AcpError> {
        let sub = self.resolve_sub(lead, who)?;
        let seq0 = lock(&self.0.subs.turns).get(&sub).map_or(0, |t| t.seq);
        lock(&self.0.subs.foreground).entry(lead.to_string()).or_default().push(sub.clone());
        let result = self.wait_loop(&sub, seq0);
        if let Some(list) = lock(&self.0.subs.foreground).get_mut(lead) {
            list.retain(|s| s != &sub);
        }
        lock(&self.0.subs.cancelled).remove(&sub);
        result
    }

    fn wait_loop(&self, sub: &str, seq0: u64) -> Result<String, AcpError> {
        loop {
            if lock(&self.0.subs.cancelled).contains(sub) {
                return Err(AcpError::Cancelled);
            }
            let (idle, dead) = {
                let tabs = lock(&self.0.tabs);
                match tabs.get(sub) {
                    None => (true, false),
                    Some(t) => (
                        t.turn_origin.is_none() && t.queued.is_none() && matches!(t.state(), AcpTabState::Ready | AcpTabState::NotStarted),
                        matches!(t.state(), AcpTabState::Crashed { .. } | AcpTabState::NotLoggedIn | AcpTabState::ClaudeNotInstalled),
                    ),
                }
            };
            let turns = lock(&self.0.subs.turns);
            if let Some(t) = turns.get(sub).filter(|t| t.seq > seq0 || idle) {
                return Ok(t.final_msg.clone());
            }
            if dead {
                return Err(AcpError::SubagentCrashed);
            }
            if idle {
                return Ok(String::new());
            }
            let _ = self.0.subs.cv.wait_timeout(turns, Duration::from_millis(100));
        }
    }

    /// The lead's subagents, oldest first.
    pub fn subagents(&self, lead: &str) -> Vec<SubagentInfo> {
        let subs: Vec<(String, String)> = lock(&self.0.core.store)
            .subagents_of(&AgentId(lead.to_string()))
            .iter()
            .map(|a| (a.id.0.clone(), a.name.clone()))
            .collect();
        let tabs = lock(&self.0.tabs);
        subs.into_iter()
            .map(|(id, name)| {
                let t = tabs.get(&id);
                SubagentInfo {
                    state: t.map(Tab::state).unwrap_or(AcpTabState::NotStarted),
                    origin_running: t.and_then(|t| t.turn_origin),
                    id,
                    name,
                }
            })
            .collect()
    }

    /// Delete a subagent: end its adapter, drop its tab and its agent.
    pub fn remove_subagent(&self, lead: &str, who: &str) -> Result<(), AcpError> {
        let sub = self.resolve_sub(lead, who)?;
        self.forget(&sub);
        lock(&self.0.subs.turns).remove(&sub);
        {
            let mut store = lock(&self.0.core.store);
            store.remove_agent(&AgentId(sub));
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
        self.0.sink.subagents_changed(lead);
        Ok(())
    }
}
