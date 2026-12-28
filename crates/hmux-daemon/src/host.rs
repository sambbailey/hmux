//! The daemon's [`Host`]: no window, events go to the connected clients.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use hmux_runtime::app_state::AppState;
use hmux_runtime::hooks_runtime::AppSink;
use hmux_runtime::host::Host;
use hmux_runtime::notify::{banner_payload, Banner, Notifier, REMOTE_BANNER_EVENT};
use hmux_runtime::tickets::engine::TicketEngine;
use hmux_runtime::usage_poller::Poller;
use serde_json::Value;

use crate::hub::Hub;

/// Which connection last told us what the user sees: only its end takes that
/// back. Held while a report is applied; nothing that holds a core lock may
/// take it.
#[derive(Default)]
struct Reporters {
    /// Sent `app_active`.
    active: Option<u64>,
    /// Sent the agent in front, the overlay or the usage card.
    view: Option<u64>,
}

#[derive(Clone)]
pub struct DaemonHost {
    state: Arc<AppState>,
    poller: Arc<Poller>,
    /// Set once the board opens; the engine itself needs this host.
    engine: Arc<OnceLock<TicketEngine>>,
    hub: Arc<Hub>,
    reporters: Arc<Mutex<Reporters>>,
}

impl DaemonHost {
    pub fn new(state: Arc<AppState>, poller: Arc<Poller>) -> DaemonHost {
        Self::with_hub(state, poller, Arc::new(Hub::default()))
    }

    /// For a host whose notifier needs the hub before the state exists.
    pub fn with_hub(state: Arc<AppState>, poller: Arc<Poller>, hub: Arc<Hub>) -> DaemonHost {
        DaemonHost {
            state,
            poller,
            engine: Arc::new(OnceLock::new()),
            hub,
            reporters: Arc::default(),
        }
    }

    pub fn set_engine(&self, engine: TicketEngine) {
        let _ = self.engine.set(engine);
    }

    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
    }

    fn reporters(&self) -> MutexGuard<'_, Reporters> {
        self.reporters.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Connection `conn` says whether the app's window is active.
    pub fn report_active(&self, conn: u64, active: bool) {
        let mut r = self.reporters();
        r.active = Some(conn);
        self.state
            .set_app_active(active, &mut AppSink(self.clone()));
    }

    /// Run `f`, which applies what `conn` says is on screen.
    pub fn report_view<R>(&self, conn: u64, f: impl FnOnce() -> R) -> R {
        let mut r = self.reporters();
        self.take_view(&mut r, conn);
        f()
    }

    /// As [`DaemonHost::report_view`], for a call that took its time: `f` is
    /// not run once `conn` has ended (`gone`).
    pub fn report_view_unless<R>(
        &self,
        conn: u64,
        gone: &AtomicBool,
        f: impl FnOnce() -> R,
    ) -> Option<R> {
        let mut r = self.reporters();
        // Set before `connection_ended` takes the lock: this report is either
        // skipped here or cleared there.
        if gone.load(Ordering::SeqCst) {
            return None;
        }
        self.take_view(&mut r, conn);
        Some(f())
    }

    /// Make `conn` the one saying what is on screen. What another said goes:
    /// its end will no longer take it back.
    fn take_view(&self, r: &mut Reporters, conn: u64) {
        if r.view.is_some_and(|other| other != conn) {
            self.clear_view();
        }
        r.view = Some(conn);
    }

    fn clear_view(&self) {
        let mut sink = AppSink(self.clone());
        // The agent first: uncovering it would mark it as looked at.
        self.state.set_focused_agent(None, &mut sink);
        self.state.set_overlay_open(false, &mut sink);
        self.poller.set_card_open(false);
    }

    /// Take back what `conn` was the last to report.
    pub fn connection_ended(&self, conn: u64) {
        let mut r = self.reporters();
        if r.active == Some(conn) {
            r.active = None;
            self.state.set_app_active(false, &mut AppSink(self.clone()));
        }
        if r.view == Some(conn) {
            r.view = None;
            self.clear_view();
        }
    }
}

impl Host for DaemonHost {
    fn emit(&self, event: &str, payload: Value) {
        self.hub.publish(event, payload);
    }

    fn state(&self) -> &AppState {
        &self.state
    }

    fn ticket_engine(&self) -> Option<&TicketEngine> {
        self.engine.get()
    }

    fn poller(&self) -> &Arc<Poller> {
        &self.poller
    }

    fn window_active(&self) -> Option<bool> {
        None
    }
}

/// Banners have no screen to land on here: the connected apps show them.
pub struct HubNotifier(Arc<Hub>);

impl HubNotifier {
    pub fn new(hub: Arc<Hub>) -> HubNotifier {
        HubNotifier(hub)
    }
}

impl Notifier for HubNotifier {
    fn request_permission(&self) {}
    fn notify(&self, b: Banner) {
        self.0.publish(REMOTE_BANNER_EVENT, banner_payload(&b));
    }
}
