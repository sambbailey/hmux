//! Agent status and the hook-driven state machine. `Status` is shared with
//! the store (Task 4); behaviour is implemented in Task 6.

use serde::{Deserialize, Serialize};

use crate::hook_event::HookEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Idle,
    Running,
    NeedsYou,
    Done,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Alert {
    NeedsYou { reason: String },
    Done { summary: Option<String> },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewCtx {
    pub pane_focused: bool,
    pub app_active: bool,
}

pub fn transition(_current: Status, _ev: &HookEvent, _view: ViewCtx) -> (Status, Option<Alert>) {
    todo!("Task 6: transition")
}

/// `!(view.pane_focused && view.app_active)`
pub fn should_banner(_view: ViewCtx) -> bool {
    todo!("Task 6: should_banner")
}

/// `Done -> Idle`, else unchanged.
pub fn on_viewed(_current: Status) -> Status {
    todo!("Task 6: on_viewed")
}
