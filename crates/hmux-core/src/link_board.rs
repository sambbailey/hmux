//! What a Mac and a linked machine say to each other for the board tools, one
//! JSON value per line over ssh: the machine says [`READY`], the Mac sends a
//! [`Call`], the machine sends an [`Answer`].

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `hmux-hook link-board`.
pub const ARG: &str = "link-board";
/// The request the machine's own hmux gets.
pub const OP: &str = "link.board";
pub const READY: &str = r#"{"linkBoard":1}"#;
/// Stands for the calling chat, which has no tab on that machine.
pub const LINKED_CHAT: &str = "linked-mac";

/// The tools a Mac's hmux itself calls, for `ask_agent` and `@`: whom a name
/// means, a question, its answer, and an agent's chat.
pub const WHO_TOOL: &str = "agent_who";
pub const TELL_TOOL: &str = "agent_tell";
pub const WAIT_TOOL: &str = "agent_wait";
pub const CHAT_TOOL: &str = "agent_chat";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Call {
    /// The workspace's id on the machine.
    pub workspace: String,
    pub tool: String,
    pub args: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Ok(String),
    Err(String),
    /// Its hmux took the call and never answered.
    Unsure,
}
