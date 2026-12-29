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
    /// A teammate answered a turn the lead started. Only ever rendered at once
    /// (wake or tool result), so it is never saved in `pending_notes`.
    MateAnswered { from: String, text: String },
    /// Such a turn ended in an error, or the adapter stopped. As above.
    MateFailed { from: String, text: String },
    /// A teammate sent this to another teammate (shown to the lead).
    PeerMessage { from: String, text: String },
    /// The lead is shown a copy of a message between two teammates.
    PeerCopy {
        from: String,
        to: String,
        text: String,
    },
    /// Two teammates were messaging each other in a loop; it was paused.
    LoopPaused { a: String, b: String },
    /// A subagent was removed but its worktree and branch were kept.
    KeptWorktree {
        sub: String,
        branch: String,
        path: String,
    },
    /// The user removed a subagent.
    OwnerRemoved { sub: String },
    /// hmux tells the tab something (a merge into its files, a refused prompt).
    FromHmux { text: String },
    /// The user mentioned an agent, which this tab may now message.
    MayAsk { agent: String, id: String },
    /// Another agent's question (shown to the one asked).
    AgentAsked { from: String, text: String },
    /// What the asked agent answered, or why it did not.
    AgentReplied {
        agent: String,
        text: String,
        failed: bool,
    },
}
