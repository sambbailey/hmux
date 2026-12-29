//! What the runtime needs from whatever hosts it: the managed state, a way
//! to publish named events, the ticket engine, and the window (if any).
//! The desktop app implements it over a Tauri `AppHandle` ([`TauriHost`]);
//! the daemon will implement it without a window.

use serde_json::Value;

use crate::app_state::AppState;
use crate::tickets::engine::TicketEngine;

pub trait Host: Clone + Send + Sync + 'static {
    /// Publish `event` with a JSON payload to every connected client.
    fn emit(&self, event: &str, payload: Value);
    fn state(&self) -> &AppState;
    fn ticket_engine(&self) -> Option<&TicketEngine>;
    fn poller(&self) -> &std::sync::Arc<crate::usage_poller::Poller>;
    /// Whether the main window is visible and focused; `None` when there is no window.
    fn window_active(&self) -> Option<bool>;
    /// Play the sound of `tone` on the machine the user is sitting at.
    fn play_alert_sound(&self, _tone: crate::notify::Tone) {}
    /// The QA build's `qa.*` requests; `None` when not one of them.
    #[cfg(feature = "qa")]
    fn qa_request(&self, _req: &hmux_core::ipc::Request) -> Option<hmux_core::ipc::Response> {
        None
    }
}
