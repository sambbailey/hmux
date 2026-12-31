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

pub mod agent_auth;
pub mod agent_models;
pub mod app;
mod asks;
pub mod auth;
pub mod bg_tasks;
pub mod blocks;
pub mod cards;
pub mod claude_models;
pub mod codex;
mod content;
mod elicit;
pub mod grok;
pub mod host;
pub mod launch;
mod lifecycle;
mod limit_wait;
mod linked_asks;
pub mod local;
mod lost;
pub mod mcp;
mod messages;
pub mod model_probe;
pub mod notes;
mod own_turn;
mod queue;
mod reconnect;
mod remote_names;
mod restart_wait;
mod run_on;
mod saved_queue;
mod session_config;
pub mod subagents;
pub mod teams;
mod titles;
mod turn;
mod types;
mod wire;
pub mod worktree;

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use hmux_core::hook_event::{HookEvent, HookMessage};
use hmux_core::ids::AgentId;
use hmux_core::store::SavedMessage;
use hmux_core::store::Status;
use serde::Serialize;
use serde_json::{json, Value};

use crate::app_state::{lock, now_ms, CoreState};
use crate::eventlog;
use crate::hooks_runtime::{handle_msg_with, EventSink};
pub use blocks::{Block, ChatBlock, Conversation};
use cards::Card;
pub use cards::{CardReply, OpenCard};
use content::*;
pub use elicit::{FieldKind, QuestionField, QuestionOption};
pub use launch::LaunchError;
pub use notes::Origin;
use notes::TurnKind;
pub use run_on::{Bridge, HereFailed, Wanted};
pub(crate) use subagents::random_token;
pub use subagents::SpawnOpts;
pub use types::*;

/// ACP's "authentication required" error code.
const AUTH_REQUIRED: i64 = -32000;
/// How much of the adapter's stderr a crash report keeps.
const STDERR_TAIL: usize = 4096;
/// A tmux host whose connection keeps dropping (while its session lives) is
/// reconnected this many times within [`REATTACH_WINDOW`], then given up on.
const MAX_REATTACHES: u32 = 3;
const REATTACH_WINDOW: std::time::Duration = std::time::Duration::from_secs(60);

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
    /// Naming the stored login before a session (Grok only).
    Authenticate,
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
    /// What Claude last said about the plan's limit.
    plan: limit_wait::PlanLimit,
    /// Permission requests hmux answers itself, by JSON-RPC id with the option to
    /// pick, that came while nothing could be sent (see [`remote_names`]).
    held: Vec<(Value, String)>,
    /// The answers hmux gave itself this turn that the host has not been seen to
    /// get: one written to a connection that just dropped is lost, and is given
    /// again on the next (see [`AcpRuntime::answer_held`]).
    given: Vec<(Value, String)>,
}

#[derive(Default)]
struct Tab {
    state: Option<AcpTabState>,
    conv: Conversation,
    /// Shell commands Claude left running in the background (see [`bg_tasks`]).
    bg: bg_tasks::BgTasks,
    /// What keeps the tab Running between prompts (see [`own_turn`]).
    after: own_turn::After,
    conn: Option<Conn>,
    /// A prompt typed while the adapter starts, sent once it is ready.
    queued: Option<(String, Vec<String>)>,
    /// Open cards, oldest first.
    /// The view shows the first; parallel tool calls can ask at once.
    permissions: VecDeque<Card>,
    stderr: VecDeque<u8>,
    /// Slash commands the adapter advertised; kept across stop/restart.
    commands: Vec<AcpCommand>,
    /// Session config options (model, effort, ...); kept across stop/restart.
    config: Vec<AcpConfigOption>,
    /// A reload was asked for mid-turn: do it once the turn has ended.
    reload_after_turn: bool,
    /// The owner restarted it, or its account changed, while it was at work
    /// (see [`restart_wait`]).
    restart_waiting: bool,
    /// The unfinished work last put in the store (see [`lost`]).
    work_noted: Option<hmux_core::store::Unfinished>,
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
    /// Queued messages (ids) recovered from a host's log: what became of them is not
    /// certain, so they only go when the owner sends them (see [`Tab::next_in_queue`]).
    held: HashSet<u64>,
    next_queued_id: u64,
    /// The user stopped the turn: leave the queue waiting when it ends.
    hold_queue: bool,
    /// The queued message the user is editing in place: while it is first in
    /// line, the queue waits for the edit to end instead of sending it.
    editing: Option<u64>,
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
    /// What a Local tab's OpenCode was started for (`local_launch`).
    local_launched: Option<String>,
    apply_effort_tried: bool,
    /// This Codex or Grok session is brand new (not `session/load`ed): the
    /// saved model for that agent may be applied to it.
    fresh_defaults: bool,
    /// The adapter reported a ChatGPT login (Codex), so only the models that
    /// account offers can answer.
    chatgpt: bool,
    /// A model to use instead of the session's current one, which its account
    /// doesn't offer (see [`codex::replacement_model`]).
    replace_model: Option<String>,
    /// Tokens in the context, and each model's window, as Grok reports them.
    tokens_used: Option<f64>,
    windows: HashMap<String, f64>,
    /// Skip the auto-compact after the next turn (the handoff brief turn).
    skip_auto_compact: bool,
    /// When the last `/clear` was sent.
    clear_sent: Option<std::time::SystemTime>,
    /// The conversation was cleared on this connection: the adapter still
    /// sends the old session's title (see [`titles`]).
    cleared: Option<titles::Cleared>,
    /// The lead's agent id when this tab is a subagent.
    parent: Option<String>,
    /// This subagent is a teammate (adopted from the store like `parent`).
    teammate: bool,
    /// Who started the turn in progress (subagent tabs).
    turn_origin: Option<Origin>,
    /// Other agents' questions the running turn took in and owes a `reply_agent` for.
    asked: Vec<u64>,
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
    /// Manual was asked for in place of the project's own mode in this session start.
    left_project_mode: bool,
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
    /// The generation of the latest bridge launch or reconnect of a `run_on` tab.
    bridge_run: u64,
    /// The bridge was lost before anything on the app's Mac answered it.
    never_joined: bool,
    last_reattach: Option<std::time::Instant>,
    /// When the adapter last said something, or was last prompted.
    heard: Option<std::time::Instant>,
    /// The remote's tools the owner said not to ask about again.
    allowed: remote_names::Allowed,
    /// Where the current turn starts in `conv`.
    turn_from: usize,
    /// When its adapter last went down with the tmux server.
    server_lost: Option<std::time::Instant>,
    /// The last run's queue was read (see [`saved_queue`]): only then is it written.
    restored: bool,
    /// The last run's messages, until they are back in `queue`.
    unrestored: Vec<SavedMessage>,
    /// Request ids of the messages found in a replayed log.
    replayed: HashSet<u64>,
    /// Queued messages (ids) that waited through a stop or a crash: held after a restart.
    parked: HashSet<u64>,
    /// A queued message being written to the adapter right now.
    sending: Option<SavedMessage>,
    /// What the store holds for this tab's queue.
    on_disk: Vec<SavedMessage>,
}

impl Tab {
    fn state(&self) -> AcpTabState {
        self.state.clone().unwrap_or(AcpTabState::NotStarted)
    }

    /// Where the message the queue sends next stands: the oldest not held.
    fn next_in_queue(&self) -> Option<usize> {
        self.queue.iter().position(|q| !self.held.contains(&q.id))
    }

    /// Put a message recovered from the host's log in the queue, for the owner to send.
    fn hold(&mut self, mut q: AcpQueued) {
        q.sent = false;
        self.held.insert(q.id);
        self.queue.push_back(q);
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
    /// A restart cut off unfinished work (see [`lost`]).
    WorkLost(String),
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
    /// Run just before the lock is released.
    release: Option<fn(&AcpRuntime, &mut T)>,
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
        if let (Some(f), Some(guard)) = (self.release, self.guard.as_mut()) {
            f(self.rt, guard);
        }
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
    /// Where Local tabs ask Ollama (tests point it at a fake).
    ollama: Mutex<String>,
    ollama_installed: Mutex<fn() -> bool>,
    /// The owner's home folder, where Claude Code keeps which projects they trust.
    home: Option<PathBuf>,
    attacher: Mutex<Option<Attacher>>,
    killer: Mutex<Option<Killer>>,
    /// What starts a `run_on` tab's bridge; none without a tmux host.
    bridge: Mutex<Option<Bridge>>,
    /// One `claude_here_reload` at a time.
    here_reload: Mutex<()>,
    /// Whether the tmux server the adapters run in just died.
    server_died: Mutex<Option<Arc<dyn Fn() -> bool + Send + Sync>>>,
    tabs: Mutex<HashMap<String, Tab>>,
    next_gen: Mutex<u64>,
    /// One launch or reconnect at a time per agent (taken without the tabs lock).
    launch_locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    subs: subagents::Shared,
    linked: linked_asks::LinkedAsks,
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
    /// True when this ticket agent builds from an owner-approved plan.
    fn has_approved_plan(&self, _agent_id: &str) -> bool {
        false
    }
    /// True when this ticket agent's ticket was created by a schedule.
    fn is_scheduled_agent(&self, _agent_id: &str) -> bool {
        false
    }
    /// True when this agent leads an epic: its active run is on an epic ticket.
    fn is_epic_lead(&self, _agent_id: &str) -> bool {
        false
    }
    /// Run one `epic_*` tool for epic lead `agent_id`; may block (merge).
    fn epic_call(&self, _agent_id: &str, _tool: &str, _args: &Value) -> Result<String, String> {
        Err("epic tools are not available here".into())
    }
    /// True when this agent works a sub-task (its active run's ticket has an epic).
    fn is_subtask_agent(&self, _agent_id: &str) -> bool {
        false
    }
    /// The `epic_overview` tool for an epic lead, a sub-task's agent or the
    /// reviewer of an epic or sub-task. Read-only.
    fn overview_call(&self, _agent_id: &str) -> Result<String, String> {
        Err("epic tools are not available here".into())
    }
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
    /// True when this agent is the read-only Proof agent of a ticket.
    fn is_proof_agent(&self, _agent_id: &str) -> bool {
        false
    }
    /// Run one `proof_*` tool for Proof tab `agent_id`.
    fn proof_call(&self, _agent_id: &str, _tool: &str, _args: &Value) -> Result<String, String> {
        Err("proof tools are not available here".into())
    }
    /// The tool patterns a Proof tab may use without a card.
    fn proof_allowed_tools(&self, _agent_id: &str) -> Vec<String> {
        Vec::new()
    }
    /// The board setting of this workspace: a chat may message a ticket's
    /// building agent without an @.
    fn chats_message_ticket_agents(&self, _project: &str) -> bool {
        false
    }
    /// The agent building the ticket `ticket` names (`T-44`, `T-18.1`), or why
    /// there is none. `None`: not a ticket reference.
    fn agent_of_ticket(&self, _project: &str, _ticket: &str) -> Option<Result<String, String>> {
        None
    }
    /// True when this agent is a ticket's merger tab.
    fn is_merger_agent(&self, _agent_id: &str) -> bool {
        false
    }
    /// Run one `merge_*` tool for merger tab `agent_id`, on its conflict only.
    fn merge_call(&self, _agent_id: &str, _tool: &str, _args: &Value) -> Result<String, String> {
        Err("merge tools are not available here".into())
    }
    /// True when this agent is the planning chat of a Backlog ticket.
    fn is_planner_agent(&self, _agent_id: &str) -> bool {
        false
    }
    /// Run one `plan_*` tool for planner tab `agent_id`, on its own ticket only.
    fn plan_call(&self, _agent_id: &str, _tool: &str, _args: &Value) -> Result<String, String> {
        Err("plan tools are not available here".into())
    }
    /// True when this agent is checking a ticket's plan.
    fn is_plan_checker(&self, _agent_id: &str) -> bool {
        false
    }
    /// Run `plan_check_done` for checker tab `agent_id`.
    fn plan_check_call(
        &self,
        _agent_id: &str,
        _tool: &str,
        _args: &Value,
    ) -> Result<String, String> {
        Err("plan check tools are not available here".into())
    }
    /// The read-only tool patterns a planner may use without a card.
    fn planner_allowed_tools(&self, _agent_id: &str) -> Vec<String> {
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
        Self::with_home(core, sink, launcher, dirs::home_dir())
    }

    pub(crate) fn with_home(
        core: Arc<CoreState>,
        sink: Arc<dyn AcpSink>,
        launcher: Launcher,
        home: Option<PathBuf>,
    ) -> AcpRuntime {
        let rt = AcpRuntime(Arc::new(Inner {
            core,
            sink,
            launcher,
            ollama: Mutex::new(crate::ollama::BASE.to_string()),
            ollama_installed: Mutex::new(crate::ollama::installed),
            home,
            attacher: Mutex::new(None),
            killer: Mutex::new(None),
            bridge: Mutex::new(None),
            here_reload: Mutex::default(),
            server_died: Mutex::new(None),
            tabs: Mutex::new(HashMap::new()),
            next_gen: Mutex::new(0),
            launch_locks: Mutex::new(HashMap::new()),
            subs: Default::default(),
            linked: Default::default(),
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
                Some(inner) => {
                    let rt = AcpRuntime(inner);
                    rt.bg_poll();
                    rt.settle_after_bg(own_turn::WAKE_GRACE);
                    rt.restart_due();
                    rt.limit_poll(limit_wait::QUIET);
                    if rt
                        .0
                        .subs
                        .asks_swept
                        .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        rt.sweep_asks(asks::ASK_GRACE_MS);
                        rt.resume_linked_waits();
                    }
                }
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
            release: None,
        }
    }

    /// The tabs lock (see [`Held`]).
    fn tabs(&self) -> Held<'_, HashMap<String, Tab>> {
        let mut tabs = self.held(&self.0.tabs);
        tabs.release = Some(Self::persist_queues);
        tabs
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
                TicketNote::WorkLost(id) => self.0.sink.work_lost(&id),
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

    pub(crate) fn session_id(&self, agent_id: &str) -> Option<String> {
        lock(&self.0.core.store)
            .agent(&AgentId(agent_id.to_string()))
            .and_then(|a| a.acp.as_ref())
            .and_then(|i| i.session_id.clone())
    }

    fn set_state(&self, agent_id: &str, tab: &mut Tab, state: AcpTabState) {
        let state = disk_full_said(state);
        if tab.state.as_ref() != Some(&state) {
            let was_card = matches!(tab.state, Some(AcpTabState::Permission { .. }));
            let is_card = matches!(state, AcpTabState::Permission { .. });
            tab.state = Some(state.clone());
            if !matches!(
                state,
                AcpTabState::Ready
                    | AcpTabState::Running
                    | AcpTabState::Permission { .. }
                    | AcpTabState::Question { .. }
            ) {
                // Stopped, crashed or starting over: nothing of before is waited for.
                tab.after.reset();
                self.end_restart_wait(agent_id, tab);
            }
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

    /// A Claude tab (not Codex or Grok); unknown agents count as Claude.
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
    pub(crate) fn agent_cwd(&self, agent_id: &str) -> Option<PathBuf> {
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
}

/// Said before a crash on a full disk, which the adapter's own tail only hints at.
pub const DISK_FULL_LINE: &str =
    "This machine's disk is full, so the agent can't run. Free some space, then send your message again.";

/// A crash whose tail says the disk is full, with [`DISK_FULL_LINE`] before it.
fn disk_full_said(state: AcpTabState) -> AcpTabState {
    match state {
        AcpTabState::Crashed { stderr_tail }
            if hmux_core::disk::is_full_text(&stderr_tail)
                && !stderr_tail.starts_with(DISK_FULL_LINE) =>
        {
            AcpTabState::Crashed {
                stderr_tail: format!("{DISK_FULL_LINE}\n\n{stderr_tail}"),
            }
        }
        other => other,
    }
}

#[cfg(test)]
pub(crate) mod tests;
