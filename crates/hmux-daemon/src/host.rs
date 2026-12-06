//! The daemon's [`Host`]: no window, events go to the connected clients.

use std::sync::Arc;

use hmux_runtime::app_state::AppState;
use hmux_runtime::host::Host;
use hmux_runtime::tickets::engine::TicketEngine;
use hmux_runtime::usage_poller::Poller;
use serde_json::Value;

use crate::hub::Hub;

#[derive(Clone)]
pub struct DaemonHost {
    state: Arc<AppState>,
    poller: Arc<Poller>,
    engine: Option<TicketEngine>,
    hub: Arc<Hub>,
}

impl DaemonHost {
    pub fn new(
        state: Arc<AppState>,
        poller: Arc<Poller>,
        engine: Option<TicketEngine>,
    ) -> DaemonHost {
        DaemonHost {
            state,
            poller,
            engine,
            hub: Arc::new(Hub::default()),
        }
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
        self.engine.as_ref()
    }

    fn poller(&self) -> &Arc<Poller> {
        &self.poller
    }

    fn window_active(&self) -> Option<bool> {
        None
    }
}
