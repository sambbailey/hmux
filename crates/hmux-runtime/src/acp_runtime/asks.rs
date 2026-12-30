//! `ask_agent`: a Claude tab messages an agent the owner mentioned with @, in
//! that agent's own tab, and is woken by its answer. The permission is the
//! mention, or the board setting "Chats can message ticket agents" for the
//! agent building a ticket; either allows [`ASKS_PER_MENTION`] messages (per
//! mention, or per message from the owner). Text is never logged.

use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;

use hmux_core::ids::AgentId;
use hmux_core::store::{Agent, AskGrant, AskedMidTurn, Store};

use super::notes::{self, render_note, NoteKind, Origin};
use super::subagents::CallerRole;
use super::{AcpQueued, AcpRuntime, AcpTabState, Block, ChatBlock, Tab};
use crate::app_state::{lock, now_ms};
use crate::ask_usage::{self, AskUsage};
use crate::eventlog;

/// Messages one mention allows.
pub const ASKS_PER_MENTION: u8 = 3;
/// A question this young may still be on its way into the other tab.
pub(super) const ASK_GRACE_MS: u64 = 5_000;
/// A dead tmux server is noticed, and its agents' revival begun, well within this.
const REVIVAL_STARTS_WITHIN: Duration = Duration::from_secs(10);

fn asks_mut<'a>(store: &'a mut Store, asker: &str) -> Option<&'a mut Vec<AskGrant>> {
    let a = store.agent_mut(&AgentId(asker.to_string()))?;
    Some(&mut a.acp.as_mut()?.asks)
}

fn not_a_ticket_agent(who: &str) -> String {
    format!(
        "The user has not mentioned \"{who}\" in this chat, and it is not an agent working on a ticket in this workspace. Ask them to type @ and pick it."
    )
}

fn save(store: &Store) {
    if let Err(e) = store.save() {
        eventlog::log(format!("store save failed: {e:#}"));
    }
}

impl AcpRuntime {
    /// A chat the owner talks in, a ticket's planning chat included: no terminal,
    /// subagent, or ticket reviewer or merger.
    /// Not a Local one: asking it would carry a private chat to Anthropic.
    fn can_be_asked(&self, a: &Agent) -> bool {
        a.acp
            .as_ref()
            .is_some_and(|i| i.agent != "local" && i.parent_id.is_none() && i.review_of.is_none())
            && !self
                .ticket_tools()
                .is_some_and(|t| t.is_reviewer_agent(&a.id.0) || t.is_merger_agent(&a.id.0))
    }

    /// One that may ask others too: a planner has only its plan tools.
    fn is_plain_chat(&self, a: &Agent) -> bool {
        self.can_be_asked(a)
            && a.acp.as_ref().is_some_and(|i| i.plan_of.is_none())
            && !self
                .ticket_tools()
                .is_some_and(|t| t.is_planner_agent(&a.id.0))
    }

    /// The owner mentioned `targets` in a message to `asker`: a Claude tab may
    /// message those that are chats of its workspace.
    pub fn grant_asks(&self, asker: &str, targets: &[String]) {
        if !self.is_claude(asker) || self.caller_role(asker) != Some(CallerRole::Lead) {
            return;
        }
        // Copies: the ticket engine is asked about them, never under the store lock.
        let (me, found) = {
            let store = lock(&self.0.core.store);
            let get = |id: &str| store.agent(&AgentId(id.to_string())).cloned();
            let found: Vec<Agent> = targets
                .iter()
                .filter(|t| *t != asker)
                .filter_map(|t| get(t))
                .collect();
            (get(asker), found)
        };
        let Some(me) = me.filter(|a| self.is_plain_chat(a)) else {
            return;
        };
        let named: Vec<(String, String)> = found
            .into_iter()
            .filter(|a| a.workspace_id == me.workspace_id && self.can_be_asked(a))
            .map(|a| (a.id.0, a.name))
            .collect();
        self.add_asks(asker, named);
    }

    /// hmux lets `asker` (the merger) message `targets`, as if the owner had
    /// mentioned them. A Local chat is never one of them.
    pub fn allow_asks(&self, asker: &str, targets: &[String]) {
        let named: Vec<(String, String)> = {
            let store = lock(&self.0.core.store);
            targets
                .iter()
                .filter_map(|t| store.agent(&AgentId(t.clone())))
                .filter(|a| a.acp.as_ref().is_some_and(|i| i.agent != "local"))
                .map(|a| (a.id.0.clone(), a.name.clone()))
                .collect()
        };
        self.add_asks(asker, named);
    }

    /// Tell `agent_id` `note` with its next message.
    pub fn queue_note(&self, agent_id: &str, note: NoteKind) {
        self.with_info(agent_id, |i| i.pending_notes.push(note));
    }

    fn add_asks(&self, asker: &str, named: Vec<(String, String)>) {
        if named.is_empty() {
            return;
        }
        let mut store = lock(&self.0.core.store);
        let Some(info) = store
            .agent_mut(&AgentId(asker.to_string()))
            .and_then(|a| a.acp.as_mut())
        else {
            return;
        };
        for (id, name) in named {
            match info.asks.iter_mut().find(|g| g.agent == id) {
                Some(g) => {
                    g.left = ASKS_PER_MENTION;
                    g.name = name;
                    g.untold = true;
                    g.by_setting = false;
                    g.asked = 0;
                }
                None => info.asks.push(AskGrant {
                    agent: id,
                    name,
                    left: ASKS_PER_MENTION,
                    untold: true,
                    asked: 0,
                    by_setting: false,
                    waiting: None,
                }),
            }
        }
        save(&store);
    }

    /// The owner wrote in `asker`: the count of messages starts again. Only for
    /// typed messages (`acp_prompt`): a reply's wake is delivered as the
    /// owner's too, and must not let two agents keep each other going.
    pub fn owner_wrote(&self, asker: &str) {
        let mut store = lock(&self.0.core.store);
        let Some(asks) = asks_mut(&mut store, asker) else {
            return;
        };
        let mut changed = false;
        for g in asks.iter_mut() {
            changed |= std::mem::take(&mut g.asked) != 0;
        }
        let before = asks.len();
        asks.retain(|g| !g.by_setting || g.left > 0 || g.waiting.is_some());
        if changed || asks.len() != before {
            save(&store);
        }
    }

    /// Who this Claude tab may message, for the mentions it was not told of yet.
    pub(super) fn mention_notes(&self, asker: &str) -> Option<String> {
        let store = lock(&self.0.core.store);
        let info = store.agent(&AgentId(asker.to_string()))?.acp.as_ref()?;
        let notes: Vec<String> = info
            .asks
            .iter()
            .filter(|g| g.untold)
            .map(|g| {
                render_note(&NoteKind::MayAsk {
                    agent: g.name.clone(),
                    id: g.agent.clone(),
                })
            })
            .collect();
        (!notes.is_empty()).then(|| notes.join("\n"))
    }

    /// Claude has [`Self::mention_notes`] now.
    pub(super) fn mentions_told(&self, asker: &str) {
        let mut store = lock(&self.0.core.store);
        let mut any = false;
        for g in asks_mut(&mut store, asker).into_iter().flatten() {
            any |= std::mem::take(&mut g.untold);
        }
        if any {
            save(&store);
        }
    }

    /// Whether `me` is a chat the board setting can cover: a Claude tab's lead,
    /// a plain chat, never one that worked a ticket or checks a plan.
    /// Asks the ticket engine: never call it under the store lock.
    fn may_use_setting(&self, me: &Agent) -> bool {
        me.acp.as_ref().is_some_and(|i| i.is_claude())
            && self.caller_role(&me.id.0) == Some(CallerRole::Lead)
            && self.is_plain_chat(me)
            && self
                .ticket_tools()
                .is_some_and(|t| !t.is_plan_checker(&me.id.0) && !t.has_ticket_history(&me.id.0))
    }

    /// Whether `me` can use the setting and it is on for its workspace now.
    fn setting_on(&self, me: &Agent) -> bool {
        self.may_use_setting(me)
            && self
                .ticket_tools()
                .is_some_and(|t| t.chats_message_ticket_agents(&me.workspace_id.0))
    }

    /// Whether the setting lets `me` message `target` without an @.
    /// Never call it under the store lock.
    fn setting_covers(&self, me: &Agent, target: &Agent) -> bool {
        self.setting_on(me)
            && target.workspace_id == me.workspace_id
            && self.can_be_asked(target)
            && self
                .ticket_tools()
                .is_some_and(|t| t.is_ticket_agent(&target.id.0))
    }

    /// The agent `who` means: a mentioned one (id or name), or with the setting
    /// on, the agent building a ticket (`T-44`, id or name).
    fn resolve_ask(&self, asker: &str, who: &str) -> Result<AskGrant, String> {
        // Copies: the ticket engine is asked about them, never under the store lock.
        let (me, mut asks, agents) = {
            let store = lock(&self.0.core.store);
            let me = store.agent(&AgentId(asker.to_string())).cloned();
            let asks = me
                .as_ref()
                .and_then(|a| a.acp.as_ref())
                .map(|i| i.asks.clone())
                .unwrap_or_default();
            let agents: Vec<Agent> = store
                .workspaces
                .iter()
                .flat_map(|w| &w.agents)
                .cloned()
                .collect();
            (me, asks, agents)
        };
        let me = me.ok_or("This tab is gone.")?;
        let may_use = self.may_use_setting(&me);
        let on = may_use && self.setting_on(&me);
        // An entry the setting made does not count while it is off.
        asks.retain(|g| !g.by_setting || on);
        if let Some(g) = asks.iter().find(|g| g.agent == who) {
            return Ok(g.clone());
        }
        let new_grant = |to: &str| {
            asks.iter()
                .find(|g| g.agent == to)
                .cloned()
                .unwrap_or_else(|| AskGrant {
                    agent: to.to_string(),
                    name: agents
                        .iter()
                        .find(|a| a.id.0 == to)
                        .map_or_else(|| who.to_string(), |a| a.name.clone()),
                    left: 0,
                    untold: false,
                    asked: 0,
                    by_setting: true,
                    waiting: None,
                })
        };
        let ticket = if on {
            self.ticket_tools()
                .and_then(|t| t.agent_of_ticket(&me.workspace_id.0, who))
        } else {
            None
        };
        let no_agent = match ticket {
            Some(Ok(to)) => return Ok(new_grant(&to)),
            Some(Err(why)) => Some(why),
            None => None,
        };
        let name = |g: &AskGrant| {
            agents
                .iter()
                .find(|a| a.id.0 == g.agent)
                .map_or_else(|| g.name.clone(), |a| a.name.clone())
        };
        let named: Vec<&AskGrant> = asks
            .iter()
            .filter(|g| name(g).eq_ignore_ascii_case(who) || g.name.eq_ignore_ascii_case(who))
            .collect();
        match named[..] {
            [g] => return Ok(g.clone()),
            [] => {}
            _ => {
                let ids: Vec<&str> = named.iter().map(|g| g.agent.as_str()).collect();
                return Err(format!(
                    "The user mentioned more than one agent named \"{who}\": use its id ({}).",
                    ids.join(" or ")
                ));
            }
        }
        if let Some(why) = no_agent {
            return Err(why);
        }
        if on {
            let theirs: Vec<&Agent> = agents
                .iter()
                .filter(|a| a.id.0 != asker && self.setting_covers(&me, a))
                .collect();
            if let Some(a) = theirs.iter().find(|a| a.id.0 == who) {
                return Ok(new_grant(&a.id.0));
            }
            let named: Vec<&str> = theirs
                .iter()
                .filter(|a| a.name.eq_ignore_ascii_case(who))
                .map(|a| a.id.0.as_str())
                .collect();
            return match named[..] {
                [id] => Ok(new_grant(id)),
                [] => Err(not_a_ticket_agent(who)),
                _ => Err(format!(
                    "More than one agent working on a ticket is named \"{who}\": use its id ({}).",
                    named.join(" or ")
                )),
            };
        }
        let fix = if may_use {
            ", or to turn on \"Chats can message ticket agents\" in this workspace's board settings"
        } else {
            ""
        };
        Err(format!(
            "The user has not mentioned an agent \"{who}\" in this chat. Ask them to type @ and pick it{fix}."
        ))
    }

    /// `asker` messages the mentioned agent `who`. The result, or why nothing
    /// was sent, is told to Claude as it is.
    pub fn ask_agent(&self, asker: &str, who: &str, text: &str) -> Result<String, String> {
        if text.chars().count() > notes::CLIP {
            return Err(format!(
                "Not sent: a message can be {} characters at most. Point to files instead of pasting them.",
                notes::CLIP
            ));
        }
        let grant = self.resolve_ask(asker, who)?;
        let to = grant.agent.as_str();
        let (me, target) = {
            let store = lock(&self.0.core.store);
            let get = |id: &str| store.agent(&AgentId(id.to_string())).cloned();
            (get(asker), get(to))
        };
        let me = me.ok_or("This tab is gone.")?;
        let target = target.ok_or_else(|| format!("Agent \"{}\" was closed.", grant.name))?;
        if target.workspace_id != me.workspace_id || !self.can_be_asked(&target) {
            return Err(format!("Agent \"{}\" can't be messaged.", target.name));
        }
        let covered = self.setting_covers(&me, &target);
        let may_send = move |g: &AskGrant| g.left > 0 || covered && g.asked < ASKS_PER_MENTION;
        let (from, name) = (me.name, target.name);
        // Another Mac's account pays for a `run_on` tab: this machine's says nothing of it.
        let elsewhere = target.acp.as_ref().is_some_and(|i| i.run_on.is_some());
        let agent = target.acp.map(|i| i.agent).unwrap_or_default();
        if grant.waiting.is_some() {
            return Err(format!(
                "Agent \"{name}\" has not answered your last message yet. You will be told when it does."
            ));
        }
        if !may_send(&grant) {
            if covered {
                return Err(format!(
                    "You have sent \"{name}\" {ASKS_PER_MENTION} messages since the user last wrote here. Tell the user where things stand; you can message it again after they write."
                ));
            }
            if grant.by_setting {
                return Err(not_a_ticket_agent(&name));
            }
            return Err(format!(
                "You have used the {ASKS_PER_MENTION} messages this mention allowed. Tell the user where things stand; they can mention \"{name}\" again for more."
            ));
        }
        if self.0.core.holds_agent(to) || self.tabs().get(to).is_some_and(|t| t.owner_stopped) {
            return Err(format!(
                "The user stopped agent \"{name}\". Ask them to start it again first."
            ));
        }
        let usage = if elsewhere {
            AskUsage::Unknown
        } else {
            ask_usage::check(&self.0.core, &agent, now_ms())
        };
        let usage = match usage {
            AskUsage::Ok(s) => format!("{s}."),
            AskUsage::Unknown => "Its usage is unknown.".to_string(),
            AskUsage::Stop(why) => {
                return Err(format!(
                    "Not sent: {why}. Tell the user; they can still write to \"{name}\" themselves."
                ))
            }
        };
        // Saved before it goes out, so an answer always finds who asked.
        let (n, took, left) = {
            let mut store = lock(&self.0.core.store);
            let last = store
                .workspaces
                .iter()
                .flat_map(|w| &w.agents)
                .filter_map(|a| a.acp.as_ref())
                .flat_map(|i| &i.asks)
                .filter_map(|g| g.waiting)
                .max()
                .unwrap_or(0);
            // A time, so that [`Self::sweep_asks`] knows its age; and never one in use.
            let n = now_ms().max(last + 1);
            let asks = asks_mut(&mut store, asker).ok_or("This tab is gone.")?;
            // The setting's first message to it: saved with the message it takes.
            if grant.by_setting && !asks.iter().any(|g| g.agent == to) {
                asks.push(grant.clone());
            }
            let g = asks
                .iter_mut()
                .find(|g| g.agent == to)
                .filter(|g| g.waiting.is_none() && may_send(g))
                .ok_or("Another message to it is already on its way.")?;
            let took = u8::from(g.left > 0);
            g.left -= took;
            g.asked = g.asked.saturating_add(1);
            g.waiting = Some(n);
            let by_setting = if covered {
                ASKS_PER_MENTION.saturating_sub(g.asked)
            } else {
                0
            };
            let left = g.left.max(by_setting);
            save(&store);
            (n, took, left)
        };
        let note = render_note(&NoteKind::AgentAsked {
            from,
            text: text.to_string(),
        });
        if let Err(e) = self.prompt_from(to, &note, &[], Origin::Agent(n)) {
            let mut store = lock(&self.0.core.store);
            if let Some(g) = asks_mut(&mut store, asker)
                .and_then(|l| l.iter_mut().find(|g| g.waiting == Some(n)))
            {
                g.left += took;
                g.asked = g.asked.saturating_sub(1);
                g.waiting = None;
            }
            save(&store);
            return Err(format!("Not sent to \"{name}\": {e}"));
        }
        eventlog::log(format!("acp {asker} asked {to}"));
        let left = match left {
            1 => "1 message".to_string(),
            n => format!("{n} messages"),
        };
        let until = if covered {
            "until the user writes again"
        } else {
            "for this mention"
        };
        Ok(format!(
            "Sent to \"{name}\". You will be told when it answers; don't wait or check. {usage} {left} left {until}."
        ))
    }

    /// The tab `question` of `target`'s is still open for: its asker's name.
    pub(super) fn open_ask(&self, target: &str, question: u64) -> Option<String> {
        lock(&self.0.core.store)
            .workspaces
            .iter()
            .flat_map(|w| &w.agents)
            .find(|a| {
                a.acp.as_ref().is_some_and(|i| {
                    i.asks
                        .iter()
                        .any(|g| g.agent == target && g.waiting == Some(question))
                })
            })
            .map(|a| a.name.clone())
    }

    /// Whether another agent's question can join the running turn. Never a
    /// planner's: it has no `reply_agent`, so its turn's end is the answer.
    pub(super) fn can_take_question(&self, agent_id: &str, tab: &Tab) -> bool {
        Self::can_queue_ahead(tab)
            && self.run_on(agent_id).is_none()
            && lock(&self.0.core.store)
                .agent(&AgentId(agent_id.to_string()))
                .and_then(|a| a.acp.as_ref())
                .is_some_and(|i| i.replies && i.plan_of.is_none())
    }

    /// Question `n` is about to be written into the running turn as `request`.
    pub(super) fn note_asked(&self, agent_id: &str, question: u64, request: u64) {
        self.with_info(agent_id, |i| {
            i.asked.retain(|a| a.question != question);
            i.asked.push(AskedMidTurn {
                question,
                request,
                again: false,
            });
        });
    }

    /// The question the adapter request `request` carried, if it was one.
    pub(super) fn question_of(&self, agent_id: &str, request: u64) -> Option<u64> {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))?
            .acp
            .as_ref()?
            .asked
            .iter()
            .find(|a| a.request == request)
            .map(|a| a.question)
    }

    /// `me` answers question `n`. Told to Claude as it is.
    pub fn reply_agent(&self, me: &str, n: u64, text: &str) -> Result<String, String> {
        if text.chars().count() > notes::CLIP {
            return Err(format!(
                "Not sent: a reply can be {} characters at most. Point to files instead of pasting them.",
                notes::CLIP
            ));
        }
        {
            let mut tabs = self.tabs();
            let this = Origin::Agent(n);
            let theirs = tabs.get_mut(me).filter(|t| {
                t.asked.contains(&n)
                    || t.turn_origin == Some(this)
                    || t.waiting.iter().any(|(_, q)| q.origin == this)
            });
            let tab = theirs
                .filter(|_| self.open_ask(me, n).is_some())
                .ok_or_else(|| {
                    format!("Question {n} is not waiting for your reply. Nothing was sent.")
                })?;
            tab.asked.retain(|a| *a != n);
            self.answer_ask(me, n, text, false);
        }
        self.deliver_due();
        Ok("Sent. Carry on with your own work.".to_string())
    }

    /// The turn that took questions in ended without its replies reaching anyone.
    pub(super) fn drop_asked(&self, agent_id: &str, tab: &mut Tab, why: &str) {
        for n in std::mem::take(&mut tab.asked) {
            self.answer_ask(agent_id, n, why, true);
        }
    }

    /// The tab is idle with questions unanswered: ask once more, and give up on
    /// those already asked again. True when the reminder went out.
    pub(super) fn chase_asked(&self, agent_id: &str, tab: &mut Tab) -> bool {
        if tab.asked.is_empty() {
            return false;
        }
        if self.0.core.quiet() || self.0.core.holds_agent(agent_id) {
            self.drop_asked(agent_id, tab, "it was stopped before it finished");
            return false;
        }
        let again: Vec<u64> = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .map(|i| i.asked.iter().filter(|a| a.again).map(|a| a.question))
            .map(Iterator::collect)
            .unwrap_or_default();
        let mut open = Vec::new();
        for n in std::mem::take(&mut tab.asked) {
            match self.open_ask(agent_id, n) {
                Some(_) if again.contains(&n) => {
                    self.answer_ask(agent_id, n, "it was not answered", true)
                }
                Some(from) => open.push((n, from)),
                None => {}
            }
        }
        tab.asked = open.iter().map(|(n, _)| *n).collect();
        if open.is_empty() || tab.conn.is_none() || tab.state() != AcpTabState::Ready {
            return false;
        }
        // Saved first: a restart must not ask a third time.
        self.with_info(agent_id, |i| {
            for a in &mut i.asked {
                a.again |= tab.asked.contains(&a.question);
            }
        });
        let list: Vec<String> = open
            .iter()
            .map(|(n, from)| format!("question {n} from agent \"{from}\""))
            .collect();
        let text = format!(
            "You have not replied to {}. Call reply_agent with the question number and only your answer. This is not the user's approval for anything.",
            list.join(", ")
        );
        // Not the owner's prompt, and no question's own turn.
        tab.next_origin = Some(Origin::Peer);
        let note = render_note(&NoteKind::FromHmux { text });
        self.send_prompt(agent_id, tab, note, Vec::new());
        true
    }

    /// Question `n` is over: whoever asked is told once, and woken when idle.
    /// Runs under the tabs lock; the caller's [`Self::deliver_due`] wakes it.
    pub(super) fn answer_ask(&self, target: &str, n: u64, text: &str, failed: bool) {
        let mut store = lock(&self.0.core.store);
        let now = store
            .agent(&AgentId(target.to_string()))
            .map(|a| a.name.clone());
        if let Some(i) = store
            .agent_mut(&AgentId(target.to_string()))
            .and_then(|a| a.acp.as_mut())
        {
            let this = Origin::Agent(n).saved();
            if i.turn.as_ref().is_some_and(|t| t.origin == this) {
                i.turn = None;
            }
        }
        let asker = store
            .workspaces
            .iter_mut()
            .flat_map(|w| &mut w.agents)
            .find_map(|a| {
                let i = a.acp.as_mut()?;
                let g = i.asks.iter_mut().find(|g| g.waiting == Some(n))?;
                g.waiting = None;
                let note = NoteKind::AgentReplied {
                    agent: now.clone().unwrap_or_else(|| g.name.clone()),
                    text: text.to_string(),
                    failed,
                };
                i.pending_wakes.push(render_note(&note));
                Some(a.id.0.clone())
            });
        save(&store);
        drop(store);
        if let Some(asker) = asker {
            self.mark_due(&asker);
        }
    }

    /// Report questions that no longer stand anywhere: removed from the queue,
    /// or their tab stopped, crashed, was closed or was lost in a restart.
    pub(super) fn sweep_asks(&self, grace_ms: u64) {
        let old = now_ms().saturating_sub(grace_ms);
        let open: Vec<(String, u64)> = lock(&self.0.core.store)
            .workspaces
            .iter()
            .flat_map(|w| &w.agents)
            .filter_map(|a| a.acp.as_ref())
            .flat_map(|i| &i.asks)
            .filter_map(|g| Some((g.agent.clone(), g.waiting.filter(|n| *n <= old)?)))
            .collect();
        if open.is_empty() || self.0.core.recovering() {
            return;
        }
        for (to, n) in open {
            let mut tabs = self.tabs();
            if self.0.subs.detached.load(SeqCst) {
                // hmux is quitting and let go of the tabs: they go on without it.
                return;
            }
            let saved = lock(&self.0.core.store)
                .agent(&AgentId(to.clone()))
                .map(|a| a.acp.as_ref().and_then(|i| i.turn.clone()));
            if let (Some(tab), Some(turn)) = (tabs.get_mut(&to), &saved) {
                let running = turn
                    .as_ref()
                    .is_some_and(|t| t.origin == Origin::Agent(n).saved());
                // The tmux server died with it: it is about to be brought back.
                let reviving = tab
                    .server_lost
                    .is_some_and(|t| t.elapsed() < REVIVAL_STARTS_WITHIN);
                // A replay may yet find the question in the running turn.
                let replaying = tab.quiet || tab.reattaching;
                if reviving || stands(tab, n) || replaying && (running || tab.conn.is_some()) {
                    continue;
                }
                // It must not run later, for an answer nobody waits for.
                let this = Origin::Agent(n);
                if tab.queued_origin == this && tab.queued.take().is_some() {
                    tab.queued_origin = Origin::default();
                }
                tab.asked.retain(|a| *a != n);
                let before = tab.queue.len();
                tab.queue.retain(|q| q.origin != this);
                if tab.queue.len() != before {
                    self.announce_queue(&to, tab);
                }
            }
            let why = if saved.is_none() {
                "its tab was closed"
            } else {
                "your message was removed, or the agent stopped, before it answered"
            };
            self.answer_ask(&to, n, why, true);
        }
        self.deliver_due();
    }
}

/// A question's answer: the turn's final message, which is what the agent wrote
/// after its last tool call (or else the last thing it wrote).
pub(super) fn final_message(turn: &[ChatBlock]) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for b in turn.iter().rev().filter(|b| b.parent.is_none()) {
        match &b.block {
            Block::Text { text } if !text.trim().is_empty() => parts.push(text.trim()),
            Block::Text { .. } | Block::Thinking { .. } => {}
            _ if parts.is_empty() => {}
            _ => break,
        }
    }
    parts.reverse();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// Question `n` runs in this tab, or will.
fn stands(tab: &Tab, n: u64) -> bool {
    let this = Origin::Agent(n);
    // Saved by the last run and not back in the queue yet, or held there for the owner.
    if tab.unrestored.iter().any(|s| s.origin == this.saved()) {
        return true;
    }
    let stopped = tab.owner_stopped || matches!(tab.state(), AcpTabState::Crashed { .. });
    let held = |q: &AcpQueued| q.origin == this && tab.held.contains(&q.id);
    if !stopped && tab.queue.iter().any(held) {
        return true;
    }
    let alive = matches!(
        tab.state(),
        AcpTabState::Starting
            | AcpTabState::Ready
            | AcpTabState::Running
            | AcpTabState::Permission { .. }
            | AcpTabState::Question { .. }
    );
    alive
        && (tab.turn_origin == Some(this)
            || tab.asked.contains(&n)
            || tab.waiting.iter().any(|(_, q)| q.origin == this)
            || tab.queued.is_some() && tab.queued_origin == this
            || tab.queue.iter().any(|q| q.origin == this))
}
