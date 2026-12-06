//! What the runtime needs from whatever hosts it: the managed state, a way
//! to publish named events, the ticket engine, and the window (if any).
//! The desktop app implements it over a Tauri `AppHandle` ([`TauriHost`]);
//! the daemon will implement it without a window.

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::app_state::AppState;
use crate::eventlog;
use crate::tickets::engine::TicketEngine;

pub trait Host: Clone + Send + Sync + 'static {
    /// Publish `event` with a JSON payload to every connected client.
    fn emit(&self, event: &str, payload: Value);
    fn state(&self) -> &AppState;
    fn ticket_engine(&self) -> Option<&TicketEngine>;
    /// Whether the main window is visible and focused; `None` when there is no window.
    fn window_active(&self) -> Option<bool>;
    /// Play the alert sound on the machine the user is sitting at.
    fn play_alert_sound(&self) {}
    /// The QA build's `qa.*` requests; `None` when not one of them.
    #[cfg(feature = "qa")]
    fn qa_request(&self, _req: &hmux_core::ipc::Request) -> Option<hmux_core::ipc::Response> {
        None
    }
}

#[derive(Clone)]
pub struct TauriHost(pub AppHandle);

impl Host for TauriHost {
    fn emit(&self, event: &str, payload: Value) {
        if let Err(e) = self.0.emit(event, payload) {
            eventlog::log(format!("emit {event} failed: {e}"));
        }
    }

    fn state(&self) -> &AppState {
        self.0.state::<AppState>().inner()
    }

    fn ticket_engine(&self) -> Option<&TicketEngine> {
        self.0.try_state::<TicketEngine>().map(|s| s.inner())
    }

    fn window_active(&self) -> Option<bool> {
        let w = self.0.get_webview_window("main")?;
        Some(w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false))
    }

    fn play_alert_sound(&self) {
        crate::notify::play_alert_sound();
    }

    #[cfg(feature = "qa")]
    fn qa_request(&self, req: &hmux_core::ipc::Request) -> Option<hmux_core::ipc::Response> {
        let state = self.0.state::<AppState>();
        let results = self
            .0
            .state::<std::sync::Arc<crate::qa_driver::QaResults>>();
        let ui = crate::qa_driver::AppUi(self.0.clone());
        crate::qa_driver::handle(
            &ui,
            &state,
            &results,
            req.clone(),
            &mut crate::hooks_runtime::AppSink(self.clone()),
        )
    }
}
