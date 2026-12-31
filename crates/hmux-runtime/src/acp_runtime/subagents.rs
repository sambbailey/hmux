//! Subagents of a Claude tab: hmux-owned ACP sessions the lead starts through
//! its `spawn_agent` / `message_agent` / `wait_agent` tools and the owner can
//! type to directly. Each subagent is its own agent (kind `Acp`, `parent_id`
//! = the lead) with its own adapter process. Conversation text is never logged.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use hmux_core::ids::AgentId;
use hmux_core::store::{AgentWorktree, PersistedTurn, Status};
use serde::Serialize;
use serde_json::{json, Value};
use std::path::PathBuf;

use super::notes::{clip, flush_into, render_note, Delivery, NoteKind, Origin, TurnKind};
use hmux_core::hook_event::HookEvent;

use super::{
    reply_since_last_prompt, session_options_meta, worktree, AcpError, AcpRuntime, AcpTabState, Tab,
};
use crate::app_state::{lock, now_ms};
use crate::eventlog;

/// Tools a subagent (and a lead with hmux's subagent tools) must not have: Claude's
/// own subagent, workflow and team tools (no nesting, and hmux owns subagents).
pub const DISALLOWED_TOOLS: [&str; 6] = [
    "Agent",
    "Task",
    "Workflow",
    "SendMessage",
    "TeamCreate",
    "TeamDelete",
];

/// Mode, model and effort copied from the lead when a subagent is spawned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartPicks {
    pub mode: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// How long a subagent stays up after finishing a lead-started turn: time to click in.
pub const TIDY_AFTER_FINISH_MS: u64 = 30_000;
/// How long an idle subagent stays up once the owner stops looking at it.
pub const TIDY_AFTER_LEAVE_MS: u64 = 15_000;
/// How often hmux checks for idle subagents whose time is up.
pub const TIDY_TICK: Duration = Duration::from_secs(1);

/// What a subagent is told with its first prompt.
pub const SUBAGENT_PREAMBLE: &str = "You are a subagent started by another Claude session (your lead). Your lead can see this conversation, including anything the user types to you here, and receives your final reply when you finish, so make that reply a complete answer. Your job:";

/// A subagent just created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnedSub {
    pub id: String,
    pub name: String,
    /// The branch of the agent's own worktree, when it got one.
    pub worktree_branch: Option<String>,
}

/// How a member is started.
#[derive(Debug, Clone, Copy, Default)]
pub struct SpawnOpts<'a> {
    pub name: Option<&'a str>,
    pub model: Option<&'a str>,
    pub teammate: bool,
    /// A teammate's job; ignored for a plain subagent.
    pub job: Option<hmux_core::job::Job>,
    /// The lead's ask for its own folder (honoured when `agent_folders` is "lead").
    pub worktree: Option<bool>,
}

/// A subagent as the lead's view lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubagentInfo {
    pub id: String,
    pub name: String,
    pub state: AcpTabState,
    /// Who started the turn in progress, when one is.
    pub origin_running: Option<Origin>,
    /// The owner typed to it: it stays open.
    pub owner_touched: bool,
    pub teammate: bool,
    /// Stopped by the lead or the owner; talking to it starts it again.
    pub ended: bool,
    /// Finished and stopped by hmux: out of the tray until the lead talks to it again.
    pub tidied: bool,
    pub worktree_branch: Option<String>,
}

/// Who is calling an MCP tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CallerRole {
    Lead,
    Teammate,
}

/// The last turn a subagent finished.
#[derive(Debug, Clone, Default)]
struct TurnDone {
    seq: u64,
    final_msg: String,
}

/// How a subagent's turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    Done,
    /// Stopped by the owner or the lead: nobody is told.
    Cancelled,
    /// The adapter answered with an error.
    Failed,
}

/// What a subagent is doing, for its lead's status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Starting or running a turn.
    Busy,
    /// A permission card is open.
    Permission,
}

/// What the lead's status roll-up knows; only for leads that have subagents.
#[derive(Debug, Default)]
pub(super) struct Roll {
    subs: HashMap<String, Phase>,
    lead_busy: bool,
    lead_perm: bool,
    /// The lead's turn ended while subagents were busy: its Stopped event
    /// (Done, Finished banner) is held back, with its last message.
    deferred: Option<Option<String>>,
    /// The roll-up put the lead's status where it is.
    rolled: bool,
}

/// The status the subagents force on their lead, if any: Running while the
/// lead or any subagent works, Needs you while a subagent has a card open
/// (the lead's own card wins).
pub fn rollup(lead_busy: bool, lead_perm: bool, subs: &[Phase]) -> Option<Status> {
    if lead_perm {
        return None;
    }
    if subs.contains(&Phase::Permission) {
        return Some(Status::NeedsYou);
    }
    let _ = lead_busy;
    subs.contains(&Phase::Busy).then_some(Status::Running)
}

/// What a subagent's tab state means for its lead.
fn phase_of(state: &AcpTabState) -> Option<Phase> {
    match state {
        AcpTabState::Starting | AcpTabState::Running => Some(Phase::Busy),
        AcpTabState::Permission { .. } | AcpTabState::Question { .. } => Some(Phase::Permission),
        _ => None,
    }
}

/// What waiters and cancellers share. Lock order: tabs, then these.
#[derive(Default)]
pub struct Shared {
    pub(super) roll: Mutex<HashMap<String, Roll>>,
    /// Each non-subagent tab's (busy, card open), whether or not it has subagents yet.
    lead_state: Mutex<HashMap<String, (bool, bool)>>,
    /// Subagents stopped mid-turn since a waiter last looked.
    stopped: Mutex<HashSet<String>>,
    /// Waits ended early because the owner typed to the lead.
    released: Mutex<HashSet<String>>,
    /// Leads whose queued wake-ups may be deliverable now (checked once the
    /// tabs lock is free).
    due: Mutex<Vec<String>>,
    /// Held while one thread delivers wake-ups: two at once could both find the lead idle
    /// and send the same wake twice.
    delivering: Mutex<()>,
    /// Idle subagents hmux will stop, with when (ms; see `tidy_due`).
    pub(super) tidy: Mutex<HashMap<String, u64>>,
    /// Subagents that finished since the owner last wrote to their lead: their work can still
    /// be read from the lead's chat, so they are not removed yet (see `chips_to_remove`).
    unread: Mutex<HashSet<String>>,
    /// Test override of the tidy delays (finished, left); unset: the real ones.
    tidy_delays: Mutex<Option<(u64, u64)>>,
    /// Subagents the lead itself cancelled (its Esc/Stop): their cancelled turn is not news.
    quiet_cancel: Mutex<HashSet<String>>,
    /// Stopped subagents stay as chips after the lead's run (only tests set it).
    keep_chips: std::sync::atomic::AtomicBool,
    /// Auto-tidy is on unless this is set (only tests switch it off).
    no_tidy: std::sync::atomic::AtomicBool,
    /// Questions between agents are swept (see `asks`): from when the tabs that
    /// outlived the last hmux are back, until this one quits.
    pub(super) asks_swept: std::sync::atomic::AtomicBool,
    /// hmux is quitting: [`AcpRuntime::detach_all`] let go of the tabs.
    pub(super) detached: std::sync::atomic::AtomicBool,
    /// `reconnect_all` calls in progress: a subagent not reached yet may still be running.
    pub(super) reconnecting: std::sync::atomic::AtomicUsize,
    /// Where the hmux request socket and `hmux-hook` are, once the app has
    /// switched the subagent tools on.
    mcp: Mutex<Option<(String, String)>>,
    /// The ticket board's tools, once the app has wired the engine in.
    ticket_tools: Mutex<Option<Arc<dyn super::TicketTools>>>,
    /// Where agent worktrees are made; unset: never.
    worktree_root: Mutex<Option<PathBuf>>,
    /// The current per-session token of each lead.
    tokens: Mutex<HashMap<String, String>>,
    turns: Mutex<HashMap<String, TurnDone>>,
    cv: Condvar,
    /// Lead id -> subagents it is blocked on right now.
    foreground: Mutex<HashMap<String, Vec<String>>>,
    /// Subagents whose wait was cancelled with their lead's turn.
    cancelled: Mutex<HashSet<String>>,
    /// Peer-started turns per (lead, lower name, higher name) since the owner or lead last spoke.
    pub(super) peer_wakes: Mutex<HashMap<(String, String, String), u32>>,
    /// Pairs whose pause the lead has been told about.
    pub(super) paused_pairs: Mutex<HashSet<(String, String, String)>>,
}

/// The tools a lead may use without a card: hmux's own.
pub const ALLOWED_TOOLS: [&str; 1] = ["mcp__hmux__*"];

/// A fresh unguessable token (from the OS).
pub(crate) fn random_token() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .is_err()
    {
        // No /dev/urandom: fall back to a hash of the clock and the process.
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        b[..8].copy_from_slice(&h.finish().to_le_bytes());
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `_meta` for a subagent's `session/new` and `session/load`.
fn subagent_meta(sources: &[&str]) -> Value {
    let mut m = session_options_meta(sources);
    m["claudeCode"]["options"]["disallowedTools"] = json!(DISALLOWED_TOOLS);
    m
}

/// Tools a ticket's reviewer never has: it reads and runs checks, it does not
/// change anything.
pub const REVIEWER_DISALLOWED_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

/// `_meta` for a reviewer's `session/new` and `session/load`: no editing
/// tools and no subagents; hmux's `review_*` tools and the read-only `allowed`
/// patterns need no card, every other command asks the owner.
pub fn reviewer_meta(sources: &[&str], allowed: Vec<String>) -> Value {
    let mut m = session_options_meta(sources);
    let disallowed: Vec<&str> = DISALLOWED_TOOLS
        .iter()
        .chain(REVIEWER_DISALLOWED_TOOLS.iter())
        .copied()
        .collect();
    m["claudeCode"]["options"]["disallowedTools"] = json!(disallowed);
    let mut tools: Vec<String> = ALLOWED_TOOLS.iter().map(|s| s.to_string()).collect();
    tools.extend(allowed);
    m["claudeCode"]["options"]["allowedTools"] = json!(tools);
    m
}

/// The first thing a teammate is told.
pub fn teammate_preamble(name: &str, lead: &str, roster: &[String]) -> String {
    let mates = if roster.is_empty() {
        "none yet".to_string()
    } else {
        roster.join(", ")
    };
    format!(
        "You are teammate \"{name}\" in a team led by \"{lead}\". Teammates: {mates}. Your final reply reaches the lead automatically, so use `team_message` for other teammates, or to ask the lead (address it as \"lead\") something mid-task. Use `team_tasks`, `task_add`, `task_claim` and `task_done` for the shared task list; keep the list current. Never ask the user about closing anyone. Your job:"
    )
}

/// The lead's own words in a first prompt, without hmux's introduction.
pub(super) fn without_preamble(prompt: &str) -> &str {
    match prompt.split_once(" Your job:\n\n") {
        Some((intro, job))
            if intro.starts_with("You are a subagent started by")
                || intro.starts_with("You are teammate \"") =>
        {
            job
        }
        _ => prompt,
    }
}

impl AcpRuntime {
    /// `_meta` for the agent's `session/new` / `session/load`: isolation, plus
    /// the disabled subagent tools for a subagent.
    pub(super) fn session_meta(&self, agent_id: &str) -> Value {
        if !self.is_claude(agent_id) {
            let grok = lock(&self.0.core.store)
                .agent(&AgentId(agent_id.to_string()))
                .and_then(|a| a.acp.as_ref().map(|i| i.agent == "grok"))
                .unwrap_or(false);
            return if grok {
                super::grok::session_meta(&self.0.core.settings().grok_mode)
            } else {
                json!({})
            };
        }
        let sources = self.setting_sources(agent_id);
        if let Some(t) = self
            .ticket_tools()
            .filter(|t| self.parent_of(agent_id).is_none() && t.is_reviewer_agent(agent_id))
        {
            return reviewer_meta(sources, t.reviewer_allowed_tools(agent_id));
        }
        if let Some(t) = self
            .ticket_tools()
            .filter(|t| self.parent_of(agent_id).is_none() && t.is_proof_agent(agent_id))
        {
            // Read-only too: hmux runs its scripts.
            return reviewer_meta(sources, t.proof_allowed_tools(agent_id));
        }
        if let Some(t) = self.ticket_tools().filter(|t| {
            self.parent_of(agent_id).is_none()
                && (t.is_planner_agent(agent_id) || t.is_plan_checker(agent_id))
        }) {
            // Read-only like a reviewer: it changes only its ticket, through hmux.
            return reviewer_meta(sources, t.planner_allowed_tools(agent_id));
        }
        if self.parent_of(agent_id).is_some() {
            let mut m = subagent_meta(sources);
            if self.is_teammate(agent_id) && lock(&self.0.subs.mcp).is_some() {
                m["claudeCode"]["options"]["allowedTools"] = json!(ALLOWED_TOOLS);
            }
            m
        } else if lock(&self.0.subs.mcp).is_some() {
            // A lead with hmux's subagent tools: Claude's own are off, hmux's need no card.
            let mut m = subagent_meta(sources);
            m["claudeCode"]["options"]["allowedTools"] = json!(ALLOWED_TOOLS);
            m
        } else {
            session_options_meta(sources)
        }
    }

    /// Switch the subagent tools on for Claude tabs: `socket` is hmux's
    /// request socket, `hook` the `hmux-hook` binary that serves MCP.
    pub fn enable_mcp(&self, socket: String, hook: String) {
        *lock(&self.0.subs.mcp) = Some((socket, hook));
    }

    /// Hand the runtime the ticket engine's tool handler.
    pub fn set_ticket_tools(&self, tools: Arc<dyn super::TicketTools>) {
        *lock(&self.0.subs.ticket_tools) = Some(tools);
    }

    pub(super) fn ticket_tools(&self) -> Option<Arc<dyn super::TicketTools>> {
        lock(&self.0.subs.ticket_tools).clone()
    }

    /// Where agents' git worktrees go (`<root>/<workspace id>/<slug>`).
    pub fn set_worktree_root(&self, root: PathBuf) {
        *lock(&self.0.subs.worktree_root) = Some(root);
    }

    /// Worktrees of these agents and their subagents, with each one's repo.
    /// Read before the agents are removed; runs git, so call with no lock held.
    pub fn worktrees_for(&self, agent_ids: &[String]) -> Vec<(PathBuf, AgentWorktree)> {
        let found: Vec<(PathBuf, AgentWorktree)> = {
            let store = lock(&self.0.core.store);
            let mut ids: Vec<AgentId> = agent_ids.iter().map(|i| AgentId(i.clone())).collect();
            for id in agent_ids {
                ids.extend(
                    store
                        .subagents_of(&AgentId(id.clone()))
                        .iter()
                        .map(|a| a.id.clone()),
                );
            }
            let mut seen = HashSet::new();
            ids.iter()
                .filter(|id| seen.insert((*id).clone()))
                .filter_map(|id| {
                    let a = store.agent(id)?;
                    let wt = a.acp.as_ref()?.worktree.clone()?;
                    Some((store.workspace(&a.workspace_id)?.path.clone(), wt))
                })
                .collect()
        };
        found
            .into_iter()
            .filter_map(|(ws, wt)| Some((worktree::repo_root(&ws)?, wt)))
            .collect()
    }

    /// Remove clean worktrees, keep changed ones. No locks held. One with no
    /// branch is a ticket's, shared by its tabs: the engine removes it, so it
    /// is left alone without a word.
    pub fn release_worktrees(list: Vec<(PathBuf, AgentWorktree)>) {
        for (repo, wt) in list {
            if wt.branch.is_empty() {
                continue;
            }
            if worktree::release(&repo, &wt) {
                eventlog::log(format!("worktree kept {}", wt.path.display()));
            }
        }
    }

    /// The token the agent's MCP server presents now, or a new one if none.
    pub(super) fn current_token(&self, agent_id: &str) -> String {
        let current = lock(&self.0.subs.tokens).get(agent_id).cloned();
        current.unwrap_or_else(|| self.issue_token(agent_id))
    }

    pub(super) fn keep_token(&self, agent_id: &str, token: &str) {
        lock(&self.0.subs.tokens).insert(agent_id.to_string(), token.to_string());
    }

    /// A new token for the lead's next session; the previous one stops working.
    pub fn issue_token(&self, lead: &str) -> String {
        let t = random_token();
        lock(&self.0.subs.tokens).insert(lead.to_string(), t.clone());
        if self.run_on(lead).is_some() {
            self.with_info(lead, |i| {
                i.run_token_hash = Some(super::run_on::token_hash(&t))
            });
        }
        t
    }

    /// The lead was reconnected after an hmux restart and its token could not be
    /// recovered from the host's log: its tools work again only once it restarts.
    pub(super) fn was_reconnected(&self, agent_id: &str) -> bool {
        self.tabs().get(agent_id).is_some_and(|t| t.reconnected)
            && !lock(&self.0.subs.tokens).contains_key(agent_id)
    }

    /// A replayed `session/new` / `session/load` hmux sent before it restarted: the
    /// token in its hmux MCP server's env is the one that still-running server
    /// presents, so it is the agent's current token again. Kept in memory only.
    pub(super) fn recover_token(&self, agent_id: &str, params: &Value) {
        let env = |server: &Value, name: &str| {
            server["env"]
                .as_array()?
                .iter()
                .find(|e| e["name"] == name)
                .and_then(|e| e["value"].as_str())
                .map(str::to_string)
        };
        let servers = params["mcpServers"].as_array().into_iter().flatten();
        let token = servers
            // Only a server hmux made for this very agent.
            .filter(|s| env(s, "HMUX_AGENT_ID").as_deref() == Some(agent_id))
            .find_map(|s| env(s, "HMUX_MCP_TOKEN"))
            .filter(|t| !t.is_empty());
        if let Some(t) = token {
            lock(&self.0.subs.tokens).insert(agent_id.to_string(), t);
            eventlog::log(format!(
                "acp {agent_id} mcp token recovered from the host log"
            ));
        }
    }

    /// Save (or, with `None`, forget) the subagent turn hmux has to handle the end
    /// of, so it survives an hmux restart (see `PersistedTurn`).
    pub(super) fn save_turn(&self, agent_id: &str, turn: Option<(Origin, u64)>) {
        let turn = turn.map(|(o, prompt_id)| PersistedTurn {
            origin: o.saved(),
            prompt_id,
        });
        let mut store = lock(&self.0.core.store);
        let Some(info) = store
            .agent_mut(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_mut())
        else {
            return;
        };
        if info.turn != turn {
            info.turn = turn;
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
    }

    /// Who started the replayed prompt `prompt_id`, when it is the turn the previous
    /// hmux saved and never handled the end of.
    pub(super) fn saved_turn_origin(&self, agent_id: &str, prompt_id: u64) -> Option<Origin> {
        let store = lock(&self.0.core.store);
        let turn = store
            .agent(&AgentId(agent_id.to_string()))?
            .acp
            .as_ref()?
            .turn
            .as_ref()?;
        (turn.prompt_id == prompt_id)
            .then(|| Origin::parse(&turn.origin))
            .flatten()
    }

    pub(crate) fn token_ok(&self, lead: &str, token: &str) -> bool {
        if token.is_empty() {
            return false;
        }
        if let Some(t) = lock(&self.0.subs.tokens).get(lead) {
            return t == token;
        }
        self.run_token_known(lead, token)
    }

    /// `mcpServers` for the agent's `session/new` / `session/load`: hmux's
    /// server for a lead when enabled, nothing otherwise (and for subagents).
    pub(super) fn mcp_servers(&self, agent_id: &str) -> Value {
        // A `run_on` tab's servers are written by the Mac that runs it, from
        // [`Self::mcp_env`]: here the token would only end up in the relay's log.
        if !self.is_claude(agent_id) || self.run_on(agent_id).is_some() {
            return json!([]);
        }
        let Some(hook) = lock(&self.0.subs.mcp).as_ref().map(|m| m.1.clone()) else {
            return json!([]);
        };
        let Some(env) = self.mcp_env(agent_id, || self.issue_token(agent_id)) else {
            return json!([]);
        };
        let env: Vec<Value> = env
            .into_iter()
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect();
        self.with_info(agent_id, |i| i.replies = true);
        json!([{"name": "hmux", "command": hook, "args": ["mcp"], "env": env}])
    }

    /// The environment of the agent's hmux MCP server; `None` when it gets none.
    pub(super) fn mcp_env(
        &self,
        agent_id: &str,
        token: impl FnOnce() -> String,
    ) -> Option<Vec<(&'static str, String)>> {
        if !self.is_claude(agent_id) {
            return None;
        }
        let (socket, _) = lock(&self.0.subs.mcp).clone()?;
        let (role, features) = if self.parent_of(agent_id).is_none() {
            let st = self.0.core.settings();
            let mut f = Vec::new();
            if st.agent_teams {
                f.push("teams");
            }
            if st.agent_folders == "lead" {
                f.push("worktree");
            }
            if let Some(t) = self.ticket_tools() {
                if t.is_planner_agent(agent_id) {
                    f.clear();
                    f.push("plan");
                } else if t.is_plan_checker(agent_id) {
                    f.clear();
                    f.push("plan_check");
                } else if t.is_merger_agent(agent_id) {
                    f.clear();
                    f.push("merger");
                } else if t.is_proof_agent(agent_id) {
                    f.clear();
                    f.push("proof");
                } else if t.is_reviewer_agent(agent_id) {
                    f.clear();
                    f.push("review");
                } else if t.is_ticket_agent(agent_id) {
                    f.push("tickets");
                    if t.has_approved_plan(agent_id) {
                        f.push("planned");
                    }
                    if t.is_scheduled_agent(agent_id) {
                        f.push("scheduled");
                    }
                    if t.is_epic_lead(agent_id) {
                        f.push("epic");
                    } else if t.is_subtask_agent(agent_id) {
                        f.push("epic_view");
                    }
                } else if !t.has_ticket_history(agent_id) {
                    f.push("board");
                }
            }
            let read_only = self.ticket_tools().is_some_and(|t| {
                t.is_planner_agent(agent_id)
                    || t.is_plan_checker(agent_id)
                    || t.is_reviewer_agent(agent_id)
            });
            if self.0.core.learns_rules() && !read_only {
                f.push("rules");
            }
            if self.0.core.agents_get_simulators() && self.may_use_panes(agent_id) {
                f.push("sims");
            }
            if self.0.core.settings().agent_terminals && self.may_use_panes(agent_id) {
                f.push("terms");
            }
            ("lead", f.join(","))
        } else if self.is_teammate(agent_id) {
            ("teammate", "teams".to_string())
        } else {
            return None;
        };
        let mut env = vec![
            ("HMUX_SOCKET", socket),
            ("HMUX_AGENT_ID", agent_id.to_string()),
            ("HMUX_MCP_TOKEN", token()),
            ("HMUX_MCP_ROLE", role.to_string()),
            ("HMUX_MCP_FEATURES", features),
        ];
        if self.told_to_queue(agent_id) {
            env.push(("HMUX_MCP_QUEUE", "1".to_string()));
        }
        Some(env)
    }

    /// The chat is told to queue full test runs: the setting is on and it is
    /// none of the ticket engine's agents, whose prompts already say so.
    pub(super) fn told_to_queue(&self, agent_id: &str) -> bool {
        self.0.core.settings().queue_full_runs
            && !self.ticket_tools().is_some_and(|t| {
                t.is_planner_agent(agent_id)
                    || t.is_plan_checker(agent_id)
                    || t.is_merger_agent(agent_id)
                    || t.is_proof_agent(agent_id)
                    || t.is_reviewer_agent(agent_id)
                    || t.is_ticket_agent(agent_id)
            })
    }

    /// The role a request's caller acts in, from the store alone: a lead has no parent,
    /// a teammate has `teammate` set; a plain subagent has neither.
    /// The workspace (project) a tab belongs to, from the store.
    pub(super) fn workspace_of(&self, agent_id: &str) -> Option<String> {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .map(|a| a.workspace_id.0.clone())
    }

    pub(super) fn caller_role(&self, agent_id: &str) -> Option<CallerRole> {
        let store = lock(&self.0.core.store);
        let info = store.agent(&AgentId(agent_id.to_string()))?.acp.as_ref()?;
        match (&info.parent_id, info.teammate) {
            (None, _) => Some(CallerRole::Lead),
            (Some(_), true) => Some(CallerRole::Teammate),
            (Some(_), false) => None,
        }
    }

    /// May use simulators and linked terminals: a Claude chat that leads its
    /// tab, and is no ticket's planner or reviewer.
    pub(crate) fn may_use_panes(&self, agent_id: &str) -> bool {
        self.is_claude(agent_id)
            && self.caller_role(agent_id) == Some(CallerRole::Lead)
            && !self.ticket_tools().is_some_and(|t| {
                t.is_planner_agent(agent_id)
                    || t.is_plan_checker(agent_id)
                    || t.is_reviewer_agent(agent_id)
            })
    }

    fn is_teammate(&self, agent_id: &str) -> bool {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .is_some_and(|i| i.teammate)
    }

    fn parent_of(&self, agent_id: &str) -> Option<String> {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .and_then(|i| i.parent_id.clone())
    }

    /// Learn from the store that this tab is a subagent (restored tabs).
    pub(super) fn adopt_parent(&self, agent_id: &str, tab: &mut Tab) {
        self.load_queue(agent_id, tab);
        if tab.parent.is_none() {
            tab.parent = self.parent_of(agent_id);
            let store = lock(&self.0.core.store);
            let info = store
                .agent(&AgentId(agent_id.to_string()))
                .and_then(|a| a.acp.as_ref());
            tab.teammate = info.is_some_and(|i| i.teammate);
            // Typed to by the owner before an hmux restart: still never auto-closed.
            tab.owner_touched |= info.is_some_and(|i| i.owner_touched);
        }
    }

    /// The owner typed to this subagent: it is never auto-closed, also after a restart.
    pub(super) fn mark_owner_touched(&self, agent_id: &str, tab: &mut Tab) {
        if tab.owner_touched {
            return;
        }
        tab.owner_touched = true;
        self.with_info(agent_id, |i| i.owner_touched = true);
    }

    /// Record how the tab's turn ended, wake anyone waiting on it, and route
    /// the final message to the lead (a subagent only).
    pub(super) fn finish_turn(&self, agent_id: &str, tab: &mut Tab, end: TurnEnd) {
        let origin = tab.turn_origin.take();
        let Some(lead) = tab.parent.clone() else {
            // A turn that ran to its end is chased for its replies once nothing follows it.
            match end {
                TurnEnd::Cancelled => {
                    self.drop_asked(agent_id, tab, "it was stopped before it finished")
                }
                TurnEnd::Failed => self.drop_asked(agent_id, tab, "its turn failed"),
                TurnEnd::Done => {}
            }
            if let Some(Origin::Agent(n)) = origin {
                let msg = super::asks::final_message(tab.conv.blocks_from(tab.turn_from))
                    .unwrap_or_default();
                match end {
                    TurnEnd::Cancelled => {
                        self.answer_ask(agent_id, n, "it was stopped before it finished", true)
                    }
                    _ if msg.is_empty() => {
                        self.answer_ask(agent_id, n, "it ended without a message", true)
                    }
                    _ => self.answer_ask(agent_id, n, &msg, end == TurnEnd::Failed),
                }
            }
            return;
        };
        // In a replay, a turn with an origin is the one the previous hmux saved and never
        // handled: it is handled now, as it would have been live (but without alerts,
        // which the replay suppresses). Without one, it was handled back then.
        let handle = !tab.quiet || origin.is_some();
        let msg = reply_since_last_prompt(tab.conv.blocks_from(0))
            .map(|t| clip(&t))
            .unwrap_or_default();
        {
            let mut turns = lock(&self.0.subs.turns);
            let e = turns.entry(agent_id.to_string()).or_default();
            e.seq += 1;
            e.final_msg = msg.clone();
        }
        self.0.subs.cv.notify_all();
        if !handle {
            // A turn whose end was handled before hmux restarted: recorded, but nobody is told or tidied.
            return;
        }
        if end == TurnEnd::Done
            && origin == Some(Origin::Lead)
            && !tab.owner_touched
            && !tab.teammate
        {
            self.schedule_tidy(agent_id);
            lock(&self.0.subs.unread).insert(agent_id.to_string());
        }
        if end == TurnEnd::Cancelled {
            // A background turn the lead started and someone else stopped (Esc in the subagent's
            // tab): the lead was promised a report, so it hears that there won't be one.
            let quiet = lock(&self.0.subs.quiet_cancel).remove(agent_id);
            if origin == Some(Origin::Lead) && !quiet {
                self.route_to_lead(
                    agent_id,
                    &lead,
                    Origin::Lead,
                    "it was stopped before it finished".to_string(),
                    true,
                );
            } else {
                self.save_turn(agent_id, None);
            }
            return;
        }
        if msg.is_empty() {
            self.save_turn(agent_id, None);
            return;
        }
        self.route_to_lead(
            agent_id,
            &lead,
            origin.unwrap_or_default(),
            msg,
            end == TurnEnd::Failed,
        );
    }

    /// Tell the lead what a subagent turn ended with, by who started it. The subagent's
    /// saved turn is forgotten in the same store save that keeps the report: a crash
    /// leaves either the turn to handle again or the report owed, never neither (nor both).
    pub(super) fn route_to_lead(
        &self,
        sub: &str,
        lead: &str,
        origin: Origin,
        msg: String,
        failed: bool,
    ) {
        let blocked = lock(&self.0.subs.foreground)
            .get(lead)
            .is_some_and(|l| l.iter().any(|s| s == sub));
        // The lead's chat shows what a teammate answered to a turn it started.
        let mate = origin == Origin::Lead && self.is_teammate(sub);
        let note = |sub: String, text: String| match (mate, failed) {
            (true, true) => NoteKind::MateFailed { from: sub, text },
            (true, false) => NoteKind::MateAnswered { from: sub, text },
            (false, true) => NoteKind::SubFailed { sub, text },
            (false, false) => NoteKind::SubReplied { sub, text },
        };
        let delivery = super::notes::route_finish(origin, blocked);
        {
            let mut store = lock(&self.0.core.store);
            let sub_id = AgentId(sub.to_string());
            let name = store
                .agent(&sub_id)
                .map(|a| a.name.clone())
                .unwrap_or_default();
            if let Some(i) = store.agent_mut(&sub_id).and_then(|a| a.acp.as_mut()) {
                i.turn = None;
            }
            if let Some(i) = store
                .agent_mut(&AgentId(lead.to_string()))
                .and_then(|a| a.acp.as_mut())
            {
                match delivery {
                    // The waiting tool call returns the message (or the error) itself.
                    Delivery::ToolResult => {}
                    Delivery::WakeLead => i.pending_wakes.push(render_note(&note(name, msg))),
                    Delivery::QueueNote => i.pending_notes.push(note(name, msg)),
                }
            }
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
        if delivery == Delivery::WakeLead {
            lock(&self.0.subs.due).push(lead.to_string());
        }
    }

    /// The adapter died: a subagent turn it was running is over, and the lead
    /// hears of it unless it is waiting on the call (that returns the error).
    pub(super) fn report_crash(&self, agent_id: &str, tab: &mut Tab) {
        self.report_lost_turn(agent_id, tab, "its adapter stopped");
    }

    /// The tab's turn will never end: its lead hears `why`.
    pub(super) fn report_lost_turn(&self, agent_id: &str, tab: &mut Tab, why: &str) {
        let Some(origin) = tab.turn_origin.take() else {
            return;
        };
        self.0.subs.cv.notify_all();
        match tab.parent.clone() {
            Some(lead) => self.route_to_lead(agent_id, &lead, origin, why.to_string(), true),
            None => self.save_turn(agent_id, None),
        }
    }

    /// After `reconnect_all` at startup: a subagent turn saved as owed whose host is gone
    /// (it died while hmux was closed) will never end. Its lead hears that its adapter
    /// stopped, as for a crash, and nothing is left owed.
    pub(super) fn report_lost_turns(&self) {
        // No tmux host (hmux-hook missing): nothing was reconnected, so nothing is known lost.
        if lock(&self.0.attacher).is_none() {
            return;
        }
        let lost: Vec<(String, String, Origin)> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                // One that is brought back goes on with its turn.
                .filter(|a| !self.0.core.is_reviving(&a.id.0))
                .filter_map(|a| {
                    let i = a.acp.as_ref()?;
                    let origin = Origin::parse(&i.turn.as_ref()?.origin).unwrap_or_default();
                    Some((a.id.0.clone(), i.parent_id.clone()?, origin))
                })
                .collect()
        };
        for (sub, lead, origin) in lost {
            if self
                .tabs()
                .get(&sub)
                .is_some_and(|t| t.conn.is_some() || t.launching.is_some())
            {
                continue;
            }
            eventlog::log(format!("acp {sub} saved turn lost with its host"));
            self.route_to_lead(&sub, &lead, origin, "its adapter stopped".to_string(), true);
        }
    }

    /// The tab's adapter is being ended mid-turn (Stop, restart): a lead
    /// waiting on it gets [`AcpError::SubagentStopped`], and the tab is idle.
    pub(super) fn end_turn_stopped(&self, agent_id: &str, tab: &mut Tab) {
        let (Some(origin), Some(lead)) = (tab.turn_origin.take(), tab.parent.clone()) else {
            return;
        };
        lock(&self.0.subs.stopped).insert(agent_id.to_string());
        self.0.subs.cv.notify_all();
        // A background turn the lead started: nobody is waiting on it, so the lead is told.
        let waited = lock(&self.0.subs.foreground)
            .get(&lead)
            .is_some_and(|l| l.iter().any(|s| s == agent_id));
        if origin == Origin::Lead && !waited && !lock(&self.0.subs.quiet_cancel).remove(agent_id) {
            self.route_to_lead(
                agent_id,
                &lead,
                Origin::Lead,
                "it was stopped before it finished".to_string(),
                true,
            );
        } else {
            self.save_turn(agent_id, None);
        }
    }

    /// The lead's own Esc/Stop: its foreground subagents are cancelled, and that is not news
    /// to the lead.
    pub(super) fn cancel_foreground_subs(&self, lead: &str) {
        for sub in self.take_foreground(lead) {
            lock(&self.0.subs.quiet_cancel).insert(sub.clone());
            self.cancel_turn(&sub, true);
        }
    }

    /// A new turn starts on a subagent: an old "the lead cancelled it" no longer applies.
    pub(super) fn new_turn_for_sub(&self, agent_id: &str, tab: &Tab) {
        if tab.parent.is_some() {
            lock(&self.0.subs.quiet_cancel).remove(agent_id);
        }
    }

    /// The owner typed to the lead while it is blocked in a wait: end those waits (the
    /// subagents keep working and now finish as ordinary background work).
    pub(super) fn release_waits(&self, lead: &str) {
        let subs = lock(&self.0.subs.foreground)
            .remove(lead)
            .unwrap_or_default();
        if !subs.is_empty() {
            lock(&self.0.subs.released).extend(subs);
            self.0.subs.cv.notify_all();
        }
    }

    /// The lead can no longer receive its foreground results (it restarts):
    /// the subagents it was blocked on finish as ordinary background work.
    pub(super) fn release_foreground(&self, lead: &str) {
        lock(&self.0.subs.foreground).remove(lead);
    }

    /// [`Self::release_foreground`] for one of the subagents the lead is blocked on.
    pub(super) fn release_foreground_sub(&self, lead: &str, sub: &str) {
        if let Some(list) = lock(&self.0.subs.foreground).get_mut(lead) {
            list.retain(|s| s != sub);
        }
    }

    /// Which launch of the tab's adapter runs now; a tool call made by another is dead.
    pub(super) fn running_launch(&self, agent_id: &str) -> Option<u64> {
        self.tabs().get(agent_id)?.conn.as_ref().map(|c| c.gen)
    }

    /// Change the agent's ACP info under the store lock and save; `None` for
    /// an unknown agent.
    pub(super) fn with_info<R>(
        &self,
        agent_id: &str,
        f: impl FnOnce(&mut hmux_core::store::AcpAgentInfo) -> R,
    ) -> Option<R> {
        let mut store = lock(&self.0.core.store);
        let r = f(store
            .agent_mut(&AgentId(agent_id.to_string()))?
            .acp
            .as_mut()?);
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
        Some(r)
    }

    /// The owner typed `text` to the subagent `sub_id`: the lead is told at
    /// its next ordinary turn.
    pub(super) fn note_owner_message(&self, sub_id: &str, lead: &str, text: &str) {
        if text.trim_start().starts_with('/') {
            return;
        }
        let name = lock(&self.0.core.store)
            .agent(&AgentId(sub_id.to_string()))
            .map(|a| a.name.clone())
            .unwrap_or_default();
        self.with_info(lead, |i| {
            i.pending_notes.push(NoteKind::OwnerToSub {
                sub: name,
                text: text.to_string(),
            })
        });
    }

    /// The text of a lead (or teammate) turn about to be sent as `session/prompt`
    /// `prompt_id`: the pending notes prepended when the turn can carry them. The notes
    /// it carries, and the owed wakes its text holds, move from owed to in flight under
    /// that id, in one store save (see [`AcpRuntime::prompt_written`]).
    pub(super) fn take_for_prompt(
        &self,
        lead: &str,
        kind: TurnKind,
        text: String,
        prompt_id: u64,
    ) -> String {
        let mut store = lock(&self.0.core.store);
        let Some(info) = store
            .agent_mut(&AgentId(lead.to_string()))
            .and_then(|a| a.acp.as_mut())
        else {
            return text;
        };
        let mut carried_notes = info.pending_notes.clone();
        let out = flush_into(kind, &text, &mut carried_notes);
        // `flush_into` drains all of them or none.
        let notes = if carried_notes.is_empty() {
            std::mem::take(&mut info.pending_notes)
        } else {
            Vec::new()
        };
        // A wake goes out in the prompt `deliver_to` built from it: as many owed copies of a
        // text as the prompt holds (two reports can read the same).
        let mut left: HashMap<String, usize> = HashMap::new();
        let mut wakes = Vec::new();
        info.pending_wakes.retain(|w| {
            let n = left
                .entry(w.clone())
                .or_insert_with(|| text.matches(w.as_str()).count());
            if *n > 0 {
                *n -= 1;
                wakes.push(w.clone());
                false
            } else {
                true
            }
        });
        if wakes.is_empty() && notes.is_empty() {
            return out;
        }
        info.in_flight.push(hmux_core::store::InFlight {
            prompt_id,
            wakes,
            notes,
        });
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
        out
    }

    /// The prompt `prompt_id` was written (`written`), or could not be: what it carried is
    /// delivered, or owed again.
    pub(super) fn prompt_written(&self, lead: &str, prompt_id: u64, written: bool) {
        let mut store = lock(&self.0.core.store);
        let Some(info) = store
            .agent_mut(&AgentId(lead.to_string()))
            .and_then(|a| a.acp.as_mut())
        else {
            return;
        };
        let Some(at) = info.in_flight.iter().position(|f| f.prompt_id == prompt_id) else {
            return;
        };
        let f = info.in_flight.remove(at);
        if !written {
            let mut wakes = f.wakes;
            wakes.append(&mut info.pending_wakes);
            info.pending_wakes = wakes;
            let mut notes = f.notes;
            notes.append(&mut info.pending_notes);
            info.pending_notes = notes;
        }
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
    }

    /// Wakes and notes still in flight from before (their prompt is not in the adapter's
    /// log, or the adapter is gone) are owed again.
    pub(super) fn restore_in_flight(&self, lead: &str) {
        let mut store = lock(&self.0.core.store);
        let Some(info) = store
            .agent_mut(&AgentId(lead.to_string()))
            .and_then(|a| a.acp.as_mut())
        else {
            return;
        };
        if info.restore_in_flight() {
            eventlog::log(format!(
                "acp {lead} owed again: a prompt never reached the adapter"
            ));
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
    }

    /// The notes the lead has not been told, rendered for a tool result;
    /// empty when none. Drains them.
    pub fn take_pending_notes(&self, lead: &str) -> String {
        let notes = self
            .with_info(lead, |i| std::mem::take(&mut i.pending_notes))
            .unwrap_or_default();
        let mut notes: Vec<String> = notes.iter().map(render_note).collect();
        if let Some(mentions) = self.mention_notes(lead) {
            notes.push(mentions);
            self.mentions_told(lead);
        }
        notes.join("\n")
    }

    /// Starts a turn of `agent_id`'s with a note from hmux, once it is idle. Call
    /// it with no lock held.
    pub fn wake_with(&self, agent_id: &str, text: &str) {
        let note = render_note(&NoteKind::FromHmux { text: text.into() });
        self.with_info(agent_id, |i| i.pending_wakes.push(note));
        self.mark_due(agent_id);
        self.deliver_due();
    }

    /// Send each lead its queued wake-ups (as one prompt) when it is idle.
    /// Called after every adapter message and at startup.
    pub fn deliver_pending_all(&self) {
        self.0
            .subs
            .asks_swept
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if self.0.core.quiet() {
            return;
        }
        let leads: Vec<String> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                .filter(|a| {
                    a.acp
                        .as_ref()
                        .is_some_and(|i| i.parent_id.is_none() && !i.pending_wakes.is_empty())
                })
                .map(|a| a.id.0.clone())
                .collect()
        };
        lock(&self.0.subs.due).extend(leads);
        self.deliver_due();
    }

    pub(super) fn deliver_due(&self) {
        // A tab not reached yet looks stopped: a wake would start a second adapter and end
        // the one still running. `reconnect_all` delivers when it is through.
        let reconnecting = &self.0.subs.reconnecting;
        if reconnecting.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            return;
        }
        loop {
            {
                // One deliverer at a time; a caller that finds one running leaves its leads in
                // `due` for it (it looks again below before it stops).
                let _one = match self.0.subs.delivering.try_lock() {
                    Ok(g) => g,
                    Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => return,
                };
                loop {
                    let due: Vec<String> = std::mem::take(&mut *lock(&self.0.subs.due));
                    if due.is_empty() {
                        break;
                    }
                    self.deliver_to(due);
                }
            }
            if lock(&self.0.subs.due).is_empty() {
                return;
            }
        }
    }

    fn deliver_to(&self, due: Vec<String>) {
        for lead in due {
            let idle = matches!(
                self.state(&lead),
                AcpTabState::Ready | AcpTabState::NotStarted
            );
            // A lead the owner stopped stays stopped; its wake-ups wait for the next start.
            // A lead still replaying (or reconnecting) may look Ready but isn't live: its
            // own `on_live` delivers them, once, in one wake.
            let held = self
                .tabs()
                .get(&lead)
                .is_some_and(|t| t.owner_stopped || t.quiet || t.reattaching)
                || self.0.core.holds_agent(&lead);
            if !idle || held {
                continue;
            }
            // Not drained here: they leave the store with the prompt that carries them (take_for_prompt).
            let wakes = lock(&self.0.core.store)
                .agent(&AgentId(lead.clone()))
                .and_then(|a| a.acp.as_ref())
                .map(|i| i.pending_wakes.clone())
                .unwrap_or_default();
            if wakes.is_empty() {
                continue;
            }
            eventlog::log(format!("acp {lead} wake with {} note(s)", wakes.len()));
            let _ = self.prompt_from(&lead, &wakes.join("\n"), &[], Origin::Owner);
        }
    }

    /// (finished, left): how long an idle subagent stays up after finishing a lead-started
    /// turn, and after the owner stops looking at it (or it went idle any other way).
    fn tidy_delays(&self) -> (u64, u64) {
        lock(&self.0.subs.tidy_delays).unwrap_or((TIDY_AFTER_FINISH_MS, TIDY_AFTER_LEAVE_MS))
    }

    /// A subagent finished a turn its lead started: stop it after the finish grace, so the
    /// owner has time to click in and read it first.
    pub(super) fn schedule_tidy(&self, agent_id: &str) {
        let (finished, _) = self.tidy_delays();
        lock(&self.0.subs.tidy).insert(agent_id.to_string(), now_ms() + finished);
    }

    /// Stop idle subagents whose time is up, like Claude Code's subagents just ending: the
    /// process goes, the agent and its conversation stay (a later `message_agent` or click
    /// restarts it lazily). One the owner is looking at stays up; once they look away it
    /// goes after the leave grace. Ones the owner typed to, and teammates, are left alone.
    /// Runs after every adapter message and on a timer.
    pub(super) fn tidy_due(&self) {
        if self
            .0
            .subs
            .no_tidy
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return;
        }
        let now = now_ms();
        let (_, left) = self.tidy_delays();
        let focused = lock(&self.0.core.view).focused_agent.clone();
        // Check and stop under one tabs lock: a prompt that arrives in between would be killed.
        let mut tabs = self.tabs();
        let mut due = lock(&self.0.subs.tidy);
        let mut stop = Vec::new();
        for (id, t) in tabs.iter() {
            if t.quiet || t.reattaching {
                // Still being rebuilt from its host's log: not idle yet, and a finish grace
                // set by a turn that ended in the log is kept.
                continue;
            }
            let tidyable =
                t.parent.is_some() && !t.teammate && !t.owner_touched && t.conn.is_some();
            let idle = t.turn_origin.is_none()
                && t.queued.is_none()
                && t.queue.is_empty()
                && t.state() == AcpTabState::Ready;
            if !tidyable || !idle || focused.as_deref() == Some(id.as_str()) {
                due.remove(id);
                continue;
            }
            if now >= *due.entry(id.clone()).or_insert(now + left) {
                stop.push(id.clone());
            }
        }
        due.retain(|id, _| tabs.contains_key(id));
        for id in stop {
            due.remove(&id);
            if let Some(t) = tabs.get_mut(&id) {
                eventlog::log(format!("acp {id} tidied (idle, untouched)"));
                self.stop_tab(&id, t);
                self.with_info(&id, |i| i.tidied = true);
                if let Some(lead) = t.parent.clone() {
                    self.0.sink.subagents_changed(&lead);
                }
            }
        }
        drop(due);
        if self
            .0
            .subs
            .keep_chips
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return;
        }
        let gone = self.chips_to_remove(&tabs, focused.as_deref());
        drop(tabs);
        for (lead, sub) in gone {
            eventlog::log(format!("acp {sub} removed (lead {lead} finished its run)"));
            let _ = self.remove_subagent(&lead, &sub);
        }
    }

    /// Stopped subagents (chips) of leads whose run is over: the lead is idle with no wake
    /// owed, and none of its subagents is working, being rebuilt from its host's log,
    /// starting, or owes the lead a turn. Nothing is judged while tabs are still being
    /// reconnected (one not reached yet may be running). Teammates, ones the owner typed
    /// to, ones that finished since the owner last wrote to the lead, and the one on screen stay.
    fn chips_to_remove(
        &self,
        tabs: &HashMap<String, Tab>,
        focused: Option<&str>,
    ) -> Vec<(String, String)> {
        if self
            .0
            .subs
            .reconnecting
            .load(std::sync::atomic::Ordering::SeqCst)
            > 0
        {
            return Vec::new();
        }
        let up = |id: &str| {
            tabs.get(id).is_some_and(|t| {
                t.conn.is_some() || t.launching.is_some() || t.state() != AcpTabState::NotStarted
            })
        };
        let busy = |id: &str| {
            tabs.get(id).is_some_and(|t| {
                t.quiet
                    || t.reattaching
                    || t.launching.is_some()
                    || t.turn_origin.is_some()
                    || t.queued.is_some()
                    || !t.queue.is_empty()
                    || !matches!(t.state(), AcpTabState::Ready | AcpTabState::NotStarted)
            })
        };
        let unread = lock(&self.0.subs.unread).clone();
        let store = lock(&self.0.core.store);
        let mut by_lead: HashMap<&str, Vec<&hmux_core::store::Agent>> = HashMap::new();
        for a in store.workspaces.iter().flat_map(|w| w.agents.iter()) {
            if let Some(lead) = a.acp.as_ref().and_then(|i| i.parent_id.as_deref()) {
                by_lead.entry(lead).or_default().push(a);
            }
        }
        let mut out = Vec::new();
        for (lead, subs) in by_lead {
            let wake_owed = store
                .agent(&AgentId(lead.to_string()))
                .and_then(|a| a.acp.as_ref())
                .is_some_and(|i| !i.pending_wakes.is_empty());
            // A saved turn is one whose end hmux has not handled yet: its report is still to
            // come, while the subagent has an adapter to end it. Without one it never ends
            // (and `report_lost_turns` told the lead), so it doesn't hold the run open.
            let has_adapter = |id: &str| {
                tabs.get(id)
                    .is_some_and(|t| t.conn.is_some() || t.launching.is_some())
            };
            let turn_owed = |s: &hmux_core::store::Agent| {
                s.acp.as_ref().is_some_and(|i| i.turn.is_some()) && has_adapter(&s.id.0)
            };
            if wake_owed || busy(lead) || subs.iter().any(|s| busy(&s.id.0) || turn_owed(s)) {
                continue;
            }
            for s in subs {
                let id = s.id.0.as_str();
                let teammate = s.acp.as_ref().is_some_and(|i| i.teammate);
                let touched = tabs.get(id).is_some_and(|t| t.owner_touched)
                    || s.acp.as_ref().is_some_and(|i| i.owner_touched);
                if !teammate && !touched && !unread.contains(id) && !up(id) && focused != Some(id) {
                    out.push((lead.to_string(), id.to_string()));
                }
            }
        }
        out
    }

    /// Tests: keep stopped subagents as chips instead of removing them when the run ends.
    #[cfg(test)]
    pub(super) fn set_keep_chips(&self, keep: bool) {
        self.0
            .subs
            .keep_chips
            .store(keep, std::sync::atomic::Ordering::Relaxed);
    }

    /// Switch the automatic tidy-up of finished subagents on or off (on by default).
    pub fn set_auto_tidy(&self, on: bool) {
        self.0
            .subs
            .no_tidy
            .store(!on, std::sync::atomic::Ordering::Relaxed);
    }

    /// Tests: shorter tidy delays (finished, left) in ms.
    #[cfg(test)]
    pub(super) fn set_tidy_delays(&self, finished_ms: u64, left_ms: u64) {
        *lock(&self.0.subs.tidy_delays) = Some((finished_ms, left_ms));
    }

    /// The owner wrote to `lead`: what its subagents finished before counts as read.
    pub(super) fn mark_subs_read(&self, lead: &str) {
        let tabs = self.tabs();
        lock(&self.0.subs.unread).retain(|s| {
            tabs.get(s)
                .is_some_and(|t| t.parent.as_deref() != Some(lead))
        });
    }

    pub(super) fn mark_due(&self, lead: &str) {
        lock(&self.0.subs.due).push(lead.to_string());
    }

    /// A tab's state changed: keep its lead's roll-up current. A plain Claude
    /// tab with no subagents never gets an entry, so nothing changes for it.
    pub(super) fn note_state(&self, agent_id: &str, tab: &Tab, state: &AcpTabState) {
        match tab.parent.as_deref() {
            Some(lead) => {
                let (lead_busy, lead_perm) = lock(&self.0.subs.lead_state)
                    .get(lead)
                    .copied()
                    .unwrap_or_default();
                let mut roll = self.held(&self.0.subs.roll);
                let r = roll.entry(lead.to_string()).or_insert_with(|| Roll {
                    lead_busy,
                    lead_perm,
                    ..Roll::default()
                });
                // Ready with a prompt about to go out (start-up, queue) is not idle.
                let about_to_run = matches!(state, AcpTabState::Ready)
                    && (tab.queued.is_some() || (tab.next_in_queue().is_some() && !tab.hold_queue));
                match phase_of(state).or(about_to_run.then_some(Phase::Busy)) {
                    Some(p) => {
                        r.subs.insert(agent_id.to_string(), p);
                    }
                    None => {
                        r.subs.remove(agent_id);
                    }
                }
                self.roll_eval(lead, r);
            }
            None => {
                let busy = matches!(
                    state,
                    AcpTabState::Starting
                        | AcpTabState::Running
                        | AcpTabState::Permission { .. }
                        | AcpTabState::Question { .. }
                );
                let perm = matches!(
                    state,
                    AcpTabState::Permission { .. } | AcpTabState::Question { .. }
                );
                lock(&self.0.subs.lead_state).insert(agent_id.to_string(), (busy, perm));
                let mut roll = self.held(&self.0.subs.roll);
                if let Some(r) = roll.get_mut(agent_id) {
                    r.lead_busy = busy;
                    r.lead_perm = perm;
                    if busy {
                        // A new turn started: the held-back Finished belonged to the old one.
                        r.deferred = None;
                    }
                    self.roll_eval(agent_id, r);
                }
            }
        }
    }

    /// Re-apply a lead's roll-up to its status (after something else set it).
    pub(super) fn reeval_roll(&self, lead: &str) {
        let mut roll = self.held(&self.0.subs.roll);
        if let Some(r) = roll.get_mut(lead) {
            self.roll_eval(lead, r);
        }
    }

    fn roll_eval(&self, lead: &str, r: &mut Roll) {
        let phases: Vec<Phase> = r.subs.values().copied().collect();
        match rollup(r.lead_busy, r.lead_perm, &phases) {
            Some(status) => {
                self.set_status(lead, status, "subagents", true);
                r.rolled = true;
            }
            None if r.rolled && !phases.is_empty() => {}
            None => {
                if std::mem::take(&mut r.rolled) {
                    let wake_owed = self.wake_owed(lead);
                    match r.deferred.take() {
                        // The wake turn about to start ends with the one Finished.
                        Some(_) if wake_owed => {
                            self.set_status(lead, Status::Idle, "subagents done, wake owed", false)
                        }
                        Some(last_message) => self.hook(lead, HookEvent::Stopped { last_message }),
                        None if !r.lead_busy => {
                            self.set_status(lead, Status::Idle, "subagents done", false)
                        }
                        None => {}
                    }
                }
            }
        }
    }

    /// The lead has subagent reports waiting for a wake turn.
    pub(super) fn wake_owed(&self, lead: &str) -> bool {
        lock(&self.0.core.store)
            .agent(&AgentId(lead.to_string()))
            .and_then(|a| a.acp.as_ref())
            .is_some_and(|i| !i.pending_wakes.is_empty())
    }

    /// The lead's turn ended: true when its Stopped event must wait for the
    /// subagents that are still busy (it is replayed when the last one ends).
    pub(super) fn defer_stop(&self, lead: &str, last_message: Option<String>) -> bool {
        let mut roll = self.held(&self.0.subs.roll);
        let Some(r) = roll.get_mut(lead) else {
            return false;
        };
        if r.subs.is_empty() {
            return false;
        }
        r.deferred = Some(last_message);
        r.rolled = true;
        true
    }

    pub(super) fn notify_waiters(&self) {
        self.0.subs.cv.notify_all();
    }

    /// The subagents `lead` is blocked on, now cancelled: their waits end
    /// with [`AcpError::Cancelled`].
    pub(super) fn take_foreground(&self, lead: &str) -> Vec<String> {
        let subs = lock(&self.0.subs.foreground)
            .remove(lead)
            .unwrap_or_default();
        if !subs.is_empty() {
            lock(&self.0.subs.cancelled).extend(subs.iter().cloned());
            self.0.subs.cv.notify_all();
        }
        subs
    }

    /// The lead sits in a wait for one of its subagents.
    pub(super) fn waits_for_subagent(&self, lead: &str) -> bool {
        lock(&self.0.subs.foreground)
            .get(lead)
            .is_some_and(|l| !l.is_empty())
    }

    #[cfg(test)]
    pub(super) fn foreground_waits(&self, lead: &str) -> usize {
        lock(&self.0.subs.foreground).get(lead).map_or(0, Vec::len)
    }

    /// The lead's subagent named by id or name: an exact id, an exact name,
    /// else one case-insensitive name.
    fn resolve_sub(&self, lead: &str, who: &str) -> Result<String, AcpError> {
        let store = lock(&self.0.core.store);
        store
            .agent(&AgentId(lead.to_string()))
            .filter(|a| a.acp.is_some())
            .ok_or(AcpError::UnknownAgent)?;
        let subs = store.subagents_of(&AgentId(lead.to_string()));
        if let Some(a) = subs
            .iter()
            .find(|a| a.id.0 == who)
            .or_else(|| subs.iter().find(|a| a.name == who))
        {
            return Ok(a.id.0.clone());
        }
        let loose: Vec<_> = subs
            .iter()
            .filter(|a| a.name.eq_ignore_ascii_case(who))
            .collect();
        match loose.len() {
            0 => Err(AcpError::UnknownAgent),
            1 => Ok(loose[0].id.0.clone()),
            _ => Err(AcpError::AmbiguousSubagent),
        }
    }

    /// Create a subagent of the Claude tab `lead` and start it on `prompt`
    /// (a lead-started turn). Mode, model and effort are copied from the
    /// lead's tab (`model` overrides the model).
    pub fn spawn_subagent(
        &self,
        lead: &str,
        name: Option<&str>,
        prompt: &str,
        model: Option<&str>,
    ) -> Result<SpawnedSub, AcpError> {
        self.spawn_member(
            lead,
            prompt,
            SpawnOpts {
                name,
                model,
                teammate: false,
                job: None,
                worktree: None,
            },
        )
    }

    /// [`AcpRuntime::spawn_subagent`] with options (own worktree per `agent_folders`).
    pub fn spawn_member(
        &self,
        lead: &str,
        prompt: &str,
        opts: SpawnOpts,
    ) -> Result<SpawnedSub, AcpError> {
        let (name, model) = (opts.name, opts.model);
        if !self.is_claude(lead) {
            return Err(AcpError::NotSupported);
        }
        if opts.teammate && !self.0.core.settings().agent_teams {
            return Err(AcpError::TeamsOff);
        }
        let lead_id = AgentId(lead.to_string());
        let (ws, ws_path) = {
            let store = lock(&self.0.core.store);
            let ws = store
                .agent(&lead_id)
                .filter(|a| a.acp.is_some())
                .ok_or(AcpError::UnknownAgent)?
                .workspace_id
                .clone();
            // No folder of its own in an untrusted project: making one runs git.
            let path = store
                .workspace(&ws)
                .filter(|w| hmux_core::trust::workspace_trusted(w))
                .map(|w| w.path.clone());
            (ws, path)
        };
        let want_wt = match self.0.core.settings().agent_folders.as_str() {
            "always" => true,
            "lead" => opts.worktree == Some(true),
            _ => false,
        };
        let base_name = name.filter(|n| !n.trim().is_empty()).unwrap_or("subagent");
        // Git runs here with no lock held.
        let wt = (|| {
            let root = lock(&self.0.subs.worktree_root)
                .clone()
                .filter(|_| want_wt)?;
            let Some(repo) = ws_path.as_ref().and_then(|p| worktree::repo_root(p)) else {
                eventlog::log(format!(
                    "acp {lead} worktree skipped: not a git repo, or not trusted"
                ));
                return None;
            };
            match worktree::create(&repo, &root.join(&ws.0), base_name) {
                Ok(mut wt) => {
                    wt.subdir = ws_path
                        .as_deref()
                        .map(|p| worktree::subdir_of(&repo, p))
                        .unwrap_or_default();
                    Some(wt)
                }
                Err(e) => {
                    eventlog::log(format!("acp {lead} worktree for {base_name} failed: {e:#}"));
                    None
                }
            }
        })();
        let (id, name) = {
            let mut store = lock(&self.0.core.store);
            let added = store
                .add_acp_subagent(&ws, &lead_id, base_name)
                .map_err(|e| AcpError::Io(e.to_string()));
            let id = match added {
                Ok(id) => id,
                Err(e) => {
                    drop(store);
                    if let (Some(wt), Some(ws_path)) = (&wt, &ws_path) {
                        if let Some(repo) = worktree::repo_root(ws_path) {
                            worktree::remove(&repo, wt);
                        }
                    }
                    return Err(e);
                }
            };
            let run_on = store
                .agent(&lead_id)
                .and_then(|a| a.acp.as_ref())
                .and_then(|i| i.run_on.clone());
            let look = opts
                .teammate
                .then(|| hmux_core::look::pick(&store.team_looks(&lead_id.0)));
            if let Some(info) = store.agent_mut(&id).and_then(|a| a.acp.as_mut()) {
                info.run_on = run_on;
                info.worktree = wt.clone();
                info.teammate = opts.teammate;
                info.job = opts.job.filter(|_| opts.teammate);
                info.look = look;
            }
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
            let name = store.agent(&id).map(|a| a.name.clone()).unwrap_or_default();
            (id.0, name)
        };
        {
            let mut tabs = self.tabs();
            let picks = tabs.get(lead).map(|t| {
                let cur = |cat: &str| {
                    t.config
                        .iter()
                        .find(|o| o.category.as_deref() == Some(cat))
                        .map(|o| o.current.clone())
                };
                StartPicks {
                    mode: cur("mode"),
                    model: cur("model"),
                    effort: cur("thought_level"),
                }
            });
            let mut picks = picks.unwrap_or_default();
            if let Some(m) = model.filter(|m| !m.trim().is_empty()) {
                picks.model = Some(m.to_string());
            }
            let tab = tabs.entry(id.clone()).or_default();
            tab.parent = Some(lead.to_string());
            tab.teammate = opts.teammate;
            tab.start_picks = Some(picks);
        }
        self.0.sink.subagents_changed(lead);
        eventlog::log(format!("acp {lead} spawn subagent {id}"));
        let first = if opts.teammate {
            let roster: Vec<String> = self
                .subagents(lead)
                .into_iter()
                .filter(|m| m.teammate && m.id != id)
                .map(|m| m.name)
                .collect();
            let lead_name = lock(&self.0.core.store)
                .agent(&lead_id)
                .map(|a| a.name.clone())
                .unwrap_or_default();
            format!(
                "{}\n\n{prompt}",
                teammate_preamble(&name, &lead_name, &roster)
            )
        } else {
            format!("{SUBAGENT_PREAMBLE}\n\n{prompt}")
        };
        self.prompt_from(&id, &first, &[], Origin::Lead)?;
        Ok(SpawnedSub {
            id,
            name,
            worktree_branch: wt.map(|w| w.branch),
        })
    }

    /// Send `text` to one of the lead's subagents as a lead-started turn
    /// (queued when it is running; starts a stopped one).
    pub fn message_subagent(&self, lead: &str, who: &str, text: &str) -> Result<(), AcpError> {
        let sub = self.resolve_sub(lead, who)?;
        self.prompt_from(&sub, text, &[], Origin::Lead)
    }

    /// Block until the subagent's current turn ends and return its final
    /// message (clipped); at once when it is idle. Ends early with
    /// [`AcpError::SubagentCrashed`] ([`AcpError::MacLost`] when the Mac that runs it
    /// is gone) or, when the lead's turn is cancelled,
    /// [`AcpError::Cancelled`].
    pub fn wait_subagent(&self, lead: &str, who: &str) -> Result<String, AcpError> {
        self.wait_subagent_for(lead, who, None)
    }

    /// [`AcpRuntime::wait_subagent`] that gives up after `timeout` with
    /// [`AcpError::WaitTimedOut`] (the lead is then no longer counted as waiting, so
    /// the subagent's later finish reaches it as a wake-up).
    pub fn wait_subagent_for(
        &self,
        lead: &str,
        who: &str,
        timeout: Option<Duration>,
    ) -> Result<String, AcpError> {
        let sub = self.resolve_sub(lead, who)?;
        let deadline = timeout.map(|t| std::time::Instant::now() + t);
        let seq0 = lock(&self.0.subs.turns).get(&sub).map_or(0, |t| t.seq);
        // Clear a stale stop before registering: a stop that lands after the
        // registration must not be erased.
        lock(&self.0.subs.stopped).remove(&sub);
        lock(&self.0.subs.released).remove(&sub);
        lock(&self.0.subs.foreground)
            .entry(lead.to_string())
            .or_default()
            .push(sub.clone());
        let result = self.wait_loop(lead, &sub, seq0, deadline);
        self.release_foreground_sub(lead, &sub);
        lock(&self.0.subs.cancelled).remove(&sub);
        result
    }

    fn wait_loop(
        &self,
        lead: &str,
        sub: &str,
        seq0: u64,
        deadline: Option<std::time::Instant>,
    ) -> Result<String, AcpError> {
        loop {
            if lock(&self.0.subs.released).remove(sub) {
                return Err(AcpError::Released);
            }
            if lock(&self.0.subs.cancelled).contains(sub) {
                return Err(AcpError::Cancelled);
            }
            if lock(&self.0.core.store)
                .agent(&AgentId(sub.to_string()))
                .is_none()
            {
                return Err(AcpError::UnknownAgent);
            }
            if lock(&self.0.subs.stopped).remove(sub) {
                return Err(AcpError::SubagentStopped);
            }
            let (idle, dead, lost) = {
                let tabs = self.tabs();
                match tabs.get(sub) {
                    None => (true, false, None),
                    Some(t) => (
                        t.turn_origin.is_none()
                            && t.queued.is_none()
                            && matches!(t.state(), AcpTabState::Ready | AcpTabState::NotStarted),
                        matches!(
                            t.state(),
                            AcpTabState::Crashed { .. }
                                | AcpTabState::NotLoggedIn
                                | AcpTabState::ClaudeNotInstalled
                                | AcpTabState::CodexNotInstalled
                                | AcpTabState::GrokNotInstalled
                                | AcpTabState::OpenCodeNotInstalled
                        ),
                        match t.state() {
                            AcpTabState::WaitingForApp { name } => Some(name),
                            _ => None,
                        },
                    ),
                }
            };
            let turns = lock(&self.0.subs.turns);
            if let Some(t) = turns.get(sub).filter(|t| t.seq > seq0 || idle) {
                return Ok(t.final_msg.clone());
            }
            if let Some(mac) = lost {
                return Err(AcpError::MacLost(mac));
            }
            if dead {
                return Err(AcpError::SubagentCrashed);
            }
            if idle {
                return Ok(String::new());
            }
            let mut slice = Duration::from_millis(100);
            if let Some(d) = deadline {
                let now = std::time::Instant::now();
                if now >= d {
                    drop(turns);
                    // Stop counting as waited-on first, so a finish from here on is a wake-up;
                    // then take a result that arrived in the meantime.
                    self.release_foreground_sub(lead, sub);
                    return match lock(&self.0.subs.turns).get(sub).filter(|t| t.seq > seq0) {
                        Some(t) => Ok(t.final_msg.clone()),
                        None => Err(AcpError::WaitTimedOut),
                    };
                }
                slice = slice.min(d - now);
            }
            let _ = self.0.subs.cv.wait_timeout(turns, slice);
        }
    }

    /// The lead's subagents, oldest first.
    pub fn subagents(&self, lead: &str) -> Vec<SubagentInfo> {
        type Row = (String, String, bool, bool, bool, Option<String>, bool);
        let subs: Vec<Row> = lock(&self.0.core.store)
            .subagents_of(&AgentId(lead.to_string()))
            .iter()
            .map(|a| {
                let i = a.acp.as_ref();
                let touched = i.is_some_and(|i| i.owner_touched);
                (
                    a.id.0.clone(),
                    a.name.clone(),
                    i.is_some_and(|i| i.teammate),
                    i.is_some_and(|i| i.ended),
                    i.is_some_and(|i| i.tidied),
                    i.and_then(|i| i.worktree.as_ref())
                        .map(|w| w.branch.clone()),
                    touched,
                )
            })
            .collect();
        let tabs = self.tabs();
        subs.into_iter()
            .map(
                |(id, name, teammate, ended, tidied, worktree_branch, touched)| {
                    let t = tabs.get(&id);
                    SubagentInfo {
                        state: t.map(Tab::state).unwrap_or(AcpTabState::NotStarted),
                        origin_running: t.and_then(|t| t.turn_origin),
                        owner_touched: touched || t.is_some_and(|t| t.owner_touched),
                        id,
                        name,
                        teammate,
                        ended,
                        tidied,
                        worktree_branch,
                    }
                },
            )
            .collect()
    }

    /// Forget the roll-up state of a lead or subagent that is gone; a lead
    /// that was waiting only on it settles.
    pub(super) fn drop_roll(&self, agent_id: &str) {
        let mut roll = self.held(&self.0.subs.roll);
        roll.remove(agent_id);
        let leads: Vec<String> = roll
            .iter()
            .filter(|(_, r)| r.subs.contains_key(agent_id))
            .map(|(l, _)| l.clone())
            .collect();
        for lead in leads {
            if let Some(r) = roll.get_mut(&lead) {
                r.subs.remove(agent_id);
                self.roll_eval(&lead, r);
            }
        }
    }

    /// The owner closed a teammate's tab: stop it, and remember it as ended so it
    /// stays a chip until it is spoken to again.
    pub fn close_teammate(&self, agent_id: &str) -> Result<(), AcpError> {
        let lead = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .filter(|i| i.teammate)
            .and_then(|i| i.parent_id.clone())
            .ok_or(AcpError::UnknownAgent)?;
        // Under the tabs lock: a prompt arriving now sees `ended` and clears it after.
        self.stop_then(agent_id, || {
            self.with_info(agent_id, |i| i.ended = true);
        });
        self.0.sink.subagents_changed(&lead);
        Ok(())
    }

    /// Stop a member's adapter and mark it ended; a lead waiting on a running turn is
    /// released as for any stopped subagent. Talking to it starts it again.
    pub fn stop_member(&self, lead: &str, who: &str) -> Result<(), AcpError> {
        let sub = self.resolve_sub(lead, who)?;
        {
            let mut tabs = self.tabs();
            if let Some(tab) = tabs.get_mut(&sub) {
                if tab.turn_origin.is_some() {
                    lock(&self.0.subs.quiet_cancel).insert(sub.clone());
                }
                self.stop_tab(&sub, tab);
            }
            // Under the tabs lock: a prompt arriving now sees `ended` and clears it after.
            self.with_info(&sub, |i| i.ended = true);
        }
        self.0.sink.subagents_changed(lead);
        self.deliver_due();
        Ok(())
    }

    /// The owner removed a subagent: [`AcpRuntime::remove_subagent`], and the lead is told.
    pub fn remove_by_owner(&self, lead: &str, who: &str) -> Result<(), AcpError> {
        let sub = self.resolve_sub(lead, who)?;
        let name = lock(&self.0.core.store)
            .agent(&AgentId(sub))
            .map(|a| a.name.clone())
            .unwrap_or_default();
        self.remove_subagent(lead, who)?;
        self.with_info(lead, |i| {
            i.pending_notes.push(NoteKind::OwnerRemoved { sub: name })
        });
        Ok(())
    }

    /// Delete a subagent: end its adapter, drop its tab and its agent.
    pub fn remove_subagent(&self, lead: &str, who: &str) -> Result<(), AcpError> {
        let sub = self.resolve_sub(lead, who)?;
        let name = lock(&self.0.core.store)
            .agent(&AgentId(sub.clone()))
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let owned = self.worktrees_for(std::slice::from_ref(&sub));
        self.forget(&sub);
        lock(&self.0.subs.turns).remove(&sub);
        lock(&self.0.subs.unread).remove(&sub);
        {
            let mut store = lock(&self.0.core.store);
            store.remove_agent(&AgentId(sub));
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
        for (repo, wt) in owned {
            if worktree::release(&repo, &wt) {
                let note = NoteKind::KeptWorktree {
                    sub: name.clone(),
                    branch: wt.branch.clone(),
                    path: wt.path.to_string_lossy().into_owned(),
                };
                self.with_info(lead, |i| i.pending_notes.push(note));
            }
        }
        self.0.sink.subagents_changed(lead);
        Ok(())
    }
}
