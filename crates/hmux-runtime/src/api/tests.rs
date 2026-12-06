use std::sync::{Arc, Mutex};

use hmux_core::paths::Paths;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use serde_json::{json, Value};

use super::*;
use crate::app_state::{AppState, CoreState};
use crate::host::Host;
use crate::notify::{Banner, Notifier};
use crate::tickets::engine::TicketEngine;

struct NoNotify;
impl Notifier for NoNotify {
    fn request_permission(&self) {}
    fn notify(&self, _b: Banner) {}
}

/// A host with no window and no ticket engine; records what is emitted.
#[derive(Clone)]
struct TestHost {
    state: Arc<AppState>,
    events: Arc<Mutex<Vec<(String, Value)>>>,
    _dir: Arc<tempfile::TempDir>,
}

impl Host for TestHost {
    fn emit(&self, event: &str, payload: Value) {
        self.events.lock().unwrap().push((event.into(), payload));
    }
    fn state(&self) -> &AppState {
        &self.state
    }
    fn ticket_engine(&self) -> Option<&TicketEngine> {
        None
    }
    fn window_active(&self) -> Option<bool> {
        None
    }
}

fn host() -> TestHost {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let socket = format!("hmux-test-api-{}", std::process::id());
    let tmux = Tmux::new(&socket, paths.tmux_conf.clone()).unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    store.add_workspace("Scran", dir.path()).unwrap();
    let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
    TestHost {
        state: Arc::new(AppState::new(core, tmux)),
        events: Arc::default(),
        _dir: Arc::new(dir),
    }
}

#[test]
fn dispatch_unknown_method_is_not_found() {
    let h = host();
    let err = dispatch(&h, "nope", json!({})).unwrap_err();
    assert_eq!(err.code, "not_found");
    assert!(err.message.contains("nope"), "{}", err.message);
}

#[test]
fn dispatch_bad_args_is_invalid() {
    let h = host();
    let err = dispatch(&h, "select_workspace", json!({"wrong": 1})).unwrap_err();
    assert_eq!(err.code, "invalid_args");
    assert!(err.message.contains("workspaceId"), "{}", err.message);
}

#[test]
fn dispatch_get_state_matches_the_direct_call() {
    let h = host();
    let via_rpc = dispatch(&h, "get_state", json!({})).unwrap();
    let direct = serde_json::to_value(get_state(&h, NoArgs {}).unwrap()).unwrap();
    assert_eq!(via_rpc, direct);
    assert_eq!(via_rpc["workspaces"][0]["name"], "Scran");
}

#[test]
fn dispatch_select_workspace_selects_and_announces() {
    let h = host();
    let id = dispatch(&h, "get_state", json!({})).unwrap()["workspaces"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let out = dispatch(&h, "select_workspace", json!({"workspaceId": id})).unwrap();
    assert_eq!(out, Value::Null);
    assert!(h
        .events
        .lock()
        .unwrap()
        .iter()
        .any(|(e, _)| e == "workspaces-changed"));
}

#[test]
fn a_failing_command_is_a_failed_error_with_its_message() {
    let h = host();
    let err = dispatch(&h, "select_workspace", json!({"workspaceId": "nope"})).unwrap_err();
    assert_eq!(err.code, "failed");
    assert!(!err.message.is_empty());
}

#[test]
fn methods_lists_every_dispatched_name() {
    assert!(METHODS.contains(&"get_state"));
    assert!(METHODS.contains(&"select_workspace"));
}
