//! `chat_copy`: the file an `@agent` chip becomes when its message is sent.

use std::time::{Duration, Instant};

use hmux_core::ids::AgentId;
use serde::Deserialize;

use super::terminals::{terminal_text, TerminalTextArgs};
use crate::acp_runtime::AcpTabState;
use crate::app_state::{lock, now_ms};
use crate::chat_copy::{self, About};
use crate::host::Host;

/// How long a chat not loaded since hmux started may take to load.
const LOAD: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatCopyArgs {
    /// The agent the message goes to.
    pub agent_id: String,
    /// The one whose chat it is; in the same workspace.
    pub of: String,
    /// The copy's file name: the name on the chip.
    pub name: String,
}

/// Save a copy of `of`'s chat (a terminal: its last lines); returns its path.
pub fn chat_copy<H: Host>(host: &H, a: ChatCopyArgs) -> Result<String, String> {
    if !chat_copy::plain_name(&a.name) {
        return Err("not a file name".into());
    }
    let state = host.state();
    let (agent, workspace, chat) = {
        let store = lock(&state.store);
        let of = store.agent(&AgentId(a.of.clone())).ok_or("it was closed")?;
        let asks = store
            .agent(&AgentId(a.agent_id.clone()))
            .ok_or("this tab is gone")?;
        if of.workspace_id != asks.workspace_id {
            return Err("it is in another workspace".into());
        }
        let ws = store
            .workspace(&of.workspace_id)
            .map(|w| w.name.clone())
            .unwrap_or_default();
        (of.name.clone(), ws, of.acp.is_some())
    };
    let about = About {
        agent: &agent,
        workspace: &workspace,
        now_ms: now_ms(),
    };
    let text = if chat {
        let rt = super::acp::acp(state)?;
        if rt.blocks_page(&a.of, 0).1 == 0 {
            rt.resume(&a.of);
            let until = Instant::now() + LOAD;
            while rt.state(&a.of) == AcpTabState::Starting && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        chat_copy::chat_text(&about, &rt.blocks(&a.of, 0)).ok_or("it has no messages to read")?
    } else {
        let args = TerminalTextArgs {
            agent_id: a.of.clone(),
            tail: 500,
        };
        chat_copy::terminal_text(&about, &terminal_text(host, args)?)
            .ok_or("its screen is empty")?
    };
    chat_copy::save(&state.paths.data_dir, &a.name, &text)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}
