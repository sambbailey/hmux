//! The daemon's [`Host`]: no window, events go to the connected clients.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use hmux_core::ids::AgentId;
use hmux_core::status::Status;
use hmux_runtime::app_state::{lock, AppState};
use hmux_runtime::eventlog;
use hmux_runtime::hooks_runtime::AppSink;
use hmux_runtime::host::Host;
use hmux_runtime::notify::{banner_payload, About, Banner, Notifier, REMOTE_BANNER_EVENT};
use hmux_runtime::tickets::engine::TicketEngine;
use hmux_runtime::tickets::TicketState;
use hmux_runtime::usage_poller::Poller;
use serde_json::Value;

use crate::alert_route::{AlertRoute, Tab, To};
use crate::attention::{Attention, Server};
use crate::hub::Hub;
use crate::sim::SimHub;

/// How often another Mac's app is asked for a sign of life. A tunnel to a Mac
/// that sleeps stays open, so its socket alone does not tell.
const PING_EVERY: Duration = Duration::from_secs(10);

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
    /// Only this Mac's own server opens the app.
    attention: Option<Arc<Attention>>,
    /// The connections that are an app's own link.
    links: Arc<Mutex<HashSet<u64>>>,
    route: Arc<Mutex<AlertRoute>>,
    /// Sent to an app on another Mac, by its id, and nothing heard from it
    /// since: it may be asleep or cut off.
    unheard: Arc<Mutex<Vec<(String, Banner)>>>,
    ping_every: Duration,
    /// None where there can be no simulators.
    sims: Option<SimHub>,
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
            attention: None,
            links: Arc::default(),
            route: Arc::default(),
            unheard: Arc::default(),
            ping_every: PING_EVERY,
            sims: None,
        }
    }

    pub fn with_sims(mut self, sims: SimHub) -> DaemonHost {
        // In the state, not only here: copies made before this one see it too.
        self.state().sims.set_driver(Arc::new(sims.clone()));
        self.sims = Some(sims);
        self
    }

    pub fn with_ping_every(mut self, every: Duration) -> DaemonHost {
        self.ping_every = every;
        self
    }

    pub fn ping_every(&self) -> Duration {
        self.ping_every
    }

    pub fn sims(&self) -> Option<&SimHub> {
        self.sims.as_ref()
    }

    /// From here on `attention` is told of the app's link, and asks this host.
    pub fn with_attention(mut self, attention: Arc<Attention>) -> DaemonHost {
        // Without it in the copy: the two would keep each other alive.
        attention.attach(Arc::new(self.clone()));
        self.attention = Some(attention);
        self
    }

    pub fn attention(&self) -> Option<&Arc<Attention>> {
        self.attention.as_ref()
    }

    /// `conn` is the app `app_id` on another Mac.
    pub fn is_app(&self, conn: u64, app_id: &str) {
        let news = lock(&self.route).is_app(conn, app_id);
        self.moved(news);
    }

    pub fn is_another_macs(&self, conn: u64) -> bool {
        lock(&self.route).side(conn).is_some()
    }

    /// Something came from `conn`: what it was sent has arrived.
    pub fn heard(&self, conn: u64) {
        let mut unheard = lock(&self.unheard);
        if unheard.is_empty() {
            return;
        }
        if let Some(app) = lock(&self.route).side(conn) {
            unheard.retain(|(a, _)| *a != app);
        }
    }

    /// Keep `b` until the Mac it goes to is heard from, if that is another.
    fn await_word(&self, b: &Banner) {
        if let To::Only(Some(app)) = self.alerts_to(&b.agent_id) {
            lock(&self.unheard).push((app, b.clone()));
        }
    }

    /// Tabs alert on another machine than before: the apps count them anew.
    fn moved(&self, moved: bool) {
        if moved {
            self.hub
                .publish("workspaces-changed", serde_json::json!({}));
        }
    }

    /// The owner opened, wrote to or answered the tab over `conn`.
    pub fn tab_used(&self, conn: u64, agent_id: &str) {
        let moved = lock(&self.route).used(conn, agent_id);
        self.moved(moved);
    }

    /// The tab is on screen over `conn`. Where hmux is in front there, that
    /// counts again even if another machine spoke last.
    pub fn tab_opened(&self, conn: u64, agent_id: &str) {
        let opened = lock(&self.route).opened(conn, agent_id);
        let Some((by, moved)) = opened else { return };
        self.moved(moved);
        let mut r = self.reporters();
        if r.active != Some(by) {
            r.active = Some(by);
            self.state.set_app_active(true, &mut AppSink(self.clone()));
        }
    }

    /// The owner may have typed into the terminal over `conn`.
    pub fn tab_typed(&self, conn: u64, agent_id: &str) {
        lock(&self.route).typed(conn, agent_id);
    }

    /// Who alerts for the tab. Whoever asks may hold the store: then the tabs
    /// are those of the last time.
    fn alerts_to(&self, agent_id: &str) -> To {
        let tabs = self.state.core.store.try_lock().ok().map(|store| {
            let all = store.workspaces.iter().flat_map(|w| &w.agents);
            all.map(|a| {
                let acp = a.acp.as_ref();
                let tab = Tab {
                    parent: acp.and_then(|i| i.parent_id.as_ref()).cloned(),
                    run_on: acp
                        .and_then(|i| i.run_on.as_ref())
                        .map(|r| r.app_id.clone()),
                };
                (a.id.0.clone(), tab)
            })
            .collect()
        });
        let mut route = lock(&self.route);
        if let Some(tabs) = tabs {
            route.set_tabs(tabs);
        }
        route.to(agent_id)
    }

    /// An alert, to the machine it is for.
    fn publish_alert(&self, event: &str, payload: Value) {
        let to = self.alerts_to(payload["agentId"].as_str().unwrap_or(""));
        let route = lock(&self.route);
        self.hub.publish_to(event, payload, |conn| match &to {
            To::Everyone => true,
            To::Only(side) => route.side(conn) == *side,
        });
    }

    /// In a `get_state` answer for this Mac's own app, mark the tabs that
    /// another Mac alerts for: they are not in its count.
    pub fn mark_elsewhere(&self, state: &mut Value) {
        let workspaces = state["workspaces"].as_array_mut();
        for w in workspaces.into_iter().flatten() {
            for a in w["agents"].as_array_mut().into_iter().flatten() {
                let to = self.alerts_to(a["id"].as_str().unwrap_or(""));
                if matches!(to, To::Only(Some(_))) {
                    a["alertsElsewhere"] = true.into();
                }
            }
        }
    }

    /// `conn` is an app's own link, and receives events from now on.
    pub fn app_link_up(&self, conn: u64) {
        lock(&self.route).link_up(conn);
        if let Some(a) = &self.attention {
            if lock(&self.links).insert(conn) {
                eventlog::log("app link up");
                a.link_up();
            }
        }
    }

    fn app_link_down(&self, conn: u64) {
        if let Some(a) = &self.attention {
            if lock(&self.links).remove(&conn) {
                eventlog::log("app link down");
                a.link_down();
            }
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
        lock(&self.route).active(conn, active);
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
        drop(r);
        let lost = {
            let mut unheard = lock(&self.unheard);
            let mut route = lock(&self.route);
            let app = route.side(conn);
            route.ended(conn);
            let gone = app.filter(|app| !route.is_here(app));
            gone.map(|app| {
                let (lost, rest) = std::mem::take(&mut *unheard)
                    .into_iter()
                    .partition::<Vec<_>, _>(|(a, _)| *a == app);
                *unheard = rest;
                lost
            })
        };
        // What it alerted for is this one's again.
        self.moved(lost.is_some());
        // From here on an ask is a banner, up to here one the app showed.
        self.app_link_down(conn);
        if let Some(a) = &self.attention {
            for (_, banner) in lost.into_iter().flatten() {
                a.raised(banner);
            }
        }
    }
}

impl Host for DaemonHost {
    fn emit(&self, event: &str, payload: Value) {
        if event == "agent-toast" {
            self.publish_alert(event, payload);
        } else {
            self.hub.publish(event, payload);
        }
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

impl Server for DaemonHost {
    fn quiet(&self) -> bool {
        self.state.core.quiet()
    }

    fn still_needed(&self, about: &About) -> bool {
        match about {
            About::Agent(id) => {
                let needed = lock(&self.state.core.store)
                    .agent(&AgentId(id.clone()))
                    .is_some_and(|a| {
                        // The Mac that runs a tab's Claude shows its alerts.
                        let elsewhere = a.acp.as_ref().is_some_and(|i| i.run_on.is_some());
                        a.status == Status::NeedsYou && !elsewhere
                    });
                needed && !matches!(self.alerts_to(id), To::Only(Some(_)))
            }
            About::Ticket(t) => {
                let Some(engine) = self.engine.get() else {
                    return true;
                };
                match engine.with_db(|db| db.ticket(&t.workspace_id, t.ticket_id)) {
                    Ok(t) => t.is_some_and(|t| t.state == TicketState::Blocked),
                    Err(e) => {
                        eventlog::log(format!("alert kept, its ticket was not read: {e:#}"));
                        true
                    }
                }
            }
            About::Everyone => true,
        }
    }

    fn send(&self, banner: &Banner, alert_id: Option<&str>) {
        self.await_word(banner);
        self.publish_alert(REMOTE_BANNER_EVENT, banner_payload(banner, alert_id));
    }

    fn elsewhere(&self, agent_id: &str) -> bool {
        matches!(self.alerts_to(agent_id), To::Only(Some(_)))
    }

    fn shown_in_app(&self, banner: &Banner) {
        self.await_word(banner);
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
        self.0
            .publish(REMOTE_BANNER_EVENT, banner_payload(&b, None));
    }
}

/// As [`HubNotifier`], and hmux is opened for a banner that needs the owner.
pub struct AttentionNotifier(Arc<Attention>);

impl AttentionNotifier {
    pub fn new(attention: Arc<Attention>) -> AttentionNotifier {
        AttentionNotifier(attention)
    }
}

impl Notifier for AttentionNotifier {
    fn request_permission(&self) {}
    fn notify(&self, b: Banner) {
        self.0.raised(b);
    }
    fn in_app(&self, b: Banner) {
        self.0.in_app(b);
    }
}
