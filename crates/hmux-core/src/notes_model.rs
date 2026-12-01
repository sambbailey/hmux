//! What the lead of a Claude tab must be told about its subagents. Stored
//! with the lead (see `AcpAgentInfo::pending_notes`) so a quit loses none.

use serde::{Deserialize, Serialize};

/// One thing the lead has not been told yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NoteKind {
    /// The user typed this to a subagent.
    OwnerToSub { sub: String, text: String },
    /// A subagent answered a turn the user started.
    SubReplied { sub: String, text: String },
    /// A subagent's turn ended in an error, or its adapter stopped.
    SubFailed { sub: String, text: String },
}
