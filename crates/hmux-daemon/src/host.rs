//! The daemon's [`Host`]: no window, events go to the connected clients.

use std::sync::{Arc, OnceLock};

use hmux_runtime::app_state::AppState;
use hmux_runtime::host::Host;
use hmux_runtime::notify::{banner_payload, Banner, Notifier, REMOTE_BANNER_EVENT};
use hmux_runtime::tickets::engine::TicketEngine;
use hmux_runtime::usage_poller::Poller;
use serde_json::Value;

use crate::hub::Hub;

#[derive(Clone)]
pub struct DaemonHost {
    state: Arc<AppState>,
    poller: Arc<Poller>,
    /// Set once the board opens; the engine itself needs this host.
    engine: Arc<OnceLock<TicketEngine>>,
    hub: Arc<Hub>,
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
        }
    }

    pub fn set_engine(&self, engine: TicketEngine) {
        let _ = self.engine.set(engine);
    }

    pub fn hub(&self) -> &Arc<Hub> {
        &self.hub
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
