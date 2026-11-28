//! Claude Code hook protocol. Parsing implemented in Task 5.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    PermissionPrompt,
    IdlePrompt,
    /// `elicitation_dialog | elicitation_url_dialog | agent_needs_input`
    NeedsInput,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HookEvent {
    SessionStart { claude_session_id: String },
    PromptSubmitted,
    ToolStarting { tool_name: String },
    ToolFinished,
    PermissionRequested { tool_name: String },
    Notification { kind: NotificationKind, message: String },
    Stopped { last_message: Option<String> },
    SessionEnded { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookMessage {
    pub agent_id: String,
    pub event: HookEvent,
    pub ts_ms: u64,
}

impl HookEvent {
    /// True for events that need the user's attention (relaunch the app).
    pub fn is_attention(&self) -> bool {
        todo!("Task 5: HookEvent::is_attention")
    }
}

/// Map a Claude Code hook name + JSON payload to an event. Unknown → `None`.
pub fn parse_hook(_event_name: &str, _payload: &serde_json::Value) -> Option<HookEvent> {
    todo!("Task 5: parse_hook")
}
