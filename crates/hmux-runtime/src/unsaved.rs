//! A store that could not be saved because the disk is full.
//!
//! [`Store::save`](hmux_core::store::Store::save) keeps the change in memory
//! and marks the store unsaved; the tab or workspace action that saved goes
//! on. [`tick`] saves again until it works and tells the UI with
//! `store-saved {saved}` once each time that changes; [`last_try`] is the
//! one more try on quit.

use std::sync::atomic::Ordering;

use serde_json::json;

use crate::app_state::{lock, CoreState};
use crate::eventlog;
use crate::hooks_runtime::{deliver_alert, AppSink};
use crate::host::Host;

/// The event the UI holds or releases its notice on.
pub const EVENT: &str = "store-saved";
pub const ALERT_TITLE: &str = "Disk full, changes not saved";
pub const ALERT_BODY: &str = "hmux keeps trying. Free some space on this machine.";

/// Save again if the store is unsaved, and say so when that changed since
/// the last tick. A remote server has no window near the owner, so it also
/// alerts when saving starts to fail.
pub fn tick<H: Host>(host: &H) {
    let core = &host.state().core;
    let unsaved = {
        let store = lock(&core.store);
        if store.unsaved() {
            if let Err(e) = store.save() {
                eventlog::log(format!("store save failed: {e:#}"));
            }
        }
        store.unsaved()
    };
    if core.told_unsaved.swap(unsaved, Ordering::SeqCst) == unsaved {
        return;
    }
    host.emit(EVENT, json!({ "saved": !unsaved }));
    eventlog::log(if unsaved {
        "store not saved: the disk is full, retrying"
    } else {
        "store saved again"
    });
    if unsaved && !core.local_server {
        let mut sink = AppSink(host.clone());
        deliver_alert(core, ALERT_TITLE.into(), ALERT_BODY.into(), &mut sink);
    }
}

/// On quit: one more save if the store is unsaved; a log line if that fails too.
pub fn last_try(core: &CoreState) {
    let store = lock(&core.store);
    if !store.unsaved() {
        return;
    }
    let saved = store.save();
    match saved {
        Ok(()) if !store.unsaved() => eventlog::log("exit: unsaved changes saved"),
        Ok(()) => eventlog::log("exit: the disk is still full, the last changes are lost"),
        Err(e) => eventlog::log(format!("exit: unsaved changes not saved: {e:#}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;
    use std::sync::{Arc, Mutex};

    use hmux_core::paths::Paths;
    use hmux_core::store::Store;
    use serde_json::Value;

    use crate::app_state::AppState;
    use crate::notify::{Banner, Notifier};

    struct NoNotify;
    impl Notifier for NoNotify {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    #[derive(Clone)]
    struct Rec {
        state: Arc<AppState>,
        events: Arc<Mutex<Vec<(String, Value)>>>,
    }

    impl Host for Rec {
        fn emit(&self, event: &str, payload: Value) {
            lock(&self.events).push((event.into(), payload));
        }
        fn state(&self) -> &AppState {
            &self.state
        }
        fn ticket_engine(&self) -> Option<&crate::tickets::engine::TicketEngine> {
            None
        }
        fn poller(&self) -> &Arc<crate::usage_poller::Poller> {
            unreachable!("not polled here")
        }
        fn window_active(&self) -> Option<bool> {
            None
        }
    }

    fn rec(dir: &tempfile::TempDir, local: bool) -> Rec {
        let paths = Paths::at(dir.path());
        paths.ensure().unwrap();
        let store = Store::load(&paths.store).unwrap();
        let core =
            Arc::new(CoreState::new(store, paths, Box::new(NoNotify)).with_local_server(local));
        let tmux =
            hmux_core::tmux::Tmux::for_tests("hmux-test-unsaved-none", dir.path().join("t.conf"))
                .unwrap();
        Rec {
            state: Arc::new(AppState::new(core, tmux)),
            events: Arc::default(),
        }
    }

    fn named(r: &Rec, name: &str) -> Vec<Value> {
        lock(&r.events)
            .iter()
            .filter(|(e, _)| e == name)
            .map(|(_, v)| v.clone())
            .collect()
    }

    fn add_and_fail(r: &Rec, dir: &tempfile::TempDir) {
        let mut store = lock(&r.state.core.store);
        store.fail_saves(Some(ErrorKind::StorageFull));
        store.add_workspace("w", dir.path()).unwrap();
        store.save().unwrap();
    }

    #[test]
    fn unsaved_tick_says_it_once_then_once_when_saved() {
        let dir = tempfile::tempdir().unwrap();
        let r = rec(&dir, true);
        tick(&r);
        assert!(named(&r, EVENT).is_empty(), "nothing to say while saved");
        add_and_fail(&r, &dir);
        tick(&r);
        tick(&r);
        assert_eq!(named(&r, EVENT), vec![json!({ "saved": false })]);
        lock(&r.state.core.store).fail_saves(None);
        tick(&r);
        tick(&r);
        assert_eq!(
            named(&r, EVENT),
            vec![json!({ "saved": false }), json!({ "saved": true })]
        );
        let back = Store::load(&r.state.core.paths.store).unwrap();
        assert_eq!(back.workspaces.len(), 1, "the tick wrote it");
        assert!(
            named(&r, "agent-toast").is_empty(),
            "this Mac shows the notice instead"
        );
    }

    #[test]
    fn unsaved_on_a_remote_alerts_once() {
        let dir = tempfile::tempdir().unwrap();
        let r = rec(&dir, false);
        add_and_fail(&r, &dir);
        tick(&r);
        tick(&r);
        let toasts = named(&r, "agent-toast");
        assert_eq!(toasts.len(), 1, "{toasts:?}");
        assert_eq!(toasts[0]["title"], ALERT_TITLE);
    }

    #[test]
    fn unsaved_last_try_saves_when_it_can() {
        let dir = tempfile::tempdir().unwrap();
        let r = rec(&dir, true);
        add_and_fail(&r, &dir);
        last_try(&r.state.core);
        assert!(lock(&r.state.core.store).unsaved(), "still full");
        lock(&r.state.core.store).fail_saves(None);
        last_try(&r.state.core);
        assert!(!lock(&r.state.core.store).unsaved());
        let back = Store::load(&r.state.core.paths.store).unwrap();
        assert_eq!(back.workspaces.len(), 1);
    }
}
