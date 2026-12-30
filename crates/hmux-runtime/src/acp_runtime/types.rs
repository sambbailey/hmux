//! What a Claude tab shows and reports: tab states, errors, cards, queued
//! messages, session config options, the sink the runtime reports to, and
//! the launcher types that start an adapter.

use super::*;

/// One option on a permission card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PermissionOption {
    pub id: String,
    pub label: String,
    /// `allow_once`, `allow_always`, `reject_once`, `reject_always`.
    pub kind: String,
}

/// What an open card is answered with when the turn is cancelled.
pub(super) fn cancelled_result(card: &AcpTabState) -> Value {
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
    CodexNotInstalled,
    GrokNotInstalled,
    /// Claude runs on the app's Mac, which isn't there: the next message asks again.
    WaitingForApp {
        name: String,
    },
    /// Sent as `open_code_not_installed`.
    OpenCodeNotInstalled,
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
    /// The connection to the Mac that runs the subagent was lost (the Mac's name).
    MacLost(String),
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
    /// The tab's agent (Codex, Grok) has no subagents or teams.
    NotSupported,
    /// The teammate is stopped: only the lead (or the owner) starts it again.
    MemberStopped(String),
    /// A shared-task change was refused.
    Task(String),
    /// The adapter doesn't offer this model (or has no model option yet).
    ModelUnavailable(String),
    /// Everything was stopped and hmux not opened since (see `stop_all`).
    Stopped,
    /// `/clear` in a tab whose Claude runs on the app's Mac, which can't take it.
    NoClear,
    /// A Local tab's model isn't in Ollama (any more); empty: it has none at all.
    LocalModelGone(String),
    /// An image for a Local tab whose model can't see.
    NoVision(String),
    /// Ollama isn't on this Mac.
    OllamaNotInstalled,
    /// Ollama doesn't answer.
    OllamaNotRunning,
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
            AcpError::MacLost(name) => write!(f, "the connection to {name} was lost"),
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
            AcpError::Stopped => write!(f, "{}", crate::stop_all::Stopped),
            AcpError::NoClear => write!(f, "{}", titles::NO_CLEAR),
            AcpError::LocalModelGone(m) if m.is_empty() => {
                write!(f, "Ollama has no model that can chat and use tools yet")
            }
            AcpError::LocalModelGone(m) => {
                write!(f, "{m} is no longer in Ollama. Pick another model.")
            }
            AcpError::NoVision(m) => write!(
                f,
                "{m} can't see images. Remove the image or pick a model that does."
            ),
            AcpError::OllamaNotInstalled => write!(f, "Ollama isn't installed"),
            AcpError::OllamaNotRunning => write!(f, "Ollama isn't running"),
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
    /// The adapter request that carried it, if it was ever written to one.
    #[serde(skip)]
    pub request: Option<u64>,
    /// Why another agent's message has not gone in yet, for the queue row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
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
    pub(super) fn parse(v: &Value) -> Option<AcpCommand> {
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
    pub(super) fn parse(v: &Value) -> Option<AcpConfigOption> {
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

    pub(super) fn parse_all(v: &Value) -> Option<Vec<AcpConfigOption>> {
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
    /// A tab's bridge waits for the app `app_id` to join it (as `claude-wanted`).
    /// Every client hears this, so the token is not in it: the app asks for that.
    fn claude_wanted(&self, _app_id: &str, _agent_id: &str) {}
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
    /// The tab was named after its session's title (as `agent-updated`).
    fn agent_renamed(&self, _agent_id: &str, _name: &str) {}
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
    /// A tab began or stopped waiting to restart (the view asks again).
    fn restart_wait_changed(&self, _agent_id: &str) {}
    /// A tab began or ended waiting for the usage limit (as `workspaces-changed`).
    fn limit_waits_changed(&self) {}
    /// Claude told a tab how much of the plan is used. Runs outside every runtime lock.
    fn plan_usage(&self, _usage: hmux_core::usage::Usage) {}
    /// An alert should show as an in-app toast (as `agent-toast`).
    fn agent_toast(&self, _event: crate::hooks_runtime::AgentToastEvent) {}
    /// Re-read the real window state into `core.view.app_active` before an
    /// alert picks banner or toast (the app sink asks the window).
    fn refresh_view(&self, _core: &CoreState) {}
    /// A top-level tab's prompt turn finished (`cancelled`: it was stopped, not
    /// completed). Runs outside every runtime lock, in order with other events.
    fn turn_ended(&self, _agent_id: &str, _cancelled: bool) {}
    /// A top-level tab was restarted over unfinished work (see [`super::lost`]).
    fn work_lost(&self, _agent_id: &str) {}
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
/// The third argument is the tab's ACP agent (`"claude"`, `"codex"` or `"grok"`).
pub type Launcher = Arc<dyn Fn(&str, &Path, &str) -> Result<Spawned, LaunchError> + Send + Sync>;

/// Reconnects to an agent's still-running adapter (a tmux host); `None` when
/// there is none. The connection's stdout replays the host's log first.
pub type Attacher = Arc<dyn Fn(&str) -> Option<Spawned> + Send + Sync>;

/// Ends an agent's tmux host (and removes its files) when hmux has no
/// connection to it: one never reconnected, or lost.
pub type Killer = Arc<dyn Fn(&str) + Send + Sync>;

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
