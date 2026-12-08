//! hmux's "Claude" tab: an ACP client driving `claude-agent-acp` over stdio
//! (see `docs/superpowers/specs/2026-11-30-hmux-claude-acp-tab-design.md`
//! and `docs/acp-claude-spike.md`).
//!
//! One adapter process per Claude tab, started lazily by the tab's first
//! prompt. A reader thread per process turns the adapter's JSON-RPC lines
//! into conversation blocks, tab states and agent statuses. Statuses go
//! through the hook pipeline ([`handle_msg_with`]) as synthetic events, so
//! a Claude tab gets the same Running / Needs you / Done rules, banners and
//! focus handling as a Claude Code tab. Conversation text is never logged.

pub mod app;
pub mod auth;
pub mod bg_tasks;
pub mod blocks;
pub mod cursor_auth;
pub mod cursor_models;
mod elicit;
pub mod host;
pub mod launch;
pub mod mcp;
pub mod notes;
pub mod subagents;
pub mod teams;
pub mod worktree;

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use hmux_core::hook_event::{HookEvent, HookMessage};
use hmux_core::ids::AgentId;
use hmux_core::store::Status;
use serde::Serialize;
use serde_json::{json, Value};

use crate::app_state::{lock, now_ms, CoreState};
use crate::eventlog;
use crate::hooks_runtime::{handle_msg_with, EventSink};
pub use blocks::{Block, ChatBlock, Conversation};
pub use elicit::{FieldKind, QuestionField, QuestionOption};
pub use launch::LaunchError;
pub use notes::Origin;
use notes::TurnKind;
pub(crate) use subagents::random_token;
pub use subagents::SpawnOpts;

/// ACP's "authentication required" error code.
const AUTH_REQUIRED: i64 = -32000;
/// How much of the adapter's stderr a crash report keeps.
const STDERR_TAIL: usize = 4096;
/// A tmux host whose connection keeps dropping (while its session lives) is
/// reconnected this many times within [`REATTACH_WINDOW`], then given up on.
const MAX_REATTACHES: u32 = 3;
const REATTACH_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

/// One option on a permission card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PermissionOption {
    pub id: String,
    pub label: String,
    /// `allow_once`, `allow_always`, `reject_once`, `reject_always`.
    pub kind: String,
}

/// What an open card is answered with when the turn is cancelled.
fn cancelled_result(card: &AcpTabState) -> Value {
    match card {
        AcpTabState::Question { .. } => json!({"action": "cancel"}),
        _ => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// The owner's answer to a question card.
#[derive(Debug, Clone, PartialEq)]
pub enum QuestionAnswer {
    /// Submit: the filled fields (`{key: value}`; nothing is required).
    Accept(Value),
    /// Skip: Claude is told the owner skipped it.
    Decline,
}

/// Where a Claude tab is, for its view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AcpTabState {
    NotStarted,
    Starting,
    Ready,
    Running,
    Permission {
        request_id: String,
        title: String,
        options: Vec<PermissionOption>,
    },
    /// Claude asks the owner something (`elicitation/create`, form mode).
    Question {
        request_id: String,
        message: String,
        fields: Vec<QuestionField>,
    },
    NotLoggedIn,
    ClaudeNotInstalled,
    CursorNotInstalled,
    Crashed {
        stderr_tail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpError {
    /// A turn is running, starting, or waiting on a permission card.
    Busy,
    UnknownAgent,
    NoSuchPermission,
    /// An answer that doesn't fit the open question (names the field).
    BadAnswer(String),
    /// That queued message was already sent or removed.
    NotQueued,
    /// A rollover brief with no text.
    Empty,
    /// A subagent name that matches more than one subagent of the lead.
    AmbiguousSubagent,
    /// The subagent's adapter died before its turn ended.
    SubagentCrashed,
    /// The wait was cancelled with the lead's turn.
    Cancelled,
    /// The subagent was stopped (its tab closed, its adapter restarted) mid-turn.
    SubagentStopped,
    /// The wait ran out of time; the subagent is still working.
    WaitTimedOut,
    /// The owner typed to the lead, so its wait was ended early (nothing was cancelled).
    Released,
    /// A teammate was asked for while Agent teams are off in Settings.
    TeamsOff,
    /// The tab's agent (Cursor) has no subagents or teams.
    NotSupported,
    /// The teammate is stopped: only the lead (or the owner) starts it again.
    MemberStopped(String),
    /// A shared-task change was refused.
    Task(String),
    /// The adapter doesn't offer this model (or has no model option yet).
    ModelUnavailable(String),
    Io(String),
}

impl std::fmt::Display for AcpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcpError::Busy => write!(f, "Claude is busy"),
            AcpError::UnknownAgent => write!(f, "not a Claude tab"),
            AcpError::NoSuchPermission => write!(f, "that permission request is no longer open"),
            AcpError::BadAnswer(field) => {
                write!(f, "the answer doesn't match the question ({field})")
            }
            AcpError::NotQueued => write!(f, "that message is no longer queued"),
            AcpError::Empty => write!(f, "the brief is empty"),
            AcpError::AmbiguousSubagent => {
                write!(f, "more than one subagent has that name; use its id")
            }
            AcpError::SubagentCrashed => write!(f, "the subagent's adapter stopped"),
            AcpError::Cancelled => write!(f, "cancelled"),
            AcpError::SubagentStopped => write!(f, "the subagent was stopped before it finished"),
            AcpError::WaitTimedOut => write!(f, "the subagent is still working"),
            AcpError::Released => write!(f, "the user sent a message, so the wait ended"),
            AcpError::TeamsOff => write!(f, "Agent teams are off in Settings"),
            AcpError::NotSupported => write!(f, "this agent doesn't support subagents or teams"),
            AcpError::MemberStopped(n) => write!(f, "\"{n}\" is stopped; ask the lead"),
            AcpError::Task(e) => write!(f, "{e}"),
            AcpError::ModelUnavailable(m) => {
                write!(f, "the model {m} is not available for this tab")
            }
            AcpError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AcpError {}

/// The first prompt of a rolled-over session: the brief, then a request to wait.
/// The assistant's top-level text since the last user prompt, joined; `None`
/// when that turn wrote none (never an earlier turn's reply).
pub fn reply_since_last_prompt(blocks: &[ChatBlock]) -> Option<String> {
    let start = blocks
        .iter()
        .rposition(|b| matches!(b.block, Block::Prompt { .. }))
        .map_or(0, |i| i + 1);
    let parts: Vec<&str> = blocks[start..]
        .iter()
        .filter(|b| b.parent.is_none())
        .filter_map(|b| match &b.block {
            Block::Text { text } if !text.trim().is_empty() => Some(text.trim()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n\n"))
    }
}

pub fn seed_prompt(brief: &str) -> String {
    format!(
        "This continues an earlier session that was rolled over to save context. Brief from that session:\n\n{}\n\nReply in one line that you're ready, then wait for my next instruction.",
        brief.trim()
    )
}

#[cfg(test)]
mod seed_tests {
    use super::{reply_since_last_prompt, seed_prompt, Block, ChatBlock};

    fn cb(block: Block, parent: Option<&str>) -> ChatBlock {
        ChatBlock {
            block,
            parent: parent.map(String::from),
            diff: None,
        }
    }
    fn text(t: &str) -> ChatBlock {
        cb(Block::Text { text: t.into() }, None)
    }
    fn prompt(t: &str) -> ChatBlock {
        cb(Block::Prompt { text: t.into() }, None)
    }

    #[test]
    fn reply_is_the_top_level_text_after_the_last_prompt_joined() {
        let blocks = [
            prompt("a"),
            text("old"),
            prompt("brief?"),
            text("one"),
            cb(
                Block::ToolUse {
                    id: "t".into(),
                    name: "n".into(),
                    arg: String::new(),
                    ts_ms: None,
                },
                None,
            ),
            text("two"),
        ];
        assert_eq!(
            reply_since_last_prompt(&blocks).as_deref(),
            Some("one\n\ntwo")
        );
    }

    #[test]
    fn a_turn_with_no_text_has_no_reply_not_the_previous_one() {
        let blocks = [prompt("a"), text("old"), prompt("brief?")];
        assert_eq!(reply_since_last_prompt(&blocks), None);
    }

    #[test]
    fn subagent_text_is_not_the_reply() {
        let blocks = [
            prompt("brief?"),
            cb(Block::Text { text: "sub".into() }, Some("tool-1")),
            text("mine"),
        ];
        assert_eq!(reply_since_last_prompt(&blocks).as_deref(), Some("mine"));
    }

    #[test]
    fn seed_prompt_wraps_brief() {
        let s = seed_prompt("  Goal: ship it \n");
        assert!(s.contains("Goal: ship it"));
        assert!(s.contains("you're ready"));
    }
}

/// A message typed while Claude was busy, sent when the turn ends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcpQueued {
    pub id: u64,
    pub text: String,
    /// Attached files (absolute paths).
    pub files: Vec<String>,
    /// Who sent it (a subagent's tab can be fed by its lead or its owner).
    #[serde(skip)]
    pub origin: Origin,
    /// Already in Claude Code's own queue: Claude takes it in at its next step.
    /// It can't be edited or removed any more.
    pub sent: bool,
}

/// A slash command the adapter advertises (`available_commands_update`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcpCommand {
    pub name: String,
    pub description: String,
    /// What to type after the name (`input.hint`).
    pub hint: Option<String>,
}

impl AcpCommand {
    /// Parse one `availableCommands[]` entry; none without a name.
    fn parse(v: &Value) -> Option<AcpCommand> {
        Some(AcpCommand {
            name: v.get("name")?.as_str()?.to_string(),
            description: v
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            hint: v
                .pointer("/input/hint")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

/// One choice of a session config option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcpConfigChoice {
    pub value: String,
    pub name: String,
}

/// A session config option the adapter reports (`configOptions[]`): the
/// model (`category` "model"), effort ("thought_level"), and others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcpConfigOption {
    pub id: String,
    pub name: String,
    pub category: Option<String>,
    pub current: String,
    pub options: Vec<AcpConfigChoice>,
}

impl AcpConfigOption {
    /// Parse one select option; none without an id, a current value, or choices.
    fn parse(v: &Value) -> Option<AcpConfigOption> {
        if v.get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t != "select")
        {
            return None;
        }
        let options: Vec<AcpConfigChoice> = v
            .get("options")?
            .as_array()?
            .iter()
            .filter_map(|o| {
                let value = o.get("value")?.as_str()?.to_string();
                let name = o
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(&value)
                    .to_string();
                Some(AcpConfigChoice { value, name })
            })
            .collect();
        Some(AcpConfigOption {
            id: v.get("id")?.as_str()?.to_string(),
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            category: v
                .get("category")
                .and_then(Value::as_str)
                .map(str::to_string),
            current: v.get("currentValue")?.as_str()?.to_string(),
            options,
        })
    }

    fn parse_all(v: &Value) -> Option<Vec<AcpConfigOption>> {
        Some(
            v.as_array()?
                .iter()
                .filter_map(AcpConfigOption::parse)
                .collect(),
        )
    }
}

/// What the runtime tells the UI.
pub trait AcpSink: Send + Sync {
    /// Blocks from index `from` on were added or changed.
    fn blocks_changed(&self, agent_id: &str, from: usize);
    fn state_changed(&self, agent_id: &str, state: &AcpTabState);
    /// The adapter advertised a new list of slash commands.
    fn commands_changed(&self, agent_id: &str, commands: &[AcpCommand]);
    /// The adapter reported new session config options (model, effort, ...).
    fn config_changed(&self, agent_id: &str, options: &[AcpConfigOption]);
    /// The adapter refused a `session/set_config_option`.
    fn config_error(&self, agent_id: &str, message: &str);
    /// A one-line note for the tab's notice line (as `acp-notice`).
    fn notice(&self, _agent_id: &str, _message: &str) {}
    /// The agent's context-window usage changed (as `agent-model`).
    fn context_changed(&self, ev: crate::agent_model::AgentModelEvent);
    /// The agent's status changed (as `agent-status`).
    fn agent_status(&self, agent_id: &str, status: Status);
    /// A mode pick was saved as the default for Claude tabs (as `settings-changed`).
    fn settings_changed(&self, settings: &hmux_core::settings::Settings);
    /// The tab's queue of messages waiting for the turn to end changed.
    fn queue_changed(&self, agent_id: &str, queue: &[AcpQueued]);
    /// The set or state of the lead's subagents changed (the view asks again).
    fn subagents_changed(&self, lead_id: &str);
    /// A tab's background tasks changed (started, ended, stopping).
    fn bg_tasks_changed(&self, _agent_id: &str) {}
    /// An alert should show as an in-app toast (as `agent-toast`).
    fn agent_toast(&self, _event: crate::hooks_runtime::AgentToastEvent) {}
    /// Re-read the real window state into `core.view.app_active` before an
    /// alert picks banner or toast (the app sink asks the window).
    fn refresh_view(&self, _core: &CoreState) {}
    /// A top-level tab's prompt turn finished (`cancelled`: it was stopped, not
    /// completed). Runs outside every runtime lock, in order with other events.
    fn turn_ended(&self, _agent_id: &str, _cancelled: bool) {}
    /// A top-level tab started waiting on a permission card.
    fn permission_opened(&self, _agent_id: &str) {}
    /// The permission card is gone (answered, cancelled, or the turn ended).
    fn permission_closed(&self, _agent_id: &str) {}
    /// The adapter exited on its own (`error`: its last stderr, when it crashed).
    fn tab_exited(&self, _agent_id: &str, _error: Option<&str>) {}
}

/// A started adapter: its pipes and a way to end it.
pub struct Spawned {
    pub stdin: Box<dyn Write + Send>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Box<dyn Read + Send>,
    pub kill: Box<dyn FnMut() + Send>,
    /// True when the adapter lives in a tmux host session that outlives this
    /// process (see `host`); false for a plain child.
    pub persistent: bool,
    /// The adapter's pid as the host reported it (0 for a plain child): a
    /// reconnect to the same host sees the same pid.
    pub host_pid: u32,
}

/// Starts the adapter for an agent in a folder.
/// The third argument is the tab's ACP agent (`"claude"` or `"cursor"`).
pub type Launcher = Arc<dyn Fn(&str, &Path, &str) -> Result<Spawned, LaunchError> + Send + Sync>;

/// Reconnects to an agent's still-running adapter (a tmux host); `None` when
/// there is none. The connection's stdout replays the host's log first.
pub type Attacher = Arc<dyn Fn(&str) -> Option<Spawned> + Send + Sync>;

/// Ends an agent's tmux host (and removes its files) when hmux has no
/// connection to it: one never reconnected, or lost.
pub type Killer = Arc<dyn Fn(&str) + Send + Sync>;

/// How much of a tmux host's log a connection had handled when it dropped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Seen {
    /// `>` lines, replayed and live.
    out: u64,
    /// Log lines (`<` and `>`) of the replay, up to its live marker.
    log: u64,
}

/// Where a connection's reader picks up the host's log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Resume {
    /// A new connection: everything in the replay is new to the tab.
    Fresh,
    /// A reconnect of a live tab: its own `<` lines and the first `out` `>`
    /// lines were handled already; the rest is live.
    Live { out: u64 },
    /// A reconnect of a tab still rebuilding quietly: the first `seen.log`
    /// log lines were handled already; the rest is rebuilt quietly as before.
    Replay { seen: Seen },
}

/// What an outstanding request of ours was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Initialize,
    New,
    Load,
    SetMode,
    SetConfig,
    /// Setting a remembered model/effort at session start (not a user pick).
    ApplyConfig,
    Prompt,
    /// A `_session/steering` request (its own JSON-RPC id): a message for the
    /// turn already running, kept in `Tab::steers` until the adapter answers.
    Steer(u64),
    /// A prompt sent mid-turn into Claude Code's own queue (its JSON-RPC id), not
    /// taken in yet; it becomes `Prompt` when Claude takes it in (`Tab::waiting`).
    Queued(u64),
}

struct Conn {
    gen: u64,
    stdin: Box<dyn Write + Send>,
    kill: Box<dyn FnMut() + Send>,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    load_supported: bool,
    /// The adapter takes `_session/steering`: a message typed mid-turn joins the
    /// running turn instead of waiting for it to end.
    steering: bool,
    /// The adapter takes a prompt sent mid-turn into Claude Code's own queue
    /// (`claudeCode.promptQueueing`), which folds it in at Claude's next step.
    prompt_queueing: bool,
    /// Our own stop: the reader's EOF is not a crash.
    stopping: bool,
    /// The adapter outlives hmux (a tmux host): quitting detaches instead of killing.
    persistent: bool,
    /// The host's adapter pid (see [`Spawned::host_pid`]).
    host_pid: u32,
}

#[derive(Default)]
struct Tab {
    state: Option<AcpTabState>,
    conv: Conversation,
    /// Shell commands Claude left running in the background (see [`bg_tasks`]).
    bg: bg_tasks::BgTasks,
    conn: Option<Conn>,
    /// A prompt typed while the adapter starts, sent once it is ready.
    queued: Option<(String, Vec<String>)>,
    /// Open permission requests, oldest first: JSON-RPC id and the card.
    /// The view shows the first; parallel tool calls can ask at once.
    permissions: VecDeque<(Value, AcpTabState)>,
    stderr: VecDeque<u8>,
    /// Slash commands the adapter advertised; kept across stop/restart.
    commands: Vec<AcpCommand>,
    /// Session config options (model, effort, ...); kept across stop/restart.
    config: Vec<AcpConfigOption>,
    /// A reload was asked for mid-turn: do it once the turn has ended.
    reload_after_turn: bool,
    /// A mode or effort pick (category, value, remember) awaiting the adapter's
    /// answer, oldest first (one entry per request in flight, `None` for any
    /// other option). Once accepted it becomes the tab's start pick (so a
    /// reload keeps it) and, when `remember`, the saved default.
    picks: VecDeque<Option<(String, String, bool)>>,
    /// Picks made mid-turn (config id, value, remember): sent when the turn ends.
    held_picks: Vec<(String, String, bool)>,
    /// Messages typed mid-turn, oldest first; the next goes out when a turn
    /// ends. Kept across stop, crash and restart.
    queue: VecDeque<AcpQueued>,
    next_queued_id: u64,
    /// The user stopped the turn: leave the queue waiting when it ends.
    hold_queue: bool,
    /// Messages sent into the running turn (`_session/steering`) the adapter
    /// hasn't answered yet, by request id, with how the transcript shows them.
    steers: HashMap<u64, (AcpQueued, String)>,
    /// Prompts sent mid-turn that Claude hasn't taken in yet, oldest first, by
    /// request id: shown in the queue (as sent) until it does.
    waiting: VecDeque<(u64, AcpQueued)>,
    /// The next adapter start makes a new session even if one is stored
    /// (a rollover); the stored id is replaced only when that session exists.
    force_new: bool,
    /// An auto-compact was sent and the context hasn't dropped below the
    /// threshold since: don't try again until it has.
    auto_compact_blocked: bool,
    /// Which remembered picks the current session start already tried.
    apply_model_tried: bool,
    apply_effort_tried: bool,
    /// This Cursor session is brand new (not `session/load`ed): the saved
    /// Cursor model may be applied to it.
    cursor_defaults: bool,
    /// Skip the auto-compact after the next turn (the handoff brief turn).
    skip_auto_compact: bool,
    /// The lead's agent id when this tab is a subagent.
    parent: Option<String>,
    /// This subagent is a teammate (adopted from the store like `parent`).
    teammate: bool,
    /// Who started the turn in progress (subagent tabs).
    turn_origin: Option<Origin>,
    /// Who started the prompt about to be sent; consumed by `send_prompt`.
    next_origin: Option<Origin>,
    /// Who sent `queued`, the prompt waiting for the adapter to start.
    queued_origin: Origin,
    /// What the prompt about to be sent is, when not an ordinary turn.
    next_kind: Option<TurnKind>,
    /// The owner typed to this subagent (it then stays open; see `subagents::tidy`).
    owner_touched: bool,
    /// The owner stopped this tab: wake-ups must not start it again by themselves.
    owner_stopped: bool,
    /// Reconnected after an hmux restart: the lead's per-session MCP token died with the
    /// old process, unless the host's log gave it back (see `recover_token`).
    reconnected: bool,
    /// Mode, model and effort copied from the lead at spawn; used instead of
    /// the saved defaults when the session starts.
    start_picks: Option<subagents::StartPicks>,
    /// Replaying a reconnected adapter's log (until `{"live":true}`): rebuild the
    /// tab, but send nothing and announce nothing; it all happened while hmux was closed.
    quiet: bool,
    /// The generation of the adapter launch in flight (launched without the tabs
    /// lock); a launch that no longer matches when it finishes is ended.
    launching: Option<u64>,
    /// The host dropped the connection while its session lives: reconnecting.
    /// Input waits (as during a replay) until the connection is live again.
    reattaching: bool,
    /// Recent reconnects after dropped connections (see [`MAX_REATTACHES`]).
    reattaches: u32,
    last_reattach: Option<std::time::Instant>,
}

impl Tab {
    fn state(&self) -> AcpTabState {
        self.state.clone().unwrap_or(AcpTabState::NotStarted)
    }
}

/// A status change the runtime makes. Effects run in the order they were made, and
/// never while their thread holds a runtime lock (see [`AcpRuntime::run_effects`]).
enum Effect {
    /// A synthetic hook event through the hook pipeline (status, alerts, focus rules).
    Hook(HookMessage),
    /// A status set directly (roll-ups, reconnects); `if_changed` skips a set to the
    /// status the agent already has when the effect runs.
    Status {
        agent_id: String,
        status: Status,
        why: &'static str,
        if_changed: bool,
    },
    /// A tab event for the ticket board (see [`AcpSink::turn_ended`]).
    Ticket(TicketNote),
}

/// A top-level tab event the sink hears about, after the runtime locks are released.
enum TicketNote {
    TurnEnded {
        agent_id: String,
        cancelled: bool,
    },
    PermissionOpened(String),
    PermissionClosed(String),
    TabExited {
        agent_id: String,
        error: Option<String>,
    },
}

thread_local! {
    /// How many runtime locks (tabs, roll-up, launch) this thread holds right now.
    static HELD: Cell<u32> = const { Cell::new(0) };
}

/// The guard of a runtime lock (tabs, roll-up, launch). While a thread holds one, the
/// effects it makes wait; they run once it releases its last one. An effect refreshes
/// the view first, which in the app waits for the main thread, and the main thread
/// takes these locks itself (startup's reconnect and sweep): waiting on it with one
/// held is a deadlock.
pub(crate) struct Held<'a, T> {
    guard: Option<MutexGuard<'a, T>>,
    rt: &'a AcpRuntime,
}

impl<T> Deref for Held<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.guard.as_ref().expect("held until dropped")
    }
}

impl<T> DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.guard.as_mut().expect("held until dropped")
    }
}

impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        // The lock is released before the effects run.
        drop(self.guard.take());
        let left = HELD.with(|h| {
            let n = h.get().saturating_sub(1);
            h.set(n);
            n
        });
        if left == 0 {
            self.rt.run_effects();
        }
    }
}

struct Inner {
    core: Arc<CoreState>,
    sink: Arc<dyn AcpSink>,
    launcher: Launcher,
    attacher: Mutex<Option<Attacher>>,
    killer: Mutex<Option<Killer>>,
    tabs: Mutex<HashMap<String, Tab>>,
    next_gen: Mutex<u64>,
    /// One launch or reconnect at a time per agent (taken without the tabs lock).
    launch_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    subs: subagents::Shared,
    /// Status changes waiting to run, oldest first (see [`Effect`]).
    effects: Mutex<VecDeque<Effect>>,
    /// Held by the one thread running effects (they run one at a time, in order).
    effects_running: Mutex<()>,
}

/// The ticket board's side of the `ticket_*` MCP tools (see `tickets::tools`).
pub trait TicketTools: Send + Sync {
    /// True when this agent is working a ticket (it has an active run).
    fn is_ticket_agent(&self, agent_id: &str) -> bool;
    /// Run one `ticket_*` tool for `agent_id`; may block (ask, submit).
    fn call(&self, agent_id: &str, tool: &str, args: &Value) -> Result<String, String>;
    /// True when this agent ever worked a ticket, ended or not: such a tab
    /// never gets the `board_*` tools.
    fn has_ticket_history(&self, agent_id: &str) -> bool;
    /// True when this agent is the read-only reviewer of a ticket in review.
    fn is_reviewer_agent(&self, _agent_id: &str) -> bool {
        false
    }
    /// Run one `review_*` tool for reviewer tab `agent_id`.
    fn review_call(&self, _agent_id: &str, _tool: &str, _args: &Value) -> Result<String, String> {
        Err("review tools are not available here".into())
    }
    /// The tool patterns a reviewer tab may use without a card (the rest of
    /// its commands ask the owner), on top of hmux's own tools.
    fn reviewer_allowed_tools(&self, _agent_id: &str) -> Vec<String> {
        Vec::new()
    }
    /// Run one `board_*` tool for chat tab `agent_id` on its project; the
    /// asking ones block until the owner answers.
    fn board_call(
        &self,
        agent_id: &str,
        project: &str,
        tool: &str,
        args: &Value,
    ) -> Result<String, String>;
}

/// Every Claude tab's adapter connection and conversation.
#[derive(Clone)]
pub struct AcpRuntime(Arc<Inner>);

/// [`EventSink`] over an [`AcpSink`], for the hook pipeline.
struct StatusSink<'a>(&'a dyn AcpSink);
impl EventSink for StatusSink<'_> {
    fn agent_status(&mut self, agent_id: &str, status: Status, _claude_active: bool) {
        self.0.agent_status(agent_id, status);
    }
    fn agent_toast(&mut self, event: crate::hooks_runtime::AgentToastEvent) {
        self.0.agent_toast(event);
    }
}

fn line(v: &Value) -> String {
    let mut s = v.to_string();
    s.push('\n');
    s
}

impl AcpRuntime {
    pub fn new(core: Arc<CoreState>, sink: Arc<dyn AcpSink>, launcher: Launcher) -> AcpRuntime {
        let rt = AcpRuntime(Arc::new(Inner {
            core,
            sink,
            launcher,
            attacher: Mutex::new(None),
            killer: Mutex::new(None),
            tabs: Mutex::new(HashMap::new()),
            next_gen: Mutex::new(0),
            launch_locks: Mutex::new(HashMap::new()),
            subs: Default::default(),
            effects: Mutex::new(VecDeque::new()),
            effects_running: Mutex::new(()),
        }));
        // Idle subagents are stopped on a clock too (nothing else may happen when their
        // grace runs out); the thread ends with the runtime.
        let weak = Arc::downgrade(&rt.0);
        std::thread::spawn(move || loop {
            std::thread::sleep(subagents::TIDY_TICK);
            match weak.upgrade() {
                Some(inner) => AcpRuntime(inner).tidy_due(),
                None => break,
            }
        });
        // Background tasks end when nothing holds their output open any more.
        let weak = Arc::downgrade(&rt.0);
        std::thread::spawn(move || loop {
            std::thread::sleep(bg_tasks::POLL_TICK);
            match weak.upgrade() {
                Some(inner) => AcpRuntime(inner).bg_poll(),
                None => break,
            }
        });
        rt
    }

    /// Take a runtime lock (see [`Held`]).
    pub(crate) fn held<'a, T>(&'a self, m: &'a Mutex<T>) -> Held<'a, T> {
        let guard = lock(m);
        HELD.with(|h| h.set(h.get() + 1));
        Held {
            guard: Some(guard),
            rt: self,
        }
    }

    /// The tabs lock (see [`Held`]).
    fn tabs(&self) -> Held<'_, HashMap<String, Tab>> {
        self.held(&self.0.tabs)
    }

    /// Queue a status change and run it now unless this thread holds a runtime lock.
    fn effect(&self, e: Effect) {
        lock(&self.0.effects).push_back(e);
        self.run_effects();
    }

    /// Set an agent's status directly, in order with the hook events (see [`Effect`]).
    pub(super) fn set_status(
        &self,
        agent_id: &str,
        status: Status,
        why: &'static str,
        if_changed: bool,
    ) {
        self.effect(Effect::Status {
            agent_id: agent_id.to_string(),
            status,
            why,
            if_changed,
        });
    }

    /// Run the queued effects, oldest first, unless this thread holds a runtime lock
    /// (its last release runs them). One thread runs them at a time; a caller that finds
    /// one running leaves its effects to it, so it never waits (the runner may be waiting
    /// on the main thread, and this may be the main thread).
    fn run_effects(&self) {
        if HELD.with(Cell::get) > 0 {
            return;
        }
        loop {
            {
                let _one = match self.0.effects_running.try_lock() {
                    Ok(g) => g,
                    Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => return,
                };
                loop {
                    let Some(e) = lock(&self.0.effects).pop_front() else {
                        break;
                    };
                    self.apply_effect(e);
                }
            }
            // An effect queued while the runner was finishing: run it (nobody else will).
            if lock(&self.0.effects).is_empty() {
                return;
            }
        }
    }

    fn apply_effect(&self, e: Effect) {
        let mut sink = StatusSink(&*self.0.sink);
        match e {
            Effect::Hook(msg) => {
                // The window state is refreshed first, as the terminal hook path does.
                self.0.sink.refresh_view(&self.0.core);
                handle_msg_with(&self.0.core, msg, &mut sink, &|_| true);
            }
            Effect::Status {
                agent_id,
                status,
                why,
                if_changed,
            } => {
                if if_changed
                    && lock(&self.0.core.store)
                        .agent(&AgentId(agent_id.clone()))
                        .map(|a| a.status)
                        == Some(status)
                {
                    return;
                }
                let _ = self
                    .0
                    .core
                    .set_status_direct(&agent_id, status, why, &mut sink);
            }
            Effect::Ticket(note) => match note {
                TicketNote::TurnEnded {
                    agent_id,
                    cancelled,
                } => {
                    // A turn that ends while the agent's own background command
                    // (a test run) still goes is the agent waiting, not stopping:
                    // the board would nudge it and then block its ticket. Claude
                    // Code starts a new turn when the command finishes.
                    if cancelled || self.bg_running(&agent_id) == 0 {
                        self.0.sink.turn_ended(&agent_id, cancelled)
                    }
                }
                TicketNote::PermissionOpened(id) => self.0.sink.permission_opened(&id),
                TicketNote::PermissionClosed(id) => self.0.sink.permission_closed(&id),
                TicketNote::TabExited { agent_id, error } => {
                    self.0.sink.tab_exited(&agent_id, error.as_deref())
                }
            },
        }
    }

    fn next_gen(&self) -> u64 {
        let mut g = lock(&self.0.next_gen);
        *g += 1;
        *g
    }

    /// The agent's launch/reconnect lock. Never taken with the tabs lock held.
    fn launch_lock(&self, agent_id: &str) -> Arc<Mutex<()>> {
        lock(&self.0.launch_locks)
            .entry(agent_id.to_string())
            .or_default()
            .clone()
    }

    /// The tab's state.
    pub fn state(&self, agent_id: &str) -> AcpTabState {
        self.tabs()
            .get(agent_id)
            .map(Tab::state)
            .unwrap_or(AcpTabState::NotStarted)
    }

    /// The slash commands the tab's adapter advertised.
    pub fn commands(&self, agent_id: &str) -> Vec<AcpCommand> {
        self.tabs()
            .get(agent_id)
            .map(|t| t.commands.clone())
            .unwrap_or_default()
    }

    /// The session config options the tab's adapter reported.
    pub fn config(&self, agent_id: &str) -> Vec<AcpConfigOption> {
        self.tabs()
            .get(agent_id)
            .map(|t| t.config.clone())
            .unwrap_or_default()
    }

    /// The mode, model and effort the tab's next session starts with (a ticket's
    /// config), in place of Settings' saved ones. Does not start the adapter.
    pub fn set_start_picks(&self, agent_id: &str, picks: subagents::StartPicks) {
        self.tabs()
            .entry(agent_id.to_string())
            .or_default()
            .start_picks = Some(picks);
    }

    /// One start pick (`model`, `thought_level` or `mode`) made in a tab's
    /// footer before its adapter has started; the others stay as they were.
    pub fn set_start_pick(
        &self,
        agent_id: &str,
        category: &str,
        value: &str,
    ) -> Result<(), AcpError> {
        let mut tabs = self.tabs();
        let tab = tabs.entry(agent_id.to_string()).or_default();
        if tab.conn.is_some() {
            return Err(AcpError::Busy);
        }
        let picks = tab.start_picks.get_or_insert_with(Default::default);
        let slot = match category {
            "model" => &mut picks.model,
            "thought_level" => &mut picks.effort,
            "mode" => &mut picks.mode,
            _ => return Err(AcpError::UnknownAgent),
        };
        *slot = Some(value.to_string());
        Ok(())
    }

    /// Ask the adapter to set a config option (model, effort). The new list
    /// arrives with the response and as a `config_option_update`. `remember`:
    /// an accepted mode or effort also becomes the saved default (a keyboard
    /// cycle passes false so stepping through values doesn't rewrite it).
    pub fn set_config(
        &self,
        agent_id: &str,
        config_id: &str,
        value: &str,
        remember: bool,
    ) -> Result<(), AcpError> {
        let sid = self.session_id(agent_id).ok_or(AcpError::UnknownAgent)?;
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id).ok_or(AcpError::UnknownAgent)?;
        match tab.state() {
            AcpTabState::Starting => return Err(AcpError::Busy),
            _ if tab.quiet || tab.reattaching => return Err(AcpError::Busy),
            AcpTabState::Running
            | AcpTabState::Permission { .. }
            | AcpTabState::Question { .. } => {
                // Mid-turn: the pick waits (the latest per option) and goes out when the turn ends.
                tab.held_picks.retain(|(id, _, _)| id != config_id);
                tab.held_picks
                    .push((config_id.to_string(), value.to_string(), remember));
                return Ok(());
            }
            _ => {}
        }
        self.send_pick(tab, &sid, config_id, value, remember);
        Ok(())
    }

    /// Switch the tab to `model` (an id or family alias, resolved against what
    /// the adapter offers like the start pick is) and make it the tab's start
    /// pick so a restart keeps it. Held until the turn ends if one is running.
    pub fn set_model(&self, agent_id: &str, model: &str) -> Result<(), AcpError> {
        let (id, value) = {
            let tabs = self.tabs();
            let tab = tabs.get(agent_id).ok_or(AcpError::UnknownAgent)?;
            let unavailable = || AcpError::ModelUnavailable(model.to_string());
            let o = tab
                .config
                .iter()
                .find(|o| o.category.as_deref() == Some("model"))
                .ok_or_else(unavailable)?;
            let offered = |v: &str| o.options.iter().any(|c| c.value == v);
            let value = if offered(model) {
                model.to_string()
            } else {
                hmux_core::models::alias_for(model)
                    .filter(|a| offered(a))
                    .map(String::from)
                    .ok_or_else(unavailable)?
            };
            (o.id.clone(), value)
        };
        self.set_config(agent_id, &id, &value, true)?;
        // Only a pick the adapter accepted becomes the start pick a restart reuses.
        if let Some(tab) = self.tabs().get_mut(agent_id) {
            tab.start_picks.get_or_insert_with(Default::default).model = Some(model.to_string());
        }
        Ok(())
    }

    /// Send one pick to the adapter (the tab is idle and connected).
    fn send_pick(&self, tab: &mut Tab, sid: &str, config_id: &str, value: &str, remember: bool) {
        let category = tab
            .config
            .iter()
            .find(|o| o.id == config_id)
            .and_then(|o| o.category.clone());
        let Some(conn) = tab.conn.as_mut() else {
            return;
        };
        tab.picks.push_back(
            category
                .filter(|c| matches!(c.as_str(), "mode" | "thought_level"))
                .map(|c| (c, value.to_string(), remember)),
        );
        Self::request(
            conn,
            "session/set_config_option",
            Pending::SetConfig,
            json!({"sessionId": sid, "configId": config_id, "value": value}),
        );
    }

    /// Send the picks made during the turn that just ended.
    fn flush_held_picks(&self, agent_id: &str, tab: &mut Tab) {
        let held = std::mem::take(&mut tab.held_picks);
        if held.is_empty() {
            return;
        }
        let Some(sid) = self.session_id(agent_id) else {
            return;
        };
        for (id, value, remember) in held {
            self.send_pick(tab, &sid, &id, &value, remember);
        }
    }

    fn apply_config(&self, agent_id: &str, tab: &mut Tab, v: &Value) {
        if let Some(opts) = AcpConfigOption::parse_all(v) {
            if opts != tab.config {
                tab.config = opts;
                self.0.sink.config_changed(agent_id, &tab.config);
            }
        }
    }

    /// The tab's blocks from index `from`.
    /// A tab's background tasks, oldest first.
    pub fn bg_tasks(&self, agent_id: &str) -> Vec<bg_tasks::BgTask> {
        self.tabs()
            .get(agent_id)
            .map(|t| t.bg.shown())
            .unwrap_or_default()
    }

    /// How many of a tab's background tasks are running.
    pub fn bg_running(&self, agent_id: &str) -> usize {
        self.tabs().get(agent_id).map_or(0, |t| t.bg.running())
    }

    /// Output of a tab's background task from byte `from` (see [`bg_tasks::read_output`]).
    pub fn bg_task_output(
        &self,
        agent_id: &str,
        task_id: &str,
        from: u64,
    ) -> Result<(String, u64, bool), String> {
        let path = self
            .tabs()
            .get(agent_id)
            .and_then(|t| t.bg.output_path(task_id))
            .ok_or_else(|| "No such background task.".to_string())?;
        bg_tasks::read_output(&path, from)
            .map_err(|_| "Could not read the task's output.".to_string())
    }

    /// Stop a running background task: end the shell writing its output.
    pub fn stop_bg_task(&self, agent_id: &str, task_id: &str) -> Result<(), String> {
        let path = {
            let mut tabs = self.tabs();
            let tab = tabs
                .get_mut(agent_id)
                .ok_or_else(|| "No such tab.".to_string())?;
            tab.bg
                .begin_stop(task_id)
                .ok_or_else(|| "That task is not running.".to_string())?
        };
        self.0.sink.bg_tasks_changed(agent_id);
        eventlog::log(format!("acp {agent_id} stop background task"));
        if bg_tasks::stop_writer(&path) == 0 {
            // Nothing to signal: it ended meanwhile; the next check settles it.
            eventlog::log(format!(
                "acp {agent_id} background task had no shell to stop"
            ));
        }
        Ok(())
    }

    /// Check which running background tasks still have their output held open.
    fn bg_poll(&self) {
        let watched: Vec<(String, String, std::path::PathBuf)> = self
            .tabs()
            .iter()
            .flat_map(|(a, t)| {
                t.bg.watched()
                    .into_iter()
                    .map(move |(id, p)| (a.clone(), id, p))
            })
            .collect();
        if watched.is_empty() {
            return;
        }
        let paths: Vec<_> = watched.iter().map(|(_, _, p)| p.clone()).collect();
        let held = bg_tasks::holders(&paths);
        let mut checked: HashMap<String, (HashSet<String>, HashSet<String>)> = HashMap::new();
        for (agent, id, path) in watched {
            let e = checked.entry(agent).or_default();
            if held.contains_key(&path) {
                e.1.insert(id.clone());
            }
            e.0.insert(id);
        }
        // Ended ones: the exit code Claude Code wrote at the end of the output.
        let exits: HashMap<String, i32> = checked
            .values()
            .flat_map(|(ids, alive)| ids.difference(alive))
            .filter_map(|id| {
                let path = paths
                    .iter()
                    .find(|p| p.file_stem().and_then(|s| s.to_str()) == Some(id))?;
                bg_tasks::exit_code_of(path).map(|c| (id.clone(), c))
            })
            .collect();
        let mut changed = Vec::new();
        {
            let mut tabs = self.tabs();
            for (agent, (ids, alive)) in &checked {
                if let Some(tab) = tabs.get_mut(agent) {
                    let at = tab.conv.len();
                    if tab.bg.settle(ids, alive, &exits, at, now_ms()) {
                        changed.push(agent.clone());
                    }
                }
            }
        }
        for agent in changed {
            self.0.sink.bg_tasks_changed(&agent);
        }
    }

    pub fn blocks(&self, agent_id: &str, from: usize) -> Vec<ChatBlock> {
        self.tabs()
            .get(agent_id)
            .map(|t| t.conv.blocks_from(from).to_vec())
            .unwrap_or_default()
    }

    /// The tab's blocks from `from`, and the index to ask from next.
    pub fn blocks_page(&self, agent_id: &str, from: usize) -> (Vec<ChatBlock>, usize) {
        let tabs = self.tabs();
        match tabs.get(agent_id) {
            Some(t) => (t.conv.blocks_from(from).to_vec(), t.conv.len()),
            None => (Vec::new(), 0),
        }
    }

    /// Send a prompt, starting the adapter first if needed.
    pub fn prompt(&self, agent_id: &str, text: &str) -> Result<(), AcpError> {
        self.prompt_with_files(agent_id, text, &[])
    }

    /// [`AcpRuntime::prompt`] with files attached (absolute paths), sent as
    /// ACP `resource_link`s after the text.
    pub fn prompt_with_files(
        &self,
        agent_id: &str,
        text: &str,
        files: &[String],
    ) -> Result<(), AcpError> {
        self.prompt_from(agent_id, text, files, Origin::Owner)
    }

    /// [`AcpRuntime::prompt_with_files`] for a prompt started by `origin`.
    pub(crate) fn prompt_from(
        &self,
        agent_id: &str,
        text: &str,
        files: &[String],
        origin: Origin,
    ) -> Result<(), AcpError> {
        let cwd = self.agent_cwd(agent_id).ok_or(AcpError::UnknownAgent)?;
        let mut tabs = self.tabs();
        let tab = tabs.entry(agent_id.to_string()).or_default();
        self.adopt_parent(agent_id, tab);
        // The owner typing to a lead that is blocked in one of hmux's wait tools frees it
        // (nothing is cancelled); its short turn then ends and this message goes out.
        if tab.parent.is_none()
            && origin == Origin::Owner
            && matches!(
                tab.state(),
                AcpTabState::Running
                    | AcpTabState::Permission { .. }
                    | AcpTabState::Question { .. }
            )
        {
            self.release_waits(agent_id);
        }
        if tab.parent.is_some() && origin == Origin::Owner {
            self.mark_owner_touched(agent_id, tab);
        }
        if matches!(origin, Origin::Lead | Origin::Owner) {
            // Someone above the team spoke: peers may talk freely again.
            self.reset_storm_guard(tab.parent.as_deref().unwrap_or(agent_id));
        }
        if let (Some(lead), Origin::Lead | Origin::Owner) = (tab.parent.clone(), origin) {
            // Talking to a stopped member starts it again.
            if self.with_info(agent_id, |i| i.ended || i.tidied) == Some(true) {
                self.with_info(agent_id, |i| {
                    i.ended = false;
                    i.tidied = false;
                });
                self.0.sink.subagents_changed(&lead);
            }
        }
        if let (Some(lead), Origin::Owner) = (tab.parent.clone(), origin) {
            // The lead always knows what the owner told its subagent.
            self.note_owner_message(agent_id, &lead, text);
        }
        // A tab replaying its host's log (or reconnecting to it) takes input like one
        // starting: it goes out once live.
        let state = if tab.quiet || tab.reattaching {
            AcpTabState::Starting
        } else {
            tab.state()
        };
        match state {
            AcpTabState::Starting if tab.queued.is_none() => {
                // Loading a stored session: the prompt goes out once it's ready.
                tab.queued = Some((text.to_string(), files.to_vec()));
                tab.queued_origin = origin;
                return Ok(());
            }
            AcpTabState::Running
            | AcpTabState::Permission { .. }
            | AcpTabState::Question { .. }
                if origin == Origin::Owner && Self::can_queue_ahead(tab) =>
            {
                // As in Claude Code: it waits in Claude Code's own queue, and Claude takes
                // it in at its next step without stopping what it's doing.
                tab.next_queued_id += 1;
                let q = AcpQueued {
                    id: tab.next_queued_id,
                    text: text.to_string(),
                    files: files.to_vec(),
                    origin,
                    sent: false,
                };
                self.send_ahead(agent_id, tab, q);
                return Ok(());
            }
            AcpTabState::Starting
            | AcpTabState::Running
            | AcpTabState::Permission { .. }
            | AcpTabState::Question { .. } => {
                tab.next_queued_id += 1;
                tab.queue.push_back(AcpQueued {
                    id: tab.next_queued_id,
                    text: text.to_string(),
                    files: files.to_vec(),
                    origin,
                    sent: false,
                });
                self.announce_queue(agent_id, tab);
                return Ok(());
            }
            AcpTabState::Ready if tab.conn.is_some() => {
                tab.next_origin = Some(origin);
                self.send_prompt(agent_id, tab, text.to_string(), files.to_vec());
                return Ok(());
            }
            _ => {}
        }
        // Not running: start the adapter; the prompt goes out once it's ready.
        tab.queued = Some((text.to_string(), files.to_vec()));
        tab.queued_origin = origin;
        let gen = self.start(agent_id, tab);
        drop(tabs);
        self.launch(agent_id, gen, &cwd);
        Ok(())
    }

    /// Messages waiting for the turn to end, oldest first.
    pub fn queue(&self, agent_id: &str) -> Vec<AcpQueued> {
        self.tabs()
            .get(agent_id)
            .map(Self::queue_view)
            .unwrap_or_default()
    }

    /// Take a message out of the queue (to edit or drop it).
    pub fn unqueue(&self, agent_id: &str, id: u64) -> Option<AcpQueued> {
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id)?;
        let at = tab.queue.iter().position(|q| q.id == id)?;
        let q = tab.queue.remove(at);
        self.announce_queue(agent_id, tab);
        q
    }

    /// Send a queued message next: a running turn is stopped first, and the
    /// message goes out as soon as it has ended.
    pub fn send_now(&self, agent_id: &str, id: u64) -> Result<(), AcpError> {
        let busy = {
            let mut tabs = self.tabs();
            let tab = tabs.get_mut(agent_id).ok_or(AcpError::NotQueued)?;
            if let Some(at) = tab.waiting.iter().position(|(_, q)| q.id == id) {
                // Claude Code already holds it for its next step: take it back, first in
                // hmux's queue, and stop the turn (which ends what Claude Code held too);
                // the stopped turn's end sends it.
                let (_, mut q) = tab.waiting.remove(at).expect("found above");
                q.sent = false;
                tab.queue.push_front(q);
                self.announce_queue(agent_id, tab);
                tab.hold_queue = false;
                drop(tabs);
                self.release_waits(agent_id);
                self.cancel_turn(agent_id, false);
                return Ok(());
            }
            let at = tab
                .queue
                .iter()
                .position(|q| q.id == id)
                .ok_or(AcpError::NotQueued)?;
            let q = tab.queue.remove(at).expect("found above");
            tab.hold_queue = false;
            if q.origin == Origin::Owner && Self::can_steer(tab) {
                // Into the running turn at once: Claude stops what it's generating
                // (a running tool goes on in the background) and reads it.
                self.announce_queue(agent_id, tab);
                self.steer(agent_id, tab, q);
                return Ok(());
            }
            tab.queue.push_front(q);
            self.announce_queue(agent_id, tab);
            match if tab.quiet || tab.reattaching {
                AcpTabState::Starting
            } else {
                tab.state()
            } {
                AcpTabState::Running
                | AcpTabState::Permission { .. }
                | AcpTabState::Question { .. } => true,
                AcpTabState::Starting => return Ok(()),
                AcpTabState::Ready if tab.conn.is_some() => {
                    self.send_next(agent_id, tab);
                    return Ok(());
                }
                _ => false,
            }
        };
        if busy {
            // A lead blocked in a wait is released, not allowed to cancel its subagent's work.
            self.release_waits(agent_id);
            self.cancel_turn(agent_id, false);
            return Ok(());
        }
        // Not running (stopped, crashed): start it; the queue goes once it's ready.
        let Some(q) = self.unqueue(agent_id, id) else {
            return Ok(());
        };
        self.prompt_with_files(agent_id, &q.text, &q.files)
    }

    /// A turn is running that a message can join: the adapter takes steering,
    /// the turn's prompt is in flight and the user hasn't stopped it.
    fn can_steer(tab: &Tab) -> bool {
        !tab.hold_queue
            && tab
                .conn
                .as_ref()
                .is_some_and(|c| c.steering && c.pending.values().any(|k| *k == Pending::Prompt))
    }

    /// A turn is running that Claude Code's own queue can take a message for: it
    /// folds the message in at Claude's next step. Only a top-level tab's (a
    /// subagent's turns report to its lead one prompt at a time).
    fn can_queue_ahead(tab: &Tab) -> bool {
        !tab.hold_queue
            && tab.parent.is_none()
            && tab.conn.as_ref().is_some_and(|c| {
                c.prompt_queueing && c.pending.values().any(|k| *k == Pending::Prompt)
            })
    }

    /// Send a message mid-turn into Claude Code's queue. It stays in hmux's queue
    /// (as sent) until Claude takes it in (see [`Self::take_in_next`]).
    fn send_ahead(&self, agent_id: &str, tab: &mut Tab, mut q: AcpQueued) {
        let (Some(sid), Some(conn)) = (self.session_id(agent_id), tab.conn.as_mut()) else {
            tab.queue.push_back(q);
            return self.announce_queue(agent_id, tab);
        };
        let id = conn.next_id + 1;
        let params = json!({"sessionId": sid, "prompt": prompt_content(&q.text, &q.files)});
        if !Self::request(conn, "session/prompt", Pending::Queued(id), params) {
            conn.pending.remove(&id);
            tab.queue.push_back(q);
            return self.announce_queue(agent_id, tab);
        }
        q.sent = true;
        tab.waiting.push_back((id, q));
        self.announce_queue(agent_id, tab);
    }

    /// The owner's messages waiting in hmux's queue go to Claude Code's (oldest
    /// first) when a running turn can take them; anyone else's wait for it to end.
    fn send_queue_ahead(&self, agent_id: &str, tab: &mut Tab) {
        if !Self::can_queue_ahead(tab) || !tab.queue.iter().any(|q| q.origin == Origin::Owner) {
            return;
        }
        let (owner, rest): (Vec<_>, Vec<_>) =
            tab.queue.drain(..).partition(|q| q.origin == Origin::Owner);
        tab.queue.extend(rest);
        for q in owner {
            self.send_ahead(agent_id, tab, q);
        }
    }

    /// The running turn handed off to the oldest waiting prompt: Claude took it in.
    /// It shows in the transcript, and the turn goes on under it.
    fn take_in_next(&self, agent_id: &str, tab: &mut Tab) {
        let Some((id, q)) = tab.waiting.pop_front() else {
            return;
        };
        if let Some(conn) = tab.conn.as_mut() {
            conn.pending.insert(id, Pending::Prompt);
        }
        let at = tab.conv.len();
        tab.conv.push_prompt(&shown_prompt(&q.text, &q.files));
        self.0.sink.blocks_changed(agent_id, at);
        self.announce_queue(agent_id, tab);
    }

    /// A waiting prompt answered before Claude took it in (the turn was stopped, or
    /// the adapter refused it): back in hmux's queue, to go when a turn ends.
    fn queued_answered(&self, agent_id: &str, tab: &mut Tab, id: u64, msg: &Value) {
        let Some(at) = tab.waiting.iter().position(|(i, _)| *i == id) else {
            return;
        };
        let (_, mut q) = tab.waiting.remove(at).expect("found above");
        if let Some(err) = msg.get("error") {
            eventlog::log(format!(
                "acp {agent_id} queued prompt error: {}",
                err.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
            ));
        }
        q.sent = false;
        tab.queue.push_back(q);
        self.announce_queue(agent_id, tab);
    }

    /// What the queue shows: the prompts Claude Code holds, then hmux's own.
    fn queue_view(tab: &Tab) -> Vec<AcpQueued> {
        tab.waiting
            .iter()
            .map(|(_, q)| q.clone())
            .chain(tab.queue.iter().cloned())
            .collect()
    }

    fn announce_queue(&self, agent_id: &str, tab: &Tab) {
        self.0.sink.queue_changed(agent_id, &Self::queue_view(tab));
    }

    /// Send a message into the running turn. It shows in the transcript once the
    /// adapter takes it; if it can't, it goes back to the queue (see [`Self::steer_answered`]).
    fn steer(&self, agent_id: &str, tab: &mut Tab, q: AcpQueued) {
        let (Some(sid), Some(conn)) = (self.session_id(agent_id), tab.conn.as_mut()) else {
            return self.requeue(agent_id, tab, q);
        };
        let id = conn.next_id + 1;
        let shown = shown_prompt(&q.text, &q.files);
        let params = json!({
            "sessionId": sid,
            "prompt": prompt_content(&q.text, &q.files),
            // When the turn has already ended, hmux sends it as a prompt itself.
            "_meta": {"steering": {"idleBehavior": "promptRequired"}},
        });
        if !Self::request(conn, "_session/steering", Pending::Steer(id), params) {
            conn.pending.remove(&id);
            return self.requeue(agent_id, tab, q);
        }
        tab.steers.insert(id, (q, shown));
    }

    /// The adapter answered a steer: shown in the transcript when it joined the
    /// turn; otherwise sent as a prompt (the turn has ended) or queued.
    fn steer_answered(&self, agent_id: &str, tab: &mut Tab, id: u64, msg: &Value) {
        let Some((q, shown)) = tab.steers.remove(&id) else {
            return;
        };
        if let Some(err) = msg.get("error") {
            eventlog::log(format!(
                "acp {agent_id} steer error: {}",
                err.get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
            ));
            return self.requeue(agent_id, tab, q);
        }
        if msg.pointer("/result/outcome").and_then(Value::as_str) == Some("promptRequired") {
            return self.requeue(agent_id, tab, q);
        }
        let at = tab.conv.len();
        tab.conv.push_prompt(&shown);
        self.0.sink.blocks_changed(agent_id, at);
    }

    /// A message that couldn't join the turn: sent now if the tab is ready,
    /// else it waits in the queue like any other.
    fn requeue(&self, agent_id: &str, tab: &mut Tab, q: AcpQueued) {
        if tab.state() == AcpTabState::Ready
            && tab.conn.is_some()
            && tab.queue.is_empty()
            && !tab.hold_queue
        {
            tab.next_origin = Some(q.origin);
            return self.send_prompt(agent_id, tab, q.text, q.files);
        }
        tab.queue.push_back(q);
        self.announce_queue(agent_id, tab);
    }

    /// Send the next queued message (the tab is ready).
    fn send_next(&self, agent_id: &str, tab: &mut Tab) -> bool {
        let Some(q) = tab.queue.pop_front() else {
            return false;
        };
        self.announce_queue(agent_id, tab);
        tab.next_origin = Some(q.origin);
        self.send_prompt(agent_id, tab, q.text, q.files);
        true
    }

    /// Start a tab's adapter just to load its stored conversation (after an
    /// app relaunch), without sending anything to the model. A fresh Cursor tab
    /// starts too, to report its models. False when there is nothing to start
    /// or the adapter already runs.
    pub fn resume(&self, agent_id: &str) -> bool {
        // A Cursor tab with no session yet still starts on open, like Zed's thread: its
        // model list comes from the adapter, so the picker needs it before a first message.
        // Claude tabs stay lazy: their adapter (and a session on disk) wait for a prompt.
        if self.session_id(agent_id).is_none() && self.is_claude(agent_id) {
            return false;
        }
        let Some(cwd) = self.agent_cwd(agent_id) else {
            return false;
        };
        let mut tabs = self.tabs();
        let tab = tabs.entry(agent_id.to_string()).or_default();
        self.adopt_parent(agent_id, tab);
        if tab.conn.is_some() || tab.state() != AcpTabState::NotStarted {
            return false;
        }
        let gen = self.start(agent_id, tab);
        drop(tabs);
        self.launch(agent_id, gen, &cwd);
        // A tab the owner stopped runs again once opened: it no longer shows Stopped.
        let stopped = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .is_some_and(|a| a.status == Status::Stopped);
        if stopped {
            self.set_status(agent_id, Status::Idle, "resumed", true);
        }
        true
    }

    /// Get the tab ready for a fresh adapter, under the tabs lock: it shows
    /// Starting and expects the launch this returns. The caller then drops the
    /// lock and runs [`AcpRuntime::launch`] with it.
    #[must_use]
    fn start(&self, agent_id: &str, tab: &mut Tab) -> u64 {
        // A connection can outlive its usefulness (not logged in): end it first.
        Self::kill(agent_id, tab);
        tab.turn_origin = None;
        // A fresh adapter runs no turn: a saved one from an adapter that is gone is moot.
        self.save_turn(agent_id, None);
        // What was in flight to the old adapter may never have reached it: owed again.
        self.restore_in_flight(agent_id);
        tab.owner_stopped = false;
        tab.reconnected = false;
        // A replay cut short (no live marker) must not leave a fresh adapter quiet.
        tab.quiet = false;
        tab.permissions.clear();
        tab.stderr.clear();
        tab.reattaches = 0;
        let gen = self.next_gen();
        tab.launching = Some(gen);
        self.set_state(agent_id, tab, AcpTabState::Starting);
        gen
    }

    /// Launch the adapter for the start that returned `gen` and send
    /// `initialize`; the reader takes it from there. A tmux host's launch runs
    /// tmux and waits on its socket, so it never holds the tabs lock. If the tab
    /// was stopped, removed or started again meanwhile, the new adapter is ended.
    fn launch(&self, agent_id: &str, gen: u64, cwd: &Path) {
        let one = self.launch_lock(agent_id);
        let _one_at_a_time = self.held(&one);
        let acp_agent = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref().map(|i| i.agent.clone()))
            .unwrap_or_else(|| "claude".to_string());
        let launched = (self.0.launcher)(agent_id, cwd, &acp_agent);
        let mut tabs = self.tabs();
        let Some(tab) = tabs.get_mut(agent_id).filter(|t| t.launching == Some(gen)) else {
            // Nobody wants this adapter any more. The lock above keeps any newer
            // launch for the agent from starting until it is gone.
            if let Ok(mut sp) = launched {
                (sp.kill)();
            }
            eventlog::log(format!(
                "acp {agent_id} launch gen {gen} dropped (stopped meanwhile)"
            ));
            return;
        };
        tab.launching = None;
        match launched {
            Ok(sp) => {
                let mut conn = Conn {
                    gen,
                    stdin: sp.stdin,
                    kill: sp.kill,
                    next_id: 0,
                    pending: HashMap::new(),
                    load_supported: false,
                    steering: false,
                    prompt_queueing: false,
                    stopping: false,
                    persistent: sp.persistent,
                    host_pid: sp.host_pid,
                };
                Self::request(
                    &mut conn,
                    "initialize",
                    Pending::Initialize,
                    json!({
                        "protocolVersion": 1,
                        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false, "elicitation": {"form": {}}},
                        "clientInfo": {"name": "hmux", "version": env!("CARGO_PKG_VERSION")},
                    }),
                );
                tab.conn = Some(conn);
                eventlog::log(format!("acp {agent_id} start gen {gen}"));
                self.spawn_readers(agent_id, gen, sp.stdout, sp.stderr, Resume::Fresh);
            }
            Err(e) => {
                eventlog::log(format!("acp {agent_id} launch failed: {e}"));
                tab.queued = None;
                let state = match e {
                    LaunchError::ClaudeNotInstalled => AcpTabState::ClaudeNotInstalled,
                    LaunchError::CursorNotInstalled => AcpTabState::CursorNotInstalled,
                    LaunchError::AdapterMissing(_) => AcpTabState::Crashed {
                        stderr_tail: e.to_string(),
                    },
                };
                self.set_state(agent_id, tab, state);
            }
        }
    }

    /// Cancel the running turn; an open permission request is answered as
    /// cancelled.
    /// Queued messages stay queued.
    pub fn cancel(&self, agent_id: &str) {
        self.cancel_turn(agent_id, true);
    }

    fn cancel_turn(&self, agent_id: &str, hold_queue: bool) {
        // A lead blocked in spawn_agent / wait_agent: its foreground subagent
        // turns end with it (background ones keep running).
        self.cancel_foreground_subs(agent_id);
        let mut tabs = self.tabs();
        let Some(tab) = tabs.get_mut(agent_id) else {
            return;
        };
        tab.hold_queue = hold_queue;
        if tab.state() == AcpTabState::Starting && tab.queued.is_some() {
            // Cancelled before its task went out: the task must not go out after all.
            tab.queued = None;
            tab.turn_origin = None;
        }
        let sid = self.session_id(agent_id);
        let Some(conn) = tab.conn.as_mut() else {
            return;
        };
        let had_cards = !tab.permissions.is_empty();
        for (rpc, card) in tab.permissions.drain(..) {
            Self::write(
                conn,
                &json!({"jsonrpc": "2.0", "id": rpc, "result": cancelled_result(&card)}),
            );
        }
        if let Some(sid) = sid {
            Self::write(
                conn,
                &json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": sid}}),
            );
        }
        if had_cards {
            // Leave Needs you now, not when the cancelled turn finally ends.
            self.hook(agent_id, HookEvent::ToolFinished);
            self.set_state(agent_id, tab, AcpTabState::Running);
        }
        eventlog::log(format!("acp {agent_id} cancel"));
    }

    /// Answer the open permission request with one of its options.
    pub fn answer_permission(
        &self,
        agent_id: &str,
        request_id: &str,
        option_id: &str,
    ) -> Result<(), AcpError> {
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id).ok_or(AcpError::NoSuchPermission)?;
        let open = matches!(&tab.state, Some(AcpTabState::Permission { request_id: r, options, .. })
            if r == request_id && options.iter().any(|o| o.id == option_id));
        if !open {
            return Err(AcpError::NoSuchPermission);
        }
        if tab.conn.is_none() {
            return Err(AcpError::NoSuchPermission);
        }
        if tab.reattaching {
            // The answer would be lost on the dropped connection; the card stays.
            return Err(AcpError::Busy);
        }
        let (rpc, _) = tab
            .permissions
            .pop_front()
            .ok_or(AcpError::NoSuchPermission)?;
        let next = tab.permissions.front().map(|(_, card)| card.clone());
        if next.is_none() {
            // Status first: the reply that follows the answer must land after it.
            self.hook(agent_id, HookEvent::ToolFinished);
        }
        let conn = tab.conn.as_mut().expect("checked above");
        Self::write(
            conn,
            &json!({"jsonrpc": "2.0", "id": rpc, "result": {"outcome": {"outcome": "selected", "optionId": option_id}}}),
        );
        self.set_state(agent_id, tab, next.unwrap_or(AcpTabState::Running));
        Ok(())
    }

    /// Answer the open question card (the oldest open card, like a permission).
    pub fn answer_question(
        &self,
        agent_id: &str,
        request_id: &str,
        answer: QuestionAnswer,
    ) -> Result<(), AcpError> {
        let mut tabs = self.tabs();
        let tab = tabs.get_mut(agent_id).ok_or(AcpError::NoSuchPermission)?;
        let Some(AcpTabState::Question {
            request_id: r,
            fields,
            ..
        }) = &tab.state
        else {
            return Err(AcpError::NoSuchPermission);
        };
        if r != request_id || tab.conn.is_none() {
            return Err(AcpError::NoSuchPermission);
        }
        let result = match answer {
            QuestionAnswer::Accept(content) => {
                json!({"action": "accept", "content": elicit::answer_content(fields, &content).map_err(AcpError::BadAnswer)?})
            }
            QuestionAnswer::Decline => json!({"action": "decline"}),
        };
        if tab.reattaching {
            // The answer would be lost on the dropped connection; the card stays.
            return Err(AcpError::Busy);
        }
        let (rpc, _) = tab
            .permissions
            .pop_front()
            .ok_or(AcpError::NoSuchPermission)?;
        let next = tab.permissions.front().map(|(_, card)| card.clone());
        if next.is_none() {
            // Status first: the reply that follows the answer must land after it.
            self.hook(agent_id, HookEvent::ToolFinished);
        }
        let conn = tab.conn.as_mut().expect("checked above");
        Self::write(
            conn,
            &json!({"jsonrpc": "2.0", "id": rpc, "result": result}),
        );
        self.set_state(agent_id, tab, next.unwrap_or(AcpTabState::Running));
        Ok(())
    }

    /// End the adapter (Stop, Restart); the conversation stays until the
    /// next start replays or replaces it.
    pub fn stop(&self, agent_id: &str) {
        // Stopping a lead blocked in a foreground call ends that subagent turn too.
        self.cancel_foreground_subs(agent_id);
        {
            let mut tabs = self.tabs();
            match tabs.get_mut(agent_id) {
                Some(tab) => {
                    self.stop_tab(agent_id, tab);
                    // A stopped lead stays stopped: only the owner starts it again.
                    tab.owner_stopped = tab.parent.is_none();
                }
                // Never opened since hmux started: a host may still run for it.
                None => self.kill_unconnected(agent_id),
            }
        }
        // A subagent stopped mid-turn may owe its lead a report.
        self.deliver_due();
    }

    /// End the tab's adapter under the tabs lock the caller already holds.
    fn stop_tab(&self, agent_id: &str, tab: &mut Tab) {
        self.end_turn_stopped(agent_id, tab);
        self.end_host(agent_id, tab);
        tab.launching = None;
        tab.queued = None;
        if !tab.held_picks.is_empty() {
            // The view shows those picks dimmed: settle it back to what the adapter has.
            tab.held_picks.clear();
            self.0.sink.config_changed(agent_id, &tab.config);
        }
        tab.picks.clear();
        tab.permissions.clear();
        tab.reload_after_turn = false;
        self.set_state(agent_id, tab, AcpTabState::NotStarted);
    }

    /// Start the tab over: end the adapter, clear the conversation and load
    /// the stored session again (no stored session leaves it not started).
    pub fn reload(&self, agent_id: &str) {
        self.reload_inner(agent_id, false);
    }

    /// Don't auto-compact after the next turn ends (a handoff brief is being written).
    pub fn hold_auto_compact(&self, agent_id: &str) {
        self.tabs()
            .entry(agent_id.to_string())
            .or_default()
            .skip_auto_compact = true;
    }

    /// What the assistant wrote in the tab's latest turn (top-level text), if anything.
    pub fn last_reply(&self, agent_id: &str) -> Option<String> {
        let tabs = self.tabs();
        reply_since_last_prompt(tabs.get(agent_id)?.conv.blocks_from(0))
    }

    /// Replace the tab's session with a fresh one seeded with `brief`: the
    /// stored session id is dropped (Claude keeps the old session on disk),
    /// the conversation is cleared and the seed prompt starts the new session.
    /// Only an idle tab with nothing queued; the tab itself stays.
    pub fn rollover(&self, agent_id: &str, brief: &str) -> Result<(), AcpError> {
        {
            let store = lock(&self.0.core.store);
            store
                .agent(&AgentId(agent_id.to_string()))
                .filter(|a| a.acp.is_some())
                .ok_or(AcpError::UnknownAgent)?;
        }
        if brief.trim().is_empty() {
            return Err(AcpError::Empty);
        }
        {
            let mut tabs = self.tabs();
            let tab = tabs.entry(agent_id.to_string()).or_default();
            let idle = matches!(tab.state(), AcpTabState::Ready | AcpTabState::NotStarted);
            if !idle || !tab.queue.is_empty() || tab.queued.is_some() {
                return Err(AcpError::Busy);
            }
            self.release_foreground(agent_id);
            self.end_host(agent_id, tab);
            tab.launching = None;
            tab.permissions.clear();
            tab.reload_after_turn = false;
            tab.conv = Conversation::default();
            self.set_state(agent_id, tab, AcpTabState::NotStarted);

            tab.force_new = true;
            tab.next_kind = Some(TurnKind::Rollover);
        }
        // What the lead hasn't been told yet travels in the brief.
        let pending = self
            .with_info(agent_id, |i| std::mem::take(&mut i.pending_notes))
            .unwrap_or_default();
        let brief = notes::rollover_brief(brief, &pending);
        self.0.sink.blocks_changed(agent_id, 0);
        self.prompt(agent_id, &seed_prompt(&brief))
    }

    /// Reload only if the tab is idle right now (checked under the lock), so a
    /// prompt that slipped in since the caller decided isn't killed.
    fn reload_if_idle(&self, agent_id: &str) {
        self.reload_inner(agent_id, true);
    }

    fn reload_inner(&self, agent_id: &str, only_if_idle: bool) {
        {
            let mut tabs = self.tabs();
            let Some(tab) = tabs.get_mut(agent_id) else {
                // A lead that restarts can no longer receive its foreground results: they come as wake-ups.
                self.release_foreground(agent_id);
                return;
            };
            if only_if_idle
                && !matches!(
                    tab.state(),
                    AcpTabState::Ready | AcpTabState::NotStarted | AcpTabState::NotLoggedIn
                )
            {
                return;
            }
            self.release_foreground(agent_id);
            self.end_turn_stopped(agent_id, tab);
            self.end_host(agent_id, tab);
            tab.launching = None;
            tab.reconnected = false;
            tab.queued = None;
            tab.permissions.clear();
            tab.reload_after_turn = false;
            tab.conv = Conversation::default();
            self.set_state(agent_id, tab, AcpTabState::NotStarted);
        }
        self.0.sink.blocks_changed(agent_id, 0);
        // `resume` takes the tabs lock itself.
        self.resume(agent_id);
    }

    /// After an account change: reload every live tab. A tab mid-turn is
    /// reloaded when its turn ends, not killed under the user.
    pub fn reload_all(&self) {
        let mut now = Vec::new();
        {
            let mut tabs = self.tabs();
            for (id, tab) in tabs.iter_mut() {
                let busy = matches!(
                    tab.state(),
                    AcpTabState::Starting
                        | AcpTabState::Running
                        | AcpTabState::Permission { .. }
                        | AcpTabState::Question { .. }
                );
                if (tab.conn.is_some() || tab.launching.is_some()) && busy {
                    tab.reload_after_turn = true;
                } else if tab.conn.is_some() || tab.state() == AcpTabState::NotLoggedIn {
                    now.push(id.clone());
                }
            }
        }
        // Cursor tabs have their own login: a Claude account change leaves them be.
        now.retain(|id| self.is_claude(id));
        for id in now {
            self.reload(&id);
        }
    }

    /// End every adapter (tmux hosts too).
    pub fn stop_all(&self) {
        // App exit: no lead may be woken (started) by a subagent stopping before it.
        for tab in self.tabs().values_mut().filter(|t| t.parent.is_none()) {
            tab.owner_stopped = true;
        }
        let ids: Vec<String> = self.tabs().keys().cloned().collect();
        for id in ids {
            self.stop(&id);
        }
    }

    /// How to reconnect to adapters that outlived the last run (see [`AcpRuntime::reconnect_all`]).
    pub fn set_attacher(&self, a: Attacher) {
        *lock(&self.0.attacher) = Some(a);
    }

    /// How to end an agent's tmux host that hmux has no connection to (Stop,
    /// Remove, tidy of a tab that was never reconnected).
    pub fn set_killer(&self, k: Killer) {
        *lock(&self.0.killer) = Some(k);
    }

    /// Whether hmux is connected to the agent's adapter.
    pub fn connected(&self, agent_id: &str) -> bool {
        self.tabs().get(agent_id).is_some_and(|t| t.conn.is_some())
    }

    /// Reconnect every Claude tab whose adapter is still running; the number reconnected.
    pub fn reconnect_all(&self) -> usize {
        let Some(attacher) = lock(&self.0.attacher).clone() else {
            return 0;
        };
        // Until every tab is reached, a subagent not reconnected yet may be running:
        // no lead's run counts as over (see `chips_to_remove`).
        use std::sync::atomic::Ordering::SeqCst;
        self.0.subs.reconnecting.fetch_add(1, SeqCst);
        struct Done<'a>(&'a std::sync::atomic::AtomicUsize);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.fetch_sub(1, SeqCst);
            }
        }
        let _done = Done(&self.0.subs.reconnecting);
        let ids: Vec<String> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                .filter(|a| a.acp.is_some())
                .map(|a| a.id.0.clone())
                .collect()
        };
        let mut n = 0;
        for id in ids {
            if self.tabs().get(&id).is_some_and(|t| t.conn.is_some()) {
                continue;
            }
            // Socket I/O: no tabs lock held.
            let one = self.launch_lock(&id);
            let _one_at_a_time = self.held(&one);
            let Some(sp) = attacher(&id) else { continue };
            let mut tabs = self.tabs();
            let tab = tabs.entry(id.clone()).or_default();
            self.adopt_parent(&id, tab);
            if tab.conn.is_some() || tab.launching.is_some() {
                continue;
            }
            let gen = self.next_gen();
            // The log is the adapter's whole lifetime: the tab is rebuilt from it.
            tab.conv = Conversation::default();
            tab.permissions.clear();
            tab.stderr.clear();
            tab.turn_origin = None;
            tab.conn = Some(Conn {
                gen,
                stdin: sp.stdin,
                kill: sp.kill,
                next_id: 0,
                pending: HashMap::new(),
                load_supported: false,
                steering: false,
                prompt_queueing: false,
                stopping: false,
                persistent: true,
                host_pid: sp.host_pid,
            });
            tab.quiet = true;
            tab.reconnected = true;
            self.set_state(&id, tab, AcpTabState::Starting);
            eventlog::log(format!("acp {id} reconnect gen {gen}"));
            self.spawn_readers(&id, gen, sp.stdout, sp.stderr, Resume::Fresh);
            n += 1;
        }
        n
    }

    /// After `reconnect_all` at startup: a Claude tab with no adapter that was saved busy
    /// (its host died while hmux was closed) is not running anything; show it idle.
    pub fn idle_unreconnected(&self) {
        let ids: Vec<String> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                .filter(|a| {
                    a.acp.is_some() && matches!(a.status, Status::Running | Status::NeedsYou)
                })
                .map(|a| a.id.0.clone())
                .collect()
        };
        for id in ids {
            if self.tabs().get(&id).is_some_and(|t| t.conn.is_some()) {
                continue;
            }
            self.set_status(&id, Status::Idle, "host gone", false);
        }
        self.report_lost_turns();
        // A lead (or teammate) not reconnected: what was in flight to its gone adapter is owed again.
        let flying: Vec<String> = {
            let store = lock(&self.0.core.store);
            store
                .workspaces
                .iter()
                .flat_map(|w| w.agents.iter())
                .filter(|a| a.acp.as_ref().is_some_and(|i| !i.in_flight.is_empty()))
                .map(|a| a.id.0.clone())
                .collect()
        };
        for id in flying {
            if !self.tabs().get(&id).is_some_and(|t| t.conn.is_some()) {
                self.restore_in_flight(&id);
            }
        }
    }

    /// App exit: adapters that outlive hmux (tmux hosts) are let go, still running;
    /// plain child adapters end. Nothing hmux is not connected to is touched.
    pub fn detach_all(&self) {
        let plain: Vec<String> = {
            let mut tabs = self.tabs();
            // App exit: no lead may be woken (started) by a subagent stopping before it.
            for tab in tabs.values_mut().filter(|t| t.parent.is_none()) {
                tab.owner_stopped = true;
            }
            for (id, tab) in tabs
                .iter_mut()
                .filter(|(_, t)| t.conn.as_ref().is_some_and(|c| c.persistent))
            {
                if let Some(mut conn) = tab.conn.take() {
                    conn.stopping = true;
                    eventlog::log(format!("acp {id} detach gen {}", conn.gen));
                    // Dropped, not killed: the adapter keeps running in its host.
                }
                // Its turn goes on without hmux: nobody is told it stopped.
                tab.turn_origin = None;
                tab.queued = None;
                tab.permissions.clear();
                tab.reload_after_turn = false;
                // Straight to the view, not through the roll-up: nothing is announced at quit.
                tab.state = Some(AcpTabState::NotStarted);
                self.0.sink.state_changed(id, &AcpTabState::NotStarted);
            }
            tabs.iter()
                .filter(|(_, t)| t.conn.is_some())
                .map(|(id, _)| id.clone())
                .collect()
        };
        // Plain adapters end as at any exit. Hosts hmux has no connection to (never
        // reconnected, launching) are left alone: quitting never ends a host.
        for id in plain {
            self.stop(&id);
        }
    }

    /// The agent is gone: end the adapter and forget the tab.
    pub fn forget(&self, agent_id: &str) {
        let mut tabs = self.tabs();
        let subs: Vec<String> = tabs
            .iter()
            .filter(|(_, t)| t.parent.as_deref() == Some(agent_id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in subs
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(agent_id))
        {
            match tabs.remove(id) {
                Some(mut tab) => self.end_host(id, &mut tab),
                None => self.kill_unconnected(id),
            }
            self.drop_roll(id);
        }
    }

    fn kill(agent_id: &str, tab: &mut Tab) {
        tab.reattaching = false;
        if let Some(mut conn) = tab.conn.take() {
            conn.stopping = true;
            (conn.kill)();
            eventlog::log(format!("acp {agent_id} stop gen {}", conn.gen));
        }
    }

    /// End the tab's adapter for good (Stop, Remove, tidy, restart): through its
    /// connection, or, with none, its tmux host if one still runs. A launch in
    /// flight is not killed here: it ends itself once it sees it is unwanted.
    fn end_host(&self, agent_id: &str, tab: &mut Tab) {
        let connected = tab.conn.is_some();
        Self::kill(agent_id, tab);
        if !connected && tab.launching.is_none() {
            self.kill_unconnected(agent_id);
        }
    }

    /// End the agent's tmux host, if one runs, that hmux has no connection to.
    fn kill_unconnected(&self, agent_id: &str) {
        if let Some(k) = lock(&self.0.killer).clone() {
            k(agent_id);
        }
    }

    fn session_id(&self, agent_id: &str) -> Option<String> {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .and_then(|i| i.session_id.clone())
    }

    /// Write one message to the adapter; false when it could not be written.
    fn write(conn: &mut Conn, v: &Value) -> bool {
        match conn
            .stdin
            .write_all(line(v).as_bytes())
            .and_then(|_| conn.stdin.flush())
        {
            Ok(()) => true,
            Err(e) => {
                eventlog::log(format!("acp write failed: {e}"));
                false
            }
        }
    }

    fn request(conn: &mut Conn, method: &str, kind: Pending, params: Value) -> bool {
        conn.next_id += 1;
        let id = conn.next_id;
        conn.pending.insert(id, kind);
        Self::write(
            conn,
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
        )
    }

    fn set_state(&self, agent_id: &str, tab: &mut Tab, state: AcpTabState) {
        if tab.state.as_ref() != Some(&state) {
            let was_card = matches!(tab.state, Some(AcpTabState::Permission { .. }));
            let is_card = matches!(state, AcpTabState::Permission { .. });
            tab.state = Some(state.clone());
            // A replayed card is not news (`on_live` reports one still open).
            if was_card != is_card && tab.parent.is_none() && !tab.quiet {
                let id = agent_id.to_string();
                self.effect(Effect::Ticket(if is_card {
                    TicketNote::PermissionOpened(id)
                } else {
                    TicketNote::PermissionClosed(id)
                }));
            }
            self.0.sink.state_changed(agent_id, &state);
            self.note_state(agent_id, tab, &state);
            if let Some(lead) = tab.parent.as_deref() {
                self.0.sink.subagents_changed(lead);
            }
        }
    }

    /// Feed a synthetic hook event through the hook pipeline (status, banners, focus
    /// rules), after the window state is refreshed. Callers often hold the tabs lock, and
    /// the refresh waits for the main thread: the event runs once this thread holds no
    /// runtime lock, in order with every other status change (see [`Held`], [`Effect`]).
    fn hook(&self, agent_id: &str, event: HookEvent) {
        let msg = HookMessage {
            agent_id: agent_id.to_string(),
            event,
            ts_ms: now_ms(),
            pane: None,
            sub: None,
            origin: None,
        };
        self.effect(Effect::Hook(msg));
    }

    fn send_prompt(&self, agent_id: &str, tab: &mut Tab, text: String, files: Vec<String>) {
        let Some(sid) = self.session_id(agent_id) else {
            return;
        };
        if tab.conn.is_none() {
            return;
        }
        tab.turn_origin = Some(tab.next_origin.take().unwrap_or_default());
        self.new_turn_for_sub(agent_id, tab);
        let carries = tab.parent.is_none() || tab.teammate;
        // The id `request` gives the prompt below: what it carries is in flight under it.
        let prompt_id = tab.conn.as_ref().map_or(0, |c| c.next_id + 1);
        let text = if carries {
            let kind = match tab.next_kind.take() {
                Some(k) => k,
                None if tab.skip_auto_compact => TurnKind::Handoff,
                None => TurnKind::Ordinary,
            };
            self.take_for_prompt(agent_id, kind, text, prompt_id)
        } else {
            text
        };
        // Status first: the turn's end must land after its start.
        self.hook(agent_id, HookEvent::PromptSubmitted);
        let conn = tab.conn.as_mut().expect("checked above");
        let content = prompt_content(&text, &files);
        let written = Self::request(
            conn,
            "session/prompt",
            Pending::Prompt,
            json!({"sessionId": sid, "prompt": content}),
        );
        if carries {
            // Only now are the reports and notes it carries delivered (a prompt that never
            // got written leaves them owed; a crash before this leaves them in flight).
            self.prompt_written(agent_id, prompt_id, written);
        }
        if tab.parent.is_some() {
            // Saved so the turn still reaches the lead the same way if hmux restarts before it ends.
            let prompt_id = conn.next_id;
            self.save_turn(agent_id, tab.turn_origin.map(|o| (o, prompt_id)));
        }
        let shown = shown_prompt(&text, &files);
        let at = tab.conv.len();
        tab.conv.push_prompt(&shown);
        tab.conv.split_notes_in_last_prompt();
        self.set_state(agent_id, tab, AcpTabState::Running);
        self.0.sink.blocks_changed(agent_id, at);
    }

    /// Read the connection's stderr and stdout. For a reconnect after a dropped
    /// connection (`resume`), the host's replay starts with what this tab already
    /// handled, which is skipped (see [`Resume`]).
    fn spawn_readers(
        &self,
        agent_id: &str,
        gen: u64,
        stdout: Box<dyn Read + Send>,
        stderr: Box<dyn Read + Send>,
        resume: Resume,
    ) {
        let rt = self.clone();
        let id = agent_id.to_string();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut stderr = stderr;
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 || !rt.on_stderr(&id, gen, &buf[..n]) {
                    break;
                }
            }
        });
        let rt = self.clone();
        let id = agent_id.to_string();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            let mut raw = Vec::new();
            // Lines of the host's log seen so far (it holds the adapter's whole lifetime).
            let mut seen = Seen::default();
            // What earlier connections handled: never less is reported, even if this
            // one drops before its replay gets that far.
            let before = match resume {
                Resume::Fresh => Seen::default(),
                Resume::Live { out } => Seen { out, log: 0 },
                Resume::Replay { seen } => seen,
            };
            let mut replaying = true;
            let mut exited = false;
            loop {
                raw.clear();
                match r.read_until(b'\n', &mut raw) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let complete = raw.last() == Some(&b'\n');
                if complete {
                    raw.pop();
                }
                let l = String::from_utf8_lossy(&raw);
                // A tmux host's relay prefixes each line with where it came from (see
                // `hmux-hook acp-host`); a plain adapter's lines are bare JSON-RPC.
                let json = |s: &str| serde_json::from_str::<Value>(s).ok();
                let keep = match l.as_bytes().first() {
                    // Cut off mid-line by a dropped connection: the log has it whole.
                    Some(b'>' | b'<') if !complete => break,
                    Some(b'>') => {
                        seen.out += 1;
                        seen.log += u64::from(replaying);
                        let handled = replaying
                            && match resume {
                                Resume::Fresh => false,
                                Resume::Live { out } => seen.out <= out,
                                Resume::Replay { seen: s } => seen.log <= s.log,
                            };
                        handled || json(&l[1..]).is_none_or(|m| rt.on_message(&id, gen, &m))
                    }
                    Some(b'<') => {
                        seen.log += u64::from(replaying);
                        let handled = match resume {
                            Resume::Fresh => false,
                            // A live tab's own lines: it sent them.
                            Resume::Live { .. } => true,
                            Resume::Replay { seen: s } => seen.log <= s.log,
                        };
                        handled || json(&l[1..]).is_none_or(|m| rt.on_sent(&id, gen, &m))
                    }
                    Some(b'!') => serde_json::from_str::<String>(&l[1..])
                        .map_or(true, |e| rt.on_stderr(&id, gen, e.as_bytes())),
                    _ => match json(&l) {
                        None => true,
                        Some(m)
                            if m.get("jsonrpc").is_none()
                                && m.get("live") == Some(&Value::Bool(true)) =>
                        {
                            replaying = false;
                            match resume {
                                Resume::Live { .. } => rt.on_reattached(&id, gen),
                                Resume::Fresh | Resume::Replay { .. } => rt.on_live(&id, gen),
                            }
                        }
                        Some(m) if m.get("jsonrpc").is_none() && m.get("exited").is_some() => {
                            eventlog::log(format!("acp {id} host reports exit {}", m["exited"]));
                            exited = true;
                            break;
                        }
                        Some(m) => rt.on_message(&id, gen, &m),
                    },
                };
                if !keep {
                    return;
                }
            }
            let seen = Seen {
                out: seen.out.max(before.out),
                log: seen.log.max(before.log),
            };
            rt.on_exit(&id, gen, exited, seen);
        });
    }

    /// Keep the tail of the adapter's stderr (for a crash report); false once
    /// this connection is no longer the tab's.
    fn on_stderr(&self, agent_id: &str, gen: u64, bytes: &[u8]) -> bool {
        let mut tabs = self.tabs();
        let Some(tab) = tabs
            .get_mut(agent_id)
            .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
        else {
            return false;
        };
        tab.stderr.extend(bytes);
        while tab.stderr.len() > STDERR_TAIL {
            tab.stderr.pop_front();
        }
        true
    }

    /// A line hmux wrote to the adapter before it reconnected (a `<` line of the
    /// host's log): rebuild what it means for the tab. Nothing is sent again.
    fn on_sent(&self, agent_id: &str, gen: u64, msg: &Value) -> bool {
        let mut tabs = self.tabs();
        let Some(tab) = tabs
            .get_mut(agent_id)
            .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
        else {
            return false;
        };
        let id = msg.get("id");
        let prompting = tab
            .conn
            .as_ref()
            .is_some_and(|c| c.pending.values().any(|k| *k == Pending::Prompt));
        if let (Some("session/prompt"), Some(n), true) = (
            msg.get("method").and_then(Value::as_str),
            id.and_then(Value::as_u64),
            prompting,
        ) {
            // Sent mid-turn into Claude Code's queue: waiting until the turn hands off to it.
            let text = shown_content(&msg["params"]["prompt"]);
            let conn = tab.conn.as_mut().expect("checked above");
            conn.pending.insert(n, Pending::Queued(n));
            conn.next_id = conn.next_id.max(n);
            tab.next_queued_id += 1;
            let q = AcpQueued {
                id: tab.next_queued_id,
                text,
                files: Vec::new(),
                origin: Origin::Owner,
                sent: true,
            };
            tab.waiting.push_back((n, q));
            self.announce_queue(agent_id, tab);
            return true;
        }
        match msg.get("method").and_then(Value::as_str) {
            Some(method) => {
                let kind = match method {
                    "initialize" => Pending::Initialize,
                    "session/new" => Pending::New,
                    "session/load" => Pending::Load,
                    "session/set_mode" => Pending::SetMode,
                    // A pick made mid-turn was the user's: answered live, it must not run the
                    // start-up chain (`apply_next` / `start_ready`) under the running turn.
                    "session/set_config_option"
                        if tab
                            .conn
                            .as_ref()
                            .is_some_and(|c| c.pending.values().any(|k| *k == Pending::Prompt)) =>
                    {
                        Pending::SetConfig
                    }
                    "session/set_config_option" => Pending::ApplyConfig,
                    "session/prompt" => Pending::Prompt,
                    "_session/steering" => match id.and_then(Value::as_u64) {
                        Some(n) => {
                            let shown = shown_content(&msg["params"]["prompt"]);
                            let q = AcpQueued {
                                id: 0,
                                text: shown.clone(),
                                files: Vec::new(),
                                origin: Origin::Owner,
                                sent: false,
                            };
                            tab.steers.insert(n, (q, shown));
                            Pending::Steer(n)
                        }
                        None => return true,
                    },
                    // session/cancel, and anything else: nothing to rebuild.
                    _ => return true,
                };
                if matches!(kind, Pending::New | Pending::Load) && tab.quiet {
                    // The MCP server this session got still runs: its token works again.
                    self.recover_token(agent_id, &msg["params"]);
                }
                let Some(n) = id.and_then(Value::as_u64) else {
                    return true;
                };
                let conn = tab.conn.as_mut().expect("checked above");
                conn.pending.insert(n, kind);
                conn.next_id = conn.next_id.max(n);
                if kind == Pending::Prompt && tab.parent.is_some() && tab.quiet {
                    // The turn the previous hmux saved and never saw end: its origin is back, so
                    // its end (live or later in this replay) reaches the lead as it would have.
                    tab.turn_origin = self.saved_turn_origin(agent_id, n);
                    if tab.turn_origin == Some(Origin::Owner) {
                        // The owner typed to it before the restart (a store from before
                        // `owner_touched` was kept may not say so): it stays open.
                        self.mark_owner_touched(agent_id, tab);
                    }
                }
                if kind == Pending::Prompt {
                    let text: Vec<&str> = msg
                        .pointer("/params/prompt")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|c| c["type"] == "text")
                        .filter_map(|c| c["text"].as_str())
                        .collect();
                    let text = text.join("\n");
                    if tab.quiet {
                        // A cancelled message was put back in the queue when its cancel was
                        // replayed; this prompt is hmux sending it from there (the queue goes
                        // in order), so it is not owed again.
                        let shown = shown_content(&msg["params"]["prompt"]);
                        let it_is = |q: &AcpQueued| {
                            q.text == text || shown_prompt(&q.text, &q.files) == shown
                        };
                        if tab.queue.front().is_some_and(it_is) {
                            tab.queue.pop_front();
                            self.announce_queue(agent_id, tab);
                        }
                    }
                    if tab.quiet && (tab.parent.is_none() || tab.teammate) {
                        // The previous hmux wrote this prompt: what it carried was delivered,
                        // even if it died before it saved that (matched by id, not text).
                        self.prompt_written(agent_id, n, true);
                    }
                    let at = tab.conv.len();
                    tab.conv.push_prompt(&text);
                    tab.conv.split_notes_in_last_prompt();
                    self.set_state(agent_id, tab, AcpTabState::Running);
                    self.0.sink.blocks_changed(agent_id, at);
                }
            }
            None => {
                // Our answer to one of the adapter's requests: a permission card was settled.
                let Some(rpc) = id else { return true };
                let before = tab.permissions.len();
                tab.permissions.retain(|(r, _)| r != rpc);
                if tab.permissions.len() != before {
                    let next = tab
                        .permissions
                        .front()
                        .map(|(_, card)| card.clone())
                        .unwrap_or(AcpTabState::Running);
                    self.set_state(agent_id, tab, next);
                }
            }
        }
        true
    }

    /// The host's log has been replayed (`{"live":true}`): from here on the tab is
    /// live again, and its status is what the rebuilt tab says.
    fn on_live(&self, agent_id: &str, gen: u64) -> bool {
        let status = {
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return false;
            };
            if !tab.quiet {
                // A fresh launch's empty log: nothing was rebuilt, nothing to restore.
                return true;
            }
            tab.quiet = false;
            tab.reattaching = false;
            if tab.parent.is_some() && tab.turn_origin.is_none() {
                // The replay did not find the saved turn's prompt still running (it ended in
                // the log, or never got there): nothing is left to wait for.
                self.save_turn(agent_id, None);
            }
            let pending: Vec<Pending> = tab
                .conn
                .as_ref()
                .map(|c| c.pending.values().copied().collect())
                .unwrap_or_default();
            let prompt = pending.contains(&Pending::Prompt);
            let (state, status) = if let Some((_, card)) = tab.permissions.front() {
                (card.clone(), Status::NeedsYou)
            } else if prompt {
                (AcpTabState::Running, Status::Running)
            } else if !pending.is_empty() && matches!(tab.state(), AcpTabState::Starting) {
                // Reconnected mid-start: the rest of the start follows live.
                (AcpTabState::Starting, Status::Idle)
            } else if matches!(tab.state(), AcpTabState::Starting | AcpTabState::Running) {
                (AcpTabState::Ready, Status::Idle)
            } else {
                // Not logged in, or Ready already.
                (tab.state(), Status::Idle)
            };
            let card_open = matches!(state, AcpTabState::Permission { .. });
            self.set_state(agent_id, tab, state);
            if card_open && tab.parent.is_none() {
                // The replay stayed quiet about it: it is still open, and news now.
                self.effect(Effect::Ticket(TicketNote::PermissionOpened(
                    agent_id.to_string(),
                )));
            }
            // What a prompt that is not in the log carried never reached the adapter: owed
            // again. Under the tabs lock, so no prompt can go out (and carry it) in between.
            self.restore_in_flight(agent_id);
            // Its PromptSubmitted then sets the status.
            let sent = self.send_held_input(agent_id, tab);
            (!sent).then_some(status)
        };
        eventlog::log(format!("acp {agent_id} live gen {gen}"));
        if let Some(status) = status {
            self.set_status(agent_id, status, "reconnected", false);
        }
        // A lead whose subagents reconnected busy shows their roll-up, not just its own state.
        self.reeval_roll(agent_id);
        // Reports of turns that ended while hmux was closed (queued during the replay) go
        // out now, and a lead that comes up idle takes the wakes waiting for it.
        self.mark_due(agent_id);
        self.deliver_due();
        self.tidy_due();
        true
    }

    /// Input that arrived while the tab replayed or reconnected (typed, or a lead's
    /// wake) goes out now, as `start_ready` would send it; true if a prompt went.
    fn send_held_input(&self, agent_id: &str, tab: &mut Tab) -> bool {
        let sent = tab.state() == AcpTabState::Ready
            && match tab.queued.take() {
                Some((text, files)) => {
                    tab.next_origin = Some(std::mem::take(&mut tab.queued_origin));
                    self.send_prompt(agent_id, tab, text, files);
                    true
                }
                None => !tab.hold_queue && self.send_next(agent_id, tab),
            };
        if !matches!(tab.state(), AcpTabState::Ready | AcpTabState::Starting) {
            // Live mid-turn (or with a card open): the prompt held for start-up waits
            // in the queue instead, shown there, and goes when the turn ends.
            if let Some((text, files)) = tab.queued.take() {
                tab.next_queued_id += 1;
                let origin = std::mem::take(&mut tab.queued_origin);
                tab.queue.push_front(AcpQueued {
                    id: tab.next_queued_id,
                    text,
                    files,
                    origin,
                    sent: false,
                });
                self.announce_queue(agent_id, tab);
            }
        }
        // Live mid-turn: the owner's waiting messages go to Claude Code's queue.
        self.send_queue_ahead(agent_id, tab);
        sent
    }

    /// A reconnect after a dropped connection is live again (see
    /// [`AcpRuntime::reattach`]): input held meanwhile goes out.
    fn on_reattached(&self, agent_id: &str, gen: u64) -> bool {
        {
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return false;
            };
            tab.reattaching = false;
            self.send_held_input(agent_id, tab);
        }
        eventlog::log(format!("acp {agent_id} live again gen {gen}"));
        // Wakes held back while it reconnected (see `deliver_to`) go out now.
        self.mark_due(agent_id);
        self.deliver_due();
        true
    }

    /// Handle one message from the adapter; false once this connection is
    /// no longer the tab's (stopped or replaced).
    fn on_message(&self, agent_id: &str, gen: u64, msg: &Value) -> bool {
        let mut hooks = Vec::new();
        let mut reload = false;
        let quiet;
        {
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return false;
            };
            quiet = tab.quiet;
            let method = msg.get("method").and_then(Value::as_str);
            let id = msg.get("id");
            match (method, id) {
                (Some("session/update"), None) => {
                    if let Some(u) = msg.pointer("/params/update") {
                        if u["sessionUpdate"] == "available_commands_update" {
                            tab.commands = u["availableCommands"]
                                .as_array()
                                .map(|a| a.iter().filter_map(AcpCommand::parse).collect())
                                .unwrap_or_default();
                            self.0.sink.commands_changed(agent_id, &tab.commands);
                        } else if u["sessionUpdate"] == "config_option_update" {
                            self.apply_config(agent_id, tab, &u["configOptions"]);
                        } else if u["sessionUpdate"] == "usage_update" {
                            let pct = match (u["used"].as_f64(), u["size"].as_f64()) {
                                (Some(used), Some(size)) if size > 0.0 && used.is_finite() => {
                                    Some(used / size * 100.0)
                                }
                                _ => None,
                            };
                            if let Some(ev) = pct.and_then(|p| {
                                crate::agent_model::apply_context(&self.0.core, agent_id, p)
                            }) {
                                self.0.sink.context_changed(ev);
                            }
                        } else {
                            if let Some(&first) = tab.conv.apply(u).iter().min() {
                                self.0.sink.blocks_changed(agent_id, first);
                            }
                            // A replay (reconnect or loaded session) tells of tasks
                            // that may be long over: the next liveness check decides.
                            let replay = tab.quiet
                                || tab.conn.as_ref().is_some_and(|c| {
                                    c.pending.values().any(|k| *k == Pending::Load)
                                });
                            if self.is_claude(agent_id) && tab.bg.observe(u, replay, now_ms()) {
                                self.0.sink.bg_tasks_changed(agent_id);
                            }
                        }
                    }
                }
                (Some(m), None) if m.ends_with("auth/status_update") => {
                    if msg.pointer("/params/state").and_then(Value::as_str)
                        == Some("unauthenticated")
                    {
                        self.set_state(agent_id, tab, AcpTabState::NotLoggedIn);
                    }
                }
                (Some("session/request_permission"), Some(rpc)) => {
                    let p = &msg["params"];
                    let options = p["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|o| PermissionOption {
                            id: o["optionId"].as_str().unwrap_or_default().to_string(),
                            label: o["name"].as_str().unwrap_or_default().to_string(),
                            kind: o["kind"].as_str().unwrap_or_default().to_string(),
                        })
                        .collect();
                    let title = p
                        .pointer("/toolCall/title")
                        .and_then(Value::as_str)
                        .unwrap_or("Use a tool")
                        .to_string();
                    let tool = tab
                        .conv
                        .blocks_from(0)
                        .iter()
                        .rev()
                        .find_map(|b| match &b.block {
                            Block::ToolUse { id, name, .. }
                                if Some(id.as_str())
                                    == p.pointer("/toolCall/toolCallId")
                                        .and_then(Value::as_str) =>
                            {
                                Some(name.clone())
                            }
                            _ => None,
                        })
                        // Never the title: for Bash it is the command, and the
                        // tool name reaches banners and the event log.
                        .unwrap_or_else(|| "a tool".to_string());
                    let request_id = match rpc {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    let card = AcpTabState::Permission {
                        request_id,
                        title,
                        options,
                    };
                    let first = tab.permissions.is_empty();
                    tab.permissions.push_back((rpc.clone(), card.clone()));
                    if first {
                        self.set_state(agent_id, tab, card);
                        hooks.push(HookEvent::PermissionRequested { tool_name: tool });
                    }
                }
                (Some("elicitation/create"), Some(rpc)) => match elicit::parse_form(&msg["params"])
                {
                    Some((message, fields)) => {
                        let request_id = match rpc {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        let card = AcpTabState::Question {
                            request_id,
                            message,
                            fields,
                        };
                        let first = tab.permissions.is_empty();
                        tab.permissions.push_back((rpc.clone(), card.clone()));
                        if first {
                            self.set_state(agent_id, tab, card);
                            // The terminal's signal for a question: Needs you, "Has a question for you".
                            hooks.push(HookEvent::ToolStarting {
                                tool_name: "AskUserQuestion".into(),
                            });
                        }
                    }
                    None => {
                        // A form hmux can't show whole (url mode, an unknown field): declined.
                        // Replayed, it was declined back then and the owner was told.
                        if let Some(conn) = tab.conn.as_mut().filter(|_| !tab.quiet) {
                            Self::write(
                                conn,
                                &json!({"jsonrpc": "2.0", "id": rpc, "result": {"action": "decline"}}),
                            );
                            self.0
                                .sink
                                .notice(agent_id, "Claude asked for input hmux can't show yet");
                        }
                    }
                },
                (Some(_), Some(rpc)) => {
                    // A client method we don't offer (a replayed one was answered back then).
                    if let Some(conn) = tab.conn.as_mut().filter(|_| !tab.quiet) {
                        Self::write(
                            conn,
                            &json!({"jsonrpc": "2.0", "id": rpc, "error": {"code": -32601, "message": "not supported by hmux"}}),
                        );
                    }
                }
                (None, Some(rpc)) => {
                    let kind = rpc
                        .as_u64()
                        .and_then(|n| tab.conn.as_mut().and_then(|c| c.pending.remove(&n)));
                    if let Some(kind) = kind {
                        self.on_response(agent_id, tab, kind, msg, &mut hooks);
                        // A reload asked for mid-turn runs once the tab is idle again.
                        if tab.reload_after_turn
                            && (tab.conn.is_none() || tab.state() == AcpTabState::Ready)
                        {
                            // The flag stays set until the reload really runs.
                            reload = tab.conn.is_some();
                            tab.reload_after_turn = reload;
                        }
                    }
                }
                _ => {}
            }
        }
        if quiet {
            // Replaying the host's log: no status alerts, wakes or tidy for the past.
            return true;
        }
        for h in hooks {
            self.hook(agent_id, h);
        }
        if reload {
            self.reload_if_idle(agent_id);
        }
        self.deliver_due();
        self.tidy_due();
        true
    }

    fn on_response(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        kind: Pending,
        msg: &Value,
        hooks: &mut Vec<HookEvent>,
    ) {
        if tab.quiet {
            return self.on_replayed_response(agent_id, tab, kind, msg);
        }
        if let Pending::Steer(id) = kind {
            return self.steer_answered(agent_id, tab, id, msg);
        }
        if let Pending::Queued(id) = kind {
            return self.queued_answered(agent_id, tab, id, msg);
        }
        if kind == Pending::Prompt && Self::handed_off(tab, msg) {
            // Not the end: Claude took the next message in, and the turn goes on.
            return self.take_in_next(agent_id, tab);
        }
        if let Some(err) = msg.get("error") {
            if kind == Pending::ApplyConfig {
                // A remembered pick the adapter refused: not the user's doing, nothing to announce.
                eventlog::log(format!(
                    "acp {agent_id} ApplyConfig error: {}",
                    err.get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("error")
                ));
                self.apply_next(agent_id, tab);
                return;
            }
            if kind == Pending::SetConfig {
                // A refused pick (e.g. an unavailable model) is not a crash.
                let text = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                eventlog::log(format!("acp {agent_id} SetConfig error: {text}"));
                tab.picks.pop_front();
                self.0.sink.config_error(agent_id, text);
                return;
            }
            if kind == Pending::SetMode {
                // E.g. bypass is turned off by policy: stay in the adapter's mode.
                let text = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                eventlog::log(format!("acp {agent_id} SetMode error: {text}"));
                self.mode_set(agent_id, tab);
                return;
            }
            let code = err.get("code").and_then(Value::as_i64);
            eventlog::log(format!("acp {agent_id} {kind:?} error {code:?}"));
            if kind == Pending::Load {
                // The stored session is gone: start a fresh one.
                tab.conv = Conversation::default();
                self.new_session(agent_id, tab);
                return;
            }
            if code == Some(AUTH_REQUIRED) {
                tab.queued = None;
                self.set_state(agent_id, tab, AcpTabState::NotLoggedIn);
                if kind == Pending::Prompt {
                    hooks.push(HookEvent::SessionEnded {
                        reason: "auth".into(),
                    });
                }
                return;
            }
            let text = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("error")
                .to_string();
            if kind == Pending::Prompt {
                tab.conv.apply(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": format!("Error: {text}")}}));
                self.0
                    .sink
                    .blocks_changed(agent_id, tab.conv.len().saturating_sub(1));
                self.finish_turn(agent_id, tab, subagents::TurnEnd::Failed);
                self.set_state(agent_id, tab, AcpTabState::Ready);
                self.flush_held_picks(agent_id, tab);
                if tab.parent.is_none() {
                    self.effect(Effect::Ticket(TicketNote::TurnEnded {
                        agent_id: agent_id.to_string(),
                        cancelled: false,
                    }));
                }
                hooks.push(HookEvent::Stopped { last_message: None });
            } else {
                Self::kill(agent_id, tab);
                self.set_state(agent_id, tab, AcpTabState::Crashed { stderr_tail: text });
            }
            return;
        }
        let result = &msg["result"];
        match kind {
            Pending::Initialize => {
                let load = result
                    .pointer("/agentCapabilities/loadSession")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let steering = result
                    .pointer("/_meta/steering/supported")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let queueing = result
                    .pointer("/agentCapabilities/_meta/claudeCode/promptQueueing")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(c) = tab.conn.as_mut() {
                    c.load_supported = load;
                    c.steering = steering;
                    c.prompt_queueing = queueing;
                }
                let force_new = std::mem::take(&mut tab.force_new);
                match self.session_id(agent_id).filter(|_| load && !force_new) {
                    Some(sid) => {
                        tab.conv = Conversation::default();
                        let cwd = self.cwd(agent_id);
                        if let Some(conn) = tab.conn.as_mut() {
                            Self::request(
                                conn,
                                "session/load",
                                Pending::Load,
                                json!({
                                    "sessionId": sid, "cwd": cwd, "mcpServers": self.mcp_servers(agent_id), "_meta": self.session_meta(agent_id),
                                }),
                            );
                        }
                    }
                    None => self.new_session(agent_id, tab),
                }
            }
            Pending::ApplyConfig => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                self.apply_next(agent_id, tab);
            }
            Pending::SetConfig => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                if let Some((category, value, remember)) = tab.picks.pop_front().flatten() {
                    // The tab's own pick: a reload or restart starts it the same way.
                    let start = tab.start_picks.get_or_insert_with(Default::default);
                    match category.as_str() {
                        "mode" => start.mode = Some(value.clone()),
                        _ => start.effort = Some(value.clone()),
                    }
                    // A subagent's picks are its own: never the saved defaults.
                    if remember && tab.parent.is_none() {
                        self.save_pick(&category, &value);
                    }
                }
                // Always answer the pick, even when nothing changed, so the UI settles.
                self.0.sink.config_changed(agent_id, &tab.config);
            }
            Pending::New => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                self.store_session_id(agent_id, result);
                self.set_mode(agent_id, tab, true);
            }
            Pending::Load => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                if !tab.conv.is_empty() {
                    self.0.sink.blocks_changed(agent_id, 0);
                }
                self.set_mode(agent_id, tab, false);
            }
            Pending::Steer(_) | Pending::Queued(_) => unreachable!("answered above"),
            Pending::SetMode => self.mode_set(agent_id, tab),
            Pending::Prompt => {
                tab.permissions.clear();
                // Record the turn (and queue any wake for the lead) before the tab turns Ready,
                // so the lead's roll-up sees the wake and doesn't announce Finished early.
                let end = if result["stopReason"] == "cancelled" {
                    subagents::TurnEnd::Cancelled
                } else {
                    subagents::TurnEnd::Done
                };
                self.finish_turn(agent_id, tab, end);
                self.set_state(agent_id, tab, AcpTabState::Ready);
                self.flush_held_picks(agent_id, tab);
                if tab.parent.is_none() {
                    self.mark_due(agent_id);
                }
                // The next queued message continues the work: no Finished in between.
                let hold = std::mem::take(&mut tab.hold_queue);
                let skip_compact = std::mem::take(&mut tab.skip_auto_compact);
                if self.below_compact_threshold(agent_id) {
                    tab.auto_compact_blocked = false;
                }
                if !hold && !tab.reload_after_turn && self.send_next(agent_id, tab) {
                    return;
                }
                if !hold
                    && !tab.reload_after_turn
                    && !skip_compact
                    && !tab.auto_compact_blocked
                    && self.auto_compact_due(agent_id)
                {
                    tab.auto_compact_blocked = true;
                    self.send_prompt(agent_id, tab, "/compact".to_string(), Vec::new());
                    return;
                }
                let last = tab
                    .conv
                    .blocks_from(0)
                    .iter()
                    .rev()
                    .find_map(|b| match &b.block {
                        Block::Text { text } => Some(text.clone()),
                        _ => None,
                    });
                // The turn ends here (nothing queued or owed continues it): tell the board.
                let turn_over = |rt: &Self| {
                    if tab.parent.is_none() {
                        rt.effect(Effect::Ticket(TicketNote::TurnEnded {
                            agent_id: agent_id.to_string(),
                            cancelled: end == subagents::TurnEnd::Cancelled,
                        }));
                    }
                };
                if tab.parent.is_none() && self.defer_stop(agent_id, last.clone()) {
                    turn_over(self);
                    return;
                }
                if tab.parent.is_none() && !tab.owner_stopped && self.wake_owed(agent_id) {
                    // Subagents reported during this turn: their wake turn goes out next
                    // (`deliver_due` below) and ends with the one Finished.
                    self.set_status(agent_id, Status::Idle, "turn done, wake owed", false);
                    return;
                }
                turn_over(self);
                hooks.push(HookEvent::Stopped { last_message: last });
            }
        }
    }

    /// A turn's prompt answered while a prompt sent after it waits: Claude Code
    /// ended that turn to take the next one in (a stopped turn ends them all).
    fn handed_off(tab: &Tab, msg: &Value) -> bool {
        !tab.waiting.is_empty()
            && msg.get("error").is_none()
            && msg.pointer("/result/stopReason").and_then(Value::as_str) != Some("cancelled")
    }

    /// A response replayed from a reconnected adapter's log: take in what the
    /// adapter said, never do what hmux did next. That (the next request, the
    /// queued message, auto-compact, the Finished alert) already happened and is
    /// in the log itself, or was hmux's to announce at the time.
    fn on_replayed_response(&self, agent_id: &str, tab: &mut Tab, kind: Pending, msg: &Value) {
        if let Pending::Queued(id) = kind {
            return self.queued_answered(agent_id, tab, id, msg);
        }
        if kind == Pending::Prompt && Self::handed_off(tab, msg) {
            return self.take_in_next(agent_id, tab);
        }
        if let Pending::Steer(id) = kind {
            // Joined the turn: show it. Otherwise the previous hmux sent or queued it itself.
            let joined = msg.pointer("/result/outcome").and_then(Value::as_str) == Some("injected");
            if let Some((_, shown)) = tab.steers.remove(&id).filter(|_| joined) {
                let at = tab.conv.len();
                tab.conv.push_prompt(&shown);
                self.0.sink.blocks_changed(agent_id, at);
            }
            return;
        }
        if let Some(err) = msg.get("error") {
            if err.get("code").and_then(Value::as_i64) == Some(AUTH_REQUIRED) {
                self.set_state(agent_id, tab, AcpTabState::NotLoggedIn);
            } else if kind == Pending::Load {
                tab.conv = Conversation::default();
            } else if kind == Pending::Prompt {
                let text = err
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                tab.conv.apply(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": format!("Error: {text}")}}));
                self.0
                    .sink
                    .blocks_changed(agent_id, tab.conv.len().saturating_sub(1));
                self.finish_turn(agent_id, tab, subagents::TurnEnd::Failed);
                self.set_state(agent_id, tab, AcpTabState::Ready);
            }
            return;
        }
        let result = &msg["result"];
        match kind {
            Pending::Initialize => {
                let load = result
                    .pointer("/agentCapabilities/loadSession")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let steering = result
                    .pointer("/_meta/steering/supported")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let queueing = result
                    .pointer("/agentCapabilities/_meta/claudeCode/promptQueueing")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if let Some(c) = tab.conn.as_mut() {
                    c.load_supported = load;
                    c.steering = steering;
                    c.prompt_queueing = queueing;
                }
            }
            Pending::New => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                self.store_session_id(agent_id, result);
            }
            Pending::Load => {
                self.apply_config(agent_id, tab, &result["configOptions"]);
                if !tab.conv.is_empty() {
                    self.0.sink.blocks_changed(agent_id, 0);
                }
            }
            Pending::ApplyConfig | Pending::SetConfig => {
                self.apply_config(agent_id, tab, &result["configOptions"])
            }
            Pending::SetMode | Pending::Steer(_) | Pending::Queued(_) => {}
            Pending::Prompt => {
                tab.permissions.clear();
                let end = if result["stopReason"] == "cancelled" {
                    subagents::TurnEnd::Cancelled
                } else {
                    subagents::TurnEnd::Done
                };
                self.finish_turn(agent_id, tab, end);
                self.set_state(agent_id, tab, AcpTabState::Ready);
            }
        }
    }

    /// A Claude tab (not Cursor); unknown agents count as Claude.
    pub(super) fn is_claude(&self, agent_id: &str) -> bool {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref().map(|i| i.is_claude()))
            .unwrap_or(true)
    }

    fn store_session_id(&self, agent_id: &str, result: &Value) {
        let sid = result
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let mut store = lock(&self.0.core.store);
        if store.set_acp_session_id(&AgentId(agent_id.to_string()), Some(&sid)) {
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
    }

    fn cwd(&self, agent_id: &str) -> String {
        self.agent_cwd(agent_id)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Where the agent works: its own worktree when it has one that still
    /// exists, else its project folder. `None` for an unknown ACP agent.
    fn agent_cwd(&self, agent_id: &str) -> Option<PathBuf> {
        let store = lock(&self.0.core.store);
        let a = store
            .agent(&AgentId(agent_id.to_string()))
            .filter(|a| a.acp.is_some())?;
        if let Some(wt) = a
            .acp
            .as_ref()
            .and_then(|i| i.worktree.as_ref())
            .filter(|w| w.path.is_dir())
        {
            let inner = wt.path.join(&wt.subdir);
            return Some(if inner.is_dir() {
                inner
            } else {
                wt.path.clone()
            });
        }
        store.workspace(&a.workspace_id).map(|w| w.path.clone())
    }

    fn new_session(&self, agent_id: &str, tab: &mut Tab) {
        let cwd = self.cwd(agent_id);
        if let Some(conn) = tab.conn.as_mut() {
            Self::request(
                conn,
                "session/new",
                Pending::New,
                json!({"cwd": cwd, "mcpServers": self.mcp_servers(agent_id), "_meta": self.session_meta(agent_id)}),
            );
        }
    }

    /// Start the session in the saved mode: Claude's for a Claude tab; for a
    /// Cursor tab, the saved Cursor mode, on a brand-new session only (`fresh`).
    fn set_mode(&self, agent_id: &str, tab: &mut Tab, fresh: bool) {
        if !self.is_claude(agent_id) {
            tab.cursor_defaults = fresh;
            return self.set_cursor_mode(agent_id, tab, fresh);
        }
        let Some(sid) = self.session_id(agent_id) else {
            return;
        };
        let picked = tab.start_picks.as_ref().and_then(|p| p.mode.clone());
        let mode = match picked {
            Some(m) => m,
            // Claude Code's own default mode stands: nothing to send.
            None if self.0.core.settings().use_default_settings => {
                return self.mode_set(agent_id, tab)
            }
            None => self.0.core.settings().claude_mode,
        };
        if let Some(conn) = tab.conn.as_mut() {
            Self::request(
                conn,
                "session/set_mode",
                Pending::SetMode,
                json!({"sessionId": sid, "modeId": mode}),
            );
        }
    }

    /// Put a new Cursor session in the saved Cursor mode when the adapter
    /// offers it and the session isn't in it already; otherwise nothing is sent.
    /// Never touches a resumed session, and never reads Claude's mode.
    fn set_cursor_mode(&self, agent_id: &str, tab: &mut Tab, fresh: bool) {
        let want = self.0.core.settings().cursor_mode;
        let differs = fresh
            && tab
                .config
                .iter()
                .find(|o| o.category.as_deref() == Some("mode"))
                .is_some_and(|o| o.current != want && o.options.iter().any(|c| c.value == want));
        let (Some(sid), true) = (self.session_id(agent_id), differs) else {
            return self.mode_set(agent_id, tab);
        };
        let Some(conn) = tab.conn.as_mut() else {
            return self.mode_set(agent_id, tab);
        };
        Self::request(
            conn,
            "session/set_mode",
            Pending::SetMode,
            json!({"sessionId": sid, "modeId": want}),
        );
    }

    /// The session's mode is settled: ready, and send what was typed meanwhile.
    fn mode_set(&self, agent_id: &str, tab: &mut Tab) {
        tab.apply_model_tried = false;
        tab.apply_effort_tried = false;
        self.apply_next(agent_id, tab);
    }

    /// Set the next remembered pick (model, then effort) or, when none is left,
    /// finish starting. One at a time: the effort list depends on the model.
    fn apply_next(&self, agent_id: &str, tab: &mut Tab) {
        if let (Some(sid), Some((id, value))) = (
            self.session_id(agent_id),
            self.next_saved_set(agent_id, tab),
        ) {
            if let Some(conn) = tab.conn.as_mut() {
                Self::request(
                    conn,
                    "session/set_config_option",
                    Pending::ApplyConfig,
                    json!({"sessionId": sid, "configId": id, "value": value}),
                );
                return;
            }
        }
        self.start_ready(agent_id, tab);
    }

    fn start_ready(&self, agent_id: &str, tab: &mut Tab) {
        self.set_state(agent_id, tab, AcpTabState::Ready);
        if tab.parent.is_none() {
            // Wake-ups held while this lead was stopped or starting are due now.
            self.mark_due(agent_id);
        }
        if let Some((text, files)) = tab.queued.take() {
            tab.next_origin = Some(std::mem::take(&mut tab.queued_origin));
            self.send_prompt(agent_id, tab, text, files);
        } else if !tab.hold_queue {
            self.send_next(agent_id, tab);
        }
    }

    /// A mode, model or effort picked in a tab becomes what new, restarted and
    /// rolled-over tabs start with.
    fn save_pick(&self, category: &str, value: &str) {
        let cur = self.0.core.settings();
        if cur.use_default_settings {
            return;
        }
        let mut next = cur.clone();
        match category {
            "mode" => next.claude_mode = value.to_string(),
            "thought_level" => next.claude_effort = Some(value.to_string()),
            _ => return,
        }
        if next == cur {
            return;
        }
        match self.0.core.update_settings(next) {
            Ok(saved) => self.0.sink.settings_changed(&saved),
            Err(e) => eventlog::log(format!("saving claude {category} {value} failed: {e:#}")),
        }
    }

    /// The tab's context is known and below the auto-compact threshold again.
    fn below_compact_threshold(&self, agent_id: &str) -> bool {
        let t = self.0.core.settings().auto_compact_threshold;
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.context_pct)
            .is_some_and(|p| p < t)
    }

    /// The auto-compact setting is on and the tab's context has reached its threshold.
    fn auto_compact_due(&self, agent_id: &str) -> bool {
        let s = self.0.core.settings();
        // `/compact` is a Claude command: never sent to Cursor.
        if !s.auto_compact || !self.is_claude(agent_id) {
            return false;
        }
        let pct = lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.context_pct);
        pct.is_some_and(|p| p >= s.auto_compact_threshold)
    }

    /// The next remembered model/effort to set: offered by the adapter (as of
    /// now) and not already current.
    fn next_saved_set(&self, agent_id: &str, tab: &mut Tab) -> Option<(String, String)> {
        let s = self.0.core.settings();
        if !self.is_claude(agent_id) {
            return Self::next_cursor_model(&s, tab);
        }
        // With the owner's Claude Code setup in use, its own effort stands.
        let remembered_effort = if s.use_default_settings {
            None
        } else {
            s.claude_effort
        };
        let (saved_model, saved_effort) = match &tab.start_picks {
            Some(p) => (
                p.model.clone().or(s.default_model),
                p.effort.clone().or(remembered_effort),
            ),
            None => (s.default_model, remembered_effort),
        };
        let pick =
            |tried: &mut bool, category: &str, saved: Option<String>| -> Option<(String, String)> {
                if std::mem::replace(tried, true) {
                    return None;
                }
                let want = saved?;
                let o = tab
                    .config
                    .iter()
                    .find(|o| o.category.as_deref() == Some(category))?;
                let offered = |v: &str| o.options.iter().any(|c| c.value == v);
                // The default model is a terminal-style id or alias; the adapter lists its own
                // values, so fall back from the exact id to its family alias (`claude-sonnet-5-5` -> `sonnet`).
                let want = if offered(&want) {
                    want
                } else {
                    hmux_core::models::alias_for(&want)
                        .filter(|a| offered(a))
                        .map(String::from)?
                };
                (o.current != want).then(|| (o.id.clone(), want))
            };
        let mut model_tried = tab.apply_model_tried;
        let mut effort_tried = tab.apply_effort_tried;
        let found = pick(&mut model_tried, "model", saved_model)
            .or_else(|| pick(&mut effort_tried, "thought_level", saved_effort));
        tab.apply_model_tried = model_tried;
        tab.apply_effort_tried = effort_tried;
        found
    }

    /// A new Cursor session's saved model, once: offered by the adapter and not
    /// already current. Cursor tabs never read Claude's `default_model`, and a
    /// resumed session keeps its own model.
    fn next_cursor_model(
        s: &hmux_core::settings::Settings,
        tab: &mut Tab,
    ) -> Option<(String, String)> {
        if std::mem::replace(&mut tab.apply_model_tried, true) || !tab.cursor_defaults {
            return None;
        }
        let want = s.cursor_model.clone()?;
        let o = tab
            .config
            .iter()
            .find(|o| o.category.as_deref() == Some("model"))?;
        (o.current != want && o.options.iter().any(|c| c.value == want))
            .then(|| (o.id.clone(), want))
    }

    /// Whether a dropped host connection may be reconnected once more (see
    /// [`MAX_REATTACHES`]); counts the attempt.
    fn may_reattach(&self, tab: &mut Tab) -> bool {
        if lock(&self.0.attacher).is_none() {
            return false;
        }
        let now = std::time::Instant::now();
        if tab
            .last_reattach
            .is_none_or(|t| now.duration_since(t) > REATTACH_WINDOW)
        {
            tab.reattaches = 0;
        }
        if tab.reattaches >= MAX_REATTACHES {
            return false;
        }
        tab.reattaches += 1;
        tab.last_reattach = Some(now);
        true
    }

    /// The host dropped this connection (e.g. a slow read stalled its writes)
    /// but may still run: connect again, keeping the tab as it is and handling
    /// only what the host's log holds beyond what was already `seen`.
    /// False when there is no host to reconnect to (the caller reports the crash).
    fn reattach(&self, agent_id: &str, gen: u64, host_pid: u32, seen: Seen) -> bool {
        let Some(attacher) = lock(&self.0.attacher).clone() else {
            return false;
        };
        let one = self.launch_lock(agent_id);
        let _one_at_a_time = self.held(&one);
        // Socket I/O: no tabs lock held. `None` when the session (or its relay) is gone.
        let Some(sp) = attacher(agent_id) else {
            return false;
        };
        let mut tabs = self.tabs();
        let Some(tab) = tabs
            .get_mut(agent_id)
            .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
        else {
            // Stopped or started again meanwhile: that already ended this host,
            // so the new connection is just let go (never killed: the session
            // name may already be a new launch's).
            return true;
        };
        if sp.host_pid != host_pid {
            eventlog::log(format!("acp {agent_id} reattach found another adapter"));
            return false;
        }
        // A tab still rebuilding from the log goes on rebuilding; a live one goes on live.
        let resume = if tab.quiet {
            Resume::Replay { seen }
        } else {
            Resume::Live { out: seen.out }
        };
        let new_gen = self.next_gen();
        let conn = tab.conn.as_mut().expect("matched above");
        conn.gen = new_gen;
        conn.stdin = sp.stdin;
        conn.kill = sp.kill;
        eventlog::log(format!("acp {agent_id} reattach gen {gen} -> {new_gen}"));
        self.spawn_readers(agent_id, new_gen, sp.stdout, sp.stderr, resume);
        true
    }

    /// The adapter's stdout closed: `exited` when its host said the adapter
    /// ended; `seen` is how much of the host's log was handled.
    fn on_exit(&self, agent_id: &str, gen: u64, exited: bool, seen: Seen) {
        let (crashed, last_words, top_level) = {
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return;
            };
            if tab.conn.as_ref().is_some_and(|c| c.stopping) {
                return;
            }
            // A host connection lost without `exited` is no crash while the
            // session lives: reconnect (a crash only when the host is gone).
            let host_pid = tab
                .conn
                .as_ref()
                .filter(|c| c.persistent && !exited)
                .map(|c| c.host_pid);
            if let Some(host_pid) = host_pid.filter(|_| self.may_reattach(tab)) {
                tab.reattaching = true;
                drop(tabs);
                if self.reattach(agent_id, gen, host_pid, seen) {
                    return;
                }
            } else {
                drop(tabs);
            }
            // Give the stderr reader a moment to collect the last words.
            std::thread::sleep(std::time::Duration::from_millis(50));
            let mut tabs = self.tabs();
            let Some(tab) = tabs
                .get_mut(agent_id)
                .filter(|t| t.conn.as_ref().is_some_and(|c| c.gen == gen))
            else {
                return;
            };
            // Reap the exited child (kill on an exited process is harmless, and waits);
            // for a tmux host, end its session and remove its files.
            tab.reattaching = false;
            if let Some(mut conn) = tab.conn.take() {
                (conn.kill)();
            }
            tab.queued = None;
            tab.permissions.clear();
            tab.reload_after_turn = false;
            tab.quiet = false;
            self.report_crash(agent_id, tab);
            let tail = String::from_utf8_lossy(&tab.stderr.iter().copied().collect::<Vec<_>>())
                .into_owned();
            let last_words = tail
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(String::from);
            let crashed = if matches!(
                tab.state(),
                AcpTabState::NotLoggedIn
                    | AcpTabState::ClaudeNotInstalled
                    | AcpTabState::CursorNotInstalled
            ) {
                false
            } else {
                self.set_state(agent_id, tab, AcpTabState::Crashed { stderr_tail: tail });
                true
            };
            (crashed, last_words, tab.parent.is_none())
        };
        eventlog::log(format!(
            "acp {agent_id} adapter exited gen {gen} crashed {crashed}"
        ));
        self.notify_waiters();
        self.deliver_due();
        if crashed {
            self.set_status(agent_id, Status::Stopped, "adapter exited", false);
        }
        if top_level {
            self.effect(Effect::Ticket(TicketNote::TabExited {
                agent_id: agent_id.to_string(),
                error: last_words,
            }));
        }
    }
}

/// A file's name (the last path component).
/// A prompt's ACP content: its text, then each attached file: an image inline (Claude
/// sees it), anything else as a link Claude can read.
fn prompt_content(text: &str, files: &[String]) -> Vec<Value> {
    let mut content = Vec::new();
    if !text.is_empty() {
        content.push(json!({"type": "text", "text": text}));
    }
    content.extend(files.iter().map(|f| {
        inline_image(f).unwrap_or_else(
            || json!({"type": "resource_link", "uri": file_uri(f), "name": file_name(f)}),
        )
    }));
    content
}

/// Largest image sent inline: the API takes up to 5 MB of base64.
const MAX_INLINE_IMAGE: u64 = 3_750_000;

/// An image file as an ACP `image` block, if it is one Claude reads and small enough.
fn inline_image(path: &str) -> Option<Value> {
    use base64::Engine;
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    };
    if std::fs::metadata(path).ok()?.len() > MAX_INLINE_IMAGE {
        return None;
    }
    let data = base64::engine::general_purpose::STANDARD.encode(std::fs::read(path).ok()?);
    Some(json!({"type": "image", "data": data, "mimeType": mime, "uri": file_uri(path)}))
}

/// How the transcript shows a prompt: its text, then an `@name` per file.
fn shown_prompt(text: &str, files: &[String]) -> String {
    let names: Vec<String> = files.iter().map(|f| file_name(f)).collect();
    with_mentions(text.to_string(), &names)
}

/// [`shown_prompt`] rebuilt from sent ACP content (a host log's replay).
fn shown_content(content: &Value) -> String {
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    let text: Vec<&str> = blocks
        .iter()
        .filter(|c| c["type"] == "text")
        .filter_map(|c| c["text"].as_str())
        .collect();
    let names: Vec<String> = blocks
        .iter()
        .filter_map(|c| match c["type"].as_str() {
            Some("resource_link") => c["name"].as_str().map(str::to_string),
            Some("image") => c["uri"]
                .as_str()
                .map(|u| percent_decode(u.rsplit('/').next().unwrap_or(u))),
            _ => None,
        })
        .collect();
    with_mentions(text.join("\n"), &names)
}

fn with_mentions(text: String, names: &[String]) -> String {
    let mentions: Vec<String> = names.iter().map(|n| format!("@{n}")).collect();
    match (text.is_empty(), mentions.is_empty()) {
        (_, true) => text,
        (true, false) => mentions.join(" "),
        (false, false) => format!("{text}\n\n{}", mentions.join(" ")),
    }
}

/// Undo [`file_uri`]'s `%XX` escapes.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (
            b[i],
            b.get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()),
        ) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// `file://` URI of an absolute path, percent-encoding all but unreserved
/// characters and `/`.
fn file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `_meta` for `session/new` and `session/load`: with `setup` the owner's
/// Claude Code settings, CLAUDE.md, skills and plugins load; without, none do.
fn session_options_meta(setup: bool) -> Value {
    let sources = if setup {
        json!(["user", "project", "local"])
    } else {
        json!([])
    };
    json!({"claudeCode": {"options": {"settingSources": sources}}})
}

#[cfg(test)]
mod tests;
