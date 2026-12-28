//! Team features of a Claude tab with teammates: messages between members,
//! the roster, the shared task list, and the guard against two teammates
//! waking each other forever.

use hmux_core::ids::AgentId;
use hmux_core::store::AcpAgentInfo;
use hmux_core::team_tasks::{self, TaskError, TeamTask};

use super::notes::{render_note, NoteKind, Origin};
use super::{AcpError, AcpRuntime, AcpTabState, Tab};
use crate::app_state::lock;

/// Peer messages one pair may wake each other with before the loop is paused.
const PEER_WAKE_LIMIT: u32 = 6;

/// One member of a team as the roster lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RosterEntry {
    pub name: String,
    /// "lead" or "teammate".
    pub role: &'static str,
    /// "working", "waiting for permission", "idle" or "stopped".
    pub state: String,
}

fn state_word(tab: Option<&Tab>, ended: bool) -> String {
    if ended {
        return "stopped".into();
    }
    match tab.map(Tab::state) {
        Some(AcpTabState::Running | AcpTabState::Starting) => "working",
        Some(AcpTabState::Permission { .. }) => "waiting for permission",
        Some(AcpTabState::Question { .. }) => "waiting for the user's answer",
        _ => "idle",
    }
    .into()
}

fn pair_key(lead: &str, a: &str, b: &str) -> (String, String, String) {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    if a <= b {
        (lead.to_string(), a, b)
    } else {
        (lead.to_string(), b, a)
    }
}

impl AcpRuntime {
    /// The lead of the team `member` is in: itself when it is a lead, its
    /// parent when it is a teammate; a plain subagent is in no team.
    pub fn team_lead_of(&self, member: &str) -> Option<String> {
        let store = lock(&self.0.core.store);
        let info = store.agent(&AgentId(member.to_string()))?.acp.as_ref()?;
        match (&info.parent_id, info.teammate) {
            (None, _) => Some(member.to_string()),
            (Some(p), true) => Some(p.clone()),
            (Some(_), false) => None,
        }
    }

    /// A new message from the owner or the lead: peers may wake each other again.
    pub(super) fn reset_storm_guard(&self, lead: &str) {
        lock(&self.0.subs.peer_wakes).retain(|k, _| k.0 != lead);
        lock(&self.0.subs.paused_pairs).retain(|k| k.0 != lead);
    }

    /// The lead itself ("lead" or its name), else one of its teammates (same rules as a subagent).
    fn resolve_member(&self, lead: &str, who: &str) -> Result<String, AcpError> {
        let store = lock(&self.0.core.store);
        let lead_agent = store
            .agent(&AgentId(lead.to_string()))
            .filter(|a| a.acp.is_some())
            .ok_or(AcpError::UnknownAgent)?;
        // Teammates may know it by the name it had before its session got a title.
        if who.eq_ignore_ascii_case("lead")
            || lead_agent.name == who
            || lead_agent.default_name.as_deref() == Some(who)
        {
            return Ok(lead.to_string());
        }
        let subs = store.subagents_of(&AgentId(lead.to_string()));
        let mates: Vec<_> = subs
            .iter()
            .filter(|a| a.acp.as_ref().is_some_and(|i| i.teammate))
            .collect();
        if let Some(a) = mates
            .iter()
            .find(|a| a.id.0 == who)
            .or_else(|| mates.iter().find(|a| a.name == who))
        {
            return Ok(a.id.0.clone());
        }
        let loose: Vec<_> = mates
            .iter()
            .filter(|a| a.name.eq_ignore_ascii_case(who))
            .collect();
        match loose.len() {
            0 => Err(AcpError::UnknownAgent),
            1 => Ok(loose[0].id.0.clone()),
            _ => Err(AcpError::AmbiguousSubagent),
        }
    }

    fn name_of(&self, id: &str) -> String {
        lock(&self.0.core.store)
            .agent(&AgentId(id.to_string()))
            .map(|a| a.name.clone())
            .unwrap_or_default()
    }

    /// `from` (a team member) tells `to` (the lead or a teammate) `text`.
    pub fn team_message(&self, from: &str, to: &str, text: &str) -> Result<(), AcpError> {
        let lead = self.team_lead_of(from).ok_or(AcpError::UnknownAgent)?;
        let target = self.resolve_member(&lead, to)?;
        if target == from {
            return Err(AcpError::Io("can't message yourself".into()));
        }
        if from == lead {
            // The lead speaking is a lead-started turn, like `message_agent`.
            return self.message_subagent(&lead, &target, text);
        }
        let ended = lock(&self.0.core.store)
            .agent(&AgentId(target.clone()))
            .and_then(|a| a.acp.as_ref())
            .is_some_and(|i| i.ended);
        let (from_name, to_name) = (self.name_of(from), self.name_of(&target));
        if ended {
            return Err(AcpError::MemberStopped(to_name));
        }
        let key = pair_key(&lead, &from_name, &to_name);
        let paused = {
            let mut wakes = lock(&self.0.subs.peer_wakes);
            let n = wakes.entry(key.clone()).or_insert(0);
            if *n < PEER_WAKE_LIMIT {
                *n += 1;
                false
            } else {
                true
            }
        };
        let note = NoteKind::PeerMessage {
            from: from_name.clone(),
            text: text.to_string(),
        };
        // A lead or teammate the owner stopped stays stopped: the message waits for its next start.
        let target_owner_stopped = self.tabs().get(&target).is_some_and(|t| t.owner_stopped)
            || self.0.core.holds_agent(&target);
        let deferred = paused || target_owner_stopped;
        if deferred {
            // Delivered with the target's next turn; nobody is woken.
            self.with_info(&target, |i| i.pending_notes.push(note.clone()));
        }
        if paused && lock(&self.0.subs.paused_pairs).insert(key) {
            let (a, b) = (from_name.clone(), to_name.clone());
            self.with_info(&lead, |i| {
                i.pending_notes.push(NoteKind::LoopPaused { a, b })
            });
        }
        if from != lead && target != lead {
            let copy = NoteKind::PeerCopy {
                from: from_name,
                to: to_name,
                text: text.to_string(),
            };
            self.with_info(&lead, |i| i.pending_notes.push(copy));
        }
        if !deferred {
            self.prompt_from(&target, &render_note(&note), &[], Origin::Peer)?;
        }
        Ok(())
    }

    /// The lead, then its teammates, with what each is doing.
    pub fn team_roster(&self, member: &str) -> Result<Vec<RosterEntry>, AcpError> {
        let lead = self.team_lead_of(member).ok_or(AcpError::UnknownAgent)?;
        let lead_name = self.name_of(&lead);
        let mates: Vec<_> = self
            .subagents(&lead)
            .into_iter()
            .filter(|m| m.teammate)
            .collect();
        let tabs = self.tabs();
        let mut out = vec![RosterEntry {
            name: lead_name,
            role: "lead",
            state: state_word(tabs.get(&lead), false),
        }];
        out.extend(mates.into_iter().map(|m| RosterEntry {
            state: state_word(tabs.get(&m.id), m.ended),
            name: m.name,
            role: "teammate",
        }));
        Ok(out)
    }

    pub fn team_tasks(&self, member: &str) -> Result<Vec<TeamTask>, AcpError> {
        let lead = self.team_lead_of(member).ok_or(AcpError::UnknownAgent)?;
        let store = lock(&self.0.core.store);
        Ok(store
            .agent(&AgentId(lead))
            .and_then(|a| a.acp.as_ref())
            .map(|i| i.team_tasks.clone())
            .unwrap_or_default())
    }

    /// Change the team's task list on behalf of `member`.
    fn task_edit(
        &self,
        member: &str,
        f: impl FnOnce(&mut AcpAgentInfo, &str) -> Result<TeamTask, TaskError>,
    ) -> Result<TeamTask, AcpError> {
        let lead = self.team_lead_of(member).ok_or(AcpError::UnknownAgent)?;
        let who = self.name_of(member);
        let task = self
            .with_info(&lead, |i| f(i, &who))
            .ok_or(AcpError::UnknownAgent)?
            .map_err(|e| AcpError::Task(e.to_string()))?;
        self.0.sink.subagents_changed(&lead);
        Ok(task)
    }

    pub fn task_add(
        &self,
        member: &str,
        title: &str,
        detail: Option<&str>,
    ) -> Result<TeamTask, AcpError> {
        self.task_edit(member, |i, _| {
            team_tasks::add(&mut i.team_tasks, title, detail)
        })
    }

    pub fn task_claim(&self, member: &str, id: u32) -> Result<TeamTask, AcpError> {
        self.task_edit(member, |i, who| {
            team_tasks::claim(&mut i.team_tasks, id, who)
        })
    }

    pub fn task_done(
        &self,
        member: &str,
        id: u32,
        note: Option<&str>,
    ) -> Result<TeamTask, AcpError> {
        self.task_edit(member, |i, who| {
            team_tasks::done(&mut i.team_tasks, id, who, note)
        })
    }
}
