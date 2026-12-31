//! `ask_agent` across a linked workspace: a chat on this Mac messages an agent
//! on the other machine. The question goes over the board tools' ssh call and
//! is kept there with its answer; a thread here waits for that answer, and
//! asks for it again after a lost connection or a restart on either side.
//! Text is never logged.

use std::collections::HashSet;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::link_board::{CHAT_TOOL, TELL_TOOL, WAIT_TOOL, WHO_TOOL};
use hmux_core::store::{Agent, AskGrant, LinkedAsk, WorkspaceLink};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::asks::{fits, next_question, refusal, save, sent_text};
use super::notes::{render_note, NoteKind, Origin};
use super::subagents::CallerRole;
use super::{AcpRuntime, Inner};
use crate::app_state::{lock, now_ms, CoreState};
use crate::eventlog;
use crate::link::board::{self, Fail};

/// How long the other machine holds a request for an answer that is not there yet.
const HOLD: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 85 });
const LOOK_EVERY: Duration = Duration::from_millis(300);
/// The first and the longest pause after a failed look.
const RETRY: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 3_000 });
const RETRY_MAX: Duration = Duration::from_secs(60);
/// Answers are kept this long for a Mac that is away.
const KEEP_MS: u64 = 14 * 24 * 60 * 60 * 1000;

type CallFn = dyn Fn(&CoreState, &str, &str, &Value) -> Result<String, Fail> + Send + Sync;

/// What the runtime keeps for questions to the other machine.
#[derive(Default)]
pub(super) struct LinkedAsks {
    /// Questions being sent or waited for by a thread.
    live: Mutex<HashSet<u64>>,
    /// Stands in for ssh in tests.
    pub(super) call: Mutex<Option<Arc<CallFn>>>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Who {
    id: String,
    name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Tell {
    pub key: String,
    /// The agent's id there.
    pub agent: String,
    /// The owner mentioned it; else that board's setting has to allow it.
    pub mentioned: bool,
    pub from: String,
    pub text: String,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Waited {
    /// No such question: it never got there.
    Unknown,
    Waiting,
    Answered {
        text: String,
        failed: bool,
    },
}

/// An agent of `machine`, as the chat names it. The page builds the same name:
/// `linkedName` in `linked.ts`.
fn named(agent: &str, machine: &str) -> String {
    format!("{agent} · {machine}")
}

fn key(asker: &str, n: u64) -> String {
    format!("{asker}-{n}")
}

/// The Mac's side.
impl AcpRuntime {
    fn linked_call(&self, workspace: &str, tool: &str, args: &Value) -> Result<String, Fail> {
        let stand_in = lock(&self.0.linked.call).clone();
        match stand_in {
            Some(f) => f(&self.0.core, workspace, tool, args),
            None => board::call_core(&self.0.core, workspace, tool, args),
        }
    }

    fn link_and_name(&self, me: &Agent) -> Option<(WorkspaceLink, String)> {
        let link = lock(&self.0.core.store)
            .workspace(&me.workspace_id)
            .and_then(|w| w.link.clone())?;
        let name = board::machine_name(&self.0.core, &link);
        Some((link, name))
    }

    /// The owner mentioned agents of the linked machine, `(id, name)`, in a
    /// message to `asker`. That machine checks them when they are messaged.
    pub fn grant_linked_asks(&self, asker: &str, targets: &[(String, String)]) {
        if targets.is_empty()
            || !self.is_claude(asker)
            || self.caller_role(asker) != Some(CallerRole::Lead)
        {
            return;
        }
        let me = lock(&self.0.core.store)
            .agent(&AgentId(asker.to_string()))
            .cloned();
        let Some(me) = me.filter(|a| self.is_plain_chat(a)) else {
            return;
        };
        let Some((link, machine)) = self.link_and_name(&me) else {
            return;
        };
        let targets = targets
            .iter()
            .map(|(id, name)| (id.clone(), named(name, &machine)))
            .collect();
        self.add_asks(asker, targets, Some(&link.remote_id));
    }

    /// [`Self::ask_agent`] for an agent of the linked machine. `machine` is what
    /// Claude called it; `None` when `who` is the id of one the owner mentioned.
    pub fn ask_linked(
        &self,
        asker: &str,
        who: &str,
        machine: Option<&str>,
        text: &str,
    ) -> Result<String, String> {
        fits(text)?;
        let me = lock(&self.0.core.store)
            .agent(&AgentId(asker.to_string()))
            .cloned()
            .ok_or("This tab is gone.")?;
        let (link, name) = self
            .link_and_name(&me)
            .ok_or("This workspace is not linked to another machine.")?;
        if let Some(m) = machine.filter(|m| !m.eq_ignore_ascii_case(&name)) {
            return Err(format!("This workspace is linked to {name}, not to {m:?}."));
        }
        let ws = me.workspace_id.0.as_str();
        let (grant, covered) = self.linked_grant(&me, &link, &name, who)?;
        if let Some(why) = refusal(&grant, &grant.name, covered) {
            return Err(why);
        }
        // Held while the number is made, so no thread asks for the answer yet.
        let sent = {
            let mut live = lock(&self.0.linked.live);
            let sent = self.reserve(asker, &grant, covered)?;
            live.insert(sent.n);
            sent
        };
        let tell = Tell {
            key: key(asker, sent.n),
            agent: grant.agent.clone(),
            mentioned: !covered,
            from: format!("{} · Mac", me.name),
            text: text.to_string(),
        };
        let res = self.linked_call(ws, TELL_TOOL, &json!(tell));
        eventlog::log(format!(
            "acp {asker} asked {} on {} {}",
            grant.agent,
            link.remote_id,
            if res.is_ok() { "ok" } else { "failed" }
        ));
        match res {
            Ok(usage) => {
                self.wait_linked(asker, sent.n);
                Ok(sent_text(&grant.name, &usage, sent.left, covered))
            }
            // It may be there: the thread finds out.
            Err(Fail::Lost(_)) => {
                self.wait_linked(asker, sent.n);
                Ok(format!(
                    "Sent to \"{}\". The connection was lost before {name} confirmed it. hmux keeps checking and tells you the answer, or that it did not arrive; don't send it again.",
                    grant.name
                ))
            }
            Err(e) => {
                self.unreserve(asker, &sent);
                lock(&self.0.linked.live).remove(&sent.n);
                Err(e.text())
            }
        }
    }

    /// Whom `who` means on the linked machine, and whether that board's setting
    /// allows it rather than a mention.
    fn linked_grant(
        &self,
        me: &Agent,
        link: &WorkspaceLink,
        machine: &str,
        who: &str,
    ) -> Result<(AskGrant, bool), String> {
        let theirs: Vec<&AskGrant> = me
            .acp
            .iter()
            .flat_map(|i| &i.asks)
            .filter(|g| g.linked.as_deref() == Some(link.remote_id.as_str()))
            .collect();
        let mentioned: Vec<&AskGrant> = theirs
            .iter()
            .copied()
            .filter(|g| !g.by_setting)
            .filter(|g| {
                g.agent == who
                    || g.name.eq_ignore_ascii_case(who)
                    || g.name.eq_ignore_ascii_case(&named(who, machine))
            })
            .collect();
        if let [_, _, ..] = mentioned[..] {
            let ids: Vec<&str> = mentioned.iter().map(|g| g.agent.as_str()).collect();
            return Err(format!(
                "The user mentioned more than one agent named \"{who}\": use its id ({}).",
                ids.join(" or ")
            ));
        }
        let mention = mentioned.first().copied();
        if let Some(g) = mention.filter(|g| g.left > 0 || g.waiting.is_some()) {
            return Ok((g.clone(), false));
        }
        if !self.may_use_setting(me) {
            return match mention {
                Some(g) => Ok((g.clone(), false)),
                None => Err(format!(
                    "The user has not mentioned an agent \"{who}\" of {machine} in this chat. Ask them to type @ and pick it."
                )),
            };
        }
        let asked = mention.map_or(who, |g| &g.agent);
        let found = self
            .linked_call(&me.workspace_id.0, WHO_TOOL, &json!({ "agent": asked }))
            .map_err(|e| e.text())
            .and_then(|t| serde_json::from_str::<Who>(&t).map_err(|e| e.to_string()));
        let found = match (found, mention) {
            (Ok(w), _) => w,
            // Not covered: the mention's own count says why.
            (Err(_), Some(g)) => return Ok((g.clone(), false)),
            (Err(e), None) => return Err(e),
        };
        let grant = theirs
            .iter()
            .find(|g| g.agent == found.id)
            .map(|g| (*g).clone())
            .unwrap_or_else(|| AskGrant {
                name: named(&found.name, machine),
                agent: found.id,
                left: 0,
                untold: false,
                asked: 0,
                by_setting: true,
                waiting: None,
                linked: Some(link.remote_id.clone()),
            });
        Ok((grant, true))
    }

    /// Wait for every question to the other machine that no thread waits for:
    /// those asked before hmux was started.
    pub(super) fn resume_linked_waits(&self) {
        let mut start = Vec::new();
        {
            let mut live = lock(&self.0.linked.live);
            let store = lock(&self.0.core.store);
            for a in store.workspaces.iter().flat_map(|w| &w.agents) {
                for g in a.acp.iter().flat_map(|i| &i.asks) {
                    if let (Some(_), Some(n)) = (&g.linked, g.waiting) {
                        if live.insert(n) {
                            start.push((a.id.0.clone(), n));
                        }
                    }
                }
            }
        }
        for (asker, n) in start {
            self.wait_linked(&asker, n);
        }
    }

    /// `n` is in `live` already.
    fn wait_linked(&self, asker: &str, n: u64) {
        let weak = Arc::downgrade(&self.0);
        let asker = asker.to_string();
        std::thread::spawn(move || {
            wait_loop(&weak, &asker, n);
            if let Some(inner) = weak.upgrade() {
                lock(&inner.linked.live).remove(&n);
            }
        });
    }

    /// The workspace of `asker` while its question `n` is open.
    fn still_waiting(&self, asker: &str, n: u64) -> Option<String> {
        let store = lock(&self.0.core.store);
        let a = store.agent(&AgentId(asker.to_string()))?;
        a.acp
            .as_ref()?
            .asks
            .iter()
            .any(|g| g.waiting == Some(n))
            .then(|| a.workspace_id.0.clone())
    }

    fn linked_answer(&self, n: u64, text: &str, failed: bool) {
        {
            let _tabs = self.tabs();
            self.answer_ask("", n, text, failed);
        }
        self.deliver_due();
    }

    /// The other machine's agent's chat, as `chat_copy` saves one.
    pub fn linked_chat(&self, workspace: &str, agent: &str) -> Result<String, String> {
        self.linked_call(workspace, CHAT_TOOL, &json!({ "agent": agent }))
            .map_err(|e| e.text())
    }
}

fn wait_loop(weak: &Weak<Inner>, asker: &str, n: u64) {
    let mut pause = RETRY;
    let mut unknown = false;
    loop {
        let Some(rt) = weak.upgrade().map(AcpRuntime) else {
            return;
        };
        if rt.0.subs.detached.load(SeqCst) {
            // Quitting: asked again at the next start.
            return;
        }
        let Some(ws) = rt.still_waiting(asker, n) else {
            return;
        };
        let got = rt.linked_call(&ws, WAIT_TOOL, &json!({ "key": key(asker, n) }));
        match got.map(|t| serde_json::from_str::<Waited>(&t)) {
            Ok(Ok(Waited::Answered { text, failed })) => {
                return rt.linked_answer(n, &text, failed);
            }
            Ok(Ok(Waited::Waiting)) => {
                pause = RETRY;
                continue;
            }
            // Once can be a message still on its way there.
            Ok(Ok(Waited::Unknown)) if unknown => {
                return rt.linked_answer(n, "your message did not arrive there", true);
            }
            Ok(Ok(Waited::Unknown)) => unknown = true,
            Err(Fail::Unlinked(why) | Fail::Refused(why)) => {
                return rt.linked_answer(n, &why, true);
            }
            Ok(Err(_)) | Err(Fail::NotSent(_) | Fail::Lost(_)) => {}
        }
        drop(rt);
        std::thread::sleep(pause);
        pause = (pause * 2).min(RETRY_MAX);
    }
}

/// The asked machine's side.
impl AcpRuntime {
    /// Answer one of a linked Mac's agent tools; `None` for any other tool.
    pub fn linked_tool(
        &self,
        workspace: &str,
        tool: &str,
        args: &Value,
    ) -> Option<Result<String, String>> {
        let agent = args["agent"].as_str().unwrap_or_default();
        Some(match tool {
            WHO_TOOL => self
                .linked_who(workspace, agent)
                .map(|w| json!(w).to_string()),
            TELL_TOOL => serde_json::from_value::<Tell>(args.clone())
                .map_err(|e| e.to_string())
                .and_then(|t| self.linked_tell(workspace, t)),
            WAIT_TOOL => {
                let w = self.linked_wait(args["key"].as_str().unwrap_or_default());
                Ok(json!(w).to_string())
            }
            _ => return None,
        })
    }

    /// The board setting is on and `a` builds a ticket. Never under the store lock.
    fn linked_covers(&self, workspace: &str, a: &Agent) -> bool {
        self.can_be_asked(a)
            && self.ticket_tools().is_some_and(|t| {
                t.chats_message_ticket_agents(workspace) && t.is_ticket_agent(&a.id.0)
            })
    }

    fn linked_who(&self, workspace: &str, who: &str) -> Result<Who, String> {
        let tools = self
            .ticket_tools()
            .filter(|t| t.chats_message_ticket_agents(workspace))
            .ok_or(
                "That machine's board does not let chats message its ticket agents, and the user has not mentioned this one with @ here. They can mention it, or turn on \"Chats can message ticket agents\" in that board's settings.",
            )?;
        let agents: Vec<Agent> = lock(&self.0.core.store)
            .workspace(&WorkspaceId(workspace.to_string()))
            .map(|w| w.agents.clone())
            .unwrap_or_default();
        let id = tools.agent_of_ticket(workspace, who).transpose()?;
        let found: Vec<&Agent> = agents
            .iter()
            .filter(|a| match &id {
                Some(id) => a.id.0 == *id,
                None => a.id.0 == who || a.name.eq_ignore_ascii_case(who),
            })
            .filter(|a| self.linked_covers(workspace, a))
            .collect();
        match found[..] {
            [a] => Ok(Who {
                id: a.id.0.clone(),
                name: a.name.clone(),
            }),
            [] => Err(format!(
                "\"{who}\" is not an agent working on a ticket on that machine, and the user has not mentioned it. Ask them to type @ and pick it."
            )),
            _ => {
                let ids: Vec<&str> = found.iter().map(|a| a.id.0.as_str()).collect();
                Err(format!(
                    "More than one agent working on a ticket there is named \"{who}\": use its id ({}).",
                    ids.join(" or ")
                ))
            }
        }
    }

    /// Put a linked Mac's question to an agent here. Returns what its account has left.
    fn linked_tell(&self, workspace: &str, t: Tell) -> Result<String, String> {
        if t.key.is_empty() || t.text.chars().count() > super::notes::CLIP {
            return Err("Not sent: the message is not a valid one.".into());
        }
        let target = lock(&self.0.core.store)
            .agent(&AgentId(t.agent.clone()))
            .cloned()
            .ok_or("That agent was closed.")?;
        let name = target.name.clone();
        if target.workspace_id.0 != workspace || !self.can_be_asked(&target) {
            return Err(format!("Agent \"{name}\" can't be messaged."));
        }
        if !t.mentioned && !self.linked_covers(workspace, &target) {
            return Err(format!(
                "That machine's board does not let chats message \"{name}\" without the user mentioning it."
            ));
        }
        let elsewhere = target.acp.as_ref().is_some_and(|i| i.run_on.is_some());
        let agent = target.acp.map(|i| i.agent).unwrap_or_default();
        let usage = self.usage_for_ask(&t.agent, &name, &agent, elsewhere)?;
        // Saved before it goes out, as on the Mac.
        let n = {
            let mut store = lock(&self.0.core.store);
            if store.linked_asks.iter().any(|q| q.key == t.key) {
                return Ok(usage);
            }
            let n = next_question(&store);
            let old = now_ms().saturating_sub(KEEP_MS);
            store
                .linked_asks
                .retain(|q| q.answer.is_none() || q.question > old);
            store.linked_asks.push(LinkedAsk {
                key: t.key,
                question: n,
                agent: t.agent.clone(),
                from: t.from.clone(),
                answer: None,
            });
            save(&store);
            n
        };
        let note = render_note(&NoteKind::AgentAsked {
            from: t.from,
            text: t.text,
        });
        if let Err(e) = self.prompt_from(&t.agent, &note, &[], Origin::Agent(n)) {
            let mut store = lock(&self.0.core.store);
            store.linked_asks.retain(|q| q.question != n);
            save(&store);
            return Err(format!("Not sent to \"{name}\": {e}"));
        }
        eventlog::log(format!("acp {} asked from a linked Mac", t.agent));
        Ok(usage)
    }

    fn linked_wait(&self, key: &str) -> Waited {
        let until = Instant::now() + HOLD;
        loop {
            {
                let store = lock(&self.0.core.store);
                let Some(q) = store.linked_asks.iter().find(|q| q.key == key) else {
                    return Waited::Unknown;
                };
                if let Some(a) = &q.answer {
                    return Waited::Answered {
                        text: a.text.clone(),
                        failed: a.failed,
                    };
                }
            }
            if Instant::now() >= until {
                return Waited::Waiting;
            }
            std::thread::sleep(LOOK_EVERY);
        }
    }
}
