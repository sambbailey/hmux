//! `chat_copy`: the file an `@agent` chip becomes when its message is sent.

use std::time::{Duration, Instant};

use hmux_core::ids::AgentId;
use serde::Deserialize;

use super::terminals::terminal_text;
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
    pub agent_id: Option<String>,
    /// Or, while that one isn't open yet, the workspace it will be in.
    pub workspace_id: Option<String>,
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
        let to = match &a.agent_id {
            Some(id) => {
                let asks = store.agent(&AgentId(id.clone()));
                Some(&asks.ok_or("this tab is gone")?.workspace_id.0)
            }
            None => a.workspace_id.as_ref(),
        };
        // A copy would hand a private chat to whoever reads the message.
        if of.acp.as_ref().is_some_and(|i| i.agent == "local") {
            return Err("a Local chat stays on this Mac".into());
        }
        if Some(&of.workspace_id.0) != to {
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
        match chat_copy::chat_text(&about, &rt.blocks(&a.of, 0)) {
            Some(t) => t,
            // Nothing said yet; one whose stored chat did not load is not called empty.
            None if rt.state(&a.of) == AcpTabState::Ready || rt.session_id(&a.of).is_none() => {
                chat_copy::no_messages(&about)
            }
            None => return Err("it has no messages to read".into()),
        }
    } else {
        chat_copy::terminal_text(&about, &terminal_text(host, &a.of, 500)?)
            .ok_or("its screen is empty")?
    };
    chat_copy::save(&state.paths.data_dir, &a.name, &text)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}
