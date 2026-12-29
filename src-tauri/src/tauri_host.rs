//! The desktop app's [`Host`]: events go to the webview, the window answers
//! focus questions, alerts use the native sound.

use hmux_runtime::app_state::AppState;
use hmux_runtime::eventlog;
use hmux_runtime::host::Host;
use hmux_runtime::tickets::engine::TicketEngine;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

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

    fn poller(&self) -> &std::sync::Arc<hmux_runtime::usage_poller::Poller> {
        self.0
            .state::<std::sync::Arc<hmux_runtime::usage_poller::Poller>>()
            .inner()
    }

    fn window_active(&self) -> Option<bool> {
        self.0.get_webview_window("main")?;
        Some(crate::lifecycle::window_active(&self.0))
    }

    fn play_alert_sound(&self, tone: hmux_runtime::notify::Tone) {
        hmux_runtime::notify::play_alert_sound(tone);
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
            &mut hmux_runtime::hooks_runtime::AppSink(self.clone()),
        )
    }
}
