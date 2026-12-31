//! JSON store of workspaces and agents.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context};
use serde::{Deserialize, Serialize};

use crate::ids::{session_name, AgentId, WorkspaceId};
pub use crate::status::Status;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Claude,
    Shell,
    /// hmux's own "Claude" tab: an ACP agent (`claude-agent-acp`) that hmux
    /// drives over stdio. It has no tmux session ([`Agent::has_tmux`]).
    Acp,
}

/// The app a tab's Claude runs on: its install id, and what to call its Mac.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunOn {
    pub app_id: String,
    pub name: String,
}

/// What an [`AgentKind::Acp`] agent runs, and the ACP session to resume.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcpAgentInfo {
    /// Which ACP agent (`"claude"`, `"codex"`, `"grok"` or `"local"`).
    pub agent: String,
    /// The app whose Mac runs this tab's Claude; absent, it runs here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_on: Option<RunOn>,
    /// SHA-256 (hex) of the MCP token a `run_on` tab's Mac holds. Its adapter's
    /// log never has the token, so this is how a restarted hmux knows it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_token_hash: Option<String>,
    /// The ACP session id, once one was created; `session/load` resumes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The Ollama model a Local tab chats with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// A Local tab's mode (`ask` or `full`); absent: the default for new tabs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// The lead's agent id when this is a subagent of a Claude tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// The ticket agent's tab this ticket reviewer is attached to. Display
    /// only: the reviewer stays a lead (it is not a subagent), but the tab
    /// strip groups it under that tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_of: Option<String>,
    /// The ticket (`T-12`, `T-12.1`) this tab was made to work on. Display
    /// only: the tab strip keeps these apart from the owner's own chats.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_of: Option<String>,
    /// The ticket (`T-12`) this tab is the planning chat of. Display only:
    /// the tab strip leaves it out; the ticket view shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_of: Option<String>,
    /// Things the owner told this lead's subagents (or they answered) that
    /// the lead has not been told yet; persisted so a quit loses none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_notes: Vec<crate::notes_model::NoteKind>,
    /// Rendered notes for subagent turns the lead started that ended while it
    /// wasn't waiting; each is sent to the lead as a prompt and removed only
    /// when that prompt is written, so a quit or a failed login drops none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_wakes: Vec<String>,
    /// A teammate: a subagent that talks to its peers and the shared task list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub teammate: bool,
    /// The teammate's job as the lead gave it at its start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<crate::job::Job>,
    /// The owner's choice of job, over the lead's and the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_job: Option<crate::job::Job>,
    /// The teammate's character (see `look`), picked at its start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<String>,
    /// The subagent was removed (or its adapter ended) but its tab is kept.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ended: bool,
    /// hmux stopped this finished subagent on its own: it leaves its lead's tray
    /// but stays (a lead `message_agent` brings it back) until the lead's run ends.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tidied: bool,
    /// The git worktree this agent works in, when it has its own folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<AgentWorktree>,
    /// The team's shared task list (kept on the lead).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub team_tasks: Vec<crate::team_tasks::TeamTask>,
    /// The turn hmux started on this subagent that it has not yet handled the end
    /// of; kept so a turn still running (or ended) across an hmux restart reaches
    /// its lead the way it would have without the restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<PersistedTurn>,
    /// The agents this Claude tab may message (see `ask_agent`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<AskGrant>,
    /// The owner typed to this subagent: hmux never closes it on its own. Kept so
    /// that still holds after an hmux restart.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub owner_touched: bool,
    /// Wakes and notes taken for a prompt that is being written: they are delivered
    /// once that prompt is in the adapter's log, and owed again if it never got there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub in_flight: Vec<InFlight>,
    /// Messages queued in the chat tab and not known to have arrived, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue: Vec<SavedMessage>,
    /// Other agents' questions written into a running turn of this adapter. Kept
    /// once answered: a replay of its log still has to know whose prompt that was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<AskedMidTurn>,
    /// The session's hmux tools include `reply_agent`: a question can join a turn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replies: bool,
    /// What the running adapter has unfinished.
    #[serde(default, skip_serializing_if = "Unfinished::is_empty")]
    pub work: Unfinished,
    /// What an ended adapter took with it, not yet told.
    #[serde(default, skip_serializing_if = "Unfinished::is_empty")]
    pub lost: Unfinished,
    /// An account change waits for the tab's work to end.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub account_due: bool,
}

/// An `ask_agent` question that went into a running turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedMidTurn {
    pub question: u64,
    /// The adapter request that carried it.
    pub request: u64,
    /// The agent was asked once more for a reply.
    #[serde(default)]
    pub again: bool,
}

/// A queued chat message, kept across an hmux restart.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedMessage {
    pub text: String,
    /// Attached files (absolute paths).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Who sent it, as [`PersistedTurn::origin`].
    pub origin: String,
    /// Only the owner sends it now.
    #[serde(default)]
    pub held: bool,
    /// It may have reached the adapter.
    #[serde(default)]
    pub sent: bool,
    /// The adapter request that carried it, if one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<u64>,
}

/// What a tab's adapter has not finished (see hmux-runtime's `lost`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unfinished {
    /// A turn is running.
    #[serde(default)]
    pub turn: bool,
    /// A background command ended and its result has not been read.
    #[serde(default)]
    pub waiting: bool,
    /// The background commands running, named shortly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
}

impl Unfinished {
    pub fn is_empty(&self) -> bool {
        !self.turn && !self.waiting && self.commands.is_empty()
    }
}

impl AcpAgentInfo {
    /// The job to show: the owner's choice, else the lead's.
    pub fn shown_job(&self) -> Option<crate::job::Job> {
        self.owner_job.or(self.job)
    }
}

/// Wakes and notes carried by one prompt to a lead (or teammate), by the JSON-RPC id
/// of its `session/prompt`: a delivery is identified by that id, never by its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InFlight {
    pub prompt_id: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wakes: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<crate::notes_model::NoteKind>,
}

impl AcpAgentInfo {
    /// A Claude chat tab (the default); Codex and Grok tabs lack subagents,
    /// teams, background-task tracking and Claude's `_meta` options.
    pub fn is_claude(&self) -> bool {
        matches!(self.agent.as_str(), "claude" | "")
    }

    /// Put the in-flight wakes and notes back in front of the owed ones (their prompt
    /// never reached the adapter). True when anything moved.
    pub fn restore_in_flight(&mut self) -> bool {
        if self.in_flight.is_empty() {
            return false;
        }
        let mut wakes = Vec::new();
        let mut notes = Vec::new();
        for f in self.in_flight.drain(..) {
            wakes.extend(f.wakes);
            notes.extend(f.notes);
        }
        wakes.append(&mut self.pending_wakes);
        notes.append(&mut self.pending_notes);
        self.pending_wakes = wakes;
        self.pending_notes = notes;
        true
    }
}

/// The owner mentioned `agent` with @ in this Claude tab, which may now message it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskGrant {
    pub agent: String,
    /// Its name when it was mentioned, for when its tab is gone.
    pub name: String,
    /// Messages left until the owner mentions it again.
    pub left: u8,
    /// Claude has not been told of this mention yet. Not a pending note: an
    /// older hmux can't read a store with a note kind it doesn't know.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untold: bool,
    /// Messages sent since the owner last wrote in the asking chat.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub asked: u8,
    /// Made by the board setting, never by an @.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_setting: bool,
    /// The number of the question it has not answered yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<u64>,
    /// It is an agent of the linked workspace's other machine: that remote's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked: Option<String>,
}

/// A question to an agent here from a chat on a linked Mac. The answer is kept
/// until that Mac has had time to fetch it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedAsk {
    /// The Mac's name for the question: one sent twice is asked once.
    pub key: String,
    /// Its number here, as [`AskGrant::waiting`]: when it came (Unix ms).
    pub question: u64,
    pub agent: String,
    /// The asking chat.
    pub from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<LinkedAnswer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkedAnswer {
    pub text: String,
    #[serde(default)]
    pub failed: bool,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// A subagent turn in progress, as saved: who started it and the JSON-RPC id
/// of its `session/prompt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedTurn {
    /// `"lead"`, `"owner"`, `"peer"` or `"agent:<question number>"`.
    pub origin: String,
    pub prompt_id: u64,
}

fn subdir_is_empty(p: &Path) -> bool {
    p.as_os_str().is_empty()
}

/// A git worktree made for an agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentWorktree {
    pub path: PathBuf,
    pub branch: String,
    /// Commit sha the branch was created from.
    pub base: String,
    /// The project folder's path inside the repo (empty at the repo root).
    #[serde(default, skip_serializing_if = "subdir_is_empty")]
    pub subdir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub id: AgentId,
    pub workspace_id: WorkspaceId,
    pub name: String,
    /// The name the tab started with, while hmux may still name it after its
    /// Claude session's title; `/clear` goes back to it. `None` = never
    /// auto-named (the owner renamed it, or it was created with a name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_name: Option<String>,
    pub kind: AgentKind,
    pub session: String,
    pub claude_session_id: Option<String>,
    pub status: Status,
    pub status_changed_ms: u64,
    /// A Terminal (shell) agent is running Claude Code right now (its hooks
    /// arrive): the UI presents it as a Claude tab until Claude exits.
    /// Always false for Claude-kind agents.
    #[serde(default)]
    pub claude_active: bool,
    /// Last model the agent's Claude Code reported (statusline
    /// `model.display_name`, e.g. "Opus 5.5"), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Its full id (`model.id`, e.g. `claude-opus-5-5`); restarts reuse it
    /// (see [`crate::models::launch_args`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    /// The model the user chose for this agent (an alias or full id, as
    /// sent to `--model` / `/model`); `None` = Claude Code's default. Kept
    /// apart from [`Agent::model`], which is only what Claude reports: the
    /// statusline can't tell "default" from an explicit pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_choice: Option<String>,
    /// Display name of the agent that created this tab through `hmux term
    /// new`; `None` for tabs the user made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// Last effort level Claude Code reported for this agent (`low` …
    /// `max`, see [`crate::models::EFFORT_LEVELS`]); restarts reuse it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The statusline is reporting [`Agent::effort`] right now: false after a
    /// line from a model without effort, and after an app relaunch until the
    /// next report. Not persisted; the UI shows effort only while live.
    #[serde(skip)]
    pub effort_live: bool,
    /// Context window used, in whole percent, as the statusline last
    /// reported it; `None` when unreported (after `/clear`, before the first
    /// message, after an app relaunch). Never persisted.
    #[serde(skip)]
    pub context_pct: Option<u8>,
    /// tmux pane id (`%0`) of the agent's own Claude, captured when its
    /// session was created. Agent-team teammates are other panes of the same
    /// session; their hooks must not drive this agent's status. `None` for
    /// agents created before this was recorded (no filtering then).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_pane: Option<String>,
    /// Set for [`AgentKind::Acp`] agents only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp: Option<AcpAgentInfo>,
    /// The saved project command this Terminal tab runs; Restart reruns it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<CommandRun>,
    /// The agent that may see and type into this terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<TermLink>,
    /// The saved server this Terminal tab is on; Restart opens a new shell there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerTab>,
}

/// A terminal linked to an agent (docs/superpowers/specs/2026-12-30-linked-terminal-design.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TermLink {
    pub agent_id: AgentId,
    /// The agent opened the terminal itself.
    #[serde(default)]
    pub opened: bool,
    /// The owner types, the agent only watches.
    #[serde(default)]
    pub guide: bool,
    /// A wake is owed to the agent.
    #[serde(default)]
    pub waiting: bool,
}

impl TermLink {
    /// A link to `agent_id` in Drive.
    pub fn new(agent_id: AgentId, opened: bool) -> TermLink {
        TermLink {
            agent_id,
            opened,
            guide: false,
            waiting: false,
        }
    }
}

/// A tab on a saved server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerTab {
    pub id: String,
    /// ssh's exit code once the shell ended (255: the connection was lost);
    /// None while it runs, or when it was stopped from hmux.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
}

/// A saved project command as a tab runs it: what Restart reruns, also after
/// an app relaunch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRun {
    pub name: String,
    /// Shell line, run with the user's login shell.
    pub line: String,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    /// When the latest run started (Unix ms); 0 in stores from before it was kept.
    #[serde(default)]
    pub started_ms: u64,
    /// How the latest run ended; None while it runs, or when it was stopped
    /// from hmux.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<RunEnd>,
}

/// The end of a [`CommandRun`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEnd {
    /// Exit code; 128 + the signal's number when a signal ended it.
    pub code: i32,
    pub took_ms: u64,
}

impl Agent {
    /// A terminal with no agent running in it.
    pub fn is_plain_terminal(&self) -> bool {
        self.kind == AgentKind::Shell && !self.claude_active
    }

    /// Whether the agent runs in a tmux session (every kind but ACP; an ACP
    /// agent's [`Agent::session`] is empty).
    pub fn has_tmux(&self) -> bool {
        self.kind != AgentKind::Acp
    }

    /// The effort the agent is reporting now (see [`Agent::effort_live`]).
    pub fn live_effort(&self) -> Option<&str> {
        self.effort.as_deref().filter(|_| self.effort_live)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub name: String,
    pub path: PathBuf,
    pub agents: Vec<Agent>,
    /// Agent last shown for this workspace; may be stale (see
    /// [`Store::resolve_selection`]).
    #[serde(default)]
    pub last_agent_id: Option<AgentId>,
    /// Split groups: top-level agent tabs shown side by side. Each agent is in
    /// at most one group; see [`Store::set_groups`] and [`Store::prune_groups`].
    #[serde(default)]
    pub groups: Vec<Group>,
    /// The owner lets hmux run git here and load the project's own settings
    /// (see [`crate::trust`]). Projects saved before hmux asked have no
    /// answer stored and count as trusted.
    #[serde(default = "trusted_before_asking")]
    pub trusted: bool,
    /// Kept at the top of the workspace menu.
    #[serde(default)]
    pub favorite: bool,
    /// Simulator tabs. Not agents, so that an older hmux still reads the file.
    #[serde(default)]
    pub sims: Vec<SimTab>,
    #[serde(default)]
    pub sim_choice: SimChoice,
    /// The same project on a remote, whose work can be brought in here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<WorkspaceLink>,
    /// Remotes this workspace was unlinked from whose ticket moves may not
    /// be finished there yet (see [`Store::set_link`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unlinked: Vec<UnlinkedPair>,
}

/// A remote workspace this one was linked to, kept until the Mac has
/// finished any ticket move the unlink cut off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnlinkedPair {
    pub remote_id: String,
    pub remote_name: String,
    pub remote_workspace_id: String,
}

/// A workspace's link to its twin on a remote. Kept on the Mac only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceLink {
    pub remote_id: String,
    pub remote_name: String,
    pub remote_workspace_id: String,
    pub remote_path: String,
    #[serde(default)]
    pub auto_bring_in: bool,
    #[serde(default)]
    pub push_after: bool,
    /// Tickets the owner makes are made on the remote.
    #[serde(default)]
    pub new_on_remote: bool,
    /// The Mac's board settings are copied to the remote.
    #[serde(default)]
    pub share_settings: bool,
    /// The remote's ticket counter has made its jump.
    #[serde(default)]
    pub numbered: bool,
    /// The last Bring in, while it can be undone.
    #[serde(default)]
    pub undo: Option<LinkUndo>,
    /// A tip the owner undid: not brought in by itself again.
    #[serde(default)]
    pub skip_tip: Option<String>,
}

/// What a Bring in moved the base from and to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkUndo {
    pub before: String,
    pub after: String,
    pub tickets: u32,
}

/// A tab that shows an iOS simulator. In splits its id is a leaf like an agent's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimTab {
    /// `sim-` and an agent-like id.
    pub id: AgentId,
    pub udid: String,
    /// The device's name when last seen, for when it is deleted.
    pub name: String,
}

/// Which simulators a workspace uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SimChoice {
    /// The ticked ones. None: any.
    pub allowed: Vec<SimRef>,
    /// What a new pane or an agent starts with; one of `allowed`, if any.
    pub first: Option<String>,
    pub last_used: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimRef {
    pub udid: String,
    pub name: String,
}

/// The share of the tab a simulator opens beside: a phone is narrow.
pub const SIM_RATIO: f32 = 0.66;

impl Workspace {
    /// The tab whose cell in a split shows `id`: a subagent's or reviewer's is
    /// its lead's. None when `id` is no tab here.
    fn cell_of(&self, id: &AgentId) -> Option<AgentId> {
        if self.sims.iter().any(|t| &t.id == id) {
            return Some(id.clone());
        }
        let a = self.agents.iter().find(|a| &a.id == id)?;
        let of = |i: &AcpAgentInfo| i.parent_id.clone().or_else(|| i.review_of.clone());
        let lead = a.acp.as_ref().and_then(of).map(AgentId);
        Some(lead.unwrap_or_else(|| id.clone()))
    }

    /// Put `tab` in a split at the right of `beside`, whatever split it was in,
    /// with `ratio` of the width left to `beside`. False, and nothing changed,
    /// when `beside` isn't there or its split is full.
    fn put_beside(&mut self, tab: &AgentId, beside: &AgentId, ratio: f32) -> bool {
        let Some(beside) = self.cell_of(beside).filter(|id| id != tab) else {
            return false;
        };
        let holds = |g: &Group| g.tree.leaves().contains(&&beside);
        if let Some(g) = self.groups.iter().find(|g| holds(g)) {
            let leaves = g.tree.leaves();
            if leaves.contains(&tab) {
                return true;
            }
            if leaves.len() >= MAX_GROUP_LEAVES {
                return false;
            }
        }
        self.groups = groups_without(std::mem::take(&mut self.groups), tab);
        let of = |id: &AgentId| LayoutNode::Leaf {
            agent_id: id.clone(),
        };
        let pair = LayoutNode::Split {
            dir: SplitDir::Row,
            ratio,
            a: Box::new(of(&beside)),
            b: Box::new(of(tab)),
        };
        match self.groups.iter_mut().find(|g| holds(g)) {
            Some(g) => g.tree = g.tree.clone().with_leaf(&beside, pair),
            None => self.groups.push(Group {
                id: format!("grp-{tab}"),
                tree: pair,
            }),
        }
        true
    }
}

fn trusted_before_asking() -> bool {
    true
}

/// Fewest and most agents a split group may hold.
pub const MIN_GROUP_LEAVES: usize = 2;
pub const MAX_GROUP_LEAVES: usize = 4;
/// Allowed range of a split's [`LayoutNode::Split::ratio`].
pub const MIN_SPLIT_RATIO: f32 = 0.1;
pub const MAX_SPLIT_RATIO: f32 = 0.9;

/// A set of agent tabs shown side by side in one workspace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub tree: LayoutNode,
}

/// How a split group's agents are laid out: leaves are agents, splits divide
/// their area between `a` and `b` (`ratio` is `a`'s share).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum LayoutNode {
    Leaf {
        agent_id: AgentId,
    },
    Split {
        dir: SplitDir,
        ratio: f32,
        a: Box<LayoutNode>,
        b: Box<LayoutNode>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SplitDir {
    /// Side by side (a left of b).
    Row,
    /// Stacked (a above b).
    Col,
}

impl LayoutNode {
    /// Agent ids of the leaves, left to right / top to bottom.
    pub fn leaves(&self) -> Vec<&AgentId> {
        match self {
            LayoutNode::Leaf { agent_id } => vec![agent_id],
            LayoutNode::Split { a, b, .. } => {
                let mut v = a.leaves();
                v.extend(b.leaves());
                v
            }
        }
    }

    /// The tree with the leaf for `id` removed; its parent split collapses
    /// into the sibling. `None` when nothing is left.
    pub fn without(self, id: &AgentId) -> Option<LayoutNode> {
        match self {
            LayoutNode::Leaf { agent_id } => {
                (&agent_id != id).then_some(LayoutNode::Leaf { agent_id })
            }
            LayoutNode::Split { dir, ratio, a, b } => match ((*a).without(id), (*b).without(id)) {
                (None, None) => None,
                (Some(only), None) | (None, Some(only)) => Some(only),
                (Some(a), Some(b)) => Some(LayoutNode::Split {
                    dir,
                    ratio,
                    a: Box::new(a),
                    b: Box::new(b),
                }),
            },
        }
    }
}

impl LayoutNode {
    /// The tree with the leaf for `id` replaced by `node`.
    fn with_leaf(self, id: &AgentId, node: LayoutNode) -> LayoutNode {
        match self {
            LayoutNode::Leaf { agent_id } if &agent_id == id => node,
            LayoutNode::Leaf { .. } => self,
            LayoutNode::Split { dir, ratio, a, b } => LayoutNode::Split {
                dir,
                ratio,
                a: Box::new(a.with_leaf(id, node.clone())),
                b: Box::new(b.with_leaf(id, node)),
            },
        }
    }
}

/// `groups` without the tab `id`: its siblings close up, and a group left with
/// fewer than [`MIN_GROUP_LEAVES`] dissolves.
fn groups_without(groups: Vec<Group>, id: &AgentId) -> Vec<Group> {
    let keep = |g: Group| {
        if !g.tree.leaves().contains(&id) {
            return Some(g);
        }
        let tree = g.tree.without(id)?;
        (tree.leaves().len() >= MIN_GROUP_LEAVES).then_some(Group { id: g.id, tree })
    };
    groups.into_iter().filter_map(keep).collect()
}

fn ratio_ok(ratio: f32) -> bool {
    ratio.is_finite() && (MIN_SPLIT_RATIO..=MAX_SPLIT_RATIO).contains(&ratio)
}

/// Every split's ratio is within range (NaN fails).
fn ratios_ok(node: &LayoutNode) -> bool {
    match node {
        LayoutNode::Leaf { .. } => true,
        LayoutNode::Split { ratio, a, b, .. } => ratio_ok(*ratio) && ratios_ok(a) && ratios_ok(b),
    }
}

/// Clamp every split's ratio into range; NaN becomes an even split.
fn clamp_ratios(node: &mut LayoutNode) {
    match node {
        LayoutNode::Leaf { .. } => {}
        LayoutNode::Split { ratio, a, b, .. } => {
            *ratio = if ratio.is_finite() {
                ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO)
            } else {
                0.5
            };
            clamp_ratios(a);
            clamp_ratios(b);
        }
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
    pub workspaces: Vec<Workspace>,
    /// Workspace on screen; may be stale (see [`Store::resolve_selection`]).
    pub selected_workspace_id: Option<WorkspaceId>,
    /// The tmux server the agents were last seen on (see [`crate::tmux::ServerId`]).
    pub tmux_server: Option<crate::tmux::ServerId>,
    /// When that server died lately (unix ms): repeated deaths stop the revival.
    pub tmux_deaths: Vec<u64>,
    /// Questions from chats on a linked Mac.
    pub linked_asks: Vec<LinkedAsk>,
    /// The Home workspace, set by [`Store::ensure_home`]; never persisted.
    home: Option<WorkspaceId>,
    /// The last save failed on a full disk: what is in memory is ahead of
    /// the file (see [`Store::save`]). Shared by clones.
    unsaved: Arc<AtomicBool>,
    /// Test hook: every save fails with this kind before it writes.
    fail_saves: Option<std::io::ErrorKind>,
}

#[derive(Serialize, Deserialize, Default)]
struct StoreFile {
    #[serde(default)]
    workspaces: Vec<Workspace>,
    #[serde(default)]
    selected_workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tmux_server: Option<crate::tmux::ServerId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tmux_deaths: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    linked_asks: Vec<LinkedAsk>,
}

/// Name of the built-in workspace at the home dir (see [`Store::ensure_home`]).
pub const HOME_WORKSPACE_NAME: &str = "Home";

/// Longest agent name accepted by [`Store::rename_agent`], in characters. The
/// UI shortens a name to the room it has, so this only stops runaway titles.
pub const MAX_AGENT_NAME: usize = 80;

/// Longest workspace name, in characters.
pub const MAX_WORKSPACE_NAME: usize = 40;

/// A Claude session title as a tab name: one line, at most [`MAX_AGENT_NAME`]
/// characters, cut at a word. `None` when nothing is left.
pub fn title_to_name(title: &str) -> Option<String> {
    let clean: String = title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.chars().count() <= MAX_AGENT_NAME {
        return Some(name).filter(|n| !n.is_empty());
    }
    let head: String = name.chars().take(MAX_AGENT_NAME - 1).collect();
    let cut = head.rfind(' ').map_or(head.as_str(), |i| &head[..i]);
    Some(format!("{cut}…"))
}

/// Trimmed name, or an error when empty, longer than [`MAX_AGENT_NAME`] or
/// containing control characters.
pub fn validate_agent_name(name: &str) -> anyhow::Result<String> {
    validate_name("agent", name, MAX_AGENT_NAME)
}

/// Same rule as [`validate_agent_name`], for workspace names (at most
/// [`MAX_WORKSPACE_NAME`]).
pub fn validate_workspace_name(name: &str) -> anyhow::Result<String> {
    validate_name("workspace", name, MAX_WORKSPACE_NAME)
}

fn validate_name(what: &str, name: &str, max: usize) -> anyhow::Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!("{what} name cannot be empty"));
    }
    if name.chars().count() > max {
        return Err(anyhow!("{what} name is longer than {max} characters"));
    }
    // Names end up in tab-separated CLI output, log lines and terminal
    // titles: no newlines, tabs, escapes or other control characters.
    if name.chars().any(char::is_control) {
        return Err(anyhow!("{what} name cannot contain control characters"));
    }
    Ok(name.to_string())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

impl Store {
    /// Missing file -> empty store. Corrupt JSON -> renamed to
    /// `<file>.corrupt-<ms>` and an empty store is returned.
    pub fn load(path: &Path) -> anyhow::Result<Store> {
        let empty = || Store {
            path: path.to_path_buf(),
            workspaces: vec![],
            selected_workspace_id: None,
            tmux_server: None,
            tmux_deaths: vec![],
            linked_asks: vec![],
            home: None,
            unsaved: Arc::default(),
            fail_saves: None,
        };
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        match serde_json::from_str::<StoreFile>(&text) {
            Ok(f) => {
                let mut s = Store {
                    path: path.to_path_buf(),
                    workspaces: f.workspaces,
                    selected_workspace_id: f.selected_workspace_id,
                    tmux_server: f.tmux_server,
                    tmux_deaths: f.tmux_deaths,
                    linked_asks: f.linked_asks,
                    home: None,
                    unsaved: Arc::default(),
                    fail_saves: None,
                };
                s.prune_groups();
                s.fill_default_names();
                s.restore_links();
                Ok(s)
            }
            Err(e) => {
                let mut name = path.as_os_str().to_owned();
                name.push(format!(".corrupt-{}", now_ms()));
                let dest = PathBuf::from(name);
                eprintln!(
                    "hmux: store {} is corrupt ({e}); moving to {} and starting empty",
                    path.display(),
                    dest.display()
                );
                if let Err(re) = std::fs::rename(path, &dest) {
                    eprintln!("hmux: could not move corrupt store aside: {re}");
                }
                Ok(empty())
            }
        }
    }

    /// The folder the store is in: hmux's data dir.
    pub fn dir(&self) -> &Path {
        self.path.parent().unwrap_or(Path::new("."))
    }

    /// Atomic: write `<file>.tmp` then rename over the target, in the data
    /// folder that `Paths::ensure` made (never made again here: a finished
    /// test's folder must not come back). A full disk is not an error: the
    /// change stays in memory, [`Store::unsaved`] says so, and the next save
    /// that works writes it. Any other failure is returned.
    pub fn save(&self) -> anyhow::Result<()> {
        let json = serde_json::to_string_pretty(&StoreFile {
            workspaces: self.workspaces.clone(),
            selected_workspace_id: self.selected_workspace_id.clone(),
            tmux_server: self.tmux_server.clone(),
            tmux_deaths: self.tmux_deaths.clone(),
            linked_asks: self.linked_asks.clone(),
        })?;
        let written = match self.fail_saves {
            Some(kind) => Err(anyhow::Error::from(std::io::Error::from(kind))
                .context(format!("writing {}", self.path.display()))),
            None => crate::atomic::write_in(&self.path, json),
        };
        match written {
            Ok(()) => {
                if self.unsaved.swap(false, Ordering::SeqCst) {
                    eprintln!("hmux: store saved again");
                }
                Ok(())
            }
            Err(e) if crate::disk::is_full(&e) => {
                if !self.unsaved.swap(true, Ordering::SeqCst) {
                    eprintln!("hmux: store not saved, the disk is full; kept in memory: {e:#}");
                }
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// A change is only in memory: the last save met a full disk.
    pub fn unsaved(&self) -> bool {
        self.unsaved.load(Ordering::SeqCst)
    }

    /// Test hook: make every save fail with `kind` (`None`: save again).
    #[doc(hidden)]
    pub fn fail_saves(&mut self, kind: Option<std::io::ErrorKind>) {
        self.fail_saves = kind;
    }

    /// Add a workspace for the directory `path`, stored canonical. If any
    /// workspace already has the same canonical path, returns its id and
    /// `false` instead of adding a duplicate; otherwise the new id and `true`.
    pub fn add_workspace(
        &mut self,
        name: &str,
        path: &Path,
    ) -> anyhow::Result<(WorkspaceId, bool)> {
        if !path.is_dir() {
            return Err(anyhow!("{} is not an existing directory", path.display()));
        }
        let canon = std::fs::canonicalize(path)
            .with_context(|| format!("canonicalizing {}", path.display()))?;
        if let Some(i) = self.position_by_path(&canon) {
            return Ok((self.workspaces[i].id.clone(), false));
        }
        let mut id = WorkspaceId::new();
        while self.workspace(&id).is_some() {
            id = WorkspaceId::new();
        }
        self.workspaces.push(Workspace {
            id: id.clone(),
            name: name.to_string(),
            path: canon,
            agents: vec![],
            last_agent_id: None,
            groups: vec![],
            trusted: false,
            favorite: false,
            sims: vec![],
            sim_choice: SimChoice::default(),
            link: None,
            unlinked: vec![],
        });
        Ok((id, true))
    }

    /// Set or drop the workspace's link to a remote. A pair (remote and
    /// remote workspace) the link leaves is remembered in
    /// [`Workspace::unlinked`]; linking a remembered pair again forgets it.
    pub fn set_link(
        &mut self,
        id: &WorkspaceId,
        link: Option<WorkspaceLink>,
    ) -> anyhow::Result<()> {
        let w = self
            .workspaces
            .iter_mut()
            .find(|w| &w.id == id)
            .ok_or_else(|| anyhow!("unknown workspace {}", id.0))?;
        let same = |a: &WorkspaceLink, b: &WorkspaceLink| {
            a.remote_id == b.remote_id && a.remote_workspace_id == b.remote_workspace_id
        };
        if let Some(old) = &w.link {
            let kept = link.as_ref().is_some_and(|new| same(old, new));
            let known = w.unlinked.iter().any(|p| {
                p.remote_id == old.remote_id && p.remote_workspace_id == old.remote_workspace_id
            });
            if !kept && !known {
                w.unlinked.push(UnlinkedPair {
                    remote_id: old.remote_id.clone(),
                    remote_name: old.remote_name.clone(),
                    remote_workspace_id: old.remote_workspace_id.clone(),
                });
            }
        }
        if let Some(new) = &link {
            w.unlinked.retain(|p| {
                !(p.remote_id == new.remote_id && p.remote_workspace_id == new.remote_workspace_id)
            });
        }
        w.link = link;
        Ok(())
    }

    /// Forget an unlinked pair once its moves are finished. Forgetting a
    /// pair that is not remembered is fine.
    pub fn forget_unlinked(
        &mut self,
        id: &WorkspaceId,
        remote_id: &str,
        remote_workspace_id: &str,
    ) -> anyhow::Result<()> {
        let w = self
            .workspaces
            .iter_mut()
            .find(|w| &w.id == id)
            .ok_or_else(|| anyhow!("unknown workspace {}", id.0))?;
        w.unlinked.retain(|p| {
            !(p.remote_id == remote_id && p.remote_workspace_id == remote_workspace_id)
        });
        Ok(())
    }

    /// Record that the owner trusts this project's folder.
    pub fn trust_workspace(&mut self, id: &WorkspaceId) -> anyhow::Result<()> {
        let w = self
            .workspaces
            .iter_mut()
            .find(|w| &w.id == id)
            .ok_or_else(|| anyhow!("unknown workspace {id}"))?;
        w.trusted = true;
        Ok(())
    }

    /// Add the workspace to the favorites, or take it out.
    pub fn set_favorite(&mut self, id: &WorkspaceId, favorite: bool) -> anyhow::Result<()> {
        self.workspace_mut(id)
            .ok_or_else(|| anyhow!("unknown workspace {id}"))?
            .favorite = favorite;
        Ok(())
    }

    /// Index of the workspace at canonical path `canon`. Stored paths may
    /// predate canonical storage, so each is compared in canonical form too.
    fn position_by_path(&self, canon: &Path) -> Option<usize> {
        self.workspaces.iter().position(|w| {
            w.path == canon || std::fs::canonicalize(&w.path).is_ok_and(|p| p == canon)
        })
    }

    /// Make sure the built-in Home workspace exists at `home`: adopt the
    /// workspace already at that folder (keeping its id and agents) or add
    /// one, name it [`HOME_WORKSPACE_NAME`], store its path canonical and
    /// move it first. Remembers it for [`Store::is_home`]. True when the
    /// store changed.
    pub fn ensure_home(&mut self, home: &Path) -> anyhow::Result<bool> {
        let canon = std::fs::canonicalize(home)
            .with_context(|| format!("canonicalizing home dir {}", home.display()))?;
        let mut changed = false;
        let i = match self.position_by_path(&canon) {
            Some(i) => i,
            None => {
                self.add_workspace(HOME_WORKSPACE_NAME, &canon)?;
                changed = true;
                self.workspaces.len() - 1
            }
        };
        if i != 0 {
            let w = self.workspaces.remove(i);
            self.workspaces.insert(0, w);
            changed = true;
        }
        let w = &mut self.workspaces[0];
        if w.name != HOME_WORKSPACE_NAME {
            w.name = HOME_WORKSPACE_NAME.to_string();
            changed = true;
        }
        if w.path != canon {
            w.path = canon;
            changed = true;
        }
        if !w.trusted {
            w.trusted = true;
            changed = true;
        }
        self.home = Some(w.id.clone());
        Ok(changed)
    }

    /// True for the Home workspace (only once [`Store::ensure_home`] ran).
    /// By id, so a legacy duplicate entry for the same folder stays an
    /// ordinary (removable) project, and no filesystem call is made.
    pub fn is_home(&self, w: &Workspace) -> bool {
        self.home.as_ref() == Some(&w.id)
    }

    pub fn home_id(&self) -> Option<WorkspaceId> {
        self.home.clone()
    }

    /// Remove a workspace from the store (never touches files on disk). When
    /// it was selected, the selection moves to the workspace now at the same
    /// index, else the previous one, else `None`.
    pub fn remove_workspace(&mut self, id: &WorkspaceId) -> Option<Workspace> {
        let i = self.workspaces.iter().position(|w| &w.id == id)?;
        let removed = self.workspaces.remove(i);
        if self.selected_workspace_id.as_ref() == Some(id) {
            let next = self
                .workspaces
                .get(i)
                .or_else(|| i.checked_sub(1).and_then(|p| self.workspaces.get(p)));
            self.selected_workspace_id = next.map(|w| w.id.clone());
        }
        Some(removed)
    }

    /// Rename a workspace with the agent-name rule (trimmed, 1-40 chars).
    pub fn rename_workspace(&mut self, id: &WorkspaceId, name: &str) -> anyhow::Result<()> {
        if self.home_id().as_ref() == Some(id) {
            return Err(anyhow!("the Home workspace can't be renamed"));
        }
        let name = validate_workspace_name(name)?;
        let w = self
            .workspace_mut(id)
            .ok_or_else(|| anyhow!("unknown workspace {id}"))?;
        w.name = name;
        Ok(())
    }

    /// Reorder to `ids`, which must be exactly a permutation of the current
    /// ids. Home is kept first whatever its position in `ids`.
    pub fn reorder_workspaces(&mut self, ids: &[WorkspaceId]) -> anyhow::Result<()> {
        let mut seen = std::collections::HashSet::new();
        let ok = ids.len() == self.workspaces.len()
            && ids
                .iter()
                .all(|id| seen.insert(id) && self.workspace(id).is_some());
        if !ok {
            return Err(anyhow!(
                "reorder ids must be a permutation of the workspace ids"
            ));
        }
        let mut old = std::mem::take(&mut self.workspaces);
        for id in ids {
            let i = old.iter().position(|w| &w.id == id).expect("checked above");
            self.workspaces.push(old.swap_remove(i));
        }
        // Home always stays first.
        if let Some(i) = self
            .workspaces
            .iter()
            .position(|w| self.is_home(w))
            .filter(|&i| i != 0)
        {
            let w = self.workspaces.remove(i);
            self.workspaces.insert(0, w);
        }
        Ok(())
    }

    pub fn select_workspace(&mut self, id: &WorkspaceId) -> anyhow::Result<()> {
        if self.workspace(id).is_none() {
            return Err(anyhow!("unknown workspace {id}"));
        }
        self.selected_workspace_id = Some(id.clone());
        Ok(())
    }

    /// Record the last-shown agent of `ws` (no-op for an unknown workspace).
    pub fn set_last_agent(&mut self, ws: &WorkspaceId, agent: Option<&AgentId>) {
        if let Some(w) = self.workspace_mut(ws) {
            w.last_agent_id = agent.cloned();
        }
    }

    /// The workspace and agent to show: the selected workspace if it exists,
    /// else the first; its `last_agent_id` if that agent is still in it, else
    /// its first agent. Never returns a stale id.
    pub fn resolve_selection(&self) -> (Option<WorkspaceId>, Option<AgentId>) {
        let ws = self
            .selected_workspace_id
            .as_ref()
            .and_then(|id| self.workspace(id))
            .or_else(|| self.workspaces.first());
        let Some(ws) = ws else {
            return (None, None);
        };
        let agent = ws
            .last_agent_id
            .as_ref()
            .and_then(|id| ws.agents.iter().find(|a| &a.id == id))
            .or_else(|| ws.agents.first())
            .map(|a| a.id.clone());
        (Some(ws.id.clone()), agent)
    }

    pub fn add_agent(
        &mut self,
        ws: &WorkspaceId,
        name: Option<&str>,
        kind: AgentKind,
    ) -> anyhow::Result<AgentId> {
        let mut id = AgentId::new();
        while self.agent(&id).is_some() {
            id = AgentId::new();
        }
        let w = self
            .workspaces
            .iter_mut()
            .find(|w| &w.id == ws)
            .ok_or_else(|| anyhow!("unknown workspace {ws}"))?;
        let named = name.is_some();
        let name = match name {
            Some(n) => n.to_string(),
            None => {
                let n = (1..)
                    .find(|n| {
                        let cand = format!("agent {n}");
                        !w.agents.iter().any(|a| a.name == cand)
                    })
                    .unwrap();
                format!("agent {n}")
            }
        };
        w.agents.push(Agent {
            id: id.clone(),
            workspace_id: ws.clone(),
            default_name: (kind == AgentKind::Claude && !named).then(|| name.clone()),
            name,
            kind,
            session: session_name(ws, &id),
            claude_session_id: None,
            status: Status::Idle,
            status_changed_ms: now_ms(),
            claude_active: false,
            model: None,
            model_id: None,
            model_choice: None,
            created_by: None,
            effort: None,
            effort_live: false,
            context_pct: None,
            lead_pane: None,
            acp: None,
            run: None,
            link: None,
            server: None,
        });
        Ok(id)
    }

    /// Add an ACP agent (`agent`: `"claude"`, `"codex"`, `"grok"` or `"local"`)
    /// named `name`, or "Claude" / "Codex" / "Grok Build" / "Local" by default. It has no tmux session.
    pub fn add_acp_agent(
        &mut self,
        ws: &WorkspaceId,
        name: Option<&str>,
        agent: &str,
    ) -> anyhow::Result<AgentId> {
        let default_name = match agent {
            "codex" => "Codex",
            "grok" => "Grok Build",
            "local" => "Local",
            _ => "Claude",
        };
        let id = self.add_agent(ws, Some(name.unwrap_or(default_name)), AgentKind::Acp)?;
        let a = self.agent_mut(&id).expect("just added");
        a.session = String::new();
        if name.is_none() && agent == "claude" {
            a.default_name = Some(default_name.to_string());
        }
        a.acp = Some(AcpAgentInfo {
            agent: agent.to_string(),
            ..Default::default()
        });
        Ok(id)
    }

    /// Add a subagent of the Claude tab `parent`: an ACP agent in the same
    /// workspace, named `name` (a repeat among the parent's subagents gets
    /// " 2", " 3", ...).
    pub fn add_acp_subagent(
        &mut self,
        ws: &WorkspaceId,
        parent: &AgentId,
        name: &str,
    ) -> anyhow::Result<AgentId> {
        let taken: Vec<String> = self
            .subagents_of(parent)
            .iter()
            .map(|a| a.name.clone())
            .collect();
        let unique = std::iter::once(name.to_string())
            .chain((2..).map(|n| format!("{name} {n}")))
            .find(|c| !taken.contains(c))
            .expect("infinite iterator");
        let id = self.add_acp_agent(ws, Some(&unique), "claude")?;
        if let Some(info) = self.agent_mut(&id).and_then(|a| a.acp.as_mut()) {
            info.parent_id = Some(parent.0.clone());
        }
        Ok(id)
    }

    /// The subagents of the Claude tab `parent`, oldest first.
    pub fn subagents_of(&self, parent: &AgentId) -> Vec<&Agent> {
        self.workspaces
            .iter()
            .flat_map(|w| w.agents.iter())
            .filter(|a| {
                a.acp.as_ref().and_then(|i| i.parent_id.as_deref()) == Some(parent.0.as_str())
            })
            .collect()
    }

    /// Record the ACP session id of an ACP agent; true when it changed.
    /// False for unknown and non-ACP agents.
    pub fn set_acp_session_id(&mut self, id: &AgentId, session_id: Option<&str>) -> bool {
        let Some(info) = self.agent_mut(id).and_then(|a| a.acp.as_mut()) else {
            return false;
        };
        if info.session_id.as_deref() == session_id {
            return false;
        }
        info.session_id = session_id.map(str::to_string);
        true
    }

    /// Agents of workspace `ws` matching `key`: the one whose id equals it,
    /// else every one whose name equals it (names may repeat).
    pub fn find_in_workspace(&self, ws: &WorkspaceId, key: &str) -> Vec<&Agent> {
        let Some(w) = self.workspaces.iter().find(|w| &w.id == ws) else {
            return vec![];
        };
        if let Some(a) = w.agents.iter().find(|a| a.id.0 == key) {
            return vec![a];
        }
        w.agents.iter().filter(|a| a.name == key).collect()
    }

    pub fn agent(&self, id: &AgentId) -> Option<&Agent> {
        self.workspaces
            .iter()
            .flat_map(|w| w.agents.iter())
            .find(|a| &a.id == id)
    }

    /// The characters of a lead's teammates, also those that left (they may be back).
    pub fn team_looks(&self, lead: &str) -> Vec<String> {
        self.workspaces
            .iter()
            .flat_map(|w| &w.agents)
            .filter_map(|a| a.acp.as_ref())
            .filter(|i| i.parent_id.as_deref() == Some(lead))
            .filter_map(|i| i.look.clone())
            .collect()
    }

    pub fn agent_mut(&mut self, id: &AgentId) -> Option<&mut Agent> {
        self.workspaces
            .iter_mut()
            .flat_map(|w| w.agents.iter_mut())
            .find(|a| &a.id == id)
    }

    pub fn workspace(&self, id: &WorkspaceId) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| &w.id == id)
    }

    pub fn workspace_mut(&mut self, id: &WorkspaceId) -> Option<&mut Workspace> {
        self.workspaces.iter_mut().find(|w| &w.id == id)
    }

    /// Rename an agent: trimmed, non-empty, at most [`MAX_AGENT_NAME`]
    /// characters. Returns the stored name.
    pub fn rename_agent(&mut self, id: &AgentId, name: &str) -> anyhow::Result<String> {
        let name = validate_agent_name(name)?;
        let a = self
            .agent_mut(id)
            .ok_or_else(|| anyhow!("unknown agent {id}"))?;
        a.name = name.clone();
        a.default_name = None;
        Ok(name)
    }

    /// Name an agent after its Claude session's title, unless its name is the
    /// owner's (see [`Agent::default_name`]). Returns the name if it changed.
    pub fn auto_name_agent(&mut self, id: &AgentId, title: &str) -> Option<String> {
        let name = title_to_name(title)?;
        let a = self.agent_mut(id).filter(|a| a.default_name.is_some())?;
        if a.name == name {
            return None;
        }
        a.name = name.clone();
        Some(name)
    }

    /// Give an auto-named agent its default name back. Returns it if the name
    /// changed.
    pub fn reset_auto_name(&mut self, id: &AgentId) -> Option<String> {
        let a = self.agent_mut(id)?;
        let name = a.default_name.clone().filter(|n| *n != a.name)?;
        a.name = name.clone();
        Some(name)
    }

    /// Stores saved before [`Agent::default_name`]: a tab still on a name hmux
    /// gave it may be auto-named.
    fn fill_default_names(&mut self) {
        for a in self.workspaces.iter_mut().flat_map(|w| &mut w.agents) {
            let default = match (a.kind, &a.acp) {
                (AgentKind::Claude, _) => a
                    .name
                    .strip_prefix("agent ")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())),
                (AgentKind::Acp, Some(i)) => {
                    i.agent == "claude"
                        && a.name == "Claude"
                        && i.parent_id.is_none()
                        && i.review_of.is_none()
                        && i.plan_of.is_none()
                }
                _ => false,
            };
            if default && a.default_name.is_none() {
                a.default_name = Some(a.name.clone());
            }
        }
    }

    /// Record the agent's current model. Empty strings count as unknown and
    /// leave that field alone. Returns whether anything changed (`false` for
    /// an unknown agent too).
    pub fn set_agent_model(
        &mut self,
        id: &AgentId,
        model_id: Option<&str>,
        display: Option<&str>,
    ) -> bool {
        let Some(a) = self.agent_mut(id) else {
            return false;
        };
        let mut changed = false;
        for (slot, new) in [(&mut a.model_id, model_id), (&mut a.model, display)] {
            if let Some(v) = new.map(str::trim).filter(|v| !v.is_empty()) {
                if slot.as_deref() != Some(v) {
                    *slot = Some(v.to_string());
                    changed = true;
                }
            }
        }
        changed
    }

    /// Record the effort level the agent's Claude Code reports, and mark it
    /// live. True when the level is valid and the stored level or the live
    /// flag changed.
    pub fn set_agent_effort(&mut self, id: &AgentId, level: &str) -> bool {
        if !crate::models::valid_effort(level) {
            return false;
        }
        let Some(a) = self.agent_mut(id) else {
            return false;
        };
        let changed = a.effort.as_deref() != Some(level) || !a.effort_live;
        a.effort = Some(level.to_string());
        a.effort_live = true;
        changed
    }

    /// Record the agent's context-window usage (whole percent; `None` = not
    /// reported). True when the stored value changed.
    pub fn set_agent_context(&mut self, id: &AgentId, pct: Option<f64>) -> bool {
        let Some(a) = self.agent_mut(id) else {
            return false;
        };
        let pct = pct.map(|p| p.round().clamp(0.0, 100.0) as u8);
        let changed = a.context_pct != pct;
        a.context_pct = pct;
        changed
    }

    /// The agent's latest statusline line had a model but no effort (a model
    /// without effort): keep the last level for restarts, stop showing it.
    /// True when it was live.
    pub fn clear_agent_effort_live(&mut self, id: &AgentId) -> bool {
        match self.agent_mut(id) {
            Some(a) if a.effort_live => {
                a.effort_live = false;
                true
            }
            _ => false,
        }
    }

    /// Record the user's model choice: `None`, blank or `"default"` mean
    /// Claude Code's default; anything else must be a
    /// [`crate::models::valid_model`]. Returns whether it changed.
    pub fn set_model_choice(&mut self, id: &AgentId, choice: Option<&str>) -> anyhow::Result<bool> {
        let choice = choice
            .map(str::trim)
            .filter(|c| !c.is_empty() && *c != "default");
        if let Some(c) = choice {
            if !crate::models::valid_model(c) {
                return Err(anyhow!("invalid model {c:?}"));
            }
        }
        let a = self
            .agent_mut(id)
            .ok_or_else(|| anyhow!("unknown agent {id}"))?;
        if a.model_choice.as_deref() == choice {
            return Ok(false);
        }
        a.model_choice = choice.map(str::to_string);
        Ok(true)
    }

    pub fn remove_agent(&mut self, id: &AgentId) -> Option<Agent> {
        let subs: Vec<AgentId> = self.subagents_of(id).iter().map(|a| a.id.clone()).collect();
        for sub in subs {
            self.remove_agent(&sub);
        }
        for w in &mut self.workspaces {
            if let Some(i) = w.agents.iter().position(|a| &a.id == id) {
                if w.last_agent_id.as_ref() == Some(id) {
                    w.last_agent_id = None;
                }
                let removed = w.agents.remove(i);
                for a in &mut w.agents {
                    if a.link.as_ref().is_some_and(|l| &l.agent_id == id) {
                        (a.link, a.created_by) = (None, None);
                    }
                }
                w.groups = groups_without(std::mem::take(&mut w.groups), id);
                return Some(removed);
            }
        }
        None
    }

    /// Give agent `to` terminal `term`, in Drive. It is no longer its opener's.
    /// Linking it again to the agent it is linked to changes nothing.
    pub fn link_terminal(&mut self, term: &AgentId, to: &AgentId) -> anyhow::Result<()> {
        let t = self
            .agent(term)
            .filter(|t| t.is_plain_terminal())
            .ok_or_else(|| anyhow!("only a plain terminal can be linked"))?;
        let agent = self
            .agent(to)
            .filter(|a| !a.is_plain_terminal())
            .filter(|a| a.acp.as_ref().is_none_or(|i| i.parent_id.is_none()))
            .ok_or_else(|| anyhow!("no such agent"))?;
        if agent.workspace_id != t.workspace_id {
            return Err(anyhow!("that agent is in another workspace"));
        }
        if t.link.as_ref().is_some_and(|l| &l.agent_id == to) {
            return Ok(());
        }
        if let Some(t) = self.agent_mut(term) {
            t.link = Some(TermLink::new(to.clone(), false));
            t.created_by = None;
        }
        Ok(())
    }

    /// Take `term` from its agent, also from the one that opened it. True when
    /// it was linked.
    pub fn unlink_terminal(&mut self, term: &AgentId) -> bool {
        let Some(t) = self.agent_mut(term).filter(|t| t.link.is_some()) else {
            return false;
        };
        (t.link, t.created_by) = (None, None);
        true
    }

    /// Move terminal `term` to the right of `beside`, sharing its place evenly.
    /// False when there is no such terminal or no room; nothing changes then.
    pub fn move_terminal_beside(
        &mut self,
        ws: &WorkspaceId,
        term: &AgentId,
        beside: &AgentId,
    ) -> bool {
        self.workspace_mut(ws).is_some_and(|w| {
            w.agents
                .iter()
                .any(|a| &a.id == term && a.kind == AgentKind::Shell)
                && w.put_beside(term, beside, 0.5)
        })
    }

    /// Links as they are after a restart: the owner's are back in Guide, since
    /// nobody knows who was in control. A terminal from before links were
    /// stored is its opener's, when only one agent has the recorded name.
    fn restore_links(&mut self) {
        for w in &mut self.workspaces {
            let names: Vec<(AgentId, String)> = w
                .agents
                .iter()
                .map(|a| (a.id.clone(), a.name.clone()))
                .collect();
            for t in &mut w.agents {
                if let Some(l) = &mut t.link {
                    if names.iter().any(|(id, _)| id == &l.agent_id) {
                        l.guide |= !l.opened;
                    } else {
                        t.link = None;
                    }
                } else if let (Some(by), AgentKind::Shell) = (&t.created_by, t.kind) {
                    let mut openers = names.iter().filter(|(id, n)| n == by && id != &t.id);
                    if let (Some((id, _)), None) = (openers.next(), openers.next()) {
                        t.link = Some(TermLink::new(id.clone(), true));
                    }
                }
            }
        }
    }

    /// The tab of simulator `udid` in `ws`. A new one opens in a split at the
    /// right of `beside`, or alone when that isn't there or its split is full.
    pub fn open_sim(
        &mut self,
        ws: &WorkspaceId,
        udid: &str,
        name: &str,
        beside: Option<&AgentId>,
    ) -> anyhow::Result<SimTab> {
        let w = self
            .workspace_mut(ws)
            .ok_or_else(|| anyhow!("unknown workspace {ws}"))?;
        w.sim_choice.last_used = Some(udid.into());
        if let Some(t) = w.sims.iter_mut().find(|t| t.udid == udid) {
            t.name = name.into();
            return Ok(t.clone());
        }
        let tab = SimTab {
            id: AgentId(format!("sim-{}", AgentId::new())),
            udid: udid.into(),
            name: name.into(),
        };
        w.sims.push(tab.clone());
        if let Some(beside) = beside {
            w.put_beside(&tab.id, beside, SIM_RATIO);
        }
        Ok(tab)
    }

    /// Move simulator tab `tab` to the right of `beside`, out of the split it
    /// is in. True when they share a split after it; when there is no such tab
    /// or no room, nothing changes.
    pub fn move_sim_beside(&mut self, ws: &WorkspaceId, tab: &AgentId, beside: &AgentId) -> bool {
        self.workspace_mut(ws).is_some_and(|w| {
            w.sims.iter().any(|t| &t.id == tab) && w.put_beside(tab, beside, SIM_RATIO)
        })
    }

    /// Show another device in simulator tab `tab`.
    pub fn set_sim_tab(&mut self, tab: &AgentId, udid: &str, name: &str) -> anyhow::Result<()> {
        let w = self
            .workspaces
            .iter_mut()
            .find(|w| w.sims.iter().any(|t| &t.id == tab))
            .ok_or_else(|| anyhow!("unknown simulator tab {tab}"))?;
        if w.sims.iter().any(|t| t.udid == udid && &t.id != tab) {
            return Err(anyhow!("{name} has a tab of its own here"));
        }
        if let Some(t) = w.sims.iter_mut().find(|t| &t.id == tab) {
            t.udid = udid.into();
            t.name = name.into();
        }
        w.sim_choice.last_used = Some(udid.into());
        Ok(())
    }

    /// True when there was such a tab. The device is left as it is.
    pub fn close_sim(&mut self, tab: &AgentId) -> bool {
        for w in &mut self.workspaces {
            if let Some(i) = w.sims.iter().position(|t| &t.id == tab) {
                w.sims.remove(i);
                w.groups = groups_without(std::mem::take(&mut w.groups), tab);
                return true;
            }
        }
        false
    }

    pub fn set_sim_choice(&mut self, ws: &WorkspaceId, c: SimChoice) -> anyhow::Result<()> {
        let w = self
            .workspace_mut(ws)
            .ok_or_else(|| anyhow!("unknown workspace {ws}"))?;
        let ticked = |u: &String| c.allowed.iter().any(|r| &r.udid == u);
        if !c.allowed.is_empty() && c.first.as_ref().is_some_and(|u| !ticked(u)) {
            return Err(anyhow!("the simulator that opens first is not ticked"));
        }
        w.sim_choice = c;
        Ok(())
    }

    /// The simulator that opens first in `ws`, of the `installed` ones.
    pub fn first_sim(&self, ws: &WorkspaceId, installed: &[String]) -> Option<String> {
        let c = &self.workspace(ws)?.sim_choice;
        let ticked = |u: &String| c.allowed.iter().any(|r| &r.udid == u);
        let may = |u: &&String| installed.contains(u) && (c.allowed.is_empty() || ticked(u));
        let wanted = [&c.first, &c.last_used].into_iter().flatten();
        let in_order = c.allowed.iter().map(|r| &r.udid);
        wanted.chain(in_order).chain(installed).find(may).cloned()
    }

    /// Replace workspace `ws`'s split groups after validating them: 2-4 leaves
    /// each, every leaf a simulator or top-level agent of `ws` (not a subagent), no tab in
    /// two places, split ratios within [`MIN_SPLIT_RATIO`]..=[`MAX_SPLIT_RATIO`],
    /// unique group ids. On error nothing changes.
    pub fn set_groups(&mut self, ws: &WorkspaceId, groups: Vec<Group>) -> anyhow::Result<()> {
        let w = self
            .workspaces
            .iter()
            .find(|w| &w.id == ws)
            .ok_or_else(|| anyhow!("unknown workspace {ws}"))?;
        let mut group_ids = std::collections::HashSet::new();
        let mut placed = std::collections::HashSet::new();
        for g in &groups {
            if !group_ids.insert(g.id.as_str()) {
                return Err(anyhow!("duplicate group id {}", g.id));
            }
            if !ratios_ok(&g.tree) {
                return Err(anyhow!(
                    "group {}: split ratio must be within {MIN_SPLIT_RATIO}..={MAX_SPLIT_RATIO}",
                    g.id
                ));
            }
            let leaves = g.tree.leaves();
            if !(MIN_GROUP_LEAVES..=MAX_GROUP_LEAVES).contains(&leaves.len()) {
                return Err(anyhow!(
                    "group {} has {} agents; needs {MIN_GROUP_LEAVES}-{MAX_GROUP_LEAVES}",
                    g.id,
                    leaves.len()
                ));
            }
            for id in leaves {
                let top_level =
                    w.agents.iter().find(|a| &a.id == id).is_some_and(|a| {
                        a.acp.as_ref().and_then(|i| i.parent_id.as_ref()).is_none()
                    });
                if !top_level && !w.sims.iter().any(|t| &t.id == id) {
                    return Err(anyhow!(
                        "group {}: agent {id} is not a top-level tab of {ws}",
                        g.id
                    ));
                }
                if !placed.insert(id) {
                    return Err(anyhow!("agent {id} is in more than one group slot"));
                }
            }
        }
        if let Some(w) = self.workspaces.iter_mut().find(|w| &w.id == ws) {
            w.groups = groups;
        }
        Ok(())
    }

    /// Drop what a loaded store can't honour, so nothing downstream sees an
    /// invalid group: leaves naming missing agents, subagents, or an agent an
    /// earlier group already holds are removed (siblings collapse); a group
    /// left with fewer than [`MIN_GROUP_LEAVES`] or more than
    /// [`MAX_GROUP_LEAVES`] leaves, or a repeated group id, is dropped; ratios
    /// are clamped into range.
    pub fn prune_groups(&mut self) {
        use std::collections::HashSet;
        for w in &mut self.workspaces {
            let top_level: HashSet<&AgentId> = w
                .agents
                .iter()
                .filter(|a| a.acp.as_ref().and_then(|i| i.parent_id.as_ref()).is_none())
                .map(|a| &a.id)
                .chain(w.sims.iter().map(|t| &t.id))
                .collect();
            let mut group_ids: HashSet<String> = HashSet::new();
            let mut placed: HashSet<AgentId> = HashSet::new();
            let mut kept = Vec::new();
            for g in std::mem::take(&mut w.groups) {
                if group_ids.contains(&g.id) {
                    continue;
                }
                let leaves: Vec<AgentId> = g.tree.leaves().into_iter().cloned().collect();
                // An agent twice in one group is ambiguous: drop the group.
                let mut seen: HashSet<&AgentId> = HashSet::new();
                if !leaves.iter().all(|id| seen.insert(id)) {
                    continue;
                }
                let mut tree = Some(g.tree);
                for id in &leaves {
                    if !(top_level.contains(id) && !placed.contains(id)) {
                        tree = tree.and_then(|t| t.without(id));
                    }
                }
                let Some(mut tree) = tree else { continue };
                if !(MIN_GROUP_LEAVES..=MAX_GROUP_LEAVES).contains(&tree.leaves().len()) {
                    continue;
                }
                clamp_ratios(&mut tree);
                placed.extend(tree.leaves().into_iter().cloned());
                group_ids.insert(g.id.clone());
                kept.push(Group { id: g.id, tree });
            }
            w.groups = kept;
        }
    }

    /// Marks agents whose session is not live as Stopped (and Stopped ones whose
    /// session is live Idle); returns orphan
    /// hmux sessions (`hmx-`, or Mavvy's `mvy-` / Agmen's `agm-`; see
    /// [`crate::ids::is_session_name`]).
    pub fn reconcile(&mut self, live_sessions: &[String]) -> Vec<String> {
        let now = now_ms();
        for a in self.workspaces.iter_mut().flat_map(|w| w.agents.iter_mut()) {
            // Claude (ACP) tabs have no tmux session to be live.
            if a.has_tmux() && !live_sessions.contains(&a.session) && a.status != Status::Stopped {
                a.status = Status::Stopped;
                a.status_changed_ms = now;
            } else if a.has_tmux()
                && live_sessions.contains(&a.session)
                && a.status == Status::Stopped
            {
                // Wrongly stopped (a check that raced its creation): the session is alive.
                a.status = Status::Idle;
                a.status_changed_ms = now;
            }
            if a.status == Status::Stopped {
                a.claude_active = false;
            }
        }
        live_sessions
            .iter()
            .filter(|s| crate::ids::is_session_name(s))
            .filter(|s| {
                !self
                    .workspaces
                    .iter()
                    .flat_map(|w| w.agents.iter())
                    .any(|a| &a.session == *s)
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store_in(dir: &tempfile::TempDir) -> Store {
        Store::load(&dir.path().join("store.json")).unwrap()
    }

    fn one_workspace(s: &mut Store, dir: &tempfile::TempDir) {
        s.add_workspace("w", dir.path()).unwrap();
    }

    fn saved_names(dir: &tempfile::TempDir) -> usize {
        let text = std::fs::read_to_string(dir.path().join("store.json")).unwrap_or_default();
        text.matches("\"name\"").count()
    }

    #[test]
    fn a_full_disk_save_is_ok_and_unsaved() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = store_in(&dir);
        s.fail_saves(Some(std::io::ErrorKind::StorageFull));
        one_workspace(&mut s, &dir);
        assert!(s.save().is_ok());
        assert!(s.unsaved());
        assert_eq!(s.workspaces.len(), 1, "the change stays in memory");
        assert_eq!(saved_names(&dir), 0);
        assert!(s.clone().unsaved(), "clones share the flag");
    }

    #[test]
    fn the_next_good_save_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = store_in(&dir);
        s.fail_saves(Some(std::io::ErrorKind::StorageFull));
        one_workspace(&mut s, &dir);
        s.save().unwrap();
        assert!(s.unsaved());
        s.fail_saves(None);
        s.save().unwrap();
        assert!(!s.unsaved());
        let back = store_in(&dir);
        assert_eq!(back.workspaces.len(), 1);
    }

    #[test]
    fn other_save_errors_are_returned() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = store_in(&dir);
        s.fail_saves(Some(std::io::ErrorKind::PermissionDenied));
        assert!(s.save().is_err());
        assert!(!s.unsaved());
    }

    #[test]
    fn saving_does_not_bring_a_deleted_folder_back() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir(&data).unwrap();
        let s = Store::load(&data.join("store.json")).unwrap();
        std::fs::remove_dir_all(&data).unwrap();
        assert!(s.save().is_err());
        assert!(!data.exists());
    }

    #[test]
    fn tmux_server_round_trips_and_old_stores_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.json");
        std::fs::write(&path, r#"{"workspaces":[]}"#).unwrap();
        let mut s = Store::load(&path).unwrap();
        assert_eq!((&s.tmux_server, s.tmux_deaths.len()), (&None, 0));
        s.tmux_server = Some(crate::tmux::ServerId {
            socket: "hmux".into(),
            pid: 7,
            start_time: 9,
        });
        s.tmux_deaths = vec![1, 2];
        s.save().unwrap();
        let r = Store::load(&path).unwrap();
        assert_eq!(r.tmux_server, s.tmux_server);
        assert_eq!(r.tmux_deaths, [1, 2]);
    }

    #[test]
    fn agent_run_round_trips_and_old_stores_load() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = store_in(&dir);
        let ws = st.add_workspace("p", dir.path()).unwrap().0;
        let id = st.add_agent(&ws, Some("api"), AgentKind::Shell).unwrap();
        let run = CommandRun {
            name: "api".into(),
            line: "npm run dev".into(),
            cwd: dir.path().join("web"),
            env: vec![("PORT".into(), "3000".into())],
            started_ms: 5,
            ended: Some(RunEnd {
                code: 1,
                took_ms: 3000,
            }),
        };
        st.agent_mut(&id).unwrap().run = Some(run.clone());
        let json = serde_json::to_string(st.agent(&id).unwrap()).unwrap();
        let back: Agent = serde_json::from_str(&json).unwrap();
        assert_eq!(back.run, Some(run));

        // A run saved before its start and end were kept.
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let r = v["run"].as_object_mut().unwrap();
        r.remove("started_ms").unwrap();
        r.remove("ended").unwrap();
        let old: Agent = serde_json::from_value(v).unwrap();
        assert_eq!(old.run.unwrap().ended, None);

        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        v.as_object_mut().unwrap().remove("run");
        let old: Agent = serde_json::from_value(v).unwrap();
        assert_eq!(old.run, None);
    }

    #[test]
    fn load_missing_is_empty() {
        let d = tempfile::tempdir().unwrap();
        assert!(store_in(&d).workspaces.is_empty());
    }

    #[test]
    fn ticket_of_round_trips_and_is_skipped_when_none() {
        let none = serde_json::to_value(AcpAgentInfo::default()).unwrap();
        assert!(none.get("ticket_of").is_none());
        let info = AcpAgentInfo {
            ticket_of: Some("T-9.1".into()),
            ..Default::default()
        };
        let back: AcpAgentInfo =
            serde_json::from_value(serde_json::to_value(&info).unwrap()).unwrap();
        assert_eq!(back.ticket_of.as_deref(), Some("T-9.1"));
    }

    #[test]
    fn plan_of_round_trips_and_is_skipped_when_none() {
        let none = serde_json::to_value(AcpAgentInfo::default()).unwrap();
        assert!(none.get("plan_of").is_none());
        let info = AcpAgentInfo {
            plan_of: Some("T-9".into()),
            ..Default::default()
        };
        let back: AcpAgentInfo =
            serde_json::from_value(serde_json::to_value(&info).unwrap()).unwrap();
        assert_eq!(back.plan_of.as_deref(), Some("T-9"));
    }

    #[test]
    fn roundtrip_save_load() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        s.agent_mut(&a).unwrap().claude_session_id = Some("sid".into());
        s.save().unwrap();
        assert!(!d.path().join("store.json.tmp").exists());
        let s2 = Store::load(&d.path().join("store.json")).unwrap();
        assert_eq!(s2.workspaces, s.workspaces);
        assert_eq!(
            s2.agent(&a).unwrap().claude_session_id.as_deref(),
            Some("sid")
        );
    }

    #[test]
    fn old_store_json_without_new_fields_loads() {
        let info: AcpAgentInfo =
            serde_json::from_str(r#"{"agent":"claude","session_id":"s1"}"#).unwrap();
        assert_eq!(info.parent_id, None);
        assert!(info.pending_notes.is_empty() && info.pending_wakes.is_empty());
    }

    #[test]
    fn teammate_job_loads_absent_and_the_owner_choice_wins() {
        use crate::job::Job;
        let mut info: AcpAgentInfo =
            serde_json::from_str(r#"{"agent":"claude","session_id":"s1"}"#).unwrap();
        assert_eq!((info.job, info.owner_job), (None, None));
        let v = serde_json::to_value(&info).unwrap();
        assert!(v.get("job").is_none() && v.get("owner_job").is_none());
        assert_eq!(info.shown_job(), None);
        info.job = Some(Job::Tests);
        assert_eq!(info.shown_job(), Some(Job::Tests));
        info.owner_job = Some(Job::Plain);
        assert_eq!(info.shown_job(), Some(Job::Plain));
    }

    #[test]
    fn acp_info_new_fields_default_and_roundtrip() {
        let info: AcpAgentInfo =
            serde_json::from_str(r#"{"agent":"claude","session_id":"s1"}"#).unwrap();
        assert!(!info.teammate && !info.ended);
        assert_eq!(info.worktree, None);
        assert!(info.team_tasks.is_empty());
        let v = serde_json::to_value(AcpAgentInfo::default()).unwrap();
        for k in ["teammate", "ended", "worktree", "team_tasks"] {
            assert!(v.get(k).is_none(), "{k}");
        }
        let full = AcpAgentInfo {
            teammate: true,
            ended: true,
            worktree: Some(AgentWorktree {
                path: "/w".into(),
                branch: "b".into(),
                base: "abc".into(),
                subdir: PathBuf::new(),
            }),
            team_tasks: vec![crate::team_tasks::TeamTask {
                id: 1,
                title: "t".into(),
                detail: None,
                status: crate::team_tasks::TaskStatus::Open,
                owner: None,
                note: None,
            }],
            ..Default::default()
        };
        let back: AcpAgentInfo =
            serde_json::from_str(&serde_json::to_string(&full).unwrap()).unwrap();
        assert_eq!(back, full);
    }

    #[test]
    fn in_flight_is_absent_by_default_and_restores_in_front() {
        let mut old: AcpAgentInfo = serde_json::from_str(r#"{"agent":"claude"}"#).unwrap();
        assert!(old.in_flight.is_empty());
        assert!(
            serde_json::to_value(&old)
                .unwrap()
                .get("in_flight")
                .is_none(),
            "no key when unset"
        );
        old.pending_wakes = vec!["new".into()];
        old.in_flight = vec![InFlight {
            prompt_id: 4,
            wakes: vec!["old".into()],
            notes: vec![],
        }];
        let back: AcpAgentInfo =
            serde_json::from_str(&serde_json::to_string(&old).unwrap()).unwrap();
        assert_eq!(back, old);
        assert!(old.restore_in_flight());
        assert_eq!(
            old.pending_wakes,
            vec!["old".to_string(), "new".to_string()]
        );
        assert!(old.in_flight.is_empty() && !old.restore_in_flight());
    }

    #[test]
    fn persisted_turn_defaults_to_none_and_round_trips() {
        let old: AcpAgentInfo =
            serde_json::from_str(r#"{"agent":"claude","session_id":"s1","parent_id":"a1"}"#)
                .unwrap();
        assert_eq!(old.turn, None);
        assert!(
            serde_json::to_value(&old).unwrap().get("turn").is_none(),
            "no key when unset"
        );
        let with = AcpAgentInfo {
            turn: Some(PersistedTurn {
                origin: "lead".into(),
                prompt_id: 7,
            }),
            ..old
        };
        let raw = serde_json::to_string(&with).unwrap();
        assert!(
            raw.contains(r#""turn":{"origin":"lead","prompt_id":7}"#),
            "{raw}"
        );
        let back: AcpAgentInfo = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, with);
    }

    #[test]
    fn owner_touched_defaults_to_false_and_round_trips() {
        let old: AcpAgentInfo =
            serde_json::from_str(r#"{"agent":"claude","session_id":"s1","parent_id":"a1"}"#)
                .unwrap();
        assert!(!old.owner_touched);
        assert!(
            serde_json::to_value(&old)
                .unwrap()
                .get("owner_touched")
                .is_none(),
            "no key when unset"
        );
        let with = AcpAgentInfo {
            owner_touched: true,
            ..old
        };
        let raw = serde_json::to_string(&with).unwrap();
        assert!(raw.contains(r#""owner_touched":true"#), "{raw}");
        let back: AcpAgentInfo = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, with);
    }

    #[test]
    fn add_acp_agent_codex_is_named_codex_and_is_not_claude() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Store::load(&d.path().join("s.json")).unwrap();
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, None, "codex").unwrap();
        let ag = s.agent(&a).unwrap();
        assert_eq!(ag.name, "Codex");
        assert!(!ag.acp.as_ref().unwrap().is_claude());
    }

    #[test]
    fn add_acp_agent_grok_is_named_grok_build_and_is_not_claude() {
        let d = tempfile::tempdir().unwrap();
        let mut s = Store::load(&d.path().join("s.json")).unwrap();
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, None, "grok").unwrap();
        let ag = s.agent(&a).unwrap();
        assert_eq!(ag.name, "Grok Build");
        assert!(!ag.acp.as_ref().unwrap().is_claude());
    }

    #[test]
    fn add_acp_agent_local_is_named_local_and_is_not_claude() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, None, "local").unwrap();
        let ag = s.agent(&a).unwrap();
        assert_eq!(ag.name, "Local");
        assert!(!ag.acp.as_ref().unwrap().is_claude());
    }

    #[test]
    fn add_acp_agent_codex_defaults_name_codex() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, None, "codex").unwrap();
        let c = s.add_acp_agent(&ws, None, "claude").unwrap();
        assert_eq!(s.agent(&a).unwrap().name, "Codex");
        assert_eq!(s.agent(&c).unwrap().name, "Claude");
    }

    #[test]
    fn codex_agent_roundtrips_through_save_and_load() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, None, "codex").unwrap();
        let c = s.add_acp_agent(&ws, None, "claude").unwrap();
        s.save().unwrap();
        let back = Store::load(&d.path().join("store.json")).unwrap();
        let ag = back.agent(&a).unwrap();
        assert_eq!(ag.kind, AgentKind::Acp);
        assert_eq!(ag.acp.as_ref().unwrap().agent, "codex");
        assert_eq!(
            back.agent(&c).unwrap().acp.as_ref().unwrap().agent,
            "claude"
        );
    }

    #[test]
    fn add_acp_subagent_names_are_unique_per_parent() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let lead = s.add_acp_agent(&ws, None, "claude").unwrap();
        let a = s.add_acp_subagent(&ws, &lead, "tests").unwrap();
        let b = s.add_acp_subagent(&ws, &lead, "tests").unwrap();
        assert_eq!(s.agent(&a).unwrap().name, "tests");
        assert_eq!(s.agent(&b).unwrap().name, "tests 2");
        assert_eq!(
            s.agent(&a)
                .unwrap()
                .acp
                .as_ref()
                .unwrap()
                .parent_id
                .as_deref(),
            Some(lead.0.as_str())
        );
        let names: Vec<_> = s
            .subagents_of(&lead)
            .iter()
            .map(|a| a.name.clone())
            .collect();
        assert_eq!(names, vec!["tests", "tests 2"]);
    }

    #[test]
    fn removing_a_lead_removes_its_subagents() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let lead = s.add_acp_agent(&ws, None, "claude").unwrap();
        let other = s.add_acp_agent(&ws, None, "claude").unwrap();
        let sub = s.add_acp_subagent(&ws, &lead, "tests").unwrap();
        let other_sub = s.add_acp_subagent(&ws, &other, "docs").unwrap();
        s.remove_agent(&lead);
        assert!(s.agent(&lead).is_none() && s.agent(&sub).is_none());
        assert!(s.agent(&other_sub).is_some());
    }

    #[test]
    fn acp_agent_round_trips_through_json() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, None, "claude").unwrap();
        s.save().unwrap();
        let s2 = Store::load(&d.path().join("store.json")).unwrap();
        let ag = s2.agent(&a).unwrap();
        assert_eq!(ag.kind, AgentKind::Acp);
        assert_eq!(ag.name, "Claude");
        assert_eq!(ag.session, "");
        assert!(!ag.has_tmux());
        assert_eq!(
            ag.acp,
            Some(AcpAgentInfo {
                agent: "claude".into(),
                ..Default::default()
            })
        );
        let raw = std::fs::read_to_string(d.path().join("store.json")).unwrap();
        assert!(raw.contains("\"kind\": \"acp\""), "{raw}");
    }

    #[test]
    fn old_store_without_acp_field_loads() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        s.save().unwrap();
        let raw = std::fs::read_to_string(d.path().join("store.json")).unwrap();
        assert!(!raw.contains("\"acp\""), "a Claude agent writes no acp key");
        let s2 = Store::load(&d.path().join("store.json")).unwrap();
        assert_eq!(s2.agent(&a).unwrap().acp, None);
        assert!(s2.agent(&a).unwrap().has_tmux());
    }

    #[test]
    fn set_acp_session_id_reports_change() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, Some("mine"), "claude").unwrap();
        assert_eq!(s.agent(&a).unwrap().name, "mine");
        assert!(s.set_acp_session_id(&a, Some("sid-1")));
        assert!(!s.set_acp_session_id(&a, Some("sid-1")));
        assert_eq!(
            s.agent(&a)
                .unwrap()
                .acp
                .as_ref()
                .unwrap()
                .session_id
                .as_deref(),
            Some("sid-1")
        );
        let c = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert!(!s.set_acp_session_id(&c, Some("x")), "not an ACP agent");
    }

    #[test]
    fn reconcile_at_startup_leaves_acp_agents_alone() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, None, "claude").unwrap();
        s.agent_mut(&a).unwrap().status = Status::Done;
        s.reconcile(&[]);
        assert_eq!(s.agent(&a).unwrap().status, Status::Done);
    }

    #[test]
    fn corrupt_file_recovers() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("store.json");
        std::fs::write(&p, "{ not json").unwrap();
        let s = Store::load(&p).unwrap();
        assert!(s.workspaces.is_empty());
        assert!(!p.exists());
        let n = std::fs::read_dir(d.path())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("store.json.corrupt-")
            })
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn add_workspace_rejects_missing_dir() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        assert!(s.add_workspace("x", &d.path().join("nope")).is_err());
        assert!(s.workspaces.is_empty());
    }

    #[test]
    fn default_agent_names_increment() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a1 = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let a2 = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        assert_eq!(s.agent(&a1).unwrap().name, "agent 1");
        assert_eq!(s.agent(&a2).unwrap().name, "agent 2");
        s.remove_agent(&a1).unwrap();
        let a3 = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(s.agent(&a3).unwrap().name, "agent 1");
        let a4 = s.add_agent(&ws, Some("custom"), AgentKind::Claude).unwrap();
        assert_eq!(s.agent(&a4).unwrap().name, "custom");
        assert!(s.agent(&a4).unwrap().session.starts_with("hmx-"));
    }

    #[test]
    fn title_to_name_fits_a_tab() {
        assert_eq!(
            title_to_name("  Agent session\nnaming "),
            Some("Agent session naming".into())
        );
        assert_eq!(title_to_name(" \n\t"), None);
        assert_eq!(
            title_to_name("Search text in agent windows and terminals").as_deref(),
            Some("Search text in agent windows and terminals"),
            "an ordinary title is kept whole"
        );
        assert_eq!(
            title_to_name(&"word ".repeat(20)).unwrap(),
            format!("{}…", ["word"; 15].join(" ")),
            "cut at a word"
        );
        let long = title_to_name(&"é".repeat(100)).unwrap();
        assert_eq!(long.chars().count(), MAX_AGENT_NAME);
        assert!(long.ends_with('…'));
        assert!(validate_agent_name(&title_to_name("a\u{1b}[31mb").unwrap()).is_ok());
    }

    #[test]
    fn auto_name_follows_titles_until_renamed() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_acp_agent(&ws, None, "claude").unwrap();
        assert_eq!(
            s.auto_name_agent(&a, "Fix login").as_deref(),
            Some("Fix login")
        );
        assert_eq!(s.auto_name_agent(&a, "Fix login"), None);
        assert_eq!(
            s.auto_name_agent(&a, "Fix logout").as_deref(),
            Some("Fix logout")
        );
        s.rename_agent(&a, "mine").unwrap();
        assert_eq!(s.auto_name_agent(&a, "Other"), None);
        assert_eq!(s.reset_auto_name(&a), None);
        s.save().unwrap();
        let mut s2 = Store::load(&d.path().join("store.json")).unwrap();
        assert_eq!(s2.auto_name_agent(&a, "Other"), None);
        assert_eq!(s2.agent(&a).unwrap().name, "mine");
    }

    #[test]
    fn reset_auto_name_restores_the_default() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let chat = s.add_acp_agent(&ws, None, "claude").unwrap();
        let term = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        for (id, default) in [(&chat, "Claude"), (&term, "agent 1")] {
            assert_eq!(s.reset_auto_name(id), None, "already the default");
            s.auto_name_agent(id, "Fix login").unwrap();
            assert_eq!(s.reset_auto_name(id).as_deref(), Some(default));
            assert_eq!(s.agent(id).unwrap().name, default);
        }
    }

    #[test]
    fn named_and_other_tabs_are_never_auto_named() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let lead = s.add_acp_agent(&ws, None, "claude").unwrap();
        let ids = [
            s.add_acp_agent(&ws, Some("mine"), "claude").unwrap(),
            s.add_agent(&ws, Some("mine"), AgentKind::Claude).unwrap(),
            s.add_acp_agent(&ws, None, "codex").unwrap(),
            s.add_agent(&ws, None, AgentKind::Shell).unwrap(),
            s.add_acp_subagent(&ws, &lead, "tests").unwrap(),
        ];
        for id in &ids {
            assert_eq!(s.agent(id).unwrap().default_name, None);
            assert_eq!(s.auto_name_agent(id, "Fix login"), None);
        }
    }

    #[test]
    fn old_stores_get_default_names_on_load() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let chat = s.add_acp_agent(&ws, None, "claude").unwrap();
        let term = s
            .add_agent(&ws, Some("agent 2"), AgentKind::Claude)
            .unwrap();
        let named = s
            .add_agent(&ws, Some("builder"), AgentKind::Claude)
            .unwrap();
        let codex = s.add_acp_agent(&ws, None, "codex").unwrap();
        let review = s.add_acp_agent(&ws, None, "claude").unwrap();
        s.agent_mut(&review)
            .unwrap()
            .acp
            .as_mut()
            .unwrap()
            .review_of = Some("a1".into());
        for id in [&chat, &term, &named, &codex, &review] {
            s.agent_mut(id).unwrap().default_name = None;
        }
        s.save().unwrap();
        let path = d.path().join("store.json");
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("default_name"));
        let s = Store::load(&path).unwrap();
        let default = |id| s.agent(id).unwrap().default_name.as_deref();
        assert_eq!(default(&chat), Some("Claude"));
        assert_eq!(default(&term), Some("agent 2"));
        for id in [&named, &codex, &review] {
            assert_eq!(default(id), None);
        }
    }

    #[test]
    fn rename_agent_trims_and_validates() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(s.rename_agent(&a, "  builder  ").unwrap(), "builder");
        assert_eq!(s.agent(&a).unwrap().name, "builder");
        assert!(s.rename_agent(&a, "   ").is_err());
        assert!(s.rename_agent(&a, &"x".repeat(MAX_AGENT_NAME + 1)).is_err());
        // Characters, not bytes.
        let max = "é".repeat(MAX_AGENT_NAME);
        assert_eq!(s.rename_agent(&a, &max).unwrap(), max);
        assert!(s.rename_agent(&AgentId("anope00".into()), "x").is_err());
        assert_eq!(
            s.agent(&a).unwrap().name,
            max,
            "failed renames change nothing"
        );
    }

    #[test]
    fn reconcile_marks_missing_stopped() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let b = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        s.agent_mut(&a).unwrap().status = Status::Running;
        s.agent_mut(&b).unwrap().status = Status::Running;
        let live = vec![s.agent(&b).unwrap().session.clone()];
        let orphans = s.reconcile(&live);
        assert!(orphans.is_empty());
        assert_eq!(s.agent(&a).unwrap().status, Status::Stopped);
        assert_eq!(s.agent(&b).unwrap().status, Status::Running);
    }

    #[test]
    fn reconcile_revives_stopped_agent_whose_session_is_live() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        s.agent_mut(&a).unwrap().status = Status::Stopped;
        let live = vec![s.agent(&a).unwrap().session.clone()];
        s.reconcile(&live);
        assert_eq!(s.agent(&a).unwrap().status, Status::Idle);
    }

    #[test]
    fn reconcile_clears_claude_active_on_stopped_shell() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        assert!(!s.agent(&a).unwrap().claude_active);
        s.agent_mut(&a).unwrap().claude_active = true;
        s.reconcile(&[]);
        assert!(!s.agent(&a).unwrap().claude_active);
    }

    #[test]
    fn agent_model_set_and_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(s.agent(&a).unwrap().model, None);
        assert!(s.set_agent_model(&a, Some("claude-opus-5-5"), Some("Opus 5.5")));
        assert!(
            !s.set_agent_model(&a, Some("claude-opus-5-5"), Some("Opus 5.5")),
            "unchanged"
        );
        assert!(!s.set_agent_model(&a, Some(""), None), "blank ignored");
        assert!(!s.set_agent_model(&AgentId("nope".into()), Some("x"), None));
        s.save().unwrap();
        let s2 = Store::load(&d.path().join("store.json")).unwrap();
        let ag = s2.agent(&a).unwrap();
        assert_eq!(ag.model.as_deref(), Some("Opus 5.5"));
        assert_eq!(ag.model_id.as_deref(), Some("claude-opus-5-5"));
    }

    #[test]
    fn model_choice_defaults_to_none_and_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(
            s.agent(&a).unwrap().model_choice,
            None,
            "new agent: Default"
        );
        assert!(s.set_model_choice(&a, Some("claude-haiku-4-5")).unwrap());
        assert!(
            !s.set_model_choice(&a, Some("claude-haiku-4-5")).unwrap(),
            "unchanged"
        );
        assert!(s.set_model_choice(&a, Some("opus")).unwrap());
        assert!(s.set_model_choice(&a, Some("claude-x; rm -rf")).is_err());
        assert!(s.set_model_choice(&AgentId("nope".into()), None).is_err());
        assert_eq!(
            s.agent(&a).unwrap().model_choice.as_deref(),
            Some("opus"),
            "invalid left it alone"
        );
        s.save().unwrap();
        let mut s2 = Store::load(&d.path().join("store.json")).unwrap();
        assert_eq!(s2.agent(&a).unwrap().model_choice.as_deref(), Some("opus"));
        assert!(s2.set_model_choice(&a, Some("default")).unwrap());
        assert_eq!(s2.agent(&a).unwrap().model_choice, None);
        assert!(!s2.set_model_choice(&a, None).unwrap());
        assert!(!s2.set_model_choice(&a, Some(" ")).unwrap());
    }

    #[test]
    fn model_choice_missing_from_older_store_is_default() {
        let a: Agent = serde_json::from_value(serde_json::json!({
            "id": "a1", "workspace_id": "w1", "name": "x", "kind": "claude", "session": "s",
            "claude_session_id": null, "status": "idle", "status_changed_ms": 0,
            "model": "Opus 5.5", "model_id": "claude-opus-5-5"
        }))
        .unwrap();
        assert_eq!(a.model_choice, None);
    }

    #[test]
    fn claude_active_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("p", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        s.agent_mut(&a).unwrap().claude_active = true;
        s.save().unwrap();
        let s2 = Store::load(&d.path().join("store.json")).unwrap();
        assert!(s2.agent(&a).unwrap().claude_active);
    }

    #[test]
    fn reconcile_returns_orphans() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let live = vec![
            "hmx-wxxxxxx-ayyyyyy".to_string(),
            "personal".to_string(),
            "agm-wxxxxxx-azzzzzz".to_string(),
            "mvy-wxxxxxx-awwwwww".to_string(),
        ];
        assert_eq!(
            s.reconcile(&live),
            vec![
                "hmx-wxxxxxx-ayyyyyy".to_string(),
                "agm-wxxxxxx-azzzzzz".to_string(),
                "mvy-wxxxxxx-awwwwww".to_string()
            ]
        );
    }

    /// Agents created by Agmen keep their `agm-` sessions: a store mixing
    /// them with new `hmx-` ones reconciles both as live and survives a save.
    #[test]
    fn legacy_agm_sessions_stay_valid() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("store.json");
        let json = r#"{"workspaces":[{"id":"wabc123","name":"Remux","path":"/tmp","agents":[
            {"id":"aabc123","workspace_id":"wabc123","name":"agent 1","kind":"claude",
             "session":"agm-wabc123-aabc123","claude_session_id":null,"status":"running",
             "status_changed_ms":1}]}]}"#;
        std::fs::write(&p, json).unwrap();
        let mut s = Store::load(&p).unwrap();
        let ws = WorkspaceId("wabc123".into());
        let new = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let new_session = s.agent(&new).unwrap().session.clone();
        assert!(new_session.starts_with("hmx-"), "{new_session}");
        let old = AgentId("aabc123".into());
        let live = vec!["agm-wabc123-aabc123".to_string(), new_session.clone()];
        assert!(
            s.reconcile(&live).is_empty(),
            "both are known, none orphaned"
        );
        assert_eq!(s.agent(&old).unwrap().status, Status::Running);
        s.save().unwrap();
        let s2 = Store::load(&p).unwrap();
        assert_eq!(s2.agent(&old).unwrap().session, "agm-wabc123-aabc123");
        assert_eq!(s2.agent(&new).unwrap().session, new_session);
    }

    /// Agents created by Mavvy keep their `mvy-` sessions alongside Agmen's
    /// `agm-` and new `hmx-` ones.
    #[test]
    fn legacy_mvy_sessions_stay_valid() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("store.json");
        let json = r#"{"workspaces":[{"id":"wabc123","name":"Remux","path":"/tmp","agents":[
            {"id":"aabc123","workspace_id":"wabc123","name":"agent 1","kind":"claude",
             "session":"agm-wabc123-aabc123","claude_session_id":null,"status":"running",
             "status_changed_ms":1},
            {"id":"adef456","workspace_id":"wabc123","name":"agent 2","kind":"claude",
             "session":"mvy-wabc123-adef456","claude_session_id":null,"status":"running",
             "status_changed_ms":1}]}]}"#;
        std::fs::write(&p, json).unwrap();
        let mut s = Store::load(&p).unwrap();
        let ws = WorkspaceId("wabc123".into());
        let new = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let new_session = s.agent(&new).unwrap().session.clone();
        assert!(new_session.starts_with("hmx-"), "{new_session}");
        let live = vec![
            "agm-wabc123-aabc123".to_string(),
            "mvy-wabc123-adef456".to_string(),
            new_session.clone(),
        ];
        assert!(
            s.reconcile(&live).is_empty(),
            "all are known, none orphaned"
        );
        let mvy = AgentId("adef456".into());
        assert_eq!(s.agent(&mvy).unwrap().status, Status::Running);
        s.save().unwrap();
        let s2 = Store::load(&p).unwrap();
        assert_eq!(s2.agent(&mvy).unwrap().session, "mvy-wabc123-adef456");
        assert_eq!(s2.agent(&new).unwrap().session, new_session);
    }

    fn ids(s: &Store) -> Vec<WorkspaceId> {
        s.workspaces.iter().map(|w| w.id.clone()).collect()
    }

    /// Three sibling project dirs plus a store, all under one tempdir.
    fn three(d: &tempfile::TempDir) -> (Store, Vec<WorkspaceId>) {
        let mut s = store_in(d);
        let mut out = vec![];
        for n in ["a", "b", "c"] {
            let p = d.path().join(n);
            std::fs::create_dir(&p).unwrap();
            out.push(s.add_workspace(n, &p).unwrap().0);
        }
        (s, out)
    }

    #[test]
    fn add_dedupes_canonical_path() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let dir = d.path().join("proj");
        std::fs::create_dir(&dir).unwrap();
        let (id, created) = s.add_workspace("proj", &dir).unwrap();
        assert!(created);
        let mut slash = dir.as_os_str().to_owned();
        slash.push("/");
        let (id2, created2) = s.add_workspace("again", Path::new(&slash)).unwrap();
        assert_eq!((id2.clone(), created2), (id.clone(), false));
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let (id3, created3) = s.add_workspace("link", &link).unwrap();
        assert_eq!((id3, created3), (id, false));
        let dotted = d.path().join("proj").join("..").join("proj");
        assert!(!s.add_workspace("dot", &dotted).unwrap().1);
        assert_eq!(s.workspaces.len(), 1);
        assert_eq!(s.workspaces[0].name, "proj");
    }

    #[test]
    fn add_stores_canonical_path() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let dir = d.path().join("proj");
        std::fs::create_dir(&dir).unwrap();
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let (id, _) = s.add_workspace("p", &link).unwrap();
        let want = std::fs::canonicalize(&dir).unwrap();
        assert_eq!(s.workspace(&id).unwrap().path, want);
    }

    #[test]
    fn remove_workspace_moves_selection() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, w) = three(&d);
        s.select_workspace(&w[1]).unwrap();
        assert_eq!(s.remove_workspace(&w[1]).unwrap().id, w[1]);
        assert_eq!(
            s.selected_workspace_id,
            Some(w[2].clone()),
            "next at same index"
        );
        assert_eq!(s.remove_workspace(&w[2]).unwrap().id, w[2]);
        assert_eq!(
            s.selected_workspace_id,
            Some(w[0].clone()),
            "last removed -> previous"
        );
        s.remove_workspace(&w[0]).unwrap();
        assert_eq!(s.selected_workspace_id, None, "only removed -> none");
        assert!(s.remove_workspace(&w[0]).is_none());
    }

    #[test]
    fn remove_unselected_workspace_keeps_selection() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, w) = three(&d);
        s.select_workspace(&w[2]).unwrap();
        s.remove_workspace(&w[0]).unwrap();
        assert_eq!(s.selected_workspace_id, Some(w[2].clone()));
    }

    #[test]
    fn rename_workspace_validates() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, w) = three(&d);
        assert!(s.rename_workspace(&w[0], "").is_err());
        assert!(s.rename_workspace(&w[0], "   ").is_err());
        assert!(s
            .rename_workspace(&w[0], &"x".repeat(MAX_WORKSPACE_NAME + 1))
            .is_err());
        assert_eq!(
            s.workspace(&w[0]).unwrap().name,
            "a",
            "failed renames change nothing"
        );
        s.rename_workspace(&w[0], "  X ").unwrap();
        assert_eq!(s.workspace(&w[0]).unwrap().name, "X");
        let max = "é".repeat(MAX_WORKSPACE_NAME);
        s.rename_workspace(&w[0], &max).unwrap();
        assert_eq!(s.workspace(&w[0]).unwrap().name, max);
        assert!(s
            .rename_workspace(&WorkspaceId("wnope00".into()), "x")
            .is_err());
    }

    #[test]
    fn set_favorite_marks_one_and_rejects_unknown() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, w) = three(&d);
        s.set_favorite(&w[1], true).unwrap();
        let favs = |s: &Store| s.workspaces.iter().map(|w| w.favorite).collect::<Vec<_>>();
        assert_eq!(favs(&s), [false, true, false]);
        s.set_favorite(&w[1], false).unwrap();
        assert_eq!(favs(&s), [false; 3]);
        assert!(s
            .set_favorite(&WorkspaceId("wnope00".into()), true)
            .is_err());
    }

    #[test]
    fn reorder_requires_permutation() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, w) = three(&d);
        assert!(
            s.reorder_workspaces(&[w[0].clone(), w[1].clone()]).is_err(),
            "missing"
        );
        assert!(
            s.reorder_workspaces(&[w[0].clone(), w[0].clone(), w[1].clone()])
                .is_err(),
            "duplicate"
        );
        assert!(
            s.reorder_workspaces(&[w[0].clone(), w[1].clone(), WorkspaceId("wnope00".into())])
                .is_err(),
            "unknown"
        );
        assert!(
            s.reorder_workspaces(&[w[0].clone(), w[1].clone(), w[2].clone(), w[2].clone()])
                .is_err(),
            "too many"
        );
        assert_eq!(ids(&s), w, "failed reorders change nothing");
        let new = vec![w[2].clone(), w[0].clone(), w[1].clone()];
        s.reorder_workspaces(&new).unwrap();
        assert_eq!(ids(&s), new);
    }

    #[test]
    fn select_workspace_rejects_unknown() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, w) = three(&d);
        s.select_workspace(&w[1]).unwrap();
        assert!(s.select_workspace(&WorkspaceId("wnope00".into())).is_err());
        assert_eq!(s.selected_workspace_id, Some(w[1].clone()));
    }

    #[test]
    fn resolve_selection_falls_back() {
        let d = tempfile::tempdir().unwrap();
        let empty = store_in(&d);
        assert_eq!(empty.resolve_selection(), (None, None));

        let (mut s, w) = three(&d);
        assert_eq!(
            s.resolve_selection(),
            (Some(w[0].clone()), None),
            "nothing selected"
        );
        let a1 = s.add_agent(&w[1], None, AgentKind::Claude).unwrap();
        let a2 = s.add_agent(&w[1], None, AgentKind::Claude).unwrap();
        s.select_workspace(&w[1]).unwrap();
        assert_eq!(
            s.resolve_selection(),
            (Some(w[1].clone()), Some(a1.clone())),
            "first agent"
        );
        s.set_last_agent(&w[1], Some(&a2));
        assert_eq!(
            s.resolve_selection(),
            (Some(w[1].clone()), Some(a2.clone()))
        );
        // Stale last agent (hand-edited store).
        s.workspaces[1].last_agent_id = Some(AgentId("agone00".into()));
        assert_eq!(
            s.resolve_selection(),
            (Some(w[1].clone()), Some(a1.clone()))
        );
        // Last agent that lives in another workspace is not valid here.
        let other = s.add_agent(&w[2], None, AgentKind::Claude).unwrap();
        s.workspaces[1].last_agent_id = Some(other);
        assert_eq!(s.resolve_selection(), (Some(w[1].clone()), Some(a1)));
        // Stale selected workspace.
        s.selected_workspace_id = Some(WorkspaceId("wgone00".into()));
        assert_eq!(s.resolve_selection(), (Some(w[0].clone()), None));
    }

    #[test]
    fn remove_agent_clears_last_agent() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, w) = three(&d);
        let a1 = s.add_agent(&w[0], None, AgentKind::Claude).unwrap();
        let a2 = s.add_agent(&w[0], None, AgentKind::Claude).unwrap();
        s.set_last_agent(&w[0], Some(&a1));
        s.remove_agent(&a2).unwrap();
        assert_eq!(
            s.workspaces[0].last_agent_id,
            Some(a1.clone()),
            "other agent: kept"
        );
        s.remove_agent(&a1).unwrap();
        assert_eq!(s.workspaces[0].last_agent_id, None);
        s.set_last_agent(&w[0], None);
        assert_eq!(s.workspaces[0].last_agent_id, None);
    }

    #[test]
    fn selection_roundtrips() {
        let d = tempfile::tempdir().unwrap();
        let (mut s, w) = three(&d);
        let a = s.add_agent(&w[2], None, AgentKind::Claude).unwrap();
        s.select_workspace(&w[2]).unwrap();
        s.set_last_agent(&w[2], Some(&a));
        s.save().unwrap();
        let s2 = Store::load(&d.path().join("store.json")).unwrap();
        assert_eq!(s2.selected_workspace_id, Some(w[2].clone()));
        assert_eq!(s2.workspaces[2].last_agent_id, Some(a));
    }

    #[test]
    fn old_store_file_loads() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("store.json");
        let json = r#"{"workspaces":[{"id":"wabc123","name":"Remux","path":"/tmp","agents":[
            {"id":"aabc123","workspace_id":"wabc123","name":"agent 1","kind":"claude",
             "session":"agm-wabc123-aabc123","claude_session_id":null,"status":"idle",
             "status_changed_ms":1}]}]}"#;
        std::fs::write(&p, json).unwrap();
        let s = Store::load(&p).unwrap();
        assert!(p.exists(), "not treated as corrupt");
        assert_eq!(s.workspaces.len(), 1);
        assert_eq!(s.workspaces[0].last_agent_id, None);
        assert_eq!(s.selected_workspace_id, None);
        assert!(
            !s.workspaces[0].agents[0].claude_active,
            "missing claude_active defaults off"
        );
        assert_eq!(
            s.resolve_selection(),
            (
                Some(WorkspaceId("wabc123".into())),
                Some(AgentId("aabc123".into()))
            )
        );
    }

    #[test]
    fn status_serializes_snake() {
        assert_eq!(
            serde_json::to_string(&Status::NeedsYou).unwrap(),
            "\"needs_you\""
        );
        assert_eq!(serde_json::to_string(&Status::Idle).unwrap(), "\"idle\"");
    }

    #[test]
    fn old_store_without_created_by_loads() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        s.save().unwrap();
        let raw = std::fs::read_to_string(d.path().join("store.json")).unwrap();
        assert!(!raw.contains("created_by"), "None is not written");
        let s2 = store_in(&d);
        assert_eq!(s2.agent(&a).unwrap().created_by, None);
    }

    #[test]
    fn created_by_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        s.agent_mut(&a).unwrap().created_by = Some("agent 1".into());
        s.save().unwrap();
        assert_eq!(
            store_in(&d).agent(&a).unwrap().created_by.as_deref(),
            Some("agent 1")
        );
    }

    /// A workspace with a chat "boss" and a plain terminal.
    fn boss_and_term(s: &mut Store, dir: &Path) -> (WorkspaceId, AgentId, AgentId) {
        let ws = s.add_workspace("proj", dir).unwrap().0;
        let boss = s.add_agent(&ws, Some("boss"), AgentKind::Claude).unwrap();
        let term = s.add_agent(&ws, Some("box"), AgentKind::Shell).unwrap();
        (ws, boss, term)
    }

    fn opened_by(agent: &AgentId) -> Option<TermLink> {
        Some(TermLink {
            agent_id: agent.clone(),
            opened: true,
            guide: false,
            waiting: false,
        })
    }

    #[test]
    fn a_link_survives_a_restart_in_guide() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (_, boss, term) = boss_and_term(&mut s, d.path());
        s.link_terminal(&term, &boss).unwrap();
        s.save().unwrap();
        let link = store_in(&d).agent(&term).unwrap().link.clone().unwrap();
        assert_eq!(
            (link.agent_id, link.guide, link.opened),
            (boss, true, false)
        );
    }

    #[test]
    fn a_terminal_an_agent_opened_stays_in_drive() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (_, boss, term) = boss_and_term(&mut s, d.path());
        s.agent_mut(&term).unwrap().link = opened_by(&boss);
        s.save().unwrap();
        assert_eq!(store_in(&d).agent(&term).unwrap().link, opened_by(&boss));
    }

    #[test]
    fn linking_starts_in_drive_and_replaces_the_opener() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, boss, term) = boss_and_term(&mut s, d.path());
        let other = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let t = s.agent_mut(&term).unwrap();
        (t.link, t.created_by) = (opened_by(&boss), Some("boss".into()));
        s.link_terminal(&term, &other).unwrap();
        let t = s.agent(&term).unwrap();
        let link = t.link.clone().unwrap();
        assert_eq!(
            (link.agent_id, link.opened, link.guide),
            (other, false, false)
        );
        assert_eq!(t.created_by, None);
    }

    #[test]
    fn unlinking_clears_created_by() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (_, boss, term) = boss_and_term(&mut s, d.path());
        let t = s.agent_mut(&term).unwrap();
        (t.link, t.created_by) = (opened_by(&boss), Some("boss".into()));
        assert!(s.unlink_terminal(&term));
        assert!(!s.unlink_terminal(&term), "nothing left to unlink");
        s.save().unwrap();
        let s = store_in(&d);
        let t = s.agent(&term).unwrap();
        assert_eq!((&t.link, &t.created_by), (&None, &None));
    }

    #[test]
    fn an_old_created_by_becomes_a_link_when_the_name_is_unique() {
        for twice in [false, true] {
            let d = tempfile::tempdir().unwrap();
            let mut s = store_in(&d);
            let (ws, boss, term) = boss_and_term(&mut s, d.path());
            if twice {
                s.add_agent(&ws, Some("boss"), AgentKind::Claude).unwrap();
            }
            s.agent_mut(&term).unwrap().created_by = Some("boss".into());
            s.save().unwrap();
            let want = if twice { None } else { opened_by(&boss) };
            assert_eq!(store_in(&d).agent(&term).unwrap().link, want);
        }
    }

    #[test]
    fn only_plain_terminals_can_be_linked() {
        let d = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, boss, term) = boss_and_term(&mut s, d.path());
        let chat = s.add_acp_agent(&ws, None, "claude").unwrap();
        let with_claude = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        s.agent_mut(&with_claude).unwrap().claude_active = true;
        let far = s.add_workspace("far", elsewhere.path()).unwrap().0;
        let stranger = s.add_agent(&far, None, AgentKind::Claude).unwrap();
        let shell = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        for (t, to) in [
            (&chat, &boss),
            (&boss, &chat),
            (&with_claude, &boss),
            (&term, &stranger),
            (&term, &term),
            (&term, &shell),
            (&term, &AgentId("nope".into())),
        ] {
            assert!(s.link_terminal(t, to).is_err(), "{t} to {to}");
        }
        assert_eq!(s.agent(&term).unwrap().link, None);
        s.link_terminal(&term, &chat).unwrap();
    }

    #[test]
    fn closing_the_agent_ends_the_link() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, boss, term) = boss_and_term(&mut s, d.path());
        let t = s.agent_mut(&term).unwrap();
        (t.link, t.created_by) = (opened_by(&boss), Some("boss".into()));
        s.remove_agent(&boss).unwrap();
        assert_eq!(s.agent(&term).unwrap().link, None);
        // A new agent of that name has no claim to it.
        s.add_agent(&ws, Some("boss"), AgentKind::Claude).unwrap();
        s.save().unwrap();
        assert_eq!(store_in(&d).agent(&term).unwrap().link, None);
    }

    #[test]
    fn moving_beside_splits_evenly_and_leaves_a_full_split_alone() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, boss, term) = boss_and_term(&mut s, d.path());
        assert!(s.move_terminal_beside(&ws, &term, &boss));
        let tree = &s.workspaces[0].groups[0].tree;
        assert_eq!(tree.leaves(), [&boss, &term]);
        assert!(
            matches!(tree, LayoutNode::Split { ratio, dir: SplitDir::Row, .. } if *ratio == 0.5)
        );
        for _ in 0..2 {
            let more = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
            assert!(s.move_terminal_beside(&ws, &more, &boss));
        }
        let before = s.workspaces[0].groups.clone();
        let fifth = s.add_agent(&ws, None, AgentKind::Shell).unwrap();
        assert!(!s.move_terminal_beside(&ws, &fifth, &boss));
        assert_eq!(s.workspaces[0].groups, before);
    }

    #[test]
    fn data_with_links_has_only_optional_fields() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (_, boss, term) = boss_and_term(&mut s, d.path());
        let v = serde_json::to_value(s.agent(&term).unwrap()).unwrap();
        assert!(v.get("link").is_none());
        let old: TermLink = serde_json::from_value(serde_json::json!({ "agentId": boss })).unwrap();
        assert_eq!(old.agent_id, boss);
    }

    #[test]
    fn find_in_workspace_by_id_beats_name() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, Some("one"), AgentKind::Shell).unwrap();
        let b = s.add_agent(&ws, Some(&a.0), AgentKind::Shell).unwrap();
        let found = s.find_in_workspace(&ws, &a.0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, a);
        assert_ne!(found[0].id, b);
    }

    #[test]
    fn find_in_workspace_ignores_other_workspaces() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let w1 = s.add_workspace("p1", d.path()).unwrap().0;
        let d2 = tempfile::tempdir().unwrap();
        let w2 = s.add_workspace("p2", d2.path()).unwrap().0;
        s.add_agent(&w2, Some("logs"), AgentKind::Shell).unwrap();
        assert!(s.find_in_workspace(&w1, "logs").is_empty());
        assert_eq!(s.find_in_workspace(&w2, "logs").len(), 1);
    }

    #[test]
    fn find_in_workspace_returns_all_duplicate_names() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        s.add_agent(&ws, Some("dev"), AgentKind::Shell).unwrap();
        s.add_agent(&ws, Some("dev"), AgentKind::Shell).unwrap();
        assert_eq!(s.find_in_workspace(&ws, "dev").len(), 2);
        assert!(s.find_in_workspace(&ws, "nope").is_empty());
    }

    #[test]
    fn set_agent_effort_only_on_change_and_valid() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(s.agent(&a).unwrap().effort, None);
        assert!(s.set_agent_effort(&a, "high"));
        assert!(
            !s.set_agent_effort(&a, "high"),
            "same level, already live: no change"
        );
        assert!(
            !s.set_agent_effort(&a, "ultracode"),
            "unknown level ignored"
        );
        assert!(!s.set_agent_effort(&AgentId("nope".into()), "low"));
        assert_eq!(s.agent(&a).unwrap().effort.as_deref(), Some("high"));
        assert!(s.set_agent_effort(&a, "max"));
    }

    #[test]
    fn old_store_without_effort_loads() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        s.save().unwrap();
        let raw = std::fs::read_to_string(d.path().join("store.json")).unwrap();
        assert!(!raw.contains("\"effort\""), "None is not written");
        assert_eq!(store_in(&d).agent(&a).unwrap().effort, None);
        s.set_agent_effort(&a, "low");
        s.save().unwrap();
        assert_eq!(
            store_in(&d).agent(&a).unwrap().effort.as_deref(),
            Some("low")
        );
    }

    #[test]
    fn effort_is_live_only_while_reported() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(s.agent(&a).unwrap().live_effort(), None);
        s.set_agent_effort(&a, "high");
        assert_eq!(s.agent(&a).unwrap().live_effort(), Some("high"));
        assert!(s.clear_agent_effort_live(&a), "was live");
        assert!(!s.clear_agent_effort_live(&a), "already not live");
        let ag = s.agent(&a).unwrap();
        assert_eq!(
            (ag.live_effort(), ag.effort.as_deref()),
            (None, Some("high")),
            "kept for restart"
        );
        assert!(
            s.set_agent_effort(&a, "high"),
            "reported again: live flips back, so a change"
        );
        assert_eq!(s.agent(&a).unwrap().live_effort(), Some("high"));
    }

    #[test]
    fn live_flag_is_not_persisted() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        s.set_agent_effort(&a, "low");
        s.save().unwrap();
        let ag = store_in(&d).agent(&a).unwrap().clone();
        assert_eq!(
            (ag.effort.as_deref(), ag.live_effort()),
            (Some("low"), None),
            "after a relaunch: remembered, not live"
        );
    }

    #[test]
    fn names_with_control_characters_are_rejected() {
        for bad in [
            "a\nb",
            "a\tb",
            "esc\x1b[31mRED",
            "bell\x07",
            "del\x7f",
            "nel\u{85}x",
            "nul\0x",
            "cr\rx",
        ] {
            assert!(validate_agent_name(bad).is_err(), "agent {bad:?}");
            assert!(validate_workspace_name(bad).is_err(), "workspace {bad:?}");
        }
        for ok in [
            "dev server",
            "ünïcode ✓",
            "emoji 🚀",
            "tabs-and-spaces",
            "  padded  ",
        ] {
            assert!(validate_agent_name(ok).is_ok(), "{ok:?}");
        }
        assert_eq!(
            validate_agent_name("  trimmed \n").unwrap(),
            "trimmed",
            "edge whitespace still trims"
        );
    }

    #[test]
    fn rename_rejects_control_characters() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, Some("ok"), AgentKind::Shell).unwrap();
        assert!(s.rename_agent(&a, "bad\nname").is_err());
        assert_eq!(s.agent(&a).unwrap().name, "ok");
    }

    #[test]
    fn set_agent_context_rounds_and_reports_change_only() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        assert_eq!(s.agent(&a).unwrap().context_pct, None);
        assert!(s.set_agent_context(&a, Some(6.4)));
        assert_eq!(s.agent(&a).unwrap().context_pct, Some(6), "whole percent");
        assert!(
            !s.set_agent_context(&a, Some(6.3)),
            "rounds to the same value: no change"
        );
        assert!(s.set_agent_context(&a, Some(6.6)));
        assert_eq!(s.agent(&a).unwrap().context_pct, Some(7));
        assert!(
            s.set_agent_context(&a, Some(0.0)),
            "0% is a value, not none"
        );
        assert_eq!(s.agent(&a).unwrap().context_pct, Some(0));
        assert!(s.set_agent_context(&a, None), "cleared");
        assert!(!s.set_agent_context(&a, None), "already none");
        assert!(!s.set_agent_context(&AgentId("nope".into()), Some(5.0)));
    }

    #[test]
    fn context_is_not_persisted() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let ws = s.add_workspace("proj", d.path()).unwrap().0;
        let a = s.add_agent(&ws, None, AgentKind::Claude).unwrap();
        s.set_agent_context(&a, Some(42.0));
        s.save().unwrap();
        let raw = std::fs::read_to_string(d.path().join("store.json")).unwrap();
        assert!(!raw.contains("context"), "never written: {raw}");
        assert_eq!(store_in(&d).agent(&a).unwrap().context_pct, None);
    }

    // --- Home workspace ---

    fn mkdir(d: &tempfile::TempDir, name: &str) -> PathBuf {
        let p = d.path().join(name);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn ensure_home_creates() {
        let d = tempfile::tempdir().unwrap();
        let home = mkdir(&d, "home");
        let mut s = store_in(&d);
        assert!(s.ensure_home(&home).unwrap());
        assert_eq!(s.workspaces.len(), 1);
        let w = &s.workspaces[0];
        assert_eq!(w.name, HOME_WORKSPACE_NAME);
        assert_eq!(w.path, std::fs::canonicalize(&home).unwrap());
        assert!(s.is_home(w));
        assert_eq!(s.home_id(), Some(w.id.clone()));
    }

    #[test]
    fn ensure_home_adopts_existing() {
        let d = tempfile::tempdir().unwrap();
        let home = mkdir(&d, "home");
        let mut s = store_in(&d);
        let a = s.add_workspace("proj", &mkdir(&d, "a")).unwrap().0;
        let h = s.add_workspace("sambailey", &home).unwrap().0;
        let agent = s.add_agent(&h, None, AgentKind::Claude).unwrap();
        s.workspace_mut(&h).unwrap().last_agent_id = Some(agent.clone());
        let b = s.add_workspace("other", &mkdir(&d, "b")).unwrap().0;
        assert!(s.ensure_home(&home).unwrap());
        let ids: Vec<_> = s.workspaces.iter().map(|w| w.id.clone()).collect();
        assert_eq!(ids, vec![h.clone(), a, b]);
        let w = &s.workspaces[0];
        assert_eq!(w.name, "Home");
        assert_eq!(w.agents.len(), 1);
        assert_eq!(w.last_agent_id, Some(agent));
    }

    #[test]
    fn only_new_projects_start_untrusted() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let p = mkdir(&d, "p");
        let id = s.add_workspace("p", &p).unwrap().0;
        assert!(!s.workspace(&id).unwrap().trusted);
        s.save().unwrap();
        let path = s.path.clone();
        assert!(!Store::load(&path).unwrap().workspaces[0].trusted);

        // Saved by an hmux that did not ask.
        let mut v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        v["workspaces"][0]
            .as_object_mut()
            .unwrap()
            .remove("trusted");
        std::fs::write(&path, v.to_string()).unwrap();
        assert!(Store::load(&path).unwrap().workspaces[0].trusted);

        s.trust_workspace(&id).unwrap();
        // Adding the same folder again keeps the answer.
        assert_eq!(s.add_workspace("p", &p).unwrap(), (id, false));
        assert!(s.workspaces[0].trusted);
        assert!(s.trust_workspace(&WorkspaceId("wnope00".into())).is_err());
        s.ensure_home(&mkdir(&d, "home")).unwrap();
        assert!(s.workspaces[0].trusted, "home is the owner's own");
    }

    #[test]
    fn ensure_home_adopts_symlinked_path() {
        let d = tempfile::tempdir().unwrap();
        let real = mkdir(&d, "real");
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut s = store_in(&d);
        s.workspaces.push(Workspace {
            id: WorkspaceId::new(),
            name: "old".into(),
            path: link,
            agents: vec![],
            last_agent_id: None,
            groups: vec![],
            trusted: true,
            favorite: false,
            sims: vec![],
            sim_choice: SimChoice::default(),
            link: None,
            unlinked: vec![],
        });
        s.ensure_home(&real).unwrap();
        assert_eq!(s.workspaces.len(), 1);
        assert!(s.is_home(&s.workspaces[0]));
    }

    #[test]
    fn ensure_home_idempotent() {
        let d = tempfile::tempdir().unwrap();
        let home = mkdir(&d, "home");
        let mut s = store_in(&d);
        assert!(s.ensure_home(&home).unwrap());
        assert!(!s.ensure_home(&home).unwrap());
    }

    #[test]
    fn rename_home_errors() {
        let d = tempfile::tempdir().unwrap();
        let home = mkdir(&d, "home");
        let mut s = store_in(&d);
        s.ensure_home(&home).unwrap();
        let h = s.home_id().unwrap();
        let e = s.rename_workspace(&h, "X").unwrap_err();
        assert!(e.to_string().contains("can't be renamed"), "{e}");
        assert_eq!(s.workspace(&h).unwrap().name, "Home");
        let a = s.add_workspace("a", &mkdir(&d, "a")).unwrap().0;
        s.rename_workspace(&a, "B").unwrap();
        assert_eq!(s.workspace(&a).unwrap().name, "B");
    }

    #[test]
    fn reorder_keeps_home_first() {
        let d = tempfile::tempdir().unwrap();
        let home = mkdir(&d, "home");
        let mut s = store_in(&d);
        s.ensure_home(&home).unwrap();
        let h = s.home_id().unwrap();
        let a = s.add_workspace("a", &mkdir(&d, "a")).unwrap().0;
        let b = s.add_workspace("b", &mkdir(&d, "b")).unwrap().0;
        s.reorder_workspaces(&[b.clone(), h.clone(), a.clone()])
            .unwrap();
        let ids: Vec<_> = s.workspaces.iter().map(|w| w.id.clone()).collect();
        assert_eq!(ids, vec![h, b, a]);
    }

    #[test]
    fn ensure_home_with_duplicate_home_paths_marks_one() {
        let d = tempfile::tempdir().unwrap();
        let home = mkdir(&d, "home");
        let mut s = store_in(&d);
        for (name, path) in [("a", home.clone()), ("b", home.join("."))] {
            s.workspaces.push(Workspace {
                id: WorkspaceId::new(),
                name: name.into(),
                path,
                agents: vec![],
                last_agent_id: None,
                groups: vec![],
                trusted: true,
                favorite: false,
                sims: vec![],
                sim_choice: SimChoice::default(),
                link: None,
                unlinked: vec![],
            });
        }
        s.ensure_home(&home).unwrap();
        let homes: Vec<_> = s.workspaces.iter().filter(|w| s.is_home(w)).collect();
        assert_eq!(homes.len(), 1);
        assert_eq!(s.workspaces[0].name, "Home");
        // The leftover is an ordinary project the user can remove.
        assert!(!s.is_home(&s.workspaces[1]));
    }

    #[test]
    fn ensure_home_rewrites_adopted_path_canonical() {
        let d = tempfile::tempdir().unwrap();
        let real = mkdir(&d, "real");
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut s = store_in(&d);
        s.workspaces.push(Workspace {
            id: WorkspaceId::new(),
            name: "Home".into(),
            path: link,
            agents: vec![],
            last_agent_id: None,
            groups: vec![],
            trusted: true,
            favorite: false,
            sims: vec![],
            sim_choice: SimChoice::default(),
            link: None,
            unlinked: vec![],
        });
        assert!(
            s.ensure_home(&real).unwrap(),
            "path rewrite counts as a change"
        );
        assert_eq!(s.workspaces[0].path, std::fs::canonicalize(&real).unwrap());
    }

    #[test]
    fn is_home_false_before_ensure() {
        let d = tempfile::tempdir().unwrap();
        let home = mkdir(&d, "home");
        let mut s = store_in(&d);
        s.add_workspace("h", &home).unwrap();
        assert!(!s.is_home(&s.workspaces[0]));
        assert_eq!(s.home_id(), None);
    }

    /// A workspace with `n` top-level Claude agents; returns their ids.
    fn ws_with_agents(
        s: &mut Store,
        d: &tempfile::TempDir,
        n: usize,
    ) -> (WorkspaceId, Vec<AgentId>) {
        let p = d.path().join("proj");
        std::fs::create_dir_all(&p).unwrap();
        let ws = s.add_workspace("proj", &p).unwrap().0;
        let agents = (0..n)
            .map(|_| s.add_agent(&ws, None, AgentKind::Claude).unwrap())
            .collect();
        (ws, agents)
    }

    fn leaf(id: &AgentId) -> LayoutNode {
        LayoutNode::Leaf {
            agent_id: id.clone(),
        }
    }

    fn split(dir: SplitDir, ratio: f32, a: LayoutNode, b: LayoutNode) -> LayoutNode {
        LayoutNode::Split {
            dir,
            ratio,
            a: Box::new(a),
            b: Box::new(b),
        }
    }

    fn group(id: &str, tree: LayoutNode) -> Group {
        Group {
            id: id.into(),
            tree,
        }
    }

    /// Row split of `ids` as a flat chain: [a, [b, [c, ...]]].
    fn chain(ids: &[AgentId]) -> LayoutNode {
        match ids {
            [only] => leaf(only),
            [first, rest @ ..] => split(SplitDir::Row, 0.5, leaf(first), chain(rest)),
            [] => panic!("empty chain"),
        }
    }

    /// The workspace as hmux had it before there were simulators.
    #[derive(Deserialize)]
    struct OldWorkspace {
        id: WorkspaceId,
        agents: Vec<Agent>,
        #[serde(default)]
        groups: Vec<Group>,
    }

    const SIM_A: &str = "00000000-0000-0000-0000-00000000000A";
    const SIM_B: &str = "00000000-0000-0000-0000-00000000000B";

    fn sim_ref(udid: &str) -> SimRef {
        SimRef {
            udid: udid.into(),
            name: "iPhone".into(),
        }
    }

    #[test]
    fn a_store_without_simulators_loads_and_one_with_them_opens_in_an_older_hmux() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 2);
        let mut v = serde_json::to_value(s.workspace(&ws).unwrap()).unwrap();
        for field in ["sims", "sim_choice"] {
            v.as_object_mut().unwrap().remove(field);
        }
        let w: Workspace = serde_json::from_value(v).unwrap();
        assert!(w.sims.is_empty() && w.sim_choice == SimChoice::default());

        s.open_sim(&ws, SIM_A, "iPhone", Some(&ids[0])).unwrap();
        let v = serde_json::to_value(s.workspace(&ws).unwrap()).unwrap();
        let old: OldWorkspace = serde_json::from_value(v).unwrap();
        assert_eq!((old.id, old.agents.len(), old.groups.len()), (ws, 2, 1));
    }

    #[test]
    fn a_simulator_opens_at_the_right_of_the_tab_beside_it() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 2);
        let t = s.open_sim(&ws, SIM_A, "iPhone 17", Some(&ids[0])).unwrap();
        assert!(t.id.0.starts_with("sim-"));
        assert_eq!((t.udid.as_str(), t.name.as_str()), (SIM_A, "iPhone 17"));
        let w = s.workspace(&ws).unwrap();
        assert_eq!(
            w.groups[0].tree,
            split(SplitDir::Row, SIM_RATIO, leaf(&ids[0]), leaf(&t.id))
        );
        assert_eq!(w.sim_choice.last_used.as_deref(), Some(SIM_A));
        // Again, from another tab: the same one, left where it is.
        let again = s.open_sim(&ws, SIM_A, "iPhone 17", Some(&ids[1])).unwrap();
        assert_eq!(again, t);
        assert_eq!(s.workspace(&ws).unwrap().sims.len(), 1);
        // Into the split there is.
        let b = s.open_sim(&ws, SIM_B, "iPad", Some(&ids[0])).unwrap();
        let w = s.workspace(&ws).unwrap();
        assert_eq!(w.groups.len(), 1);
        assert_eq!(w.groups[0].tree.leaves(), [&ids[0], &b.id, &t.id]);
    }

    #[test]
    fn a_simulator_moves_beside_another_tab_unless_its_split_is_full() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 6);
        let t = s.open_sim(&ws, SIM_A, "x", Some(&ids[0])).unwrap();
        assert!(s.move_sim_beside(&ws, &t.id, &ids[1]));
        let w = s.workspace(&ws).unwrap();
        assert_eq!(w.groups.len(), 1, "the split it left is gone");
        assert_eq!(
            w.groups[0].tree,
            split(SplitDir::Row, SIM_RATIO, leaf(&ids[1]), leaf(&t.id))
        );

        let mut groups = w.groups.clone();
        groups.push(group("full", chain(&ids[2..])));
        s.set_groups(&ws, groups.clone()).unwrap();
        assert!(!s.move_sim_beside(&ws, &t.id, &ids[2]), "no room");
        assert!(!s.move_sim_beside(&ws, &t.id, &AgentId("anope".into())));
        assert!(!s.move_sim_beside(&ws, &ids[0], &ids[1]), "no simulator");
        assert_eq!(s.workspace(&ws).unwrap().groups, groups);
    }

    #[test]
    fn a_simulator_opens_alone_when_there_is_no_room_or_no_tab() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 4);
        s.set_groups(&ws, vec![group("g", chain(&ids))]).unwrap();
        s.open_sim(&ws, SIM_A, "x", Some(&ids[0])).unwrap();
        s.open_sim(&ws, SIM_B, "x", Some(&AgentId("anope".into())))
            .unwrap();
        let w = s.workspace(&ws).unwrap();
        assert_eq!((w.sims.len(), w.groups[0].tree.leaves().len()), (2, 4));
        assert!(s
            .open_sim(&WorkspaceId("wnope".into()), SIM_A, "x", None)
            .is_err());
    }

    #[test]
    fn beside_a_subagent_means_beside_its_lead() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 2);
        s.agent_mut(&ids[1]).unwrap().acp = Some(AcpAgentInfo {
            parent_id: Some(ids[0].0.clone()),
            ..Default::default()
        });
        let t = s.open_sim(&ws, SIM_A, "x", Some(&ids[1])).unwrap();
        let w = s.workspace(&ws).unwrap();
        assert_eq!(w.groups[0].tree.leaves(), [&ids[0], &t.id]);
    }

    #[test]
    fn a_split_with_a_simulator_survives_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 1);
        s.open_sim(&ws, SIM_A, "x", Some(&ids[0])).unwrap();
        let groups = s.workspace(&ws).unwrap().groups.clone();
        s.prune_groups();
        assert_eq!(s.workspace(&ws).unwrap().groups, groups);
        // And the owner can move it about.
        s.set_groups(&ws, groups).unwrap();
        s.set_groups(&ws, vec![]).unwrap();
    }

    #[test]
    fn closing_a_simulator_or_its_agent_collapses_the_split() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 2);
        let t = s.open_sim(&ws, SIM_A, "x", Some(&ids[0])).unwrap();
        assert!(s.close_sim(&t.id));
        assert!(!s.close_sim(&t.id));
        assert!(s.workspace(&ws).unwrap().groups.is_empty());
        let t = s.open_sim(&ws, SIM_A, "x", Some(&ids[0])).unwrap();
        s.remove_agent(&ids[0]);
        let w = s.workspace(&ws).unwrap();
        assert!(w.groups.is_empty());
        assert_eq!(w.sims, [t]);
    }

    #[test]
    fn the_picker_changes_a_tabs_device() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 1);
        let t = s.open_sim(&ws, SIM_A, "x", Some(&ids[0])).unwrap();
        s.set_sim_tab(&t.id, SIM_B, "iPad").unwrap();
        let w = s.workspace(&ws).unwrap();
        assert_eq!((w.sims[0].udid.as_str(), &w.sims[0].id), (SIM_B, &t.id));
        assert_eq!(w.sim_choice.last_used.as_deref(), Some(SIM_B));
        s.open_sim(&ws, SIM_A, "x", None).unwrap();
        assert!(s.set_sim_tab(&t.id, SIM_A, "x").is_err(), "it has a tab");
        assert!(s.set_sim_tab(&ids[0], SIM_A, "x").is_err());
    }

    #[test]
    fn which_simulator_opens_first() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, _) = ws_with_agents(&mut s, &d, 0);
        let installed = ["C".to_string(), SIM_A.into(), SIM_B.into()];
        let first = |s: &Store| s.first_sim(&ws, &installed);
        assert_eq!(first(&s).as_deref(), Some("C"), "the first there is");
        assert_eq!(s.first_sim(&ws, &[]), None);
        let mut c = SimChoice {
            last_used: Some(SIM_B.into()),
            ..Default::default()
        };
        s.set_sim_choice(&ws, c.clone()).unwrap();
        assert_eq!(first(&s).as_deref(), Some(SIM_B), "last used");
        c.allowed = vec![sim_ref("gone"), sim_ref(SIM_A)];
        s.set_sim_choice(&ws, c.clone()).unwrap();
        assert_eq!(first(&s).as_deref(), Some(SIM_A), "ticked and installed");
        c.allowed.push(sim_ref(SIM_B));
        c.first = Some(SIM_A.into());
        s.set_sim_choice(&ws, c.clone()).unwrap();
        assert_eq!(first(&s).as_deref(), Some(SIM_A), "opens first");
        c.first = Some("gone".into());
        s.set_sim_choice(&ws, c.clone()).unwrap();
        assert_eq!(first(&s).as_deref(), Some(SIM_B), "that one is deleted");
        c.allowed = vec![sim_ref("gone")];
        c.first = None;
        s.set_sim_choice(&ws, c.clone()).unwrap();
        assert_eq!(first(&s), None, "none of the ticked ones is installed");
        c.first = Some(SIM_A.into());
        assert!(s.set_sim_choice(&ws, c).is_err(), "not ticked");
    }

    #[test]
    fn set_groups_rejects_more_than_four_leaves() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 5);
        assert!(s
            .set_groups(&ws, vec![group("g", chain(&ids[..4]))])
            .is_ok());
        assert!(s.set_groups(&ws, vec![group("g", chain(&ids))]).is_err());
    }

    #[test]
    fn set_groups_rejects_one_leaf_group() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 1);
        assert!(s.set_groups(&ws, vec![group("g", leaf(&ids[0]))]).is_err());
        assert!(s.workspace(&ws).unwrap().groups.is_empty());
    }

    #[test]
    fn set_groups_rejects_agent_in_two_groups() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 3);
        let two = vec![group("g1", chain(&ids[..2])), group("g2", chain(&ids[1..]))];
        assert!(s.set_groups(&ws, two).is_err());
        assert!(
            s.workspace(&ws).unwrap().groups.is_empty(),
            "failed call leaves groups alone"
        );
        // The same agent twice inside one group is also a repeat.
        let dup = vec![group(
            "g",
            split(SplitDir::Col, 0.5, leaf(&ids[0]), leaf(&ids[0])),
        )];
        assert!(s.set_groups(&ws, dup).is_err());
    }

    #[test]
    fn set_groups_rejects_unknown_or_subagent() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 1);
        let ghost = AgentId("ghost".into());
        let bad = vec![group(
            "g",
            split(SplitDir::Row, 0.5, leaf(&ids[0]), leaf(&ghost)),
        )];
        assert!(s.set_groups(&ws, bad).is_err());
        let sub = s.add_acp_subagent(&ws, &ids[0], "sub").unwrap();
        let bad = vec![group(
            "g",
            split(SplitDir::Row, 0.5, leaf(&ids[0]), leaf(&sub)),
        )];
        assert!(s.set_groups(&ws, bad).is_err());
        assert!(s.workspace(&ws).unwrap().groups.is_empty());
    }

    #[test]
    fn set_groups_rejects_ratio_outside_0_1_to_0_9() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 2);
        for bad in [0.05_f32, 0.95, 0.0, 1.0, f32::NAN] {
            let g = vec![group(
                "g",
                split(SplitDir::Row, bad, leaf(&ids[0]), leaf(&ids[1])),
            )];
            assert!(s.set_groups(&ws, g).is_err(), "ratio {bad} accepted");
        }
        for ok in [0.1_f32, 0.5, 0.9] {
            let g = vec![group(
                "g",
                split(SplitDir::Row, ok, leaf(&ids[0]), leaf(&ids[1])),
            )];
            assert!(s.set_groups(&ws, g).is_ok(), "ratio {ok} rejected");
        }
    }

    #[test]
    fn remove_agent_collapses_group_and_dissolves_pair() {
        let d = tempfile::tempdir().unwrap();
        let mut s = store_in(&d);
        let (ws, ids) = ws_with_agents(&mut s, &d, 3);
        s.set_groups(&ws, vec![group("g", chain(&ids))]).unwrap();
        // Three leaves: removing the middle one collapses to a two-leaf group.
        s.remove_agent(&ids[1]).unwrap();
        let groups = &s.workspace(&ws).unwrap().groups;
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups[0].tree,
            split(SplitDir::Row, 0.5, leaf(&ids[0]), leaf(&ids[2]))
        );
        // Two leaves: removing either dissolves the group.
        s.remove_agent(&ids[0]).unwrap();
        assert!(s.workspace(&ws).unwrap().groups.is_empty());
    }

    #[test]
    fn load_prunes_groups_naming_missing_agents() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("store.json");
        let mut s = Store::load(&p).unwrap();
        let (ws, ids) = ws_with_agents(&mut s, &d, 4);
        let sub = s.add_acp_subagent(&ws, &ids[2], "sub").unwrap();
        let ghost = AgentId("ghost".into());
        // Written directly: set_groups would refuse all of these.
        s.workspace_mut(&ws).unwrap().groups = vec![
            group(
                "ok",
                split(SplitDir::Row, 0.5, leaf(&ids[0]), leaf(&ids[1])),
            ),
            // ids[0] is already placed by "ok"; ghost is missing -> group dies.
            group(
                "dup-ghost",
                split(SplitDir::Row, 0.5, leaf(&ids[0]), leaf(&ghost)),
            ),
            // subagent is not allowed, leaving one leaf -> group dies.
            group("sub", split(SplitDir::Row, 0.5, leaf(&sub), leaf(&ids[2]))),
            // Three leaves, ghost missing: prunes to a collapsed pair (ratio clamped).
            group(
                "shrink",
                split(
                    SplitDir::Col,
                    0.5,
                    leaf(&ghost),
                    split(SplitDir::Row, 2.0, leaf(&ids[2]), leaf(&ids[3])),
                ),
            ),
        ];
        s.save().unwrap();
        let loaded = Store::load(&p).unwrap();
        let groups = &loaded.workspace(&ws).unwrap().groups;
        let ids_out: Vec<&str> = groups.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids_out, ["ok", "shrink"]);
        assert_eq!(
            groups[1].tree,
            split(SplitDir::Row, 0.9, leaf(&ids[2]), leaf(&ids[3]))
        );
    }

    #[test]
    fn load_prunes_and_clamps_out_of_range_ratio() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("store.json");
        let mut s = Store::load(&p).unwrap();
        let (ws, ids) = ws_with_agents(&mut s, &d, 2);
        s.workspace_mut(&ws).unwrap().groups = vec![group(
            "g",
            split(SplitDir::Row, 2.0, leaf(&ids[0]), leaf(&ids[1])),
        )];
        s.save().unwrap();
        let loaded = Store::load(&p).unwrap();
        assert_eq!(
            loaded.workspace(&ws).unwrap().groups[0].tree,
            split(SplitDir::Row, 0.9, leaf(&ids[0]), leaf(&ids[1]))
        );
    }

    #[test]
    fn old_state_file_without_groups_loads() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("store.json");
        std::fs::write(
            &p,
            r#"{"workspaces":[{"id":"w1","name":"proj","path":"/tmp/proj","agents":[]}]}"#,
        )
        .unwrap();
        let s = Store::load(&p).unwrap();
        assert_eq!(s.workspaces.len(), 1);
        assert!(s.workspaces[0].groups.is_empty());
    }

    #[test]
    fn groups_serialize_in_documented_shape() {
        let g = group(
            "g1",
            split(
                SplitDir::Col,
                0.25,
                leaf(&AgentId("a".into())),
                leaf(&AgentId("b".into())),
            ),
        );
        let v = serde_json::to_value(&g).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "id": "g1",
                "tree": {
                    "type": "split",
                    "dir": "col",
                    "ratio": 0.25,
                    "a": {"type": "leaf", "agentId": "a"},
                    "b": {"type": "leaf", "agentId": "b"}
                }
            })
        );
        let back: Group = serde_json::from_value(v).unwrap();
        assert_eq!(back, g);
    }

    #[test]
    fn a_store_without_links_loads() {
        let old = r#"{"id":"w1","name":"a","path":"/tmp/a","agents":[]}"#;
        let w: Workspace = serde_json::from_str(old).unwrap();
        assert_eq!(w.link, None);
        assert!(w.unlinked.is_empty());
    }

    fn a_link(remote_id: &str, remote_workspace_id: &str) -> WorkspaceLink {
        WorkspaceLink {
            remote_id: remote_id.into(),
            remote_name: format!("{remote_id} box"),
            remote_workspace_id: remote_workspace_id.into(),
            remote_path: "/home/sam/code".into(),
            auto_bring_in: false,
            push_after: false,
            new_on_remote: false,
            share_settings: false,
            numbered: false,
            undo: None,
            skip_tip: None,
        }
    }

    #[test]
    fn unlinking_remembers_the_pair_until_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("store.json");
        let mut store = Store::load(&file).unwrap();
        let (id, _) = store.add_workspace("a", dir.path()).unwrap();
        store.set_link(&id, Some(a_link("devbox", "w9"))).unwrap();
        store.set_link(&id, None).unwrap();
        let want = vec![UnlinkedPair {
            remote_id: "devbox".into(),
            remote_name: "devbox box".into(),
            remote_workspace_id: "w9".into(),
        }];
        assert_eq!(store.workspace(&id).unwrap().unlinked, want);
        store.save().unwrap();
        let mut again = Store::load(&file).unwrap();
        assert_eq!(again.workspace(&id).unwrap().unlinked, want);
        again.forget_unlinked(&id, "devbox", "w9").unwrap();
        assert!(again.workspace(&id).unwrap().unlinked.is_empty());
        again.forget_unlinked(&id, "devbox", "w9").unwrap();
        assert!(again
            .forget_unlinked(&WorkspaceId("nope".into()), "devbox", "w9")
            .is_err());
    }

    #[test]
    fn changing_a_links_settings_remembers_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(&dir.path().join("store.json")).unwrap();
        let (id, _) = store.add_workspace("a", dir.path()).unwrap();
        store.set_link(&id, Some(a_link("devbox", "w9"))).unwrap();
        let mut changed = a_link("devbox", "w9");
        changed.push_after = true;
        store.set_link(&id, Some(changed)).unwrap();
        assert!(store.workspace(&id).unwrap().unlinked.is_empty());
    }

    #[test]
    fn linking_the_same_pair_again_forgets_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::load(&dir.path().join("store.json")).unwrap();
        let (id, _) = store.add_workspace("a", dir.path()).unwrap();
        store.set_link(&id, Some(a_link("devbox", "w9"))).unwrap();
        store.set_link(&id, None).unwrap();
        store.set_link(&id, Some(a_link("devbox", "w9"))).unwrap();
        assert!(store.workspace(&id).unwrap().unlinked.is_empty());

        // Linking a different pair keeps the first one remembered.
        store.set_link(&id, Some(a_link("other", "w1"))).unwrap();
        let left = &store.workspace(&id).unwrap().unlinked;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].remote_id, "devbox");
        assert_eq!(left[0].remote_workspace_id, "w9");
    }

    #[test]
    fn a_link_survives_save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("store.json");
        let mut store = Store::load(&file).unwrap();
        let (id, _) = store.add_workspace("a", dir.path()).unwrap();
        let link = WorkspaceLink {
            remote_id: "devbox".into(),
            remote_name: "devbox".into(),
            remote_workspace_id: "w9".into(),
            remote_path: "/home/sam/code".into(),
            auto_bring_in: true,
            push_after: false,
            new_on_remote: false,
            share_settings: false,
            numbered: false,
            undo: Some(LinkUndo {
                before: "a".repeat(40),
                after: "b".repeat(40),
                tickets: 2,
            }),
            skip_tip: None,
        };
        store.set_link(&id, Some(link.clone())).unwrap();
        store.save().unwrap();
        let again = Store::load(&file).unwrap();
        assert_eq!(again.workspace(&id).unwrap().link, Some(link));
    }
}
