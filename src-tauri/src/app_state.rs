//! AppState: Store, Tmux, PtyRegistry, ViewState. Implemented in Task 9.

/// Which pane the user is looking at and whether the app window is focused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ViewState {
    pub focused_agent: Option<String>,
    pub app_active: bool,
}
