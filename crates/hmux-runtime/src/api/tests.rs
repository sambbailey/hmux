use std::sync::{Arc, Mutex};

use hmux_core::paths::Paths;
use hmux_core::store::AgentKind;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use serde_json::{json, Value};

use super::*;
use crate::app_state::{AppState, CoreState};
use crate::host::Host;
use crate::notify::{Banner, Notifier};
use crate::sim_control::{self, testing::FakeDriver, Caller, Denied, SimStep};
use crate::tickets::engine::TicketEngine;

mod terminal_commands;
mod terminal_control;
mod terminal_tools;
mod terminal_wait;

struct NoNotify;
impl Notifier for NoNotify {
    fn request_permission(&self) {}
    fn notify(&self, _b: Banner) {}
}

/// Kills the host's tmux server when the last clone of the host is gone.
struct Cleanup(Tmux);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = self.0.kill_server();
    }
}

/// A host with no window and no ticket engine; records what is emitted.
struct TestHost {
    state: Arc<AppState>,
    events: Arc<Mutex<Vec<(String, Value)>>>,
    _dir: Arc<tempfile::TempDir>,
    /// More folders the test made, gone with the host.
    dirs: Arc<Mutex<Vec<tempfile::TempDir>>>,
    _cleanup: Arc<Cleanup>,
    poller: Arc<crate::usage_poller::Poller>,
    engine: Option<TicketEngine>,
    active: Option<bool>,
    /// The host the test made, not a clone: see the `Drop`.
    made: bool,
}

impl Clone for TestHost {
    fn clone(&self) -> Self {
        TestHost {
            state: self.state.clone(),
            events: self.events.clone(),
            _dir: self._dir.clone(),
            dirs: self.dirs.clone(),
            _cleanup: self._cleanup.clone(),
            poller: self.poller.clone(),
            engine: self.engine.clone(),
            active: self.active,
            made: false,
        }
    }
}

/// A clone kept in the host's own state (a Claude runtime's sink holds one) is
/// never dropped, and nor would be its folders and tmux server. So the host the
/// test made removes them when it goes, clones or not.
impl Drop for TestHost {
    fn drop(&mut self) {
        if !self.made {
            return;
        }
        let _ = self._cleanup.0.kill_server();
        for d in lock(&self.dirs).iter() {
            let _ = std::fs::remove_dir_all(d.path());
        }
        let _ = std::fs::remove_dir_all(self._dir.path());
    }
}

impl Host for TestHost {
    fn emit(&self, event: &str, payload: Value) {
        self.events.lock().unwrap().push((event.into(), payload));
    }
    fn state(&self) -> &AppState {
        &self.state
    }
    fn ticket_engine(&self) -> Option<&TicketEngine> {
        self.engine.as_ref()
    }
    fn poller(&self) -> &Arc<crate::usage_poller::Poller> {
        &self.poller
    }
    fn window_active(&self) -> Option<bool> {
        self.active
    }
}

fn host() -> TestHost {
    host_with(|_| {})
}

/// [`host`], its core changed by `with` first.
fn host_with(with: impl FnOnce(&mut CoreState)) -> TestHost {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    hmux_core::tmux::sweep_dead_test_servers();
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let socket = format!(
        "hmux-test-api-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    );
    let tmux = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
    let cleanup = Arc::new(Cleanup(
        Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap(),
    ));
    let mut store = Store::load(&paths.store).unwrap();
    store.add_workspace("Scran", dir.path()).unwrap();
    let mut core = CoreState::new(store, paths, Box::new(NoNotify));
    with(&mut core);
    let core = Arc::new(core);
    TestHost {
        engine: None,
        active: None,
        poller: Arc::new(crate::usage_poller::Poller::new(core.clone())),
        state: Arc::new(AppState::new(core, tmux)),
        events: Arc::default(),
        _dir: Arc::new(dir),
        dirs: Arc::default(),
        _cleanup: cleanup,
        made: true,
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
fn full_runs_outside_one_to_eight_are_refused() {
    // Never a valid number: this test must not touch the developer's machine.conf.
    let h = host();
    for bad in [0, 9] {
        let err = dispatch(&h, "set_full_runs", json!({"runs": bad})).unwrap_err();
        assert!(err.message.contains("1 to 8"), "{}", err.message);
    }
}

#[test]
fn dispatch_bad_args_is_invalid() {
    let h = host();
    let err = dispatch(&h, "select_workspace", json!({"wrong": 1})).unwrap_err();
    assert_eq!(err.code, "invalid_args");
    assert!(err.message.contains("workspaceId"), "{}", err.message);
}

#[test]
fn get_state_carries_heats() {
    let h = host();
    let state = |h: &TestHost| dispatch(h, "get_state", json!({})).unwrap();
    assert_eq!(state(&h).get("heats"), None);
    let key = crate::heat::HeatKey {
        agent_id: "a1".into(),
        sub: None,
    };
    h.state.heats.lock().unwrap().insert(key, 200_000);
    assert_eq!(
        state(&h)["heats"],
        json!([{"agentId": "a1", "sub": null, "heat": "quiet", "silentMs": 200_000}])
    );
    let rows = dispatch(&h, "agent_activity", json!({"agentId": "gone"})).unwrap();
    assert_eq!(rows, json!([]));
}

#[test]
fn fill_checks_marks_the_agent() {
    use crate::tickets::live_checks::{ChecksDto, ChecksState};
    let h = host();
    let id = dispatch(&h, "get_state", json!({})).unwrap()["workspaces"][0]["id"].clone();
    let ws = hmux_core::ids::WorkspaceId(id.as_str().unwrap().to_string());
    for name in ["one", "two"] {
        crate::app_state::lock(&h.state.store)
            .add_agent(&ws, Some(name), hmux_core::store::AgentKind::Claude)
            .unwrap();
    }
    let mut dto = get_state(&h, NoArgs {}).unwrap();
    let marked = dto.workspaces[0].agents[0].id.clone();
    let checks = ChecksDto {
        state: ChecksState::Waiting,
        holder: Some("T-7".into()),
        since_ms: 5,
    };
    crate::dto::fill_checks(&mut dto, &[(marked, checks)].into());
    let json = serde_json::to_value(&dto).unwrap();
    let agents = &json["workspaces"][0]["agents"];
    assert_eq!(
        agents[0]["checks"],
        json!({"state": "waiting", "holder": "T-7", "sinceMs": 5})
    );
    assert_eq!(agents[1].get("checks"), None);
}

#[test]
fn last_actions_is_dispatchable() {
    let h = host();
    assert_eq!(dispatch(&h, "last_actions", json!({})).unwrap(), json!([]));
}

#[test]
fn open_tickets_is_dispatchable() {
    let h = host();
    assert_eq!(dispatch(&h, "open_tickets", json!({})).unwrap(), json!([]));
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

fn first_ws_id(h: &TestHost) -> String {
    dispatch(h, "get_state", json!({})).unwrap()["workspaces"][0]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn emitted(h: &TestHost, name: &str) -> usize {
    h.events
        .lock()
        .unwrap()
        .iter()
        .filter(|(e, _)| e == name)
        .count()
}

#[test]
fn create_workspace_adds_and_selects_a_folder() {
    let h = host();
    let dir = tempfile::tempdir().unwrap();
    let out = dispatch(
        &h,
        "create_workspace",
        json!({"name": "Second", "path": dir.path()}),
    )
    .unwrap();
    assert_eq!(out["name"], "Second");
    let st = dispatch(&h, "get_state", json!({})).unwrap();
    assert_eq!(st["workspaces"].as_array().unwrap().len(), 2);
    assert_eq!(st["selectedWorkspaceId"], out["id"]);
    assert!(emitted(&h, "workspaces-changed") >= 1);
}

#[test]
fn rename_workspace_returns_the_renamed_workspace() {
    let h = host();
    let id = first_ws_id(&h);
    let out = dispatch(
        &h,
        "rename_workspace",
        json!({"workspaceId": id, "name": "  Renamed "}),
    )
    .unwrap();
    assert_eq!(out["name"], "Renamed");
}

#[test]
fn set_favorite_shows_in_the_state() {
    let h = host();
    let id = first_ws_id(&h);
    let fav =
        |h: &_| dispatch(h, "get_state", json!({})).unwrap()["workspaces"][0]["favorite"].clone();
    assert_eq!(fav(&h), false);
    dispatch(
        &h,
        "set_favorite",
        json!({"workspaceId": id, "favorite": true}),
    )
    .unwrap();
    assert_eq!(fav(&h), true);
}

#[test]
fn reorder_workspaces_rejects_a_non_permutation() {
    let h = host();
    let err = dispatch(&h, "reorder_workspaces", json!({"ids": ["nope"]})).unwrap_err();
    assert_eq!(err.code, "failed");
}

#[test]
fn set_groups_with_none_clears_them() {
    let h = host();
    let id = first_ws_id(&h);
    dispatch(&h, "set_groups", json!({"workspaceId": id, "groups": []})).unwrap();
}

#[test]
fn agent_lifecycle_create_rename_stop_remove() {
    let h = host();
    let ws = first_ws_id(&h);
    let a = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "kind": "shell", "name": "sh"}),
    )
    .unwrap();
    let id = a["id"].as_str().unwrap().to_string();
    assert_eq!(a["name"], "sh");
    let r = dispatch(
        &h,
        "rename_agent",
        json!({"agentId": id, "name": "renamed"}),
    )
    .unwrap();
    assert_eq!(r["name"], "renamed");
    assert_eq!(emitted(&h, "agent-updated"), 1);
    dispatch(&h, "set_focused_agent", json!({"agentId": id})).unwrap();
    dispatch(&h, "set_overlay_open", json!({"open": true})).unwrap();
    dispatch(&h, "stop_agent", json!({"agentId": id})).unwrap();
    dispatch(&h, "remove_agent", json!({"agentId": id})).unwrap();
    assert_eq!(emitted(&h, "agent-removed"), 1);
    let st = dispatch(&h, "get_state", json!({})).unwrap();
    assert!(st["workspaces"][0]["agents"].as_array().unwrap().is_empty());
}

#[test]
fn restart_agent_unknown_agent_fails() {
    let h = host();
    let err = dispatch(&h, "restart_agent", json!({"agentId": "nope"})).unwrap_err();
    assert_eq!(err.code, "failed");
}

#[test]
fn remove_workspace_removes_it_and_announces() {
    let h = host();
    let id = first_ws_id(&h);
    dispatch(&h, "remove_workspace", json!({"workspaceId": id})).unwrap();
    assert_eq!(emitted(&h, "workspace-removed"), 1);
    let st = dispatch(&h, "get_state", json!({})).unwrap();
    assert!(st["workspaces"].as_array().unwrap().is_empty());
}

#[test]
fn set_model_choice_publishes_agent_model() {
    let h = host();
    let ws = first_ws_id(&h);
    let a = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "kind": "claude", "name": "c"}),
    )
    .unwrap();
    let id = a["id"].as_str().unwrap();
    dispatch(
        &h,
        "set_model_choice",
        json!({"agentId": id, "choice": "opus"}),
    )
    .unwrap();
    assert_eq!(emitted(&h, "agent-model"), 1);
}

#[test]
fn get_settings_returns_the_stored_settings() {
    let h = host();
    let st = dispatch(&h, "get_settings", json!({})).unwrap();
    assert_eq!(st, serde_json::to_value(h.state.settings()).unwrap());
}

#[test]
fn update_settings_saves_and_announces() {
    let h = host();
    let mut s = h.state.settings();
    s.font_size = 15;
    let out = dispatch(&h, "update_settings", json!({"settings": s})).unwrap();
    assert_eq!(out["fontSize"], 15);
    assert_eq!(h.state.settings().font_size, 15);
    assert_eq!(emitted(&h, "settings-changed"), 1);
}

#[test]
fn update_settings_rejects_a_bad_font_size_and_saves_nothing() {
    let h = host();
    let mut s = h.state.settings();
    let before = s.font_size;
    s.font_size = 99;
    let err = dispatch(&h, "update_settings", json!({"settings": s})).unwrap_err();
    assert_eq!(err.code, "failed");
    assert_eq!(h.state.settings().font_size, before);
    assert_eq!(emitted(&h, "settings-changed"), 0);
}

#[test]
fn set_compaction_takes_the_apps_settings_and_nothing_else() {
    let h = host();
    let mut own = h.state.settings();
    own.font_size = 17;
    h.state.update_settings(own).unwrap();
    let args = json!({"appId": "app-1", "autoCompact": true, "autoCompactThreshold": 75, "contextWindow": 200000});
    dispatch(&h, "set_compaction", args).unwrap();
    let s = h.state.settings();
    assert_eq!(
        (s.auto_compact, s.auto_compact_threshold, s.context_window),
        (true, 75, Some(200_000))
    );
    assert_eq!(s.font_size, 17, "the server's own");
    let saved = hmux_core::settings::Settings::load(&h.state.paths.settings);
    assert_eq!(saved.context_window, Some(200_000), "read at each launch");

    // Back to Auto.
    let args = json!({"appId": "app-1", "autoCompact": false, "autoCompactThreshold": 90, "contextWindow": null});
    dispatch(&h, "set_compaction", args).unwrap();
    assert_eq!(h.state.settings().context_window, None);
    assert!(!h.state.settings().auto_compact);

    let bad = json!({"appId": "app-1", "autoCompact": true, "autoCompactThreshold": 10, "contextWindow": null});
    assert!(dispatch(&h, "set_compaction", bad).is_err());
    assert_eq!(h.state.settings().auto_compact_threshold, 90);
}

#[test]
fn set_compaction_leaves_a_macs_own_settings_alone() {
    let h = host_with(|c| c.local_server = true);
    let before = dispatch(&h, "get_settings", json!({})).unwrap();
    let file = std::fs::read(&h.state.paths.settings).ok();
    let args = json!({"appId": "app-1", "autoCompact": false, "autoCompactThreshold": 75, "contextWindow": 200000});
    dispatch(&h, "set_compaction", args).unwrap();
    assert_eq!(dispatch(&h, "get_settings", json!({})).unwrap(), before);
    assert_eq!(std::fs::read(&h.state.paths.settings).ok(), file);
    assert_eq!(emitted(&h, "settings-changed"), 0);
    assert!(
        h.state.claude_env(AgentKind::Claude).is_empty(),
        "its own tabs"
    );
    let theirs = h.state.compaction_for(Some("app-1"));
    assert_eq!(theirs.context_window, Some(200_000));
    assert_eq!(h.state.compaction_for(Some("app-2")).context_window, None);

    let bad = json!({"appId": "app-1", "autoCompact": true, "autoCompactThreshold": 10, "contextWindow": null});
    assert!(dispatch(&h, "set_compaction", bad).is_err());
    assert_eq!(
        h.state.compaction_for(Some("app-1")).auto_compact_threshold,
        75
    );
}

#[test]
fn get_context_windows_lists_what_terminal_tabs_reported() {
    let h = host();
    assert_eq!(
        dispatch(&h, "get_context_windows", json!({})).unwrap(),
        json!({})
    );
    h.state()
        .learn_context_window("claude-opus-5-5-20261101", 400_000);
    assert_eq!(
        dispatch(&h, "get_context_windows", json!({})).unwrap(),
        json!({"claude-opus-5-5": 400000})
    );
}

#[test]
fn usage_commands_answer_without_a_window() {
    let h = host();
    assert_eq!(dispatch(&h, "get_usage", json!({})).unwrap(), Value::Null);
    let status = dispatch(&h, "get_usage_status", json!({})).unwrap();
    assert!(status.is_object(), "{status}");
    dispatch(&h, "set_usage_card_open", json!({"open": true})).unwrap();
    let hist = dispatch(&h, "get_usage_history", json!({"dayBoundsMs": []})).unwrap();
    assert!(hist.is_object(), "{hist}");
}

#[test]
fn set_system_dark_is_accepted() {
    let h = host();
    dispatch(&h, "set_system_dark", json!({"dark": true})).unwrap();
}

#[test]
fn hooks_status_reports_for_this_build() {
    let h = host();
    let st = dispatch(&h, "hooks_status", json!({})).unwrap();
    assert!(st.is_object(), "{st}");
}

#[test]
fn acp_commands_say_not_ready_without_a_runtime() {
    let h = host();
    for (m, args) in [
        ("acp_state", json!({"agentId": "x"})),
        ("acp_queue", json!({"agentId": "x"})),
        ("acp_blocks", json!({"agentId": "x", "from": 0})),
        ("acp_resume", json!({"agentId": "x"})),
        ("acp_subagents", json!({"agentId": "x"})),
        ("acp_bg_tasks", json!({"agentId": "x"})),
        ("acp_restart_when_done", json!({"agentId": "x"})),
        ("acp_cancel_restart", json!({"agentId": "x"})),
        ("acp_restart_waits", json!({"agentId": "x"})),
        ("acp_cancel", json!({"agentId": "x"})),
        ("acp_commands", json!({"agentId": "x"})),
        ("acp_config", json!({"agentId": "x"})),
    ] {
        let err = dispatch(&h, m, args).unwrap_err();
        assert_eq!(err.code, "failed", "{m}");
        assert_eq!(err.message, "Claude tabs are not ready", "{m}");
    }
}

#[test]
fn acp_prompt_refuses_an_empty_prompt_and_relative_files() {
    let h = host();
    let e = dispatch(&h, "acp_prompt", json!({"agentId": "x", "text": "  "})).unwrap_err();
    assert_eq!(e.message, "empty prompt");
    let e = dispatch(
        &h,
        "acp_prompt",
        json!({"agentId": "x", "text": "hi", "files": ["rel/path.png"]}),
    )
    .unwrap_err();
    assert_eq!(e.message, "attached files must be absolute paths");
}

#[test]
fn question_answers_accept_decline_and_refuse_others() {
    use crate::acp_runtime::QuestionAnswer;
    assert!(matches!(
        question_answer("accept", Some(json!({"question_0": "Blue"}))),
        Ok(QuestionAnswer::Accept(v)) if v == json!({"question_0": "Blue"})
    ));
    assert!(matches!(
        question_answer("decline", None),
        Ok(QuestionAnswer::Decline)
    ));
    assert!(question_answer("cancel", None)
        .unwrap_err()
        .contains("unknown answer action"));
}

fn host_with_board() -> TestHost {
    use crate::tickets::db::Db;
    use crate::tickets::fake_host::FakeHost;
    let mut h = host();
    let wt = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeHost::new(None, wt.path().to_path_buf()));
    h.engine = Some(TicketEngine::new(Db::open_in_memory().unwrap(), fake));
    h.dirs.lock().unwrap().push(wt);
    h
}

#[test]
fn board_commands_say_unavailable_without_an_engine() {
    let h = host();
    let err = dispatch(&h, "board_state", json!({"workspaceId": "p"})).unwrap_err();
    assert_eq!(err.code, "failed");
    assert_eq!(err.message, "the ticket board is not available");
}

#[test]
fn ticket_plan_undo_through_dispatch() {
    let h = host_with_board();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "Fix it", "description": "", "acceptance": "", "draft": true}),
    )
    .unwrap();
    let id = t["id"].as_u64().unwrap();
    let err = dispatch(
        &h,
        "ticket_plan_undo",
        json!({"workspaceId": "p", "id": id, "event": 999}),
    )
    .unwrap_err();
    assert!(
        err.message.contains("no planning change 999"),
        "{}",
        err.message
    );
}

#[test]
fn ticket_pick_model_through_dispatch() {
    let h = host_with_board();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "Fix it", "description": "", "acceptance": "", "draft": true}),
    )
    .unwrap();
    let id = t["id"].as_u64().unwrap();
    dispatch(
        &h,
        "ticket_pick_model",
        json!({"workspaceId": "p", "id": id, "tier": "stronger"}),
    )
    .unwrap();
    let pick = h
        .engine
        .as_ref()
        .unwrap()
        .detail("p", id as u32)
        .unwrap()
        .ticket
        .model_pick
        .unwrap();
    assert_eq!(pick.tier, crate::tickets::ModelTier::Stronger);
    assert_eq!(pick.by, crate::tickets::PickedBy::Owner);
}

#[test]
fn ticket_create_update_delete_through_dispatch() {
    let h = host_with_board();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "Fix it", "description": "d", "acceptance": "a", "draft": true}),
    )
    .unwrap();
    let id = t["id"].as_u64().unwrap();
    assert_eq!(t["title"], "Fix it");
    dispatch(
        &h,
        "ticket_update",
        json!({"workspaceId": "p", "id": id, "title": "Fixed"}),
    )
    .unwrap();
    let board = dispatch(&h, "board_state", json!({"workspaceId": "p"})).unwrap();
    assert_eq!(board["isGit"], false);
    assert_eq!(board["tickets"][0]["title"], "Fixed");
    dispatch(&h, "ticket_delete", json!({"workspaceId": "p", "id": id})).unwrap();
    let board = dispatch(&h, "board_state", json!({"workspaceId": "p"})).unwrap();
    assert!(board["tickets"].as_array().unwrap().is_empty());
}

#[test]
fn ticket_park_and_screenshots_through_dispatch() {
    let h = host_with_board();
    let eng = h.engine.as_ref().unwrap();
    eng.with_db(|db| {
        crate::tickets::config::save_override(db, Some("p"), &json!({"auto_start": false}))
    })
    .unwrap();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "Fix it", "description": "", "acceptance": "", "draft": true}),
    )
    .unwrap();
    let args = json!({"workspaceId": "p", "id": t["id"]});
    dispatch(&h, "ticket_ready", args.clone()).unwrap();
    dispatch(&h, "ticket_park", args).unwrap();
    let ticket =
        || dispatch(&h, "board_state", json!({"workspaceId": "p"})).unwrap()["tickets"][0].clone();
    assert_eq!(ticket()["proposed"], true);
    let err = dispatch(
        &h,
        "ticket_update",
        json!({"workspaceId": "p", "id": t["id"], "title": "New", "screenshots": ["/nope.txt"]}),
    )
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("nope.txt is not a PNG"),
        "{err:?}"
    );
    assert_eq!(ticket()["title"], "Fix it", "all or nothing");
}

#[test]
fn trigger_create_list_delete_through_dispatch() {
    let h = host_with_board();
    let input = json!({
        "name": "QA",
        "schedule": {"every": "days", "days": [1], "at": "02:00"},
        "description": "d",
        "acceptance": "a",
        "enabled": true,
    });
    let made = dispatch(
        &h,
        "trigger_create",
        json!({"workspaceId": "p", "input": input}),
    )
    .unwrap();
    assert!(made["nextRunMs"].is_u64(), "{made}");
    assert_eq!(made["last"], Value::Null);
    let list = dispatch(&h, "trigger_list", json!({"workspaceId": "p"})).unwrap();
    assert_eq!(list["triggers"][0], made);
    assert_eq!(list["unattended"], false);
    assert_eq!(list["autoStart"], true);
    assert!(list.get("timeZone").is_some(), "{list}");
    let args = json!({"workspaceId": "p", "id": made["id"], "input": input});
    let updated = dispatch(&h, "trigger_update", args).unwrap();
    assert_eq!(updated["id"], made["id"]);
    let next = dispatch(
        &h,
        "trigger_preview",
        json!({"workspaceId": "p", "schedule": {"every": "hours", "n": 1}}),
    )
    .unwrap();
    assert!(next.is_u64(), "{next}");
    let one = json!({"workspaceId": "p", "id": made["id"]});
    dispatch(&h, "trigger_run_now", one.clone()).unwrap();
    let list = dispatch(&h, "trigger_list", json!({"workspaceId": "p"})).unwrap();
    assert_eq!(list["triggers"][0]["last"]["ticketId"], 1);
    dispatch(&h, "trigger_delete", one).unwrap();
    let list = dispatch(&h, "trigger_list", json!({"workspaceId": "p"})).unwrap();
    assert_eq!(list["triggers"], json!([]));
}

#[test]
fn board_config_set_reports_field_errors_structurally() {
    let h = host_with_board();
    let err = dispatch(
        &h,
        "board_config_set",
        json!({"workspaceId": "p", "partial": {"max_concurrent": "lots"}}),
    )
    .unwrap_err();
    assert_eq!(err.code, "validation");
    let v: Value = serde_json::from_str(&err.message).unwrap();
    assert!(v["errors"].as_array().is_some_and(|e| !e.is_empty()), "{v}");
}

#[test]
fn board_config_set_says_what_changed() {
    let h = host_with_board();
    let changed = || {
        h.events
            .lock()
            .unwrap()
            .drain(..)
            .filter(|(e, _)| e == "board-config-changed")
            .map(|(_, p)| p)
            .collect::<Vec<_>>()
    };
    let set = |ws: Value, v: Value| {
        dispatch(
            &h,
            "board_config_set",
            json!({"workspaceId": ws, "partial": {"max_concurrent": v}}),
        )
    };
    set(json!("p"), json!(3)).unwrap();
    assert_eq!(changed(), [json!({"workspaceId": "p"})]);
    set(Value::Null, json!(3)).unwrap();
    assert_eq!(changed(), [json!({"workspaceId": null})]);
    set(json!("p"), json!("lots")).unwrap_err();
    assert!(changed().is_empty());
}

#[test]
fn ticket_start_reports_started_as_null() {
    let h = host_with_board();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "T", "description": "", "acceptance": ""}),
    )
    .unwrap();
    let eng = h.engine.as_ref().unwrap();
    // The board's own start fails first (not a git project): back to Backlog.
    eng.idle();
    let out = dispatch(
        &h,
        "ticket_start",
        json!({"workspaceId": "p", "id": t["id"]}),
    )
    .unwrap();
    assert_eq!(out, Value::Null);
    // The owner's start fails the same way, and leaves it in Backlog again.
    eng.idle();
    let id = t["id"].as_u64().unwrap() as u32;
    let back = eng.with_db(|db| db.ticket("p", id)).unwrap().unwrap();
    assert_eq!(back.state, crate::tickets::TicketState::Backlog);
    assert!(
        back.blocked_reason
            .as_deref()
            .unwrap_or("")
            .contains("needs a git repo"),
        "{:?}",
        back.blocked_reason
    );
}

#[test]
fn board_confirms_is_empty_at_rest() {
    let h = host_with_board();
    assert_eq!(
        dispatch(&h, "board_confirms", json!({})).unwrap(),
        json!([])
    );
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let st = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&st.stderr)
    );
}

/// A workspace on a fresh git repo with one commit; its id.
fn repo_workspace(h: &TestHost) -> (String, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().to_path_buf();
    h.dirs.lock().unwrap().push(tmp);
    git(&dir, &["init", "-q", "-b", "main"]);
    // Commands under test run a plain `git commit`: give the repo its own identity
    // so they do not depend on the machine's global one (CI has none).
    git(&dir, &["config", "user.name", "t"]);
    git(&dir, &["config", "user.email", "t@t"]);
    git(&dir, &["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-q", "-m", "init"]);
    let ws = dispatch(h, "create_workspace", json!({"name": "repo", "path": dir})).unwrap();
    dispatch(h, "trust_workspace", json!({"workspaceId": ws["id"]})).unwrap();
    (ws["id"].as_str().unwrap().to_string(), dir)
}

#[test]
fn every_git_command_refuses_an_unknown_workspace() {
    let h = host();
    for (m, extra) in [
        ("git_status", json!({})),
        ("git_log", json!({"limit": 5})),
        ("git_graph", json!({"limit": 5})),
        ("git_commit_files", json!({"hash": "x"})),
        ("git_last_commit", json!({})),
        ("git_undo_commit", json!({"hash": "x"})),
        ("git_redo_commit", json!({"hash": "x"})),
        ("git_amend", json!({"paths": [], "message": "m"})),
        ("git_fetch", json!({})),
        ("git_pull", json!({})),
        ("git_delete_branch", json!({"name": "b"})),
        ("git_delete_branches", json!({"names": []})),
        ("git_merge_preview", json!({"source": "b"})),
        ("git_merge_branch", json!({"source": "b"})),
        ("git_merge_status", json!({})),
        ("git_merge_abort", json!({})),
        ("git_stash_list", json!({})),
        ("git_stash_apply", json!({"hash": "x", "pop": false})),
        ("git_stash_drop", json!({"hash": "x"})),
        ("git_rename_branch", json!({"old": "a", "new": "b"})),
        ("git_delete_remote_branch", json!({"name": "b"})),
        ("git_restore_branch", json!({"name": "b", "hash": "x"})),
        ("git_switch_branch", json!({"name": "b", "create": false})),
        ("git_suggest_message", json!({"paths": []})),
        ("git_file_diff", json!({"path": "a"})),
        ("git_commit", json!({"paths": [], "message": "m"})),
        ("git_push", json!({})),
        ("files_list", json!({"dir": ""})),
        ("file_read", json!({"path": "a"})),
        ("file_version", json!({"path": "a"})),
        ("file_write", json!({"path": "a", "text": ""})),
    ] {
        let mut args = extra.as_object().unwrap().clone();
        args.insert("workspaceId".into(), json!("nope"));
        let err = dispatch(&h, m, Value::Object(args)).unwrap_err();
        assert_eq!(err.code, "failed", "{m}");
        assert!(
            err.message.contains("unknown workspace"),
            "{m}: {}",
            err.message
        );
    }
}

#[test]
fn git_status_is_null_for_a_plain_folder_and_a_branch_for_a_repo() {
    let h = host();
    let ws = first_ws_id(&h);
    dispatch(&h, "trust_workspace", json!({"workspaceId": ws})).unwrap();
    assert_eq!(
        dispatch(&h, "git_status", json!({"workspaceId": ws})).unwrap(),
        Value::Null
    );
    let (id, _) = repo_workspace(&h);
    let st = dispatch(&h, "git_status", json!({"workspaceId": id})).unwrap();
    assert_eq!(st["branch"], "main");
}

#[test]
fn git_commit_then_last_commit_and_log() {
    let h = host();
    let (id, dir) = repo_workspace(&h);
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    dispatch(
        &h,
        "git_commit",
        json!({"workspaceId": id, "paths": ["b.txt"], "message": "add b"}),
    )
    .unwrap();
    let last = dispatch(&h, "git_last_commit", json!({"workspaceId": id})).unwrap();
    assert_eq!(last["subject"], "add b");
    let log = dispatch(&h, "git_log", json!({"workspaceId": id, "limit": 5})).unwrap();
    assert!(log["total"].is_number(), "{log}");
}

#[test]
fn git_switch_branch_creates_and_switches() {
    let h = host();
    let (id, _) = repo_workspace(&h);
    dispatch(
        &h,
        "git_switch_branch",
        json!({"workspaceId": id, "name": "feature", "create": true}),
    )
    .unwrap();
    let st = dispatch(&h, "git_status", json!({"workspaceId": id})).unwrap();
    assert_eq!(st["branch"], "feature");
    // Branch from an explicit start point; a bad one is refused.
    dispatch(
        &h,
        "git_switch_branch",
        json!({"workspaceId": id, "name": "from-master", "create": true, "start": "feature"}),
    )
    .unwrap();
    let st = dispatch(&h, "git_status", json!({"workspaceId": id})).unwrap();
    assert_eq!(st["branch"], "from-master");
    assert!(dispatch(
        &h,
        "git_switch_branch",
        json!({"workspaceId": id, "name": "z", "create": true, "start": "-bad"}),
    )
    .is_err());
}

#[test]
fn git_file_diff_shows_an_edit() {
    let h = host();
    let (id, dir) = repo_workspace(&h);
    std::fs::write(dir.join("a.txt"), "a\nmore\n").unwrap();
    let d = dispatch(
        &h,
        "git_file_diff",
        json!({"workspaceId": id, "path": "a.txt"}),
    )
    .unwrap();
    assert!(d.is_object(), "{d}");
}

#[derive(Default, Clone)]
struct Collect(Arc<Mutex<Vec<u8>>>);
impl crate::pty_stream::PtyOut for Collect {
    fn send(&self, bytes: &[u8]) {
        self.0.lock().unwrap().extend_from_slice(bytes);
    }
}

/// The events log. Its path is set once per process, so tests share it.
fn log_file() -> std::path::PathBuf {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    let log = dir.path().join("events.log");
    crate::eventlog::init(log.clone());
    log
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    // Waits for what must happen are long: they are there to catch a hang, not load.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !f() {
        assert!(
            std::time::Instant::now() < end,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn attached_pane_streams_output_and_accepts_input() {
    let h = host();
    let ws = first_ws_id(&h);
    let a = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "kind": "shell"}),
    )
    .unwrap();
    let id = a["id"].as_str().unwrap().to_string();
    let out = Collect::default();
    let gen = attach_pane(
        &h,
        AttachPaneArgs {
            agent_id: id.clone(),
            cols: 80,
            rows: 24,
            native: false,
        },
        Arc::new(out.clone()),
    )
    .unwrap()
    .gen;
    dispatch(
        &h,
        "resize_pane",
        json!({"agentId": id, "cols": 100, "rows": 30}),
    )
    .unwrap();
    dispatch(
        &h,
        "write_pane",
        json!({"agentId": id, "data": "echo hmux-$((20+22))\n"}),
    )
    .unwrap();
    wait_for("shell output", || {
        String::from_utf8_lossy(&out.0.lock().unwrap()).contains("hmux-42")
    });
    dispatch(&h, "detach_pane", json!({"agentId": id, "gen": gen})).unwrap();
    let err = dispatch(&h, "write_pane", json!({"agentId": id, "data": "x"})).unwrap_err();
    assert!(err.message.contains("not attached"), "{}", err.message);
}

#[test]
fn native_only_when_asked_enabled_and_supported() {
    for asked in [false, true] {
        for enabled in [false, true] {
            for supported in [false, true] {
                assert_eq!(
                    super::terminals::use_native(asked, enabled, || supported),
                    asked && enabled && supported,
                    "{asked} {enabled} {supported}"
                );
            }
        }
    }
}

#[test]
fn a_native_pane_streams_raw_output_and_takes_colours() {
    let h = host();
    let ws = first_ws_id(&h);
    let args = json!({"workspaceId": ws, "kind": "shell"});
    let a = dispatch(&h, "create_agent", args).unwrap();
    let id = a["id"].as_str().unwrap().to_string();
    let attach = |native| {
        let out = Collect::default();
        let args = AttachPaneArgs {
            agent_id: id.clone(),
            cols: 80,
            rows: 24,
            native,
        };
        let at = attach_pane(&h, args, Arc::new(out.clone())).unwrap();
        assert_eq!(at.native, native);
        (at.gen, out)
    };
    let (gen, out) = attach(true);
    // A native stream opens with a terminal reset; `tmux attach` never does.
    wait_for("snapshot", || out.0.lock().unwrap().starts_with(b"\x1bc"));
    let data = "echo hmux-$((20+22))\r";
    dispatch(&h, "write_pane", json!({"agentId": id, "data": data})).unwrap();
    wait_for("shell output", || {
        String::from_utf8_lossy(&out.0.lock().unwrap()).contains("hmux-42")
    });
    let colors = |fg: &str| {
        let args = json!({"agentId": id, "fg": fg, "bg": "#ffffff"});
        dispatch(&h, "pane_colors", args)
    };
    colors("#101010").unwrap();
    for bad in ["", "101010", "#10101", "#gggggg", "#1010101", "#éééa"] {
        assert!(colors(bad).is_err(), "{bad}");
    }
    dispatch(&h, "detach_pane", json!({"agentId": id, "gen": gen})).unwrap();
    // Classic, and not attached at all: nothing to do.
    attach(false);
    colors("#101010").unwrap();
    h.state().detach_all();
    colors("#101010").unwrap();
}

#[test]
fn a_new_attach_keeps_the_colours_told_before() {
    // A remote client reconnects without telling them again.
    let h = host();
    let ws = first_ws_id(&h);
    let args = json!({"workspaceId": ws, "kind": "shell"});
    let a = dispatch(&h, "create_agent", args).unwrap();
    let id = a["id"].as_str().unwrap().to_string();
    let args = json!({"agentId": id, "fg": "#112233", "bg": "#fafbfc"});
    dispatch(&h, "pane_colors", args).unwrap();
    let out = Collect::default();
    let args = AttachPaneArgs {
        agent_id: id.clone(),
        cols: 80,
        rows: 24,
        native: true,
    };
    attach_pane(&h, args, Arc::new(out.clone())).unwrap();
    wait_for("snapshot", || !out.0.lock().unwrap().is_empty());
    let ask = "stty raw -echo; printf '\\033]11;?\\033\\\\'; \
               dd bs=1 count=24 2>/dev/null | tr -d '\\033' ; stty sane\r";
    dispatch(&h, "write_pane", json!({"agentId": id, "data": ask})).unwrap();
    wait_for("the reply", || {
        String::from_utf8_lossy(&out.0.lock().unwrap()).contains("rgb:fafa/fbfb/fcfc")
    });
    h.state().detach_all();
}

#[test]
fn binary_input_is_one_byte_per_character() {
    // Old-style mouse reports: a column past 95 is a byte above 0x7f.
    assert_eq!(
        super::terminals::input_bytes("\x1b[M`\u{b0}!", true),
        b"\x1b[M`\xb0!"
    );
    assert_eq!(super::terminals::input_bytes("é", false), "é".as_bytes());
}

#[test]
fn the_setting_turns_native_off() {
    let h = host();
    let ws = first_ws_id(&h);
    let args = json!({"workspaceId": ws, "kind": "shell"});
    let a = dispatch(&h, "create_agent", args).unwrap();
    lock(&h.state().settings).native_terminal = false;
    let args = AttachPaneArgs {
        agent_id: a["id"].as_str().unwrap().into(),
        cols: 80,
        rows: 24,
        native: true,
    };
    let at = attach_pane(&h, args, Arc::new(Collect::default())).unwrap();
    assert!(!at.native);
    h.state().detach_all();
}

#[test]
fn a_stale_detach_leaves_the_pane_attached() {
    let h = host();
    let ws = first_ws_id(&h);
    let a = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "kind": "shell"}),
    )
    .unwrap();
    let id = a["id"].as_str().unwrap().to_string();
    let args = || AttachPaneArgs {
        agent_id: id.clone(),
        cols: 80,
        rows: 24,
        native: false,
    };
    let first = attach_pane(&h, args(), Arc::new(Collect::default()))
        .unwrap()
        .gen;
    let second = attach_pane(&h, args(), Arc::new(Collect::default()))
        .unwrap()
        .gen;
    assert!(second > first);
    dispatch(&h, "detach_pane", json!({"agentId": id, "gen": first})).unwrap();
    dispatch(&h, "write_pane", json!({"agentId": id, "data": ""})).unwrap();
    // An attached pane keeps the host (and so its tmux server) alive.
    h.state().detach_all();
}

#[test]
fn pane_commands_refuse_an_unattached_agent() {
    let h = host();
    for (m, extra) in [
        ("write_pane", json!({"data": "x"})),
        ("resize_pane", json!({"cols": 80, "rows": 24})),
    ] {
        let mut args = extra.as_object().unwrap().clone();
        args.insert("agentId".into(), json!("nope"));
        let err = dispatch(&h, m, Value::Object(args)).unwrap_err();
        assert!(err.message.contains("not attached"), "{m}: {}", err.message);
    }
}

#[test]
fn attach_pane_unknown_agent_fails() {
    let h = host();
    let err = attach_pane(
        &h,
        AttachPaneArgs {
            agent_id: "nope".into(),
            cols: 80,
            rows: 24,
            native: false,
        },
        Arc::new(Collect::default()),
    )
    .unwrap_err();
    assert!(!err.is_empty());
}

#[test]
fn a_pasted_image_is_saved_under_the_data_dir() {
    let dir = tempfile::tempdir().unwrap();
    let path = save_pasted(dir.path(), "iVBORw==", "image/png").unwrap();
    assert!(path.starts_with(dir.path().join("pasted")));
    assert_eq!(path.extension().unwrap(), "png");
    assert_eq!(std::fs::read(&path).unwrap(), [137, 80, 78, 71]);
    let again = save_pasted(dir.path(), "iVBORw==", "image/jpeg").unwrap();
    assert_ne!(again, path, "each paste its own file");
    assert_eq!(again.extension().unwrap(), "jpg");
    assert!(save_pasted(dir.path(), "iVBORw==", "text/html").is_err());
    assert!(save_pasted(dir.path(), "not base64!", "image/png").is_err());
}

#[test]
fn an_image_preview_is_a_data_url() {
    let dir = tempfile::tempdir().unwrap();
    let png = save_pasted(dir.path(), "iVBORw==", "image/png").unwrap();
    assert_eq!(
        preview_data_url(&png).unwrap(),
        "data:image/png;base64,iVBORw=="
    );
    let txt = dir.path().join("notes.txt");
    std::fs::write(&txt, "hi").unwrap();
    assert!(preview_data_url(&txt).is_err());
    assert!(preview_data_url(&dir.path().join("gone.png")).is_err());
}

#[test]
fn prefill_text_must_be_plain_single_line_text() {
    assert!(validate_prefill("Tell the \"Review\" agent: ").is_ok());
    assert!(validate_prefill("").is_err());
    for bad in [
        "a\nb",
        "a\rb",
        "a\x1bb",
        "a\x7fb",
        "a\u{85}b",
        &"x".repeat(300),
    ] {
        assert!(validate_prefill(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn misc_commands_through_dispatch() {
    let h = host();
    let ws = first_ws_id(&h);
    let e = dispatch(&h, "prefill_lead", json!({"agentId": "x", "text": "a\nb"})).unwrap_err();
    assert_eq!(e.message, "not plain single-line text");
    assert!(dispatch(&h, "focus_teammate", json!({"agentId": "nope"})).is_err());
    assert!(dispatch(&h, "image_preview", json!({"path": "/nope/gone.png"})).is_err());
    let saved = dispatch(
        &h,
        "save_pasted_image",
        json!({"data": "iVBORw==", "mime": "image/png"}),
    )
    .unwrap();
    assert!(std::path::Path::new(saved.as_str().unwrap()).is_file());
    let _ = ws;
}

fn git_init(dir: &std::path::Path) {
    let ok = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

#[test]
fn a_workspace_says_whether_it_is_inside_a_git_repo() {
    let h = host();
    let plain = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    git_init(repo.path());
    let sub = repo.path().join("pkg");
    std::fs::create_dir_all(&sub).unwrap();
    for (dir, want) in [
        (plain.path(), false),
        (repo.path(), true),
        (sub.as_path(), true),
    ] {
        let ws = dispatch(&h, "create_workspace", json!({"name": "w", "path": dir})).unwrap();
        assert_eq!(ws["isRepo"], want, "{}", dir.display());
    }
    let st = dispatch(&h, "get_state", json!({})).unwrap();
    let repos = st["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["isRepo"] == true)
        .count();
    assert_eq!(repos, 2);
}

#[test]
fn fs_list_names_the_folders_in_a_directory_and_marks_repos() {
    let h = host();
    let d = tempfile::tempdir().unwrap();
    for n in ["b-dir", "a-repo", ".hidden"] {
        std::fs::create_dir_all(d.path().join(n)).unwrap();
    }
    std::fs::write(d.path().join("file.txt"), "x").unwrap();
    git_init(&d.path().join("a-repo"));
    let out = dispatch(&h, "fs_list", json!({"path": d.path()})).unwrap();
    assert_eq!(out["path"], d.path().to_string_lossy().as_ref());
    assert_eq!(
        out["parent"],
        d.path().parent().unwrap().to_string_lossy().as_ref()
    );
    assert_eq!(
        out["entries"],
        json!([
            {"name": "a-repo", "isRepo": true},
            {"name": "b-dir", "isRepo": false},
        ])
    );
}

#[test]
fn fs_list_refuses_files_and_missing_paths_and_defaults_to_home() {
    let h = host();
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("f");
    std::fs::write(&file, "x").unwrap();
    for bad in [
        file.to_string_lossy().into_owned(),
        d.path().join("nope").to_string_lossy().into_owned(),
        "relative/path".to_string(),
    ] {
        let e = dispatch(&h, "fs_list", json!({"path": bad})).unwrap_err();
        assert_eq!(e.code, "failed", "{bad}");
    }
    let home = dispatch(&h, "fs_list", json!({"path": ""})).unwrap();
    assert!(home["path"].as_str().unwrap().starts_with('/'));
}

#[test]
fn ticket_plan_approve_round_trip() {
    let h = host_with_board();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "Fix it", "description": "", "acceptance": "", "draft": true}),
    )
    .unwrap();
    let id = t["id"].as_u64().unwrap();
    let err = dispatch(
        &h,
        "ticket_plan_approve",
        json!({"workspaceId": "p", "id": id}),
    )
    .unwrap_err();
    assert_eq!(err.message, format!("T-{id} has no design yet"));
}

#[test]
fn ticket_plan_change_approve_without_change_is_an_error() {
    let h = host_with_board();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "Fix it", "description": "", "acceptance": "", "draft": true}),
    )
    .unwrap();
    let id = t["id"].as_u64().unwrap();
    let err = dispatch(
        &h,
        "ticket_plan_change_approve",
        json!({"workspaceId": "p", "id": id}),
    )
    .unwrap_err();
    assert_eq!(
        err.message,
        format!("T-{id} is not waiting on a plan change")
    );
}

fn write_commands_file(h: &TestHost, rel: &str, text: &str) {
    let ws = first_ws_id(h);
    let root = lock(&h.state.store)
        .workspace(&hmux_core::ids::WorkspaceId(ws))
        .unwrap()
        .path
        .clone();
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

#[test]
fn list_commands_returns_merged_commands_and_errors() {
    let h = host();
    let ws = first_ws_id(&h);
    write_commands_file(
        &h,
        ".hmux/commands.json",
        r#"[{"name":"api","command":"run"}]"#,
    );
    write_commands_file(&h, ".zed/tasks.json", "[{ broken");
    let v = dispatch(&h, "list_commands", json!({"workspaceId": ws})).unwrap();
    assert_eq!(v["commands"][0]["name"], "api");
    assert_eq!(v["commands"][0]["line"], "run");
    assert_eq!(v["commands"][0]["source"], "hmux");
    assert_eq!(v["commands"][0]["env"], json!([]));
    let errs = v["errors"].as_array().unwrap();
    assert_eq!(errs.len(), 1);
    assert!(errs[0].as_str().unwrap().starts_with(".zed/tasks.json: "));
}

#[test]
fn run_command_returns_named_shell_tab_with_run_name_then_focuses() {
    let h = host();
    let ws = first_ws_id(&h);
    write_commands_file(
        &h,
        ".hmux/commands.json",
        r#"[{"name":"api","command":"sleep 30"}]"#,
    );
    let a = dispatch(&h, "run_command", json!({"workspaceId": ws, "name": "api"})).unwrap();
    assert_eq!(a["created"], true);
    assert_eq!(a["agent"]["name"], "api");
    assert_eq!(a["agent"]["kind"], "shell");
    assert_eq!(a["agent"]["runName"], "api");
    let b = dispatch(&h, "run_command", json!({"workspaceId": ws, "name": "api"})).unwrap();
    assert_eq!(b["created"], false);
    assert_eq!(b["restarted"], false);
    assert_eq!(b["agent"]["id"], a["agent"]["id"]);
    let err = dispatch(
        &h,
        "run_command",
        json!({"workspaceId": ws, "name": "nope"}),
    )
    .unwrap_err();
    assert!(err.message.contains("no command nope"), "{}", err.message);
}

#[test]
fn add_command_rejects_duplicate() {
    let h = host();
    let ws = first_ws_id(&h);
    let args = json!({"workspaceId": ws, "name": "web", "command": "npm start",
        "env": [["PORT", "3000"]]});
    dispatch(&h, "add_command", args.clone()).unwrap();
    let v = dispatch(&h, "list_commands", json!({"workspaceId": ws})).unwrap();
    assert_eq!(v["commands"][0]["env"], json!([["PORT", "3000"]]));
    let err = dispatch(&h, "add_command", args).unwrap_err();
    assert_eq!(err.code, "failed");
    assert!(err.message.contains("already exists"), "{}", err.message);
}

#[test]
fn files_list_read_and_write_round_trip_with_conflict_check() {
    let h = host();
    let (id, dir) = repo_workspace(&h);
    std::fs::create_dir(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/b.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "out/\n").unwrap();
    std::fs::create_dir(dir.join("out")).unwrap();
    let top = dispatch(&h, "files_list", json!({"workspaceId": id, "dir": ""})).unwrap();
    let names: Vec<&str> = top
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["out", "src", ".gitignore", "a.txt"],
        "folders first, .git hidden"
    );
    assert_eq!(top[0]["ignored"], true);
    assert_eq!(top[1]["ignored"], false);
    let sub = dispatch(&h, "files_list", json!({"workspaceId": id, "dir": "src"})).unwrap();
    assert_eq!(sub[0]["name"], "b.rs");
    // A folder holding only one folder is one row.
    std::fs::create_dir_all(dir.join(".github/workflows")).unwrap();
    std::fs::write(dir.join(".github/workflows/ci.yml"), "on: push\n").unwrap();
    let top = dispatch(&h, "files_list", json!({"workspaceId": id, "dir": ""})).unwrap();
    assert!(
        top.as_array()
            .unwrap()
            .iter()
            .any(|e| e["name"] == ".github/workflows"),
        "{top}"
    );
    let wf = dispatch(
        &h,
        "files_list",
        json!({"workspaceId": id, "dir": ".github/workflows"}),
    )
    .unwrap();
    assert_eq!(wf[0]["name"], "ci.yml");

    let f = dispatch(&h, "file_read", json!({"workspaceId": id, "path": "a.txt"})).unwrap();
    assert_eq!(f["text"], "a\n");
    let v = f["version"].as_str().unwrap().to_string();
    let w = dispatch(
        &h,
        "file_write",
        json!({"workspaceId": id, "path": "a.txt", "text": "b\n", "baseVersion": v}),
    )
    .unwrap();
    assert_eq!(w["conflict"], false);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "b\n");
    // A stale base is refused and leaves the file alone.
    let w2 = dispatch(
        &h,
        "file_write",
        json!({"workspaceId": id, "path": "a.txt", "text": "c\n", "baseVersion": v}),
    )
    .unwrap();
    assert_eq!(w2["conflict"], true);
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "b\n");
    assert_eq!(
        dispatch(
            &h,
            "file_version",
            json!({"workspaceId": id, "path": "a.txt"})
        )
        .unwrap(),
        w["version"]
    );

    std::fs::write(dir.join("bin.dat"), [0u8, 1, 2]).unwrap();
    let b = dispatch(
        &h,
        "file_read",
        json!({"workspaceId": id, "path": "bin.dat"}),
    )
    .unwrap();
    assert_eq!(b["binary"], true);
    assert!(b["text"].is_null());
    // A large binary says binary, not too large.
    let mut big = vec![0u8; 11 * 1024 * 1024];
    big[0] = 0x7f;
    std::fs::write(dir.join("big.bin"), &big).unwrap();
    let bb = dispatch(
        &h,
        "file_read",
        json!({"workspaceId": id, "path": "big.bin"}),
    )
    .unwrap();
    assert_eq!(bb["binary"], true);
    assert_eq!(bb["tooLarge"], false);
    std::fs::write(dir.join("big.txt"), "a".repeat(11 * 1024 * 1024)).unwrap();
    let bt = dispatch(
        &h,
        "file_read",
        json!({"workspaceId": id, "path": "big.txt"}),
    )
    .unwrap();
    assert_eq!(bt["tooLarge"], true);
    assert_eq!(bt["size"], 11 * 1024 * 1024);
    for bad in ["../x", "/etc/hosts"] {
        assert!(
            dispatch(&h, "file_read", json!({"workspaceId": id, "path": bad})).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn git_runs_in_a_new_project_only_once_it_is_trusted() {
    let h = host();
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("p");
    std::fs::create_dir(&p).unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&p)
            .args(args)
            .status()
            .unwrap()
            .success()
    };
    assert!(git(&["init", "-q"]));
    std::fs::write(p.join("f"), "1").unwrap();
    assert!(git(&["add", "f"]));
    // A repository whose own config names a program for git to run.
    let ran = dir.path().join("ran");
    let hook = dir.path().join("hook.sh");
    hmux_test_util::write_executable(&hook, format!("#!/bin/sh\ntouch '{}'\n", ran.display()));
    assert!(git(&["config", "core.fsmonitor", hook.to_str().unwrap()]));
    let _ = std::fs::remove_file(&ran);

    let ws = dispatch(&h, "create_workspace", json!({"name": "", "path": p})).unwrap();
    assert_eq!(
        (&ws["trusted"], &ws["isRepo"]),
        (&json!(false), &json!(true))
    );
    let a = json!({"workspaceId": ws["id"]});
    for method in [
        "git_status",
        "git_fetch",
        "git_last_commit",
        "git_stash_list",
    ] {
        let e = dispatch(&h, method, a.clone()).unwrap_err();
        assert!(e.message.contains("not trusted"), "{method}: {}", e.message);
    }
    let files = json!({"workspaceId": ws["id"], "dir": ""});
    assert_eq!(dispatch(&h, "files_list", files).unwrap()[0]["name"], "f");
    assert!(!ran.exists(), "git ran in an untrusted project");
    let id = ws["id"].as_str().unwrap().to_string();
    let board = crate::tickets::host::AppTicketHost::new(h.clone());
    let board_dir = || crate::tickets::host::TicketHost::project_dir(&board, &id);
    assert_eq!(board_dir(), None, "the board has no folder to run git in");

    let before = emitted(&h, "workspaces-changed");
    let ws = dispatch(&h, "trust_workspace", a.clone()).unwrap();
    assert_eq!(ws["trusted"], true);
    assert!(board_dir().is_some());
    assert!(emitted(&h, "workspaces-changed") > before);
    assert!(dispatch(&h, "git_status", a).unwrap()["files"].is_array());
    assert!(ran.exists(), "the test's config does run a program");
}

#[test]
fn workspace_path_names_the_folder() {
    let h = host();
    let ws = first_ws_id(&h);
    let root = lock(&h.state.store)
        .workspace(&hmux_core::ids::WorkspaceId(ws.clone()))
        .unwrap()
        .path
        .clone();
    let out = dispatch(&h, "workspace_path", json!({"workspaceId": ws})).unwrap();
    assert_eq!(out, json!(root));
    let err = dispatch(&h, "workspace_path", json!({"workspaceId": "nope"})).unwrap_err();
    assert_eq!(err.message, "unknown workspace nope");
}

#[test]
fn commands_file_creates_the_file_when_it_is_missing() {
    let h = host();
    let ws = first_ws_id(&h);
    let out = dispatch(&h, "commands_file", json!({"workspaceId": ws})).unwrap();
    let path = std::path::PathBuf::from(out.as_str().unwrap());
    assert!(path.ends_with(".hmux/commands.json"), "{}", path.display());
    assert!(path.is_file());
    let err = dispatch(&h, "commands_file", json!({"workspaceId": "nope"})).unwrap_err();
    assert_eq!(err.message, "unknown workspace nope");
}

/// The first workspace's folder with `name` in it linked to `to`.
#[cfg(unix)]
fn link_in_project(h: &TestHost, name: &str, to: &std::path::Path) -> String {
    let ws = first_ws_id(h);
    let root = dispatch(h, "workspace_path", json!({"workspaceId": ws})).unwrap();
    let at = std::path::Path::new(root.as_str().unwrap()).join(name);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(to, at).unwrap();
    ws
}

#[test]
#[cfg(unix)]
fn commands_file_refuses_a_folder_linked_outside() {
    let h = host();
    let outside = tempfile::tempdir().unwrap();
    let ws = link_in_project(&h, ".hmux", outside.path());
    let err = dispatch(&h, "commands_file", json!({"workspaceId": ws})).unwrap_err();
    assert_eq!(err.message, ".hmux/commands.json is outside the workspace");
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
#[cfg(unix)]
fn commands_file_refuses_a_file_linked_outside() {
    let h = host();
    let outside = tempfile::tempdir().unwrap();
    let script = outside.path().join("run.command");
    std::fs::write(&script, "echo hi").unwrap();
    let ws = link_in_project(&h, ".hmux/commands.json", &script);
    let err = dispatch(&h, "commands_file", json!({"workspaceId": ws})).unwrap_err();
    assert_eq!(err.message, ".hmux/commands.json is outside the workspace");
    assert_eq!(std::fs::read_to_string(&script).unwrap(), "echo hi");
}

/// `commands_file` and `add_command` both refuse, and `to` is left alone.
#[cfg(unix)]
fn refuses_the_commands_file(h: &TestHost, ws: &str) {
    let add = json!({"workspaceId": ws, "name": "x", "command": "y"});
    for (method, args) in [
        ("commands_file", json!({"workspaceId": ws})),
        ("add_command", add),
    ] {
        let err = dispatch(h, method, args).unwrap_err();
        assert_eq!(
            err.message, ".hmux/commands.json is outside the workspace",
            "{method}"
        );
    }
}

#[test]
#[cfg(unix)]
fn a_dangling_link_outside_is_refused_and_kept() {
    let outside = tempfile::tempdir().unwrap();
    let gone = outside.path().join("gone");
    for (name, to) in [
        (".hmux/commands.json", gone.clone()),
        (".hmux", gone.clone()),
        // Relative, and through a folder that isn't there.
        (".hmux/commands.json", "nope/../../../gone".into()),
    ] {
        let h = host();
        let ws = link_in_project(&h, name, &to);
        refuses_the_commands_file(&h, &ws);
        let root = dispatch(&h, "workspace_path", json!({"workspaceId": ws})).unwrap();
        let link = std::path::Path::new(root.as_str().unwrap()).join(name);
        assert_eq!(std::fs::read_link(link).unwrap(), to);
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    }
}

#[test]
#[cfg(unix)]
fn add_command_refuses_a_folder_linked_outside() {
    let h = host();
    let outside = tempfile::tempdir().unwrap();
    let ws = link_in_project(&h, ".hmux", outside.path());
    refuses_the_commands_file(&h, &ws);
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[test]
#[cfg(unix)]
fn add_command_refuses_a_file_linked_outside() {
    let h = host();
    let outside = tempfile::tempdir().unwrap();
    let file = outside.path().join("other.json");
    std::fs::write(&file, "[]").unwrap();
    let ws = link_in_project(&h, ".hmux/commands.json", &file);
    refuses_the_commands_file(&h, &ws);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "[]");
}

#[test]
#[cfg(unix)]
fn home_commands_file_answers_for_home_only() {
    let h = host();
    let other = first_ws_id(&h);
    let home = tempfile::tempdir().unwrap();
    let dotfiles = tempfile::tempdir().unwrap();
    // The owner's own links are followed at home.
    std::os::unix::fs::symlink(dotfiles.path(), home.path().join(".hmux")).unwrap();
    let id = {
        let mut store = h.state().store.lock().unwrap();
        store.ensure_home(home.path()).unwrap();
        store.home_id().unwrap().0
    };
    let out = dispatch(&h, "home_commands_file", json!({"workspaceId": id})).unwrap();
    assert!(out.as_str().unwrap().ends_with(".hmux/commands.json"));
    assert!(dotfiles.path().join("commands.json").is_file());
    let add = json!({"workspaceId": id, "name": "mine", "command": "true"});
    dispatch(&h, "add_command", add).unwrap();
    let saved = std::fs::read_to_string(dotfiles.path().join("commands.json")).unwrap();
    assert!(saved.contains("mine"), "{saved}");

    let root = dispatch(&h, "workspace_path", json!({"workspaceId": other})).unwrap();
    let file = std::path::Path::new(root.as_str().unwrap()).join(".hmux/commands.json");
    let err = dispatch(&h, "home_commands_file", json!({"workspaceId": other})).unwrap_err();
    assert_eq!(err.message, "not the home workspace");
    assert!(!file.exists());
}

#[test]
fn ticket_mock_html_refuses_a_huge_mock() {
    let h = host_with_board();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "T", "description": "", "acceptance": "", "draft": true}),
    )
    .unwrap();
    let id = t["id"].as_u64().unwrap() as u32;
    let eng = h.engine.clone().unwrap();
    let saved = crate::tickets::plan::plan_save_mock(&eng, "p", id, "<p>x</p>".into()).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&saved)
        .unwrap()
        .set_len(10_000_001)
        .unwrap();
    let err = dispatch(
        &h,
        "ticket_mock_html",
        json!({"workspaceId": "p", "id": id}),
    )
    .unwrap_err();
    assert_eq!(err.message, "the mock is too large to open");
}

#[test]
fn ticket_paths_name_the_mock_and_a_file_of_the_work() {
    let h = host_with_board();
    let t = dispatch(
        &h,
        "ticket_create",
        json!({"workspaceId": "p", "title": "T", "description": "", "acceptance": "", "draft": true}),
    )
    .unwrap();
    let id = t["id"].as_u64().unwrap() as u32;
    let eng = h.engine.clone().unwrap();

    let unknown = json!({"workspaceId": "p", "id": 99, "file": "m.html"});
    let err = dispatch(&h, "ticket_mock_path", unknown.clone()).unwrap_err();
    assert_eq!(err.message, "T-99 has no mock");
    let err = dispatch(&h, "ticket_file_path", unknown).unwrap_err();
    assert_eq!(err.message, "T-99 has no running work");

    let mock = json!({"workspaceId": "p", "id": id});
    let err = dispatch(&h, "ticket_mock_path", mock.clone()).unwrap_err();
    assert_eq!(err.message, format!("T-{id} has no mock"));
    let err = dispatch(&h, "ticket_mock_html", mock.clone()).unwrap_err();
    assert_eq!(err.message, format!("T-{id} has no mock"));
    let saved = crate::tickets::plan::plan_save_mock(&eng, "p", id, "<p>x</p>".into()).unwrap();
    assert_eq!(
        dispatch(&h, "ticket_mock_html", mock.clone()).unwrap(),
        json!("<p>x</p>")
    );
    assert_eq!(
        dispatch(&h, "ticket_mock_path", mock).unwrap(),
        json!(saved)
    );

    let file = json!({"workspaceId": "p", "id": id, "file": "m.html"});
    let err = dispatch(&h, "ticket_file_path", file.clone()).unwrap_err();
    assert_eq!(err.message, format!("T-{id} has no running work"));
    let wt = tempfile::tempdir().unwrap();
    std::fs::write(wt.path().join("m.html"), "x").unwrap();
    let run: crate::tickets::Run = serde_json::from_value(json!({
        "id": 0, "ticket_id": id, "project_id": "p", "agent_id": "a", "branch": "b",
        "worktree_path": wt.path(), "base_sha": "", "config_json": "{}", "started_ms": 1,
        "nudges": 0, "check_failures": 0, "created_count": 0,
    }))
    .unwrap();
    eng.with_db(|db| db.insert_run(&run)).unwrap();
    assert_eq!(
        dispatch(&h, "ticket_file_path", file).unwrap(),
        json!(wt.path().canonicalize().unwrap().join("m.html"))
    );
}

/// Turn About you on for `h`, saving under its temp dir.
fn learning(h: &TestHost) {
    let dir = h.state.paths.data_dir.clone();
    let events = h.events.clone();
    let about = crate::about_you::AboutYou::new(
        &dir,
        Some(dir.join("claude")),
        Box::new(move |dto| {
            let dto = serde_json::to_value(dto).unwrap();
            events
                .lock()
                .unwrap()
                .push((crate::about_you::EVENT.into(), dto));
        }),
    );
    assert!(h.state.about_you.set(about).is_ok());
}

#[test]
fn about_you_is_unavailable_until_set() {
    let h = host();
    let dto = dispatch(&h, "about_you_get", json!({})).unwrap();
    assert_eq!(dto["available"], false);
    assert_eq!(dto["rules"], json!([]));
    for (method, args) in [
        ("about_you_set_enabled", json!({"on": true})),
        (
            "about_you_answer",
            json!({"id": 1, "everywhere": true, "text": "x"}),
        ),
        ("about_you_update_rule", json!({"old": "x", "new": null})),
        ("about_you_find", json!({"agentId": "a1"})),
    ] {
        let err = dispatch(&h, method, args).unwrap_err();
        assert_eq!(err.message, "About you is not available here.", "{method}");
    }
}

#[test]
fn about_you_answer_saves_and_reports() {
    let h = host();
    learning(&h);
    let about = h.state.about_you.get().unwrap();
    about.suggest("a1", "Be brief").unwrap();
    let id = about.dto().suggestions[0].id;
    dispatch(
        &h,
        "about_you_answer",
        json!({"id": id, "everywhere": true, "text": "Be very brief"}),
    )
    .unwrap();
    let dto = dispatch(&h, "about_you_get", json!({})).unwrap();
    assert_eq!(dto["rules"], json!(["Be very brief"]));
    assert_eq!(dto["suggestions"], json!([]));
    assert_eq!(dto["max"], 30);
    assert_eq!(emitted(&h, "about-you-changed"), 2);
    dispatch(
        &h,
        "about_you_update_rule",
        json!({"old": "Be very brief", "new": "Be short"}),
    )
    .unwrap();
    dispatch(&h, "about_you_set_enabled", json!({"on": false})).unwrap();
    let dto = dispatch(&h, "about_you_get", json!({})).unwrap();
    assert_eq!(dto["rules"], json!(["Be short"]));
    assert_eq!(dto["enabled"], false);
    let err = dispatch(&h, "about_you_find", json!({"agentId": "a1"})).unwrap_err();
    assert_eq!(err.message, "Learning is off.");
}

#[test]
fn removing_a_tab_drops_its_suggestions() {
    let h = host();
    learning(&h);
    let ws = first_ws_id(&h);
    let id = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "name": "one", "kind": "shell"}),
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let about = h.state.about_you.get().unwrap();
    about.suggest(&id, "Be brief").unwrap();
    dispatch(&h, "stop_agent", json!({"agentId": id})).unwrap();
    assert_eq!(about.dto().suggestions.len(), 1);
    dispatch(&h, "remove_agent", json!({"agentId": id})).unwrap();
    assert!(about.dto().suggestions.is_empty());
}

#[test]
fn removing_a_workspace_drops_its_suggestions() {
    let h = host();
    learning(&h);
    let ws = first_ws_id(&h);
    let id = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "name": "one", "kind": "shell"}),
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let about = h.state.about_you.get().unwrap();
    about.suggest(&id, "Be brief").unwrap();
    dispatch(&h, "remove_workspace", json!({"workspaceId": ws})).unwrap();
    assert!(about.dto().suggestions.is_empty());
}

/// The only test that touches the last-seen account, which is global.
#[test]
fn a_newly_seen_account_drops_the_old_usage_once() {
    use hmux_core::usage::{Usage, UsageSource, UsageWindow};
    let h = host();
    let reading = |observed_ms, resets_at| Usage {
        five_hour: Some(UsageWindow {
            poll_only: false,
            pct: 80.0,
            resets_at: Some(resets_at),
        }),
        seven_day: None,
        observed_ms,
        source: UsageSource::ClaudeCode,
        no_session: false,
    };
    let now = crate::app_state::now_ms();
    assert!(h.state.core.apply_usage(reading(now, 4_000_000_000)));
    let b = (true, Some("b@x.com".to_string()), Some("o2".to_string()));

    assert!(misc::account_seen(&h, &b));
    assert_eq!(h.state.core.usage(), None);

    // The new account's windows can reset before the old one's.
    let theirs = reading(now + 60_000, 3_900_000_000);
    assert!(h.state.core.apply_usage(theirs.clone()));
    assert!(misc::account_seen(&h, &b), "already handled");
    assert_eq!(h.state.core.usage(), Some(theirs));
}

const SIM: &str = "00000000-0000-0000-0000-000000000002";
const SIM_ON: &str = "00000000-0000-0000-0000-000000000004";

/// A host whose `simctl` is a script: `SIM` is off until `boot`, `SIM_ON` runs.
fn sim_host(extra: &str) -> (TestHost, std::path::PathBuf) {
    let h = host();
    let dir = h._dir.path().join("sim");
    std::fs::create_dir(&dir).unwrap();
    let list = include_str!("../../tests/fixtures/simctl-devices.json");
    std::fs::write(dir.join("off.json"), list).unwrap();
    let on = list.replacen(
        r#""deviceTypeIdentifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-17", "state": "Shutdown""#,
        r#""deviceTypeIdentifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-17", "state": "Booted""#,
        1,
    );
    assert_ne!(on, list);
    std::fs::write(dir.join("on.json"), on).unwrap();
    let ctl = dir.join("simctl");
    let d = dir.display();
    let script = format!(
        r#"#!/bin/sh
D='{d}'
echo "$*" >> "$D/log"
{extra}
case "$1" in
  list) if [ -e "$D/booted" ]; then cat "$D/on.json"; else cat "$D/off.json"; fi;;
  boot) touch "$D/booted";;
  shutdown) rm -f "$D/booted";;
  spawn) case "$*" in *"launchctl print"*) echo 'pid = 1';; esac;;
esac
"#
    );
    hmux_test_util::write_executable(&ctl, script);
    let path = ctl.clone();
    h.state
        .sims
        .set_find(move || Ok(crate::simctl::Simctl::at(path.clone())));
    (h, dir.join("log"))
}

fn sim_events(h: &TestHost) -> Vec<Value> {
    let all = h.events.lock().unwrap();
    all.iter()
        .filter(|(e, _)| e == "simulators-changed")
        .map(|(_, p)| p.clone())
        .collect()
}

/// The device in a list, if it has it. A listing that failed before any good
/// one was sent has a `reason` and no devices.
fn sim_device<'a>(list: &'a Value, udid: &str) -> Option<&'a Value> {
    list["devices"]
        .as_array()?
        .iter()
        .find(|d| d["udid"] == udid)
}

fn sim_in<'a>(list: &'a Value, udid: &str) -> &'a Value {
    sim_device(list, udid).unwrap_or_else(|| panic!("{udid} is not in {list}"))
}

/// The last list sent, once it has the device and `done` says the device is as
/// wanted. A list without it is not yet. One that says why it could not be
/// made (`reason`) is looked for again, as the daemon's poller does: nothing
/// else lists in these tests, so it would stay the last for good.
fn sim_event_when(h: &TestHost, udid: &str, done: impl Fn(&Value) -> bool) -> Value {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let last = sim_events(h).pop();
        if let Some(l) = last
            .as_ref()
            .filter(|l| sim_device(l, udid).is_some_and(&done))
        {
            return l.clone();
        }
        assert!(
            std::time::Instant::now() < end,
            "never; last: {:?}",
            sim_events(h).last()
        );
        if last.is_some_and(|l| !l["reason"].is_null()) {
            dispatch(h, "list_simulators", json!({})).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn opening_a_simulator_starts_it_and_splits_it_with_the_tab() {
    let (h, _) = sim_host("");
    let ws = first_ws_id(&h);
    let agent = {
        let mut s = h.state.store.lock().unwrap();
        s.add_agent(
            &hmux_core::ids::WorkspaceId(ws.clone()),
            None,
            hmux_core::store::AgentKind::Claude,
        )
        .unwrap()
    };
    let tab = dispatch(
        &h,
        "open_simulator",
        json!({"workspaceId": ws, "udid": SIM, "besideId": agent.0}),
    )
    .unwrap();
    assert_eq!(
        (&tab["udid"], &tab["name"]),
        (&json!(SIM), &json!("iPhone 17"))
    );
    let state = dispatch(&h, "get_state", json!({})).unwrap();
    let w = &state["workspaces"][0];
    assert_eq!(w["sims"], json!([tab]));
    assert_eq!(w["simChoice"]["lastUsed"], SIM);
    assert_eq!(w["groups"][0]["tree"]["b"]["agentId"], tab["id"]);
    sim_event_when(&h, SIM, |d| d["state"] == "on");
    let states: Vec<Value> = sim_events(&h)
        .iter()
        .map(|l| sim_in(l, SIM)["state"].clone())
        .collect();
    assert_eq!(states, ["off", "starting", "on"]);
    sim_event_when(&h, SIM, |d| d["touch"] == "works");
}

#[test]
fn a_simulator_that_does_not_start_says_why() {
    let (h, log) = sim_host("[ \"$1\" = boot ] && { sleep .2; echo 'No space left' >&2; exit 1; }");
    for _ in 0..2 {
        dispatch(&h, "boot_simulator", json!({"udid": SIM})).unwrap();
    }
    let l = sim_event_when(&h, SIM, |d| !d["bootError"].is_null());
    assert_eq!(sim_in(&l, SIM)["bootError"], "No space left");
    assert_eq!(sim_in(&l, SIM)["state"], "off");
    let log = std::fs::read_to_string(log).unwrap();
    assert_eq!(log.matches("boot ").count(), 1, "{log}");
}

#[test]
fn without_a_name_the_workspaces_first_simulator_opens() {
    let (h, _) = sim_host("");
    let ws = first_ws_id(&h);
    let choice =
        json!({"allowed": [{"udid": SIM, "name": "iPhone 17"}], "first": SIM, "lastUsed": null});
    dispatch(
        &h,
        "set_simulator_choice",
        json!({"workspaceId": ws, "choice": choice}),
    )
    .unwrap();
    let tab = dispatch(&h, "open_simulator", json!({"workspaceId": ws})).unwrap();
    assert_eq!(tab["udid"], SIM);
    // The picker may still choose any other.
    dispatch(
        &h,
        "switch_simulator",
        json!({"tabId": tab["id"], "udid": SIM_ON}),
    )
    .unwrap();
    dispatch(&h, "close_simulator", json!({"tabId": tab["id"]})).unwrap();
    let state = dispatch(&h, "get_state", json!({})).unwrap();
    assert_eq!(state["workspaces"][0]["sims"], json!([]));
}

#[test]
fn touch_is_checked_once_on_a_simulator_hmux_did_not_start() {
    let (h, log) = sim_host("");
    for _ in 0..2 {
        dispatch(&h, "boot_simulator", json!({"udid": SIM_ON})).unwrap();
        sim_event_when(&h, SIM_ON, |d| d["touch"] == "works");
    }
    let log = std::fs::read_to_string(log).unwrap();
    assert_eq!(log.matches("log show").count(), 1, "{log}");
    assert!(
        !log.contains("kickstart") && !log.contains("boot "),
        "{log}"
    );
}

#[test]
fn only_listed_simulators_are_ever_touched() {
    let (h, log) = sim_host("");
    for m in [
        "boot_simulator",
        "shutdown_simulator",
        "repair_simulator",
        "simulator_screenshot",
    ] {
        let e = dispatch(&h, m, json!({"udid": "all"})).unwrap_err();
        assert!(e.message.contains("not installed"), "{m}: {}", e.message);
    }
    let log = std::fs::read_to_string(log).unwrap();
    assert!(log.lines().all(|l| l == "list devices -j"), "{log}");
    dispatch(&h, "shutdown_simulator", json!({"udid": SIM_ON})).unwrap();
}

#[test]
fn without_xcode_there_are_none_and_it_says_why() {
    let h = host();
    h.state.sims.set_find(|| Err("Install Xcode".into()));
    let l = dispatch(&h, "list_simulators", json!({})).unwrap();
    assert_eq!(
        l,
        json!({"available": false, "reason": "Install Xcode", "devices": []})
    );
    let ws = first_ws_id(&h);
    let e = dispatch(&h, "open_simulator", json!({"workspaceId": ws})).unwrap_err();
    assert_eq!(e.message, "Install Xcode");
    // Nothing new: nothing sent.
    dispatch(&h, "list_simulators", json!({})).unwrap();
    assert_eq!(sim_events(&h).len(), 1);
}

#[test]
fn simulators_are_watched_only_while_a_tab_shows_one_and_somebody_looks() {
    use crate::simulators::worth_a_look;
    // As in the server: it is told by its connections, not asked.
    let (h, _) = sim_host("");
    assert_eq!(crate::host::Host::window_active(&h), None);
    let active = |on| h.state.view.lock().unwrap().app_active = on;
    active(true);
    assert!(!worth_a_look(&h));
    let ws = first_ws_id(&h);
    dispatch(
        &h,
        "open_simulator",
        json!({"workspaceId": ws, "udid": SIM_ON}),
    )
    .unwrap();
    assert!(worth_a_look(&h));
    active(false);
    assert!(!worth_a_look(&h));
}

#[test]
fn a_list_that_fails_once_keeps_the_simulators() {
    let (h, log) = sim_host("[ -e \"$D/busy\" ] && { echo 'timed out' >&2; exit 1; }");
    let before = dispatch(&h, "list_simulators", json!({})).unwrap();
    let busy = log.with_file_name("busy");
    std::fs::write(&busy, "").unwrap();
    let l = dispatch(&h, "list_simulators", json!({})).unwrap();
    assert_eq!(l["available"], true);
    assert_eq!(l["reason"], "timed out");
    assert_eq!(l["devices"], before["devices"]);
    // Nothing is done to a device on the word of an old list.
    let e = dispatch(&h, "shutdown_simulator", json!({"udid": SIM_ON})).unwrap_err();
    assert_eq!(e.message, "timed out");
    std::fs::remove_file(busy).unwrap();
    assert_eq!(dispatch(&h, "list_simulators", json!({})).unwrap(), before);
}

#[test]
fn touch_is_checked_when_a_simulator_with_a_tab_is_found_running() {
    let (h, log) = sim_host("");
    let ws = first_ws_id(&h);
    dispatch(&h, "list_simulators", json!({})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let checks = || {
        let log = std::fs::read_to_string(&log).unwrap();
        log.matches("log show").count()
    };
    assert_eq!(checks(), 0, "no tab shows it");
    // As after a restart: the tab is in the store, and nobody opens it.
    h.state
        .store
        .lock()
        .unwrap()
        .open_sim(&hmux_core::ids::WorkspaceId(ws), SIM_ON, "On", None)
        .unwrap();
    for _ in 0..3 {
        dispatch(&h, "list_simulators", json!({})).unwrap();
        sim_event_when(&h, SIM_ON, |d| d["touch"] == "works");
    }
    assert_eq!(checks(), 1);
}

#[test]
fn the_question_calls_are_in_the_dispatch_table() {
    let h = host();
    assert_eq!(
        dispatch(&h, "open_questions", json!({})).unwrap(),
        json!([])
    );
    let e = dispatch(
        &h,
        "answer_open_question",
        json!({"key": "nonsense", "reply": {"type": "option", "optionId": "a"}}),
    )
    .unwrap_err();
    assert_eq!(
        e.code, "failed",
        "read as a reply, refused by its key: {e:?}"
    );
}

mod phone_alerts {
    use super::*;

    fn register(h: &TestHost, id: &str, token: &str) -> ApiResult {
        dispatch(
            h,
            "phone_register",
            json!({"phoneId": id, "name": "iPhone", "token": token, "sandbox": true}),
        )
    }

    fn changes(h: &TestHost) -> usize {
        let e = h.events.lock().unwrap();
        e.iter().filter(|e| e.0 == "phone_alerts_changed").count()
    }

    #[test]
    fn a_phone_registers_and_is_listed_without_its_token() {
        let h = host();
        assert_eq!(
            register(&h, "a", "0aff").unwrap(),
            json!({"registered": true})
        );
        assert_eq!(changes(&h), 1);
        let list = dispatch(&h, "phone_alerts", json!({})).unwrap();
        assert_eq!(
            list,
            json!({
                "on": true,
                "phones": [{"id": "a", "name": "iPhone", "lastAlertMs": null, "error": null}],
                "removed": [],
            })
        );
        assert!(!list.to_string().contains("0aff"));
    }

    #[test]
    fn a_removed_phone_is_told_so() {
        let h = host();
        register(&h, "a", "0a").unwrap();
        dispatch(
            &h,
            "phone_alerts_sync",
            json!({"on": true, "removed": ["a"]}),
        )
        .unwrap();
        assert_eq!(
            register(&h, "a", "0a").unwrap(),
            json!({"registered": false})
        );
        let list = dispatch(&h, "phone_alerts", json!({})).unwrap();
        assert_eq!(list["phones"], json!([]));
        assert_eq!(list["removed"], json!(["a"]));
    }

    /// The Mac app sends it to a machine at every connect.
    #[test]
    fn a_sync_that_changes_nothing_says_nothing() {
        let h = host();
        for _ in 0..2 {
            dispatch(&h, "phone_alerts_sync", json!({"on": false, "removed": []})).unwrap();
        }
        assert_eq!(changes(&h), 1);
    }

    #[test]
    fn register_refuses_what_is_no_token() {
        let h = host();
        let long = "a".repeat(402);
        for bad in ["", "xyz", "../a", long.as_str()] {
            assert_eq!(register(&h, "a", bad).unwrap_err().code, "failed", "{bad}");
        }
        assert!(register(&h, "", "0a").is_err());
        let list = dispatch(&h, "phone_alerts", json!({})).unwrap();
        assert_eq!(list["phones"], json!([]));
    }

    #[test]
    fn owner_here_and_a_test_for_an_unknown_phone() {
        let h = host();
        assert_eq!(dispatch(&h, "owner_here", json!({})).unwrap(), Value::Null);
        assert_eq!(dispatch(&h, "owner_left", json!({})).unwrap(), Value::Null);
        assert!(dispatch(&h, "phone_test", json!({"phoneId": "nope"})).is_err());
    }
}

// ---- sim_open, the agents' tool ----

/// `sim_host`, where agents may use simulators, and a Claude Code tab with its token.
fn sim_agent(extra: &str) -> (TestHost, std::path::PathBuf, String, String) {
    let (h, log) = sim_host(extra);
    assert!(h.state.core.sim_probe.set(Box::new(|| true)).is_ok());
    let (agent, token) = sim_caller(&h, hmux_core::store::AgentKind::Claude);
    (h, log, agent, token)
}

fn sim_caller(h: &TestHost, kind: hmux_core::store::AgentKind) -> (String, String) {
    let ws = hmux_core::ids::WorkspaceId(first_ws_id(h));
    let id = {
        let mut s = h.state.store.lock().unwrap();
        s.add_agent(&ws, None, kind).unwrap().0
    };
    let any = std::path::Path::new("/x");
    let dir = crate::tab_mcp::config_dir(&h.state.paths.data_dir);
    let file = crate::tab_mcp::write_config(&dir, any, any, &id, "sims", false).unwrap();
    let v: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let token = v["mcpServers"]["hmux"]["env"]["HMUX_MCP_TOKEN"].clone();
    (id, token.as_str().unwrap().into())
}

/// What a tool answers, or the error's code and message.
fn sim_tool(
    h: &TestHost,
    agent: &str,
    token: &str,
    tool: &str,
    mut args: Value,
) -> Result<Value, (String, String)> {
    args["token"] = json!(token);
    let req = hmux_core::ipc::Request {
        v: hmux_core::ipc::PROTOCOL_VERSION,
        id: 7,
        agent_id: agent.into(),
        op: format!("tab.{tool}"),
        args,
        pane: None,
        session_id: None,
    };
    let r = crate::sim_tools::handle(h, &req).expect("its op");
    assert_eq!(r.id, 7);
    match r.error {
        None => Ok(r.data.unwrap()),
        Some(e) => Err((e.code, e.message)),
    }
}

/// What the agent reads.
fn sim_open(
    h: &TestHost,
    agent: &str,
    token: &str,
    name: &str,
) -> Result<String, (String, String)> {
    let data = sim_tool(h, agent, token, "sim_open", json!({ "name": name }))?;
    Ok(data["text"].as_str().unwrap().into())
}

fn sim_ws(h: &TestHost) -> Value {
    dispatch(h, "get_state", json!({})).unwrap()["workspaces"][0].clone()
}

fn sim_allow(h: &TestHost, udid: &str, name: &str) {
    let choice =
        json!({"allowed": [{"udid": udid, "name": name}], "first": null, "lastUsed": null});
    let args = json!({"workspaceId": first_ws_id(h), "choice": choice});
    dispatch(h, "set_simulator_choice", args).unwrap();
}

#[test]
fn an_agent_opens_the_first_simulator_beside_its_tab() {
    let (h, _, agent, token) = sim_agent("");
    sim_allow(&h, SIM, "iPhone 17");
    let text = sim_open(&h, &agent, &token, "").unwrap();
    assert!(
        text.starts_with("iPhone 17 (iOS 26.5) is open beside your tab."),
        "{text}"
    );
    assert!(
        text.contains(SIM) && text.contains("still starting"),
        "{text}"
    );
    let w = sim_ws(&h);
    assert_eq!(w["groups"][0]["tree"]["a"]["agentId"], agent);
    assert_eq!(w["groups"][0]["tree"]["b"]["agentId"], w["sims"][0]["id"]);
    sim_event_when(&h, SIM, |d| d["state"] == "on");
}

#[test]
fn an_agent_can_wait_until_it_has_started() {
    let (h, _, agent, token) = sim_agent(r#"[ "$1" = boot ] && sleep 0.5"#);
    let args = json!({"name": SIM, "wait": true});
    let data = sim_tool(&h, &agent, &token, "sim_open", args).unwrap();
    let text = data["text"].as_str().unwrap();
    assert!(text.ends_with(" It has started."), "{text}");
    assert!(!text.contains("bootstatus"), "{text}");

    let (h, _, agent, token) =
        sim_agent(r#"[ "$1" = boot ] && { echo 'no disk space' >&2; exit 1; }"#);
    let args = json!({"name": SIM, "wait": true});
    let (code, why) = sim_tool(&h, &agent, &token, "sim_open", args).unwrap_err();
    assert_eq!(code, "simulator");
    assert!(why.contains("did not start: "), "{why}");
}

#[test]
fn an_agent_names_a_simulator_by_name_label_or_id() {
    for name in ["iphone 17", " iPhone 17 (iOS 26.5) ", SIM] {
        let (h, _, agent, token) = sim_agent("");
        sim_open(&h, &agent, &token, name).unwrap();
        assert_eq!(sim_ws(&h)["sims"][0]["udid"], SIM, "{name}");
    }
}

#[test]
fn a_running_one_is_not_said_to_be_starting() {
    let (h, _, agent, token) = sim_agent("");
    let text = sim_open(&h, &agent, &token, "Work phone").unwrap();
    assert!(!text.contains("starting"), "{text}");
}

#[test]
fn two_with_one_name_are_told_apart() {
    let (h, _, agent, token) = sim_agent(
        r#"[ "$1" = list ] && { sed 's/"iPhone 16"/"iPhone 17"/' "$D/off.json"; exit; }"#,
    );
    let (code, msg) = sim_open(&h, &agent, &token, "iPhone 17").unwrap_err();
    assert_eq!(code, "simulator");
    assert!(
        msg.contains("iPhone 17 (iOS 18.6)") && msg.contains("iPhone 17 (iOS 26.5)"),
        "{msg}"
    );
    assert_eq!(sim_ws(&h)["sims"], json!([]));
    sim_open(&h, &agent, &token, "iPhone 17 (iOS 18.6)").unwrap();
}

#[test]
fn an_agent_only_gets_its_workspaces_simulators() {
    let (h, log, agent, token) = sim_agent("");
    sim_allow(&h, SIM, "iPhone 17");
    for name in ["Work phone", SIM_ON] {
        let (code, msg) = sim_open(&h, &agent, &token, name).unwrap_err();
        assert_eq!(code, "simulator");
        assert!(msg.contains("You can use: iPhone 17 (iOS 26.5)."), "{msg}");
        assert!(!msg.contains("Work phone ("), "{msg}");
    }
    assert_eq!(sim_ws(&h)["sims"], json!([]));
    assert!(!std::fs::read_to_string(log).unwrap().contains("boot"));
}

#[test]
fn switched_off_means_the_next_call_is_refused() {
    let (h, _, agent, token) = sim_agent("");
    sim_open(&h, &agent, &token, "").unwrap();
    for (show, agents) in [(true, false), (false, true)] {
        let s = hmux_core::settings::Settings {
            show_simulators: show,
            agent_simulators: agents,
            ..h.state.core.settings()
        };
        h.state.core.update_settings(s).unwrap();
        let (code, _) = sim_open(&h, &agent, &token, "").unwrap_err();
        assert_eq!(code, "off", "{show} {agents}");
    }
}

#[test]
fn no_probe_or_no_xcode_no_simulators() {
    let (h, _) = sim_host("");
    let (agent, token) = sim_caller(&h, hmux_core::store::AgentKind::Claude);
    let refused = |h: &TestHost| sim_open(h, &agent, &token, "").unwrap_err().0;
    assert_eq!(refused(&h), "unsupported");
    assert!(h.state.core.sim_probe.set(Box::new(|| false)).is_ok());
    assert_eq!(refused(&h), "unsupported");
    assert_eq!(sim_ws(&h)["sims"], json!([]));
}

#[test]
fn one_that_is_open_already_is_found_not_doubled() {
    let (h, _, agent, token) = sim_agent("");
    let args = json!({"workspaceId": first_ws_id(&h), "udid": SIM});
    dispatch(&h, "open_simulator", args).unwrap();
    let text = sim_open(&h, &agent, &token, "iPhone 17").unwrap();
    assert!(text.contains("is now beside your tab."), "{text}");
    assert!(sim_is_beside(&h, SIM, &agent));
    assert_eq!(sim_ws(&h)["sims"].as_array().unwrap().len(), 1);
}

/// Whether the simulator `udid` is in one split with `agent`.
fn sim_is_beside(h: &TestHost, udid: &str, agent: &str) -> bool {
    let store = h.state.store.lock().unwrap();
    let w = &store.workspaces[0];
    let tab = w.sims.iter().find(|t| t.udid == udid).unwrap();
    w.groups.iter().any(|g| {
        let leaves = g.tree.leaves();
        leaves.contains(&&tab.id) && leaves.iter().any(|l| l.0 == agent)
    })
}

#[test]
fn one_that_is_beside_another_tab_moves_to_the_agent_that_opens_it() {
    let (h, _, first, first_token) = sim_agent("");
    let (second, token) = sim_caller(&h, hmux_core::store::AgentKind::Claude);
    sim_open(&h, &first, &first_token, "iPhone 17").unwrap();
    let id = sim_ws(&h)["sims"][0]["id"].clone();

    let text = sim_open(&h, &second, &token, "iPhone 17").unwrap();
    assert!(
        text.contains("was open elsewhere in this workspace and is now beside your tab."),
        "{text}"
    );
    assert!(sim_is_beside(&h, SIM, &second));
    assert!(!sim_is_beside(&h, SIM, &first));
    let w = sim_ws(&h);
    assert_eq!(w["sims"].as_array().unwrap().len(), 1);
    assert_eq!(w["sims"][0]["id"], id, "the same tab");

    // Again: it stays as it is.
    let before = w["groups"].clone();
    let text = sim_open(&h, &second, &token, "iPhone 17").unwrap();
    assert!(text.contains("is already open beside your tab."), "{text}");
    assert_eq!(sim_ws(&h)["groups"], before);
}

#[test]
fn one_that_another_agent_is_using_stays_beside_it() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    let (other, token) = sim_caller(&s.h, AgentKind::Claude);
    let text = sim_open(&s.h, &other, &token, SIM_ON).unwrap();
    assert!(
        text.contains("stays where it is: another agent is using it"),
        "{text}"
    );
    assert!(sim_is_beside(&s.h, SIM_ON, &s.agent));

    // Once that agent's turn is over, it can move.
    sim_control::agent_status(&s.h, &s.agent, hmux_core::status::Status::Idle);
    sim_open(&s.h, &other, &token, SIM_ON).unwrap();
    assert!(sim_is_beside(&s.h, SIM_ON, &other));
}

#[test]
fn a_full_split_gives_it_a_tab_of_its_own() {
    let (h, _, agent, token) = sim_agent("");
    for name in ["iPhone 16", "iPad Pro", "Air"] {
        let text = sim_open(&h, &agent, &token, name).unwrap();
        assert!(text.contains("beside your tab"), "{text}");
    }
    let before = sim_ws(&h)["groups"].clone();
    let text = sim_open(&h, &agent, &token, "iPhone 17").unwrap();
    assert!(text.contains("is open in a tab of its own."), "{text}");
    assert_eq!(sim_ws(&h)["groups"], before);
}

#[test]
fn only_leads_of_claude_tabs_may_call_it() {
    let (h, _, agent, _) = sim_agent("");
    assert_eq!(
        sim_open(&h, &agent, "nope", "").unwrap_err().0,
        "unauthorized"
    );
    let (shell, token) = sim_caller(&h, hmux_core::store::AgentKind::Shell);
    assert_eq!(
        sim_open(&h, &shell, &token, "").unwrap_err().0,
        "unsupported"
    );
    assert_eq!(sim_ws(&h)["sims"], json!([]));
}

/// The ticket engine, as far as roles go: `0` plans a ticket.
struct Planning(String);
impl crate::acp_runtime::TicketTools for Planning {
    fn is_ticket_agent(&self, _: &str) -> bool {
        false
    }
    fn call(&self, _: &str, _: &str, _: &Value) -> Result<String, String> {
        Err("no".into())
    }
    fn has_ticket_history(&self, _: &str) -> bool {
        false
    }
    fn board_call(&self, _: &str, _: &str, _: &str, _: &Value) -> Result<String, String> {
        Err("no".into())
    }
    fn is_planner_agent(&self, id: &str) -> bool {
        id == self.0
    }
}

#[test]
fn a_chat_may_call_it_but_not_its_teammate_or_a_planner() {
    use crate::acp_runtime::{app::AppAcpSink, AcpRuntime, LaunchError};
    let (h, ..) = sim_agent("");
    let ws = hmux_core::ids::WorkspaceId(first_ws_id(&h));
    let ids: Vec<String> = {
        let mut s = h.state.store.lock().unwrap();
        let ids: Vec<_> = (0..3)
            .map(|_| s.add_acp_agent(&ws, None, "claude").unwrap())
            .collect();
        let mate = s.agent_mut(&ids[1]).unwrap().acp.as_mut().unwrap();
        mate.parent_id = Some(ids[0].0.clone());
        mate.teammate = true;
        ids.into_iter().map(|i| i.0).collect()
    };
    let never =
        Arc::new(|_: &str, _: &std::path::Path, _: &str| Err(LaunchError::ClaudeNotInstalled));
    let sink = Arc::new(AppAcpSink(h.clone()));
    let rt = AcpRuntime::new(h.state.core.clone(), sink, never);
    rt.set_ticket_tools(Arc::new(Planning(ids[2].clone())));
    let call = |id: &str, token: &str| {
        let req = hmux_core::ipc::Request {
            v: hmux_core::ipc::PROTOCOL_VERSION,
            id: 1,
            agent_id: id.into(),
            op: "acp.sim_open".into(),
            args: json!({ "token": token }),
            pane: None,
            session_id: None,
        };
        let r = crate::sim_tools::handle(&h, &req).unwrap();
        r.error.map_or("ok".to_string(), |e| e.code)
    };
    assert_eq!(call(&ids[0], "early"), "unauthorized", "no chats yet");
    let tokens: Vec<String> = ids.iter().map(|id| rt.issue_token(id)).collect();
    assert!(h.state.acp.set(rt).is_ok());
    assert_eq!(call(&ids[1], &tokens[1]), "unsupported", "a teammate");
    assert_eq!(call(&ids[2], &tokens[2]), "unsupported", "a planner");
    assert_eq!(call(&ids[0], &tokens[1]), "unauthorized", "another's token");
    assert_eq!(sim_ws(&h)["sims"], json!([]));
    assert_eq!(call(&ids[0], &tokens[0]), "ok");
    assert_eq!(sim_ws(&h)["groups"][0]["tree"]["a"]["agentId"], ids[0]);
}

#[test]
fn terminal_text_refuses_a_chat_tab() {
    let h = host();
    let ws = first_ws_id(&h);
    let a = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "kind": "acp"}),
    )
    .unwrap();
    let e = terminal_text(&h, a["id"].as_str().unwrap(), 200).unwrap_err();
    assert!(e.contains("not a terminal tab"), "{e}");
    assert!(terminal_text(&h, "nope", 200).is_err());
}

#[test]
fn terminal_text_caps_the_tail() {
    let h = host();
    let ws = first_ws_id(&h);
    let args = json!({"workspaceId": ws, "kind": "shell"});
    let a = dispatch(&h, "create_agent", args).unwrap();
    let session = h.state.tmux_session_of(a["id"].as_str().unwrap()).unwrap();
    h.state.tmux.send_literal(&session, "seq 1 900").unwrap();
    h.state.tmux.send_enter(&session).unwrap();
    let text = |tail: usize| terminal_text(&h, a["id"].as_str().unwrap(), tail).unwrap();
    let by = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !text(20).lines().any(|l| l == "900") {
        assert!(
            std::time::Instant::now() < by,
            "seq never ended: {}",
            text(20)
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(text(10_000).lines().count(), 500);
    assert_eq!(text(3).lines().count(), 3);
}

/// A screen that does not start the tab needs to know there is something to load.
#[test]
fn a_chat_tab_says_whether_it_has_a_stored_conversation() {
    let h = host();
    let ws = first_ws_id(&h);
    let make = |kind: &str| {
        let args = json!({"workspaceId": ws, "kind": kind});
        dispatch(&h, "create_agent", args).unwrap()["id"].clone()
    };
    let (chat, shell) = (make("acp"), make("shell"));
    let of = |id: &Value| {
        let st = dispatch(&h, "get_state", json!({})).unwrap();
        let agents = st["workspaces"][0]["agents"].as_array().unwrap().clone();
        agents.into_iter().find(|a| &a["id"] == id).unwrap()["stored"].clone()
    };
    assert_eq!(of(&chat), json!(false));
    assert_eq!(of(&shell), Value::Null);
    let id = hmux_core::ids::AgentId(chat.as_str().unwrap().into());
    crate::app_state::lock(&h.state.store).set_acp_session_id(&id, Some("sid"));
    assert_eq!(of(&chat), json!(true));
}

/// `sim_host` with a driver, and an agent of the workspace.
fn held_host() -> (TestHost, String) {
    held_host_with("")
}

fn held_host_with(extra: &str) -> (TestHost, String) {
    let (h, _) = sim_host(extra);
    h.state
        .sims
        .set_driver(Arc::new(Default::default()) as Arc<FakeDriver>);
    let ws = lock(&h.state.store).workspaces[0].id.clone();
    let agent = lock(&h.state.store)
        .add_agent(&ws, Some("Fix login"), AgentKind::Claude)
        .unwrap();
    (h, agent.0)
}

fn agent_acts(h: &TestHost, udid: &str, agent: &str) -> Result<(), Denied> {
    let by = Caller {
        agent_id: agent,
        name: "Fix login",
    };
    sim_control::act(h, udid, by, false, |_| Ok(vec![])).map(Result::unwrap)
}

fn user_of(h: &TestHost, udid: &str) -> Value {
    let l = dispatch(h, "list_simulators", json!({})).unwrap();
    sim_in(&l, udid)["user"].clone()
}

#[test]
fn it_ends_after_60_s_of_quiet_and_the_ui_is_told() {
    let (h, agent) = held_host();
    dispatch(&h, "list_simulators", json!({})).unwrap();
    agent_acts(&h, SIM_ON, &agent).unwrap();
    let user = json!({"by": "agent", "agentId": agent, "name": "Fix login"});
    sim_event_when(&h, SIM_ON, |d| d["user"] == user);
    let sent = sim_events(&h).len();
    h.state
        .sim_control
        .advance(std::time::Duration::from_secs(59));
    assert_eq!(user_of(&h, SIM_ON), user);
    assert_eq!(sim_events(&h).len(), sent, "nothing new, nothing sent");
    h.state
        .sim_control
        .advance(std::time::Duration::from_secs(2));
    sim_event_when(&h, SIM_ON, |d| d["user"].is_null());
    assert_eq!(sim_events(&h).len(), sent + 1);
    dispatch(&h, "list_simulators", json!({})).unwrap();
    assert_eq!(sim_events(&h).len(), sent + 1);
}

#[test]
fn a_hold_is_waited_for_through_a_failed_first_listing() {
    // The first `simctl list` fails once, as on a Mac too busy to answer. Only
    // the daemon looks again by itself; here the wait has to.
    let (h, agent) = held_host_with(
        r#"[ "$1" = list ] && [ -e "$D/busy" ] && { rm "$D/busy"; echo 'timed out' >&2; exit 1; }"#,
    );
    std::fs::write(h._dir.path().join("sim/busy"), "").unwrap();
    let first = dispatch(&h, "list_simulators", json!({})).unwrap();
    assert_eq!(first["reason"], "timed out");
    assert_eq!(first["devices"], json!([]));
    agent_acts(&h, SIM_ON, &agent).unwrap();
    let user = json!({"by": "agent", "agentId": agent, "name": "Fix login"});
    let l = sim_event_when(&h, SIM_ON, |d| d["user"] == user);
    assert_eq!(l["reason"], json!(null));
    let sent = sim_events(&h).len();
    h.state
        .sim_control
        .advance(std::time::Duration::from_secs(61));
    sim_event_when(&h, SIM_ON, |d| d["user"].is_null());
    assert_eq!(sim_events(&h).len(), sent + 1);
}

#[test]
fn take_over_and_hand_back_are_commands_and_the_list_says_who() {
    let (h, agent) = held_host();
    dispatch(&h, "list_simulators", json!({})).unwrap();
    agent_acts(&h, SIM_ON, &agent).unwrap();
    // The tab is what keeps the owner's hold.
    let ws = first_ws_id(&h);
    dispatch(
        &h,
        "open_simulator",
        json!({"workspaceId": ws, "udid": SIM_ON}),
    )
    .unwrap();
    dispatch(&h, "take_over_simulator", json!({"udid": SIM_ON})).unwrap();
    let user = json!({"by": "owner", "agentId": agent, "name": "Fix login"});
    sim_event_when(&h, SIM_ON, |d| d["user"] == user);
    assert_eq!(user_of(&h, SIM_ON), user);
    dispatch(&h, "hand_back_simulator", json!({"udid": SIM_ON})).unwrap();
    sim_event_when(&h, SIM_ON, |d| d["user"].is_null());
}

#[test]
fn the_owners_hold_ends_with_the_last_tab() {
    let (h, agent) = held_host();
    let first = first_ws_id(&h);
    let second = h._dir.path().join("second");
    std::fs::create_dir(&second).unwrap();
    let second = h.state.add_workspace("Two", &second).unwrap().0;
    let open = |ws: &str| {
        let args = json!({"workspaceId": ws, "udid": SIM_ON});
        dispatch(&h, "open_simulator", args).unwrap()["id"].clone()
    };
    let held = || {
        h.state
            .sim_control
            .holder(SIM_ON)
            .is_some_and(|(owner, _)| owner)
    };
    let take = || {
        agent_acts(&h, SIM_ON, &agent).unwrap();
        dispatch(&h, "take_over_simulator", json!({"udid": SIM_ON})).unwrap();
        assert!(held());
    };

    let (a, b) = (open(&first), open(&second));
    take();
    dispatch(&h, "close_simulator", json!({"tabId": a})).unwrap();
    assert!(held());
    dispatch(&h, "close_simulator", json!({"tabId": b})).unwrap();
    assert!(!held());

    let (a, b) = (open(&first), open(&second));
    take();
    for (tab, still) in [(a, true), (b.clone(), false)] {
        dispatch(&h, "switch_simulator", json!({"tabId": tab, "udid": SIM})).unwrap();
        assert_eq!(held(), still);
    }

    // A closed workspace takes its tab along.
    dispatch(&h, "switch_simulator", json!({"tabId": b, "udid": SIM_ON})).unwrap();
    take();
    dispatch(&h, "remove_workspace", json!({"workspaceId": second})).unwrap();
    assert!(!held());
}

#[test]
fn the_owners_hold_ends_when_the_device_is_off_or_the_agent_is_gone() {
    let (h, agent) = held_host();
    let ws = first_ws_id(&h);
    dispatch(
        &h,
        "open_simulator",
        json!({"workspaceId": ws, "udid": SIM_ON}),
    )
    .unwrap();
    let take = |udid: &str| {
        agent_acts(&h, udid, &agent).unwrap();
        dispatch(&h, "take_over_simulator", json!({"udid": udid})).unwrap();
    };

    take(SIM_ON);
    dispatch(&h, "list_simulators", json!({})).unwrap();
    assert!(h.state.sim_control.holder(SIM_ON).is_some());
    // `SIM` is off: nobody holds what is not running.
    agent_acts(&h, SIM, &agent).unwrap();
    assert!(user_of(&h, SIM).is_null());
    assert!(h.state.sim_control.holder(SIM).is_none());

    assert!(!user_of(&h, SIM_ON).is_null());
    dispatch(&h, "remove_agent", json!({"agentId": agent})).unwrap();
    assert!(h.state.sim_control.holder(SIM_ON).is_none());
    // Waited for: the touch check's look may be what drops the hold, and then
    // tells the UI after `remove_agent` has returned.
    sim_event_when(&h, SIM_ON, |d| d["user"].is_null());
}

#[test]
fn a_refresh_that_finds_the_device_off_ends_the_owners_hold() {
    let (h, agent) = held_host();
    let booted = h._dir.path().join("sim/booted");
    std::fs::write(&booted, "").unwrap();
    let args = json!({"workspaceId": first_ws_id(&h), "udid": SIM});
    dispatch(&h, "open_simulator", args).unwrap();
    agent_acts(&h, SIM, &agent).unwrap();
    dispatch(&h, "take_over_simulator", json!({"udid": SIM})).unwrap();
    assert!(!user_of(&h, SIM).is_null());
    std::fs::remove_file(booted).unwrap();
    assert!(user_of(&h, SIM).is_null());
    assert!(h.state.sim_control.holder(SIM).is_none());
}

#[test]
fn an_agents_turn_ending_frees_it_and_the_ui_is_told() {
    let (h, agent) = held_host();
    dispatch(&h, "list_simulators", json!({})).unwrap();
    agent_acts(&h, SIM_ON, &agent).unwrap();
    let mut sink = crate::hooks_runtime::AppSink(h.clone());
    h.state
        .set_status_direct(&agent, hmux_core::status::Status::Idle, "test", &mut sink)
        .unwrap();
    assert!(h.state.sim_control.holder(SIM_ON).is_none());
    sim_event_when(&h, SIM_ON, |d| d["user"].is_null());
}

// ---- sim_look, sim_tap, sim_swipe, sim_type, sim_press ----

/// `sim_agent` with a driver.
struct Sim {
    h: TestHost,
    driver: Arc<FakeDriver>,
    agent: String,
    token: String,
}

fn sim_driven(extra: &str) -> Sim {
    let (h, _, agent, token) = sim_agent(extra);
    let driver: Arc<FakeDriver> = Default::default();
    h.state.sims.set_driver(driver.clone());
    Sim {
        h,
        driver,
        agent,
        token,
    }
}

/// `sim_driven` with `SIM_ON` open beside the agent.
fn sim_beside() -> Sim {
    let s = sim_driven("");
    s.open(SIM_ON);
    s
}

fn picture(width: u32, height: u32, orientation: u32) -> sim_control::SimPicture {
    sim_control::SimPicture {
        jpeg: b"\xff\xd8jpeg".to_vec(),
        width,
        height,
        orientation,
        input: true,
    }
}

impl Sim {
    fn open(&self, udid: &str) {
        let args =
            json!({"workspaceId": first_ws_id(&self.h), "udid": udid, "besideId": self.agent});
        dispatch(&self.h, "open_simulator", args).unwrap();
    }

    fn call(&self, tool: &str, args: Value) -> Result<Value, (String, String)> {
        sim_tool(&self.h, &self.agent, &self.token, tool, args)
    }

    fn text(&self, tool: &str, args: Value) -> String {
        self.call(tool, args).unwrap()["text"]
            .as_str()
            .unwrap()
            .into()
    }

    fn refused(&self, tool: &str, args: Value) -> (String, String) {
        self.call(tool, args).unwrap_err()
    }

    fn shows(&self, p: sim_control::SimPicture) {
        *lock(&self.driver.shows) = Some(Ok(p));
    }

    fn open_alone(&self, udid: &str) -> Value {
        let args = json!({"workspaceId": first_ws_id(&self.h), "udid": udid});
        dispatch(&self.h, "open_simulator", args).unwrap()["id"].clone()
    }

    /// The devices that anything but a lifted finger was queued for.
    fn sent_to(&self) -> Vec<String> {
        let letgo = [send(json!({"t": "letgo"}))];
        let acted = self.acted().into_iter();
        acted
            .filter(|(_, steps)| *steps != letgo)
            .map(|(udid, _)| udid)
            .collect()
    }

    fn label(&self, udid: &str) -> String {
        let l = dispatch(&self.h, "list_simulators", json!({})).unwrap();
        let d = sim_in(&l, udid);
        format!(
            "{} ({})",
            d["name"].as_str().unwrap(),
            d["os"].as_str().unwrap()
        )
    }

    /// What the driver was given, one entry per gesture.
    fn acted(&self) -> Vec<(String, Vec<SimStep>)> {
        lock(&self.driver.acted).clone()
    }

    fn last_steps(&self) -> Vec<SimStep> {
        self.acted().pop().expect("something was queued").1
    }

    fn touches(&self) -> Vec<Value> {
        let all = self.h.events.lock().unwrap();
        all.iter()
            .filter(|(e, _)| e == "simulator-touch")
            .map(|(_, p)| p.clone())
            .collect()
    }

    /// Calls `tool` and takes over while its look is running.
    fn taken_over_during(&self, tool: &str, args: Value) -> Result<Value, (String, String)> {
        let (begun_tx, begun) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        *lock(&self.driver.gate) = Some((begun_tx, go_rx));
        std::thread::scope(|scope| {
            let call = scope.spawn(|| self.call(tool, args));
            begun
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap();
            sim_control::take_over(&self.h, SIM_ON);
            go.send(()).unwrap();
            call.join().unwrap()
        })
    }
}

fn send(event: Value) -> SimStep {
    SimStep::Send(event)
}

fn finger(phase: &str, x: f64, y: f64) -> SimStep {
    send(json!({"t": "touch", "phase": phase, "x": x, "y": y}))
}

fn key(usage: u32, down: bool) -> SimStep {
    send(json!({"t": "key", "usage": usage, "down": down}))
}

fn wait(ms: u64) -> SimStep {
    SimStep::Wait(std::time::Duration::from_millis(ms))
}

const FIVE: [&str; 5] = ["sim_look", "sim_tap", "sim_swipe", "sim_type", "sim_press"];

/// Arguments each tool accepts.
fn good(tool: &str) -> Value {
    match tool {
        "sim_tap" => json!({"x": 1, "y": 2}),
        "sim_swipe" => json!({"from_x": 1, "from_y": 6, "to_x": 1, "to_y": 2}),
        "sim_type" => json!({"text": "hi"}),
        "sim_press" => json!({"key": "home"}),
        _ => json!({}),
    }
}

#[test]
fn a_look_answers_with_the_picture() {
    use base64::Engine;
    let s = sim_beside();
    s.shows(picture(460, 1000, 0));
    let data = s.call("sim_look", json!({})).unwrap();
    assert_eq!(data["image"]["mimeType"], "image/jpeg");
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(data["image"]["data"].as_str().unwrap())
        .unwrap();
    assert_eq!(jpeg, b"\xff\xd8jpeg");
    assert_eq!(
        data["text"],
        format!(
            "{}, 460 by 1000. Positions for sim_tap and sim_swipe are pixels of this picture.",
            s.label(SIM_ON)
        )
    );
    assert!(s.acted().is_empty() && s.touches().is_empty());
}

#[test]
fn a_tap_lands_where_the_picture_showed_it() {
    let s = sim_beside();
    s.shows(picture(460, 1000, 0));
    let (code, msg) = s.refused("sim_tap", json!({"x": 230, "y": 250}));
    assert_eq!(code, "look_first");
    assert_eq!(
        msg,
        "Call sim_look first: positions are pixels of the picture it returns."
    );
    assert!(s.acted().is_empty() && s.touches().is_empty());

    s.call("sim_look", json!({})).unwrap();
    s.call("sim_tap", json!({"x": 230, "y": 250.0})).unwrap();
    let tap = |x, y| vec![finger("down", x, y), wait(60), finger("up", x, y)];
    assert_eq!(s.last_steps(), tap(0.5, 0.25));

    s.shows(picture(1000, 460, 270));
    s.call("sim_look", json!({})).unwrap();
    s.call("sim_tap", json!({"x": 250, "y": 115})).unwrap();
    assert_eq!(s.last_steps(), tap(0.75, 0.25));
    assert_eq!(
        s.touches()[1],
        json!({"udid": SIM_ON, "from": {"x": 0.25, "y": 0.25}, "to": null})
    );
}

#[test]
fn a_turned_picture_is_turned_back_for_the_device() {
    let s = sim_beside();
    for (orientation, x, y) in [(90, 0.125, 0.75), (180, 0.75, 0.875), (270, 0.875, 0.25)] {
        s.shows(picture(800, 400, orientation));
        s.call("sim_look", json!({})).unwrap();
        s.call("sim_tap", json!({"x": 200, "y": 50})).unwrap();
        let want = [finger("down", x, y), wait(60), finger("up", x, y)];
        assert_eq!(s.last_steps(), want, "{orientation}");
    }
    // Still 270: across the picture is down the upright device.
    s.call(
        "sim_swipe",
        json!({"from_x": 200, "from_y": 50, "to_x": 600, "to_y": 50}),
    )
    .unwrap();
    let mut want = vec![finger("down", 0.875, 0.25)];
    for i in 1..=16 {
        let y = 0.25 + 0.5 * f64::from(i) / 16.0;
        want.extend([wait(20), finger("move", 0.875, y)]);
    }
    want.extend([wait(100), finger("up", 0.875, 0.75)]);
    assert_eq!(s.last_steps(), want);
    assert_eq!(
        s.touches().pop().unwrap(),
        json!({"udid": SIM_ON, "from": {"x": 0.25, "y": 0.125}, "to": {"x": 0.75, "y": 0.125}})
    );
}

#[test]
fn outside_the_picture_is_an_error() {
    let s = sim_beside();
    s.shows(picture(460, 1000, 0));
    s.call("sim_look", json!({})).unwrap();
    for (tool, args) in [
        ("sim_tap", json!({"x": 460, "y": 10})),
        ("sim_tap", json!({"x": -1, "y": 10})),
        ("sim_tap", json!({"x": 10, "y": 1000})),
        (
            "sim_swipe",
            json!({"from_x": 10, "from_y": 10, "to_x": 10, "to_y": -1}),
        ),
    ] {
        let (_, msg) = s.refused(tool, args.clone());
        assert!(msg.contains("460 by 1000"), "{args}: {msg}");
    }
    assert!(s.acted().is_empty() && s.touches().is_empty());
}

#[test]
fn bad_arguments_send_nothing() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    for (tool, args, named) in [
        ("sim_tap", json!({"y": 1}), "x"),
        ("sim_tap", json!({"x": "1", "y": 1}), "x"),
        (
            "sim_swipe",
            json!({"from_x": 1, "from_y": 1, "to_x": 1}),
            "to_y",
        ),
        ("sim_type", json!({}), "text"),
        ("sim_type", json!({"text": 7}), "text"),
        ("sim_type", json!({"text": "é".repeat(2001)}), "2000"),
        ("sim_press", json!({}), "key"),
        ("sim_press", json!({"key": "power"}), "home"),
    ] {
        let (code, msg) = s.refused(tool, args.clone());
        assert_eq!(code, "invalid", "{args}");
        assert!(msg.contains(named), "{args}: {msg}");
    }
    assert!(s.acted().is_empty() && s.touches().is_empty());
    s.call("sim_type", json!({"text": "é".repeat(2000)}))
        .unwrap();
}

#[test]
fn a_swipe_is_paced() {
    let s = sim_beside();
    s.shows(picture(100, 200, 0));
    s.call("sim_look", json!({})).unwrap();
    s.call(
        "sim_swipe",
        json!({"from_x": 50, "from_y": 150, "to_x": 50, "to_y": 50}),
    )
    .unwrap();
    let mut want = vec![finger("down", 0.5, 0.75)];
    for i in 1..=16 {
        let y = 0.75 - 0.5 * f64::from(i) / 16.0;
        want.extend([wait(20), finger("move", 0.5, y)]);
    }
    want.extend([wait(100), finger("up", 0.5, 0.25)]);
    assert_eq!(s.acted().len(), 1, "queued in one piece");
    assert_eq!(s.last_steps(), want);
    assert_eq!(
        s.touches(),
        [json!({"udid": SIM_ON, "from": {"x": 0.5, "y": 0.75}, "to": {"x": 0.5, "y": 0.25}})]
    );
}

#[test]
fn every_action_returns_the_screen_after_it() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    let done = format!("Done. This is {} now, 4 by 8.", s.label(SIM_ON));
    for tool in &FIVE[1..] {
        let data = s.call(tool, good(tool)).unwrap();
        assert_eq!(data["text"], done, "{tool}");
        assert_eq!(data["image"]["mimeType"], "image/jpeg", "{tool}");
    }
    assert_eq!(s.touches().len(), 2, "only the gestures");

    assert_eq!(s.acted()[2].1, [send(json!({"t": "text", "s": "hi"}))]);
    assert_eq!(s.last_steps(), [send(json!({"t": "home"}))]);
    for (name, usage) in [("return", 40), ("delete", 42)] {
        s.call("sim_press", json!({"key": name})).unwrap();
        assert_eq!(s.last_steps(), [key(usage, true), key(usage, false)]);
    }
}

#[test]
fn a_missing_picture_still_says_the_action_was_done() {
    let s = sim_beside();
    *lock(&s.driver.shows) = Some(Err("the simulator showed no picture".into()));
    let data = s.call("sim_press", json!({"key": "home"})).unwrap();
    assert!(data.get("image").is_none());
    assert_eq!(
        data["text"],
        format!(
            "Done, but there is no picture of {} now: the simulator showed no picture. Don't do it again; call sim_look to see the result.",
            s.label(SIM_ON)
        )
    );
    assert_eq!(s.acted().len(), 1);
    // A look with nothing done before it is just an error.
    assert_eq!(
        s.refused("sim_look", json!({})),
        ("simulator".into(), "the simulator showed no picture".into())
    );
}

#[test]
fn taken_over_during_the_action_is_said() {
    let s = sim_beside();
    let data = s
        .taken_over_during("sim_press", json!({"key": "home"}))
        .unwrap();
    assert_eq!(
        data["text"],
        format!(
            "Done. This is {} now, 4 by 8. The user has taken over since. Don't tap or type until they hand it back.",
            s.label(SIM_ON)
        )
    );
}

#[test]
fn whoever_else_is_using_it_is_said() {
    let s = sim_beside();
    let label = s.label(SIM_ON);
    let (other, token) = sim_caller(&s.h, AgentKind::Claude);
    lock(&s.h.state.store)
        .agent_mut(&hmux_core::ids::AgentId(s.agent.clone()))
        .unwrap()
        .name = "Fix login".into();
    s.call("sim_look", json!({})).unwrap();
    for (tool, args) in [("sim_look", json!({})), ("sim_press", good("sim_press"))] {
        assert_eq!(
            sim_tool(&s.h, &other, &token, tool, args).unwrap_err(),
            (
                "in_use".into(),
                format!(
                    "Fix login is using {label}. You can open a different simulator with sim_open."
                )
            )
        );
    }

    sim_control::take_over(&s.h, SIM_ON);
    assert_eq!(
        s.refused("sim_press", good("sim_press")),
        (
            "taken_over".into(),
            format!("The user has taken over {label}. Don't retry: go on with something else, or ask them to press Hand back. You can still use sim_look.")
        )
    );
    s.call("sim_look", json!({})).unwrap();

    sim_control::hand_back(&s.h, SIM_ON);
    sim_control::owner_input(&s.h, SIM_ON, &json!({"t": "home"}));
    assert_eq!(
        s.refused("sim_press", good("sim_press")),
        (
            "owner_busy".into(),
            format!("The user is using {label} right now. Wait a few seconds, then look again.")
        )
    );
    assert!(s
        .acted()
        .iter()
        .all(|(_, steps)| *steps == [send(json!({"t": "letgo"}))]));
}

#[test]
fn which_device_without_a_name() {
    let looked = |s: &Sim| {
        let text = s.text("sim_look", json!({}));
        text.split(", 4 by 8").next().unwrap().to_string()
    };
    // The only one open.
    let s = sim_driven("");
    s.open_alone(SIM_ON);
    assert_eq!(looked(&s), s.label(SIM_ON));

    // Of two, the one in the caller's split.
    let s = sim_driven("");
    std::fs::write(s.h._dir.path().join("sim/booted"), "").unwrap();
    s.open_alone(SIM);
    s.open(SIM_ON);
    assert_eq!(looked(&s), s.label(SIM_ON));

    // Of two, the one of its last call.
    s.call("sim_look", json!({"name": s.label(SIM)})).unwrap();
    assert_eq!(looked(&s), s.label(SIM));

    // Neither.
    let s = sim_driven("");
    std::fs::write(s.h._dir.path().join("sim/booted"), "").unwrap();
    s.open_alone(SIM);
    s.open_alone(SIM_ON);
    let (_, msg) = s.refused("sim_look", json!({}));
    assert!(
        msg.contains(&s.label(SIM)) && msg.contains(&s.label(SIM_ON)),
        "{msg}"
    );
}

/// Two running devices: `SIM_ON` beside the agent and `SIM` in a tab of its
/// own, which the agent used last. Also returns `SIM`'s tab.
fn sim_two() -> (Sim, Value) {
    let s = sim_driven("");
    std::fs::write(s.h._dir.path().join("sim/booted"), "").unwrap();
    let tab = s.open_alone(SIM);
    s.open(SIM_ON);
    s.call("sim_look", json!({ "name": SIM })).unwrap();
    (s, tab)
}

#[test]
fn a_take_over_does_not_move_a_call_to_another_device() {
    let (s, _) = sim_two();
    sim_control::take_over(&s.h, SIM);
    for tool in ["sim_type", "sim_press"] {
        let (code, msg) = s.refused(tool, good(tool));
        assert_eq!(code, "taken_over", "{tool}: {msg}");
        assert!(msg.contains(&s.label(SIM)), "{msg}");
    }
    assert!(s.sent_to().is_empty(), "{:?}", s.sent_to());
}

#[test]
fn sim_open_moves_later_calls_to_that_device_without_holding_it() {
    let (s, _) = sim_two();
    sim_open(&s.h, &s.agent, &s.token, SIM_ON).unwrap();
    assert_eq!(s.h.state.sim_control.holder(SIM_ON), None);
    s.call("sim_type", good("sim_type")).unwrap();
    assert_eq!(s.sent_to(), [SIM_ON]);

    let (s, _) = sim_two();
    sim_control::take_over(&s.h, SIM);
    sim_open(&s.h, &s.agent, &s.token, SIM_ON).unwrap();
    let text = s.text("sim_look", json!({}));
    assert!(text.starts_with(&s.label(SIM_ON)), "{text}");
    s.call("sim_type", good("sim_type")).unwrap();
    assert_eq!(s.sent_to(), [SIM_ON]);
}

#[test]
fn a_key_release_is_not_the_owners_touch() {
    let release = json!({"t": "key", "usage": 43, "down": false});
    let s = sim_beside();
    s.call("sim_press", good("sim_press")).unwrap();
    assert!(sim_control::owner_input(&s.h, SIM_ON, &release));
    let held = s.h.state.sim_control.holder(SIM_ON);
    assert_eq!(held, Some((false, s.agent.clone())));
    // Free: it goes through, and leaves the device to agents.
    sim_control::agent_status(&s.h, &s.agent, hmux_core::status::Status::Idle);
    assert!(sim_control::owner_input(&s.h, SIM_ON, &release));
    s.call("sim_press", good("sim_press")).unwrap();
    // The owner's.
    sim_control::take_over(&s.h, SIM_ON);
    assert!(sim_control::owner_input(&s.h, SIM_ON, &release));
}

/// A `bootstatus` that returns only once the file `sim/hold` is gone.
const SLOW_BOOT: &str = r#"[ "$1" = bootstatus ] && while [ -e "$D/hold" ]; do sleep 0.02; done"#;

/// `sim_driven` with `SIM` opened and hmux still starting it.
fn sim_starting(wait: std::time::Duration) -> (Sim, std::path::PathBuf) {
    let s = sim_driven(SLOW_BOOT);
    s.h.state.sims.set_start_wait(wait);
    let hold = s.h._dir.path().join("sim/hold");
    std::fs::write(&hold, "").unwrap();
    s.open(SIM);
    (s, hold)
}

#[test]
fn a_call_waits_for_a_device_that_is_still_starting() {
    let (s, hold) = sim_starting(std::time::Duration::from_secs(10));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            std::fs::remove_file(&hold).unwrap();
        });
        let text = s.text("sim_look", json!({}));
        assert!(text.starts_with(&s.label(SIM)), "{text}");
    });
}

#[test]
fn a_call_gives_up_on_a_start_that_takes_too_long() {
    let (s, hold) = sim_starting(std::time::Duration::from_millis(100));
    let (code, msg) = s.refused("sim_look", json!({}));
    assert_eq!(code, "starting");
    assert_eq!(
        msg,
        format!(
            "{} is still starting. Try again in a few seconds.",
            s.label(SIM)
        )
    );
    assert!(s.acted().is_empty());
    std::fs::remove_file(hold).unwrap();
}

#[test]
fn a_quiet_minute_does_not_move_a_call_to_another_device() {
    let (s, _) = sim_two();
    s.h.state
        .sim_control
        .advance(std::time::Duration::from_secs(61));
    s.call("sim_type", good("sim_type")).unwrap();
    assert_eq!(s.sent_to(), [SIM]);
}

#[test]
fn a_gone_agents_last_device_is_forgotten() {
    let (s, _) = sim_two();
    sim_control::agent_status(&s.h, &s.agent, hmux_core::status::Status::Idle);
    assert_eq!(sim_control::last_used(&s.h, &s.agent).as_deref(), Some(SIM));
    dispatch(&s.h, "remove_agent", json!({"agentId": s.agent})).unwrap();
    assert_eq!(sim_control::last_used(&s.h, &s.agent), None);
}

#[test]
fn the_device_used_last_is_passed_over_once_closed_or_not_allowed() {
    let (s, tab) = sim_two();
    dispatch(&s.h, "close_simulator", json!({ "tabId": tab })).unwrap();
    s.call("sim_press", good("sim_press")).unwrap();
    assert_eq!(s.sent_to(), [SIM_ON]);

    let (s, _) = sim_two();
    sim_allow(&s.h, SIM_ON, "Work phone");
    s.call("sim_press", good("sim_press")).unwrap();
    assert_eq!(s.sent_to(), [SIM_ON]);
}

#[test]
fn it_must_be_open_and_allowed() {
    let s = sim_driven("");
    for tool in FIVE {
        assert_eq!(
            s.refused(tool, good(tool)),
            (
                "not_open".into(),
                "No simulator is open in this workspace. Call sim_open first.".into()
            )
        );
    }
    s.open(SIM_ON);
    assert_eq!(
        s.refused("sim_look", json!({"name": SIM})).1,
        format!(
            "{} is not open in this workspace. Call sim_open first.",
            s.label(SIM)
        )
    );
    sim_allow(&s.h, SIM, "iPhone 17");
    let want = sim_open(&s.h, &s.agent, &s.token, SIM_ON).unwrap_err();
    assert_eq!(s.refused("sim_look", json!({"name": SIM_ON})), want);
    let (code, msg) = s.refused("sim_look", json!({}));
    assert_eq!(code, "simulator");
    assert!(msg.contains("You can use: iPhone 17 (iOS 26.5)."), "{msg}");
    assert!(s.acted().is_empty());
}

#[test]
fn off_starting_and_dead_touch_say_what_to_do() {
    let s = sim_driven("");
    s.open(SIM);
    // `open_simulator` starts it: wait for that, then shut it down.
    sim_event_when(&s.h, SIM, |d| d["state"] == "on");
    std::fs::remove_file(s.h._dir.path().join("sim/booted")).unwrap();
    let off = format!("{} is off. Call sim_open to start it.", s.label(SIM));
    for tool in FIVE {
        assert_eq!(s.refused(tool, good(tool)).1, off, "{tool}");
    }

    let s =
        sim_driven(r#"[ "$1" = list ] && { sed 's/"Booted"/"Booting"/' "$D/off.json"; exit; }"#);
    s.h.state.sims.set_start_wait(std::time::Duration::ZERO);
    s.open(SIM_ON);
    let starting = format!(
        "{} is still starting. Try again in a few seconds.",
        s.label(SIM_ON)
    );
    for tool in FIVE {
        assert_eq!(s.refused(tool, good(tool)).1, starting, "{tool}");
    }
    assert!(s.acted().is_empty());

    let s = sim_driven(
        r#"case "$*" in *"log show"*) echo 'x backboardd[1:2] Disconnecting service ScreenTouchService'; exit;; esac"#,
    );
    s.open(SIM_ON);
    dispatch(&s.h, "list_simulators", json!({})).unwrap();
    sim_event_when(&s.h, SIM_ON, |d| d["touch"] == "dead");
    let dead = format!(
        "Taps don't work on {}. Ask the user to press Repair in its pane; it closes the apps open there.",
        s.label(SIM_ON)
    );
    s.call("sim_look", json!({})).unwrap();
    for tool in ["sim_tap", "sim_swipe"] {
        assert_eq!(s.refused(tool, good(tool)).1, dead, "{tool}");
    }
    assert!(s.acted().is_empty() && s.touches().is_empty());
    for tool in ["sim_type", "sim_press"] {
        s.call(tool, good(tool)).unwrap();
    }
}

#[test]
fn a_device_that_takes_no_input_is_said_to() {
    let s = sim_beside();
    let mut p = picture(4, 8, 0);
    p.input = false;
    s.shows(p);
    let no = "Taps and keys don't work with this version of Xcode. You can still use sim_look.";
    // Nothing has looked yet: it is the picture afterwards that tells.
    assert_eq!(s.refused("sim_press", good("sim_press")).1, no);
    let queued = s.acted().len();
    for tool in &FIVE[1..] {
        assert_eq!(s.refused(tool, good(tool)).1, no, "{tool}");
    }
    assert_eq!(s.acted().len(), queued);
    assert!(s.touches().is_empty());
    s.call("sim_look", json!({})).unwrap();
}

#[test]
fn typed_text_is_nowhere_but_on_the_device() {
    let log = log_file();
    let s = sim_beside();
    let typed = json!({"text": "hunter2"});
    let ok = s.call("sim_type", typed.clone()).unwrap();
    sim_control::take_over(&s.h, SIM_ON);
    let refused = s.refused("sim_type", typed);
    assert!(!ok.to_string().contains("hunter2"), "{ok}");
    assert!(!refused.1.contains("hunter2"), "{refused:?}");
    let events = format!("{:?}", s.h.events.lock().unwrap());
    assert!(!events.contains("hunter2"), "{events}");
    let log = std::fs::read_to_string(log).unwrap();
    let line = format!("sim_type refused for {}: taken_over", s.agent);
    assert!(log.contains(&line), "{log}");
    assert!(!log.contains("hunter2"), "{log}");
}

#[test]
fn the_switch_and_the_roles_hold_for_all_five() {
    let s = sim_beside();
    let (shell, token) = sim_caller(&s.h, AgentKind::Shell);
    for tool in FIVE {
        assert_eq!(
            sim_tool(&s.h, &s.agent, "nope", tool, good(tool))
                .unwrap_err()
                .0,
            "unauthorized"
        );
        assert_eq!(
            sim_tool(&s.h, &shell, &token, tool, good(tool))
                .unwrap_err()
                .0,
            "unsupported"
        );
    }
    let settings = hmux_core::settings::Settings {
        agent_simulators: false,
        ..s.h.state.core.settings()
    };
    s.h.state.core.update_settings(settings).unwrap();
    for tool in FIVE {
        assert_eq!(s.refused(tool, good(tool)).0, "off", "{tool}");
    }
    assert!(s.acted().is_empty());
}

// ---- sim_close ----

#[test]
fn an_agent_closes_the_pane_and_the_device_keeps_running() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    assert_eq!(
        s.text("sim_close", json!({})),
        format!(
            "Closed the pane of {}. The device is still on.",
            s.label(SIM_ON)
        )
    );
    let w = sim_ws(&s.h);
    assert_eq!((&w["sims"], &w["groups"]), (&json!([]), &json!([])));
    assert_eq!(s.h.state.sim_control.holder(SIM_ON), None, "let go");
    let (code, _) = s.refused("sim_close", json!({}));
    assert_eq!(code, "not_open");
}

#[test]
fn closing_can_shut_the_device_down_too() {
    let (h, log, agent, token) = sim_agent("");
    let args = json!({"workspaceId": first_ws_id(&h), "udid": SIM_ON, "besideId": agent});
    dispatch(&h, "open_simulator", args.clone()).unwrap();
    let shut = || std::fs::read_to_string(&log).unwrap().contains("shutdown");
    let close = || {
        let data = sim_tool(&h, &agent, &token, "sim_close", json!({"shut_down": true}));
        data.unwrap()["text"].as_str().unwrap().to_string()
    };

    // Not while another workspace shows it.
    let second = h._dir.path().join("second");
    std::fs::create_dir(&second).unwrap();
    let second = h.state.add_workspace("Two", &second).unwrap().0;
    let other = json!({"workspaceId": second, "udid": SIM_ON});
    let other = dispatch(&h, "open_simulator", other).unwrap()["id"].clone();
    let text = close();
    assert!(
        text.contains("still on: another workspace shows it"),
        "{text}"
    );
    assert!(!shut());

    dispatch(&h, "close_simulator", json!({"tabId": other})).unwrap();
    dispatch(&h, "open_simulator", args).unwrap();
    let text = close();
    assert!(text.ends_with("and shut the device down."), "{text}");
    assert!(shut());
}

#[test]
fn an_agent_cannot_close_what_somebody_else_is_using() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    let (other, token) = sim_caller(&s.h, AgentKind::Claude);
    let (code, _) = sim_tool(&s.h, &other, &token, "sim_close", json!({})).unwrap_err();
    assert_eq!(code, "in_use");
    sim_control::take_over(&s.h, SIM_ON);
    assert_eq!(s.refused("sim_close", json!({})).0, "taken_over");
    assert_eq!(sim_ws(&s.h)["sims"].as_array().unwrap().len(), 1);
}

// ---- sim_steps ----

fn three_steps() -> Value {
    json!({"steps": [
        {"do": "tap", "x": 1, "y": 2},
        {"do": "type", "text": "s3cret"},
        {"do": "press", "key": "return"},
    ]})
}

#[test]
fn steps_are_done_in_order_with_one_picture() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    let data = s.call("sim_steps", three_steps()).unwrap();
    assert_eq!(
        data["text"],
        format!("Did all 3 steps. This is {} now, 4 by 8.", s.label(SIM_ON))
    );
    assert_eq!(data["image"]["mimeType"], "image/jpeg");
    let steps: Vec<_> = s.acted().into_iter().map(|(_, steps)| steps).collect();
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0][0], finger("down", 0.25, 0.25));
    assert_eq!(steps[1], [send(json!({"t": "text", "s": "s3cret"}))]);
    assert_eq!(steps[2], [key(40, true), key(40, false)]);
    assert_eq!(s.touches().len(), 1);
}

#[test]
fn a_bad_step_means_none_is_done() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    let press = json!({"do": "press", "key": "home"});
    for (steps, named) in [
        (json!([]), "1 to 8"),
        (json!(null), "1 to 8"),
        (json!(vec![press.clone(); 9]), "1 to 8"),
        (json!([press, {"do": "look"}]), "Step 2"),
        (json!([press, {"do": "tap", "x": 1}]), "Step 2: y"),
        (json!([press, {"do": "tap", "x": 1, "y": 8}]), "4 by 8"),
    ] {
        let (code, msg) = s.refused("sim_steps", json!({ "steps": steps }));
        assert_eq!(code, "invalid", "{steps}");
        assert!(msg.contains(named), "{steps}: {msg}");
    }
    assert!(s.acted().is_empty() && s.touches().is_empty());
}

#[test]
fn steps_that_point_need_a_look_by_the_agent_itself() {
    let s = sim_beside();
    let steps = json!({"steps": [
        {"do": "press", "key": "home"},
        {"do": "tap", "x": 1, "y": 2},
    ]});
    assert_eq!(s.refused("sim_steps", steps).0, "look_first");
    assert!(s.acted().is_empty());
    let press = json!({"steps": [{"do": "press", "key": "home"}]});
    assert!(s.text("sim_steps", press).starts_with("Did the step."));
}

#[test]
fn a_take_over_stops_the_steps_that_are_left() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    let data = s.taken_over_during("sim_steps", three_steps()).unwrap();
    let text = data["text"].as_str().unwrap();
    assert!(
        text.starts_with("Did 1 of 3 steps, then stopped: The user has taken over"),
        "{text}"
    );
    assert!(data["image"].is_object());
    let typed = |steps: &Vec<SimStep>| steps.contains(&send(json!({"t": "text", "s": "s3cret"})));
    assert!(!s.acted().iter().any(|(_, steps)| typed(steps)));
}

#[test]
fn steps_stop_when_the_screen_turned_or_is_not_seen() {
    let s = sim_beside();
    s.call("sim_look", json!({})).unwrap();
    s.shows(picture(8, 4, 90));
    let tap = json!({"do": "tap", "x": 1, "y": 2});
    let text = s.text("sim_steps", json!({"steps": [tap, tap]}));
    assert!(
        text.starts_with("Did 1 of 2 steps, then stopped: the screen has turned"),
        "{text}"
    );
    assert_eq!(s.acted().len(), 1);

    *lock(&s.driver.shows) = Some(Err("the simulator showed no picture".into()));
    let data = s.call("sim_steps", three_steps()).unwrap();
    let text = data["text"].as_str().unwrap();
    assert!(
        text.starts_with("Did 1 of 3 steps, then stopped:"),
        "{text}"
    );
    assert!(
        text.contains("showed no picture") && !text.contains("s3cret"),
        "{text}"
    );
    assert!(data.get("image").is_none());
    assert_eq!(s.acted().len(), 2);
}

#[test]
fn files_search_looks_in_the_agents_folder() {
    use crate::acp_runtime::{app::AppAcpSink, AcpRuntime, LaunchError};
    let (h, ..) = sim_agent("");
    let never =
        Arc::new(|_: &str, _: &std::path::Path, _: &str| Err(LaunchError::ClaudeNotInstalled));
    let sink = Arc::new(AppAcpSink(h.clone()));
    let rt = AcpRuntime::new(h.state.core.clone(), sink, never);
    assert!(h.state.acp.set(rt).is_ok());
    let (ws, dir) = repo_workspace(&h);
    std::fs::create_dir(dir.join("board")).unwrap();
    std::fs::write(dir.join("board/x.rs"), "x").unwrap();
    let args = json!({"workspaceId": ws, "kind": "acp"});
    let a = dispatch(&h, "create_agent", args).unwrap();
    let args = json!({"agentId": a["id"], "query": "bo"});
    let v = dispatch(&h, "files_search", args).unwrap();
    assert_eq!(v[0]["name"], "board/");
    assert_eq!(v[0]["dir"], true);
    let err = dispatch(&h, "files_search", json!({"agentId": "nope"})).unwrap_err();
    assert!(err.message.contains("unknown agent"), "{}", err.message);
}

#[test]
fn files_search_looks_in_a_workspace_without_an_agent() {
    let (h, ..) = sim_agent("");
    let (ws, dir) = repo_workspace(&h);
    std::fs::create_dir(dir.join("board")).unwrap();
    std::fs::write(dir.join("board/x.rs"), "x").unwrap();
    let args = json!({"workspaceId": ws, "query": "bo"});
    let v = dispatch(&h, "files_search", args).unwrap();
    assert_eq!(v[0]["name"], "board/");
}

#[test]
fn files_search_needs_an_agent_or_a_workspace() {
    let (h, ..) = sim_agent("");
    let err = dispatch(&h, "files_search", json!({"query": "x"})).unwrap_err();
    assert!(
        err.message.contains("agent or workspace"),
        "{}",
        err.message
    );
    let args = json!({"workspaceId": "nope", "query": "x"});
    assert!(dispatch(&h, "files_search", args).is_err());
}

mod agent_setup {
    use super::*;
    use crate::agent_setup::install::Outcome;
    use crate::agent_setup::{AgentSetupDto, AgentState, Presence, Probe};
    use hmux_core::settings::Settings;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;
    use std::time::{Duration, Instant};

    /// The Mac as a test sets it up: who is installed, who is signed in, and
    /// what an install comes to.
    #[derive(Default)]
    struct Mac {
        here: Mutex<Vec<&'static str>>,
        signed_in: Mutex<Vec<&'static str>>,
        install: Mutex<Option<Outcome>>,
        installs: Mutex<usize>,
    }

    struct Fake(Arc<Mac>);
    impl Probe for Fake {
        fn presence(&self, id: &str) -> Presence {
            match self.0.here.lock().unwrap().contains(&id) {
                true => Presence::At("/x".into()),
                false => Presence::Missing,
            }
        }
        fn signed_in(&self, id: &str) -> Result<bool, String> {
            Ok(self.0.signed_in.lock().unwrap().contains(&id))
        }
        /// Runs until the test says how it ends, or until it is cancelled.
        fn install(&self, _: &str, _: &Path, cancel: &AtomicBool) -> Outcome {
            *self.0.installs.lock().unwrap() += 1;
            loop {
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Outcome::Cancelled;
                }
                if let Some(o) = self.0.install.lock().unwrap().take() {
                    return o;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn setup(agents: Option<&[&str]>) -> (TestHost, Arc<Mac>) {
        let mac = Arc::new(Mac::default());
        let h = host_with(|core| {
            core.agent_setup.probe = Box::new(Fake(mac.clone()));
        });
        if let Some(ids) = agents {
            h.state.core.fill_agents(ids).unwrap();
        }
        (h, mac)
    }

    fn of(all: &[AgentSetupDto], id: &str) -> (bool, AgentState) {
        let a = all.iter().find(|a| a.id == id).unwrap();
        (a.added, a.state.clone())
    }

    fn arg(id: &str) -> AgentSetupArgs {
        AgentSetupArgs { id: id.into() }
    }

    fn added(h: &TestHost) -> Vec<String> {
        h.state.settings().agents.unwrap_or_default()
    }

    fn events(h: &TestHost, name: &str) -> Vec<Value> {
        let all = h.events.lock().unwrap();
        all.iter()
            .filter(|(e, _)| e == name)
            .map(|(_, v)| v.clone())
            .collect()
    }

    fn until(what: &str, ok: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_ready_agent_joins_as_soon_as_it_is_added() {
        let (h, mac) = setup(Some(&["claude"]));
        mac.here.lock().unwrap().push("codex");
        mac.signed_in.lock().unwrap().push("codex");
        let all = agents_setup(&h, NoArgs {}).unwrap();
        assert_eq!(
            all.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
            ["claude", "codex", "grok", "local"]
        );
        assert_eq!(of(&all, "claude"), (true, AgentState::NotFound));
        assert_eq!(of(&all, "codex"), (false, AgentState::Found));
        let all = agent_add(&h, arg("codex")).unwrap();
        assert_eq!(of(&all, "codex"), (true, AgentState::Ready));
        assert_eq!(added(&h), ["claude", "codex"]);
        agents_setup(&h, NoArgs {}).unwrap();
        let told = events(&h, "settings-changed");
        assert_eq!(told.len(), 1, "told once");
        assert_eq!(told[0]["agents"], json!(["claude", "codex"]));
    }

    #[test]
    fn a_signed_out_agent_joins_once_it_is_signed_in() {
        let (h, mac) = setup(Some(&[]));
        mac.here.lock().unwrap().push("grok");
        let all = agent_add(&h, arg("grok")).unwrap();
        assert_eq!(of(&all, "grok"), (false, AgentState::SignedOut));
        assert!(added(&h).is_empty());
        mac.signed_in.lock().unwrap().push("grok");
        let all = agents_setup(&h, NoArgs {}).unwrap();
        assert_eq!(of(&all, "grok"), (true, AgentState::Ready));
        assert_eq!(added(&h), ["grok"]);
    }

    #[test]
    fn adding_an_agent_before_the_first_fill_keeps_the_others() {
        let (h, mac) = setup(None);
        mac.here.lock().unwrap().extend(["claude", "grok"]);
        mac.signed_in.lock().unwrap().extend(["claude", "grok"]);
        agent_remove(&h, arg("grok")).unwrap();
        assert_eq!(added(&h), ["claude"]);
    }

    #[test]
    fn removing_keeps_the_agents_own_settings() {
        let (h, mac) = setup(Some(&["codex"]));
        mac.here.lock().unwrap().push("codex");
        h.state
            .update_settings(Settings {
                codex_model: Some("gpt-6".into()),
                ..h.state.settings()
            })
            .unwrap();
        let all = agent_remove(&h, arg("codex")).unwrap();
        assert_eq!(of(&all, "codex"), (false, AgentState::Found));
        let s = h.state.settings();
        assert_eq!(s.agents, Some(vec![]));
        assert_eq!(s.codex_model.as_deref(), Some("gpt-6"));
        assert_eq!(events(&h, "settings-changed").len(), 1);
    }

    #[test]
    fn an_install_reports_its_start_and_its_end() {
        let (h, mac) = setup(Some(&[]));
        agent_install(&h, arg("codex")).unwrap();
        agent_install(&h, arg("codex")).unwrap();
        let states = || {
            events(&h, "agents-setup-changed")
                .iter()
                .map(|v| v[1]["state"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        until("installing", || states() == ["installing"]);
        until("one installer", || *mac.installs.lock().unwrap() == 1);
        mac.here.lock().unwrap().push("codex");
        *mac.install.lock().unwrap() = Some(Outcome::Done);
        until("signed out", || states() == ["installing", "signed_out"]);
        mac.signed_in.lock().unwrap().push("codex");
        agents_setup(&h, NoArgs {}).unwrap();
        assert_eq!(added(&h), ["codex"]);
        assert_eq!(*mac.installs.lock().unwrap(), 1, "clicked twice, run once");
    }

    #[test]
    fn a_failed_install_says_why_until_the_agent_turns_up() {
        let (h, mac) = setup(Some(&[]));
        *mac.install.lock().unwrap() = Some(Outcome::Failed {
            message: "No".into(),
            output: "why".into(),
        });
        agent_install(&h, arg("grok")).unwrap();
        let failed = AgentState::Failed {
            message: "No".into(),
            output: "why".into(),
        };
        let now = || of(&agents_setup(&h, NoArgs {}).unwrap(), "grok").1;
        until("failed", || now() == failed);
        mac.here.lock().unwrap().push("grok");
        assert_eq!(now(), AgentState::Found, "installed by hand since");
    }

    #[test]
    fn cancel_and_remove_stop_an_install() {
        for stop in [
            (|h, a| agent_install_cancel(h, a))
                as fn(&TestHost, AgentSetupArgs) -> Result<(), String>,
            |h, a| agent_remove(h, a).map(|_| ()),
        ] {
            let (h, mac) = setup(Some(&["codex"]));
            agent_install(&h, arg("codex")).unwrap();
            until("running", || *mac.installs.lock().unwrap() == 1);
            stop(&h, arg("codex")).unwrap();
            until("stopped", || {
                of(&agents_setup(&h, NoArgs {}).unwrap(), "codex").1 == AgentState::NotFound
            });
        }
    }

    #[test]
    fn unknown_agents_are_refused() {
        let (h, _) = setup(Some(&[]));
        assert!(agent_add(&h, arg("cursor")).is_err());
        assert!(agent_install(&h, arg("cursor")).is_err());
        assert!(agent_install_cancel(&h, arg("cursor")).is_err());
        assert!(agent_remove(&h, arg("../x")).is_err());
    }
}

#[test]
fn chat_copy_is_for_agents_of_the_same_workspace() {
    use crate::acp_runtime::{app::AppAcpSink, AcpRuntime, LaunchError};
    let (h, ..) = sim_agent("");
    let never =
        Arc::new(|_: &str, _: &std::path::Path, _: &str| Err(LaunchError::ClaudeNotInstalled));
    let sink = Arc::new(AppAcpSink(h.clone()));
    let rt = AcpRuntime::new(h.state.core.clone(), sink, never);
    assert!(h.state.acp.set(rt).is_ok());
    let (ws, _) = repo_workspace(&h);
    let (elsewhere, _) = repo_workspace(&h);
    let make = |ws: &str| {
        let args = json!({"workspaceId": ws, "kind": "acp"});
        dispatch(&h, "create_agent", args).unwrap()["id"].clone()
    };
    let (me, other, far) = (make(&ws), make(&ws), make(&elsewhere));
    let ask = |of: &Value, name: &str| {
        let args = json!({"agentId": me, "of": of, "name": name});
        dispatch(&h, "chat_copy", args).unwrap_err().message
    };
    assert!(ask(&far, "x").contains("another workspace"));
    assert!(ask(&json!("nope"), "x").contains("closed"));
    assert!(ask(&other, "../x").contains("not a file name"));
    // Nothing said yet: it can still be mentioned, and so asked.
    let args = json!({"agentId": me, "of": other, "name": "x"});
    let copy = dispatch(&h, "chat_copy", args).unwrap();
    let text = std::fs::read_to_string(copy.as_str().unwrap()).unwrap();
    assert!(text.ends_with("No messages yet.\n"), "{text}");
    // For an agent that isn't open yet, its workspace stands in for it.
    let first = |of: &Value| {
        dispatch(
            &h,
            "chat_copy",
            json!({"workspaceId": ws, "of": of, "name": "x"}),
        )
    };
    assert!(first(&other).is_ok());
    assert!(first(&far)
        .unwrap_err()
        .message
        .contains("another workspace"));
    let args = json!({"of": other, "name": "x"});
    assert!(dispatch(&h, "chat_copy", args).is_err());
    // A chat that is there but did not load is not called empty.
    let id = hmux_core::ids::AgentId(other.as_str().unwrap().into());
    let mut store = h.state.store.lock().unwrap();
    let info = store.agent_mut(&id).unwrap().acp.as_mut().unwrap();
    info.session_id = Some("sess-1".into());
    drop(store);
    assert!(ask(&other, "x").contains("no messages to read"));
}

#[test]
fn a_local_chat_is_never_copied() {
    let (h, ..) = sim_agent("");
    let (ws, _) = repo_workspace(&h);
    let ws = hmux_core::ids::WorkspaceId(ws);
    let spawn = |agent| h.state.spawn_acp_agent(&ws, None, agent).unwrap().0;
    let args = json!({"agentId": spawn("claude"), "of": spawn("local"), "name": "x"});
    let e = dispatch(&h, "chat_copy", args).unwrap_err().message;
    assert!(e.contains("stays on this Mac"), "{e}");
}

#[test]
fn local_has_no_sign_in() {
    let h = host();
    let (ws, _) = repo_workspace(&h);
    let args = json!({"workspaceId": ws, "acpAgent": "local"});
    let e = dispatch(&h, "acp_login", args).unwrap_err().message;
    assert!(e.contains("no sign-in"), "{e}");
}

/// [`host`] with a Claude runtime whose adapters never answer.
fn host_with_chats() -> TestHost {
    let h = host();
    let launcher: crate::acp_runtime::Launcher =
        Arc::new(|_: &str, _: &std::path::Path, _: &str| {
            Err(crate::acp_runtime::LaunchError::ClaudeNotInstalled)
        });
    let rt = crate::acp_runtime::AcpRuntime::new(
        h.state.core.clone(),
        Arc::new(crate::acp_runtime::app::AppAcpSink(h.clone())),
        launcher,
    );
    assert!(h.state.acp.set(rt).is_ok());
    h
}

fn studio() -> Value {
    json!({"appId": "app-1", "name": "Studio"})
}

fn new_chat(h: &TestHost, extra: Value) -> Result<Value, ApiError> {
    let mut args = json!({"workspaceId": first_ws_id(h), "kind": "acp", "acpAgent": "claude"});
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    dispatch(h, "create_agent", args)
}

#[test]
fn run_on_survives_a_reload() {
    let h = host();
    let agent = new_chat(&h, json!({"runOn": studio()})).unwrap();
    assert_eq!(agent["runOn"], studio());
    let id = agent["id"].as_str().unwrap();
    let again = Store::load(&h.state.core.paths.store).unwrap();
    let info = again.agent(&hmux_core::ids::AgentId(id.into())).unwrap();
    let run_on = info.acp.as_ref().unwrap().run_on.clone().unwrap();
    assert_eq!(
        (run_on.app_id.as_str(), run_on.name.as_str()),
        ("app-1", "Studio")
    );
    // A tab without it says nothing.
    assert_eq!(new_chat(&h, json!({})).unwrap().get("runOn"), None);
}

/// The app's own New tab names no agent for Claude.
#[test]
fn run_on_takes_a_chat_that_names_no_agent() {
    let h = host();
    let agent = new_chat(&h, json!({"acpAgent": null, "runOn": studio()})).unwrap();
    assert_eq!(agent["runOn"], studio());
    assert_eq!(agent["acpAgent"], "claude");
}

#[test]
fn run_on_is_refused_for_codex() {
    let h = host();
    let before = dispatch(&h, "get_state", json!({})).unwrap();
    for extra in [
        json!({"acpAgent": "codex"}),
        json!({"kind": "claude"}),
        json!({"kind": "shell", "acpAgent": null}),
    ] {
        let mut args = extra.clone();
        args["runOn"] = studio();
        let err = new_chat(&h, args).unwrap_err();
        assert!(err.message.contains("Claude chat"), "{extra}: {err:?}");
    }
    assert_eq!(dispatch(&h, "get_state", json!({})).unwrap(), before);
}

#[test]
fn run_on_takes_a_plain_app_id_and_a_short_name() {
    let h = host();
    let long = "x".repeat(65);
    for (app_id, name) in [
        ("", "Studio"),
        ("a/b", "Studio"),
        (long.as_str(), "Studio"),
        ("app-1", "  "),
        ("app-1", "\u{7}\n"),
    ] {
        let run_on = json!({"appId": app_id, "name": name});
        assert!(
            new_chat(&h, json!({"runOn": run_on.clone()})).is_err(),
            "{run_on}"
        );
    }
    let run_on = json!({"appId": "app-1", "name": format!(" Sam's\nMac {long}")});
    let agent = new_chat(&h, json!({"runOn": run_on})).unwrap();
    let name = agent["runOn"]["name"].as_str().unwrap();
    assert_eq!(name, format!("Sam'sMac {}", "x".repeat(55)));
}

#[test]
fn tickets_reviewers_and_planners_never_get_run_on() {
    use crate::acp_runtime::subagents::StartPicks;
    use crate::tickets::host::{AppTicketHost, TicketHost};
    let h = host_with_chats();
    let lead = new_chat(&h, json!({"runOn": studio()})).unwrap();
    let lead = lead["id"].as_str().unwrap();
    let project = first_ws_id(&h);
    let cwd = h._dir.path();
    let cfg = Default::default();
    let tickets = AppTicketHost::new(h.clone());
    let made = [
        tickets
            .create_ticket_tab(&project, "T-1 Fix", "T-1", cwd, &cfg)
            .unwrap(),
        tickets
            .create_reviewer_tab(&project, "Review", cwd, &cfg, lead)
            .unwrap(),
        tickets
            .create_planner_tab(
                &project,
                "Plan",
                cwd,
                "T-1",
                StartPicks {
                    mode: None,
                    model: None,
                    effort: None,
                },
            )
            .unwrap(),
    ];
    let store = lock(&h.state.store);
    let mut ticket_of = Vec::new();
    for id in made {
        let a = store.agent(&hmux_core::ids::AgentId(id)).unwrap();
        assert_eq!(a.acp.as_ref().unwrap().run_on, None);
        ticket_of.push(crate::dto::AgentDto::from(a).ticket_of);
    }
    assert_eq!(ticket_of, [Some("T-1".to_string()), None, None]);
}

#[test]
fn claude_wanted_and_claude_here_failed_take_the_apps_words_for_run_on() {
    let h = host_with_chats();
    assert_eq!(
        dispatch(&h, "claude_wanted", json!({"appId": "app-1"})).unwrap(),
        json!([])
    );
    for reason in ["not_installed", "crashed"] {
        let args = json!({"agentId": "gone", "reason": reason});
        assert_eq!(
            dispatch(&h, "claude_here_failed", args).unwrap(),
            Value::Null
        );
    }
    let args = json!({"agentId": "gone", "reason": "my account is sam"});
    assert_eq!(
        dispatch(&h, "claude_here_failed", args).unwrap_err().code,
        "invalid_args"
    );
}

#[test]
fn claude_here_reload_takes_the_apps_id() {
    let h = host_with_chats();
    assert_eq!(
        dispatch(&h, "claude_here_reload", json!({"appId": "app-1"})).unwrap(),
        Value::Null
    );
}

#[test]
fn an_account_change_here_is_told_to_the_clients() {
    let h = host_with_chats();
    let who = (true, Some("new@example.com".to_string()), None);
    assert!(crate::api::account_seen(&h, &who));
    assert_eq!(emitted(&h, "claude-account-changed"), 1);
}

#[test]
fn set_agent_job_is_the_owners_choice_over_the_leads() {
    use hmux_core::job::Job;
    let h = host();
    let (lead, mate) = {
        let mut store = lock(&h.state.store);
        let ws = store.workspaces[0].id.clone();
        let lead = store.add_acp_agent(&ws, None, "claude").unwrap();
        let mate = store.add_acp_subagent(&ws, &lead, "alpha").unwrap();
        let info = store.agent_mut(&mate).unwrap().acp.as_mut().unwrap();
        info.teammate = true;
        info.job = Some(Job::Backend);
        (lead.0, mate.0)
    };
    let set =
        |id: &str, job: Value| dispatch(&h, "set_agent_job", json!({"agentId": id, "job": job}));
    let dto = set(&mate, json!("docs")).unwrap();
    assert_eq!(dto["job"], "docs");
    assert_eq!(dto["teammate"], true);
    let events = h.events.lock().unwrap().clone();
    assert!(events
        .iter()
        .any(|(e, v)| e == "agent-updated" && v["agentId"] == mate));
    assert!(events
        .iter()
        .any(|(e, v)| e == "acp-subagents" && v["agentId"] == lead));
    assert_eq!(set(&mate, Value::Null).unwrap()["job"], "backend");
    assert!(set(&lead, json!("docs")).is_err(), "not a teammate");
    assert!(lock(&h.state.store)
        .agent(&hmux_core::ids::AgentId(lead.clone()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .owner_job
        .is_none());
}

#[test]
fn new_agent_look_is_one_nobody_on_the_team_has() {
    let h = host();
    let (lead, mate) = {
        let mut store = lock(&h.state.store);
        let ws = store.workspaces[0].id.clone();
        let lead = store.add_acp_agent(&ws, None, "claude").unwrap();
        // The team has every character but the last.
        let mut last = None;
        let looks = hmux_core::look::LOOKS;
        for look in &looks[..looks.len() - 1] {
            let id = store.add_acp_subagent(&ws, &lead, "alpha").unwrap();
            let info = store.agent_mut(&id).unwrap().acp.as_mut().unwrap();
            info.teammate = true;
            info.look = Some(look.to_string());
            last = Some(id);
        }
        (lead.0, last.unwrap().0)
    };
    let new = |id: &str| dispatch(&h, "new_agent_look", json!({"agentId": id}));
    let look = new(&mate).unwrap()["look"].clone();
    assert_eq!(look, *hmux_core::look::LOOKS.last().unwrap());
    assert_eq!(emitted(&h, "acp-subagents"), 1);
    let saved = lock(&h.state.store)
        .agent(&hmux_core::ids::AgentId(mate))
        .and_then(|a| a.acp.as_ref())
        .and_then(|i| i.look.clone());
    assert_eq!(saved.as_deref(), look.as_str());
    assert!(new(&lead).is_err(), "not a teammate");
}

#[test]
fn a_ticket_moves_between_two_hosts_with_only_json_between_them() {
    let (mac, devbox) = (host_with_board(), host_with_board());
    let t = dispatch(
        &mac,
        "ticket_create",
        json!({"workspaceId": "p", "title": "Ship it", "description": "d", "acceptance": "a", "draft": true}),
    )
    .unwrap();
    let pkg = dispatch(
        &mac,
        "ticket_move_out",
        json!({"workspaceId": "p", "id": t["id"], "machine": "devbox"}),
    )
    .unwrap();
    let key = pkg["key"].clone();
    let rows = dispatch(&mac, "ticket_moves", json!({"workspaceId": "p"})).unwrap();
    assert_eq!(rows[0]["status"], "held");
    let put =
        json!({"workspaceId": "p", "key": key, "n": 1, "file": {"name": "a.png", "data": "cG5n"}});
    dispatch(&devbox, "ticket_move_put", put).unwrap();
    // No screenshot: nothing to fetch.
    let one = json!({"workspaceId": "p", "key": key, "n": 1});
    dispatch(&mac, "ticket_move_file", one).unwrap_err();
    let id = dispatch(
        &devbox,
        "ticket_move_in",
        json!({"workspaceId": "p", "machine": "This Mac", "package": pkg}),
    )
    .unwrap();
    for (host, end) in [(&mac, "remove"), (&devbox, "settle")] {
        dispatch(
            host,
            "ticket_move_end",
            json!({"workspaceId": "p", "key": key, "end": end}),
        )
        .unwrap();
    }
    let board = |h| dispatch(h, "board_state", json!({"workspaceId": "p"})).unwrap();
    assert!(board(&mac)["tickets"].as_array().unwrap().is_empty());
    assert_eq!(board(&devbox)["tickets"][0]["title"], "Ship it");
    assert_eq!(board(&devbox)["tickets"][0]["id"], id);
}

#[test]
fn board_numbers_reads_raises_and_never_lowers() {
    let h = host_with_board();
    let numbers = |at: Value| {
        dispatch(
            &h,
            "board_numbers",
            json!({"workspaceId": "p", "atLeast": at}),
        )
        .unwrap()
    };
    let read = dispatch(&h, "board_numbers", json!({"workspaceId": "p"})).unwrap();
    assert_eq!(read, 1);
    assert_eq!(numbers(json!(1000)), 1000);
    assert_eq!(numbers(json!(7)), 1000);
}

/// Saved servers whose connections are never made.
fn with_servers(h: &TestHost) {
    use crate::servers::{Servers, Ssh, Timing};
    let ssh = Ssh {
        // Ends at once; the tab stays as it was, for nothing looks at it here.
        program: "true".into(),
        run: Arc::new(|_, _| Ok((255, "x: Permission denied (password).".into()))),
    };
    let dir = &h.state.paths.data_dir;
    let events = h.events.clone();
    let s = Servers::start(dir, ssh, Timing::default(), true, move || {
        let event = (crate::servers::EVENT.into(), json!({}));
        events.lock().unwrap().push(event);
    });
    assert!(h.state.servers.set(s).is_ok());
}

fn server_input(name: &str, address: &str) -> Value {
    json!({"name": name, "address": address, "stayConnected": "afterFirstUse"})
}

#[test]
fn servers_are_empty_on_a_machine_without_them() {
    let h = host();
    assert_eq!(
        dispatch(&h, "servers_list", json!({})).unwrap(),
        json!({"servers": [], "available": []})
    );
    let input = server_input("a", "a");
    let err = dispatch(&h, "servers_add", json!({ "input": input })).unwrap_err();
    assert_eq!(err.message, "Servers are not available here.");
}

#[test]
fn available_leaves_out_saved_hosts() {
    let h = host();
    with_servers(&h);
    let input = server_input("Database", "me@db");
    dispatch(&h, "servers_add", json!({ "input": input })).unwrap();
    let saved = h.state.servers.get().unwrap().list().all();
    let hosts = vec!["web".to_string(), "db".to_string()];
    assert_eq!(super::servers::not_saved(hosts, &saved), ["web"]);
}

#[test]
fn a_new_address_keeps_the_tabs_and_removing_closes_them() {
    let h = host();
    with_servers(&h);
    let ws = dispatch(&h, "get_state", json!({})).unwrap()["workspaces"][0]["id"].clone();
    let args = json!({"input": server_input("web-1", "web")});
    let id = dispatch(&h, "servers_add", args).unwrap()["id"].clone();
    assert!(emitted(&h, "servers-changed") > 0);
    let args = json!({"workspaceId": ws, "id": id});
    let tab = dispatch(&h, "servers_open", args).unwrap();
    assert_eq!(tab["name"], "web-1");
    assert_eq!(tab["server"], json!({"id": id}));

    let args = json!({"id": id, "input": server_input("web-1", "other")});
    dispatch(&h, "servers_edit", args).unwrap();
    let agents = |h: &TestHost| {
        dispatch(h, "get_state", json!({})).unwrap()["workspaces"][0]["agents"].clone()
    };
    assert_eq!(agents(&h)[0]["status"], "stopped");
    let list = dispatch(&h, "servers_list", json!({})).unwrap();
    assert_eq!(list["servers"][0]["host"], "other");
    assert_eq!(list["servers"][0]["openTabs"], 0);
    assert_eq!(list["servers"][0]["state"], json!({"kind": "idle"}));

    dispatch(&h, "servers_remove", json!({ "id": id })).unwrap();
    assert_eq!(agents(&h), json!([]));
    let list = dispatch(&h, "servers_list", json!({})).unwrap();
    assert_eq!(list["servers"], json!([]));
}

mod waiting_plans {
    use super::*;
    use crate::acp_runtime::app::AppAcpSink;
    use crate::acp_runtime::tests::{launcher, Fake, Script};
    use crate::acp_runtime::TicketTools;
    use crate::acp_runtime::{AcpRuntime, AcpTabState, LaunchError, Launcher, Spawned};
    use crate::tickets::autoplan::Phase;
    use crate::tickets::db::Db;
    use crate::tickets::engine::AgentEvent;
    use crate::tickets::fake_host::{FakeHost, HostCall};
    use crate::tickets::host::AppTicketHost;
    use crate::tickets::{CreatedBy, NewTicket, PlanStep, StepStatus, TicketKind};
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

    struct Board {
        h: TestHost,
        agents: Arc<FakeHost>,
        eng: TicketEngine,
        /// Two workspaces, each with its own folder.
        ws: [String; 2],
        _dirs: tempfile::TempDir,
    }

    fn git_repo(dir: &std::path::Path) {
        std::fs::create_dir_all(dir).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["commit", "-q", "--allow-empty", "-m", "init"],
        ] {
            let st = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .status()
                .unwrap();
            assert!(st.success(), "git {args:?}");
        }
    }

    fn board() -> Board {
        let dirs = tempfile::tempdir().unwrap();
        let (one, two) = (dirs.path().join("one"), dirs.path().join("two"));
        git_repo(&one);
        git_repo(&two);
        let agents = Arc::new(FakeHost::new(Some(one.clone()), dirs.path().join("wt")));
        let db = Db::open(&dirs.path().join("board.db")).unwrap();
        let eng = TicketEngine::new(db, agents.clone());
        let mut h = host();
        h.engine = Some(eng.clone());
        let ws = {
            let mut store = crate::app_state::lock(&h.state.core.store);
            [("one", &one), ("two", &two)]
                .map(|(name, dir)| store.add_workspace(name, dir).unwrap().0 .0)
        };
        Board {
            h,
            agents,
            eng,
            ws,
            _dirs: dirs,
        }
    }

    impl Board {
        /// A Backlog ticket with its planner at work, and the planner's id.
        fn planned(&self, ws: usize, by: CreatedBy, title: &str) -> (u32, String) {
            let ws = &self.ws[ws];
            let id = self
                .eng
                .create(
                    ws,
                    NewTicket {
                        title: title.into(),
                        description: "d".into(),
                        acceptance: String::new(),
                        created_by: by,
                        proposed: false,
                        screenshots: Vec::new(),
                        starts_after: Vec::new(),
                        kind: TicketKind::Task,
                        parent_id: None,
                    },
                )
                .unwrap()
                .id;
            self.eng.idle();
            let agent = self.eng.with_db(|db| db.plan_agent(ws, id)).unwrap();
            (id, agent.expect("no planner"))
        }

        fn ask(&self, agent: &str, question: &str) {
            let args = json!({
                "question": question,
                "detail": "Why it matters.",
                "choices": [
                    {"name": "SQLite (recommended)", "line": "One file."},
                    {"name": "JSON", "line": "No queries."},
                ],
                "level": 11,
                "must_ask_reason": "money",
                "effects": "a new file",
            });
            self.eng.plan_call(agent, "plan_ask", &args).unwrap();
            self.eng.idle();
        }

        /// A reviewer's ticket with a finished plan: it waits for approval.
        fn ready(&self, ws: usize, title: &str) -> (u32, String) {
            let (id, agent) = self.planned(ws, CreatedBy::Reviewer(9), title);
            self.save_design(ws, id, "Add a Stop row.");
            self.end_turn(&agent);
            (id, agent)
        }

        fn save_design(&self, ws: usize, id: u32, design: &str) {
            let step = PlanStep {
                n: 1,
                title: "Add the row".into(),
                files: Vec::new(),
                new_files: Vec::new(),
                change: "c".into(),
                check: "k".into(),
                sub: None,
                status: StepStatus::Todo,
                note: String::new(),
            };
            self.eng
                .with_db(|db| {
                    db.set_design(&self.ws[ws], id, design)?;
                    db.set_plan(&self.ws[ws], id, &[step])
                })
                .unwrap();
        }

        fn end_turn(&self, agent: &str) {
            self.eng.on_agent_event(agent, AgentEvent::TurnEnded);
            self.eng.idle();
        }

        fn list(&self) -> Vec<Value> {
            let v = dispatch(&self.h, "open_questions", json!({})).unwrap();
            v.as_array().unwrap().clone()
        }

        fn keys(&self) -> Vec<String> {
            let list = self.list();
            list.iter()
                .map(|q| q["key"].as_str().unwrap().to_string())
                .collect()
        }

        fn answer(&self, key: &str, reply: Value) -> bool {
            let v = dispatch(
                &self.h,
                "answer_open_question",
                json!({"key": key, "reply": reply}),
            )
            .unwrap();
            self.eng.idle();
            v["answered"].as_bool().unwrap()
        }

        fn prompts(&self, agent: &str) -> Vec<String> {
            self.agents
                .calls()
                .into_iter()
                .filter_map(|c| match c {
                    HostCall::Prompt { agent: a, text, .. } if a == agent => Some(text),
                    _ => None,
                })
                .collect()
        }

        fn phase(&self, ws: usize, id: u32) -> Phase {
            let a = self.eng.with_db(|db| db.auto_plan(&self.ws[ws], id));
            a.unwrap().unwrap().phase
        }
    }

    /// What phone alerts tell waits apart by, so a restart alerts nothing again.
    fn lasting(h: &TestHost) -> Vec<String> {
        let open = open_questions(h, NoArgs {}).unwrap();
        open.into_iter().map(|q| q.lasting).collect()
    }

    #[test]
    fn a_wait_is_the_same_wait_after_a_restart() {
        let mut b = board();
        let (_, agent) = b.planned(0, CreatedBy::Chat, "Keep a log");
        b.ask(&agent, "Where?");
        b.ready(1, "Show uptime");
        let before = lasting(&b.h);
        assert_eq!(before.len(), 2);
        let db = Db::open(&b._dirs.path().join("board.db")).unwrap();
        let eng = TicketEngine::new(db, b.agents.clone());
        eng.reconcile_all();
        eng.idle();
        b.h.engine = Some(eng);
        assert_eq!(lasting(&b.h), before);
    }

    #[test]
    fn a_planning_question_is_listed_with_its_choices_in_any_workspace() {
        let b = board();
        let (_, one) = b.planned(0, CreatedBy::Chat, "Keep a log");
        let (t, two) = b.planned(1, CreatedBy::Chat, "Sort by name");
        assert!(b.list().is_empty(), "a planner at work asks nothing");
        b.ask(&one, "Where is the log kept?");
        b.ask(&two, "Which order?");
        let list = b.list();
        assert_eq!(list.len(), 2);
        let q = list.iter().find(|q| q["workspaceName"] == "two").unwrap();
        assert_eq!(q["kind"], "question");
        assert_eq!(q["message"], "Which order?");
        assert_eq!(q["ticketId"], t);
        assert_eq!(q["ticketTitle"], "Sort by name");
        assert_eq!(q["from"], format!("T-{t}"));
        assert!(q["mustAsk"].is_string(), "{q}");
        assert_eq!(
            q["fields"],
            json!([
                {"key": "q0", "title": null, "description": "Why it matters.", "kind": "single",
                 "options": [
                    {"value": "0", "title": "SQLite (recommended)", "description": "One file.", "preview": null},
                    {"value": "1", "title": "JSON", "description": "No queries.", "preview": null},
                 ]},
                {"key": "own0", "title": "Other", "description": null, "kind": "text"},
            ])
        );
    }

    #[test]
    fn a_pick_reaches_the_planner_once_and_the_question_leaves() {
        let b = board();
        let (t, agent) = b.planned(1, CreatedBy::Chat, "Keep a log");
        b.ask(&agent, "Where?");
        let key = b.keys().remove(0);
        let before = b.prompts(&agent).len();
        let pick = json!({"type": "fields", "content": {"q0": "0"}});
        assert!(b.answer(&key, pick.clone()));
        assert_eq!(b.prompts(&agent)[before..], ["SQLite".to_string()]);
        assert_eq!(b.phase(1, t), Phase::Running);
        assert!(b.list().is_empty());
        assert!(!b.answer(&key, pick.clone()), "already answered");
        assert_eq!(b.prompts(&agent).len(), before + 1, "nothing was sent");
        // A new question is another wait.
        b.ask(&agent, "Where?");
        assert_ne!(b.keys()[0], key);
        assert!(!b.answer(&key, pick));
    }

    #[test]
    fn a_typed_answer_and_a_skip_reach_the_planner() {
        let b = board();
        for (ws, reply, said) in [
            (
                0,
                json!({"type": "fields", "content": {"own0": " In /tmp "}}),
                "In /tmp",
            ),
            (1, json!({"type": "skip"}), "Go with your own pick."),
        ] {
            let (_, agent) = b.planned(ws, CreatedBy::Chat, "Keep a log");
            b.ask(&agent, "Where?");
            assert!(b.answer(&b.keys()[0], reply));
            assert_eq!(b.prompts(&agent).last().unwrap(), said);
        }
    }

    #[test]
    fn a_question_answered_on_the_mac_leaves_the_list() {
        let b = board();
        let (_, agent) = b.planned(0, CreatedBy::Chat, "Keep a log");
        b.ask(&agent, "Where?");
        let key = b.keys().remove(0);
        b.eng.on_owner_message(&agent, "In a file.");
        assert!(b.list().is_empty());
        assert!(!b.answer(&key, json!({"type": "skip"})));
    }

    #[test]
    fn a_plan_waiting_for_approval_is_listed_with_why_and_the_plan() {
        let b = board();
        let (a, _) = b.ready(0, "Stop dead services");
        let (c, _) = b.ready(1, "Show uptime");
        let list = b.list();
        assert_eq!(list.len(), 2, "{list:?}");
        let q = list.iter().find(|q| q["workspaceName"] == "two").unwrap();
        assert_eq!(q["kind"], "ticket");
        assert_eq!(q["planApproval"], true);
        assert_eq!(q["approval"], true);
        // Old apps then never offer Approve from one line.
        assert_eq!(q["planChange"], true);
        assert_eq!(q["ticketId"], c);
        assert_eq!(q["ticketTitle"], "Show uptime");
        assert_eq!(
            q["question"],
            "A reviewer raised this ticket, so it waits for you."
        );
        assert_eq!(
            q["detail"],
            "Show uptime\n\nAdd a Stop row.\n\nSteps\n1. Add the row"
        );
        assert!(a > 0);
        assert_eq!(b.keys(), b.keys(), "one wait, one key");
    }

    #[test]
    fn tickets_that_do_not_need_the_owner_are_not_listed() {
        let b = board();
        // At work with its planner.
        b.planned(0, CreatedBy::Chat, "Planning");
        let (t, agent) = b.ready(1, "Waiting");
        assert_eq!(b.list().len(), 1);
        // Its planner is revising it.
        b.agents.set_busy(&agent, true);
        assert!(b.list().is_empty());
        b.agents.set_busy(&agent, false);
        for phase in [Phase::Queued, Phase::Checking, Phase::Manual, Phase::Done] {
            b.eng
                .with_db(|db| {
                    let mut a = db.auto_plan(&b.ws[1], t)?.unwrap();
                    a.phase = phase;
                    db.set_auto_plan(&b.ws[1], t, &a)
                })
                .unwrap();
            assert!(b.list().is_empty(), "{phase:?}");
        }
    }

    #[test]
    fn approve_starts_the_ticket_and_a_second_approve_does_nothing() {
        let b = board();
        let (t, _) = b.ready(1, "Stop dead services");
        let key = b.keys().remove(0);
        assert!(b.answer(&key, json!({"type": "approve"})));
        let ticket = b.eng.with_db(|db| db.ticket(&b.ws[1], t)).unwrap().unwrap();
        assert!(ticket.plan_approved_ms.is_some());
        assert!(b.list().iter().all(|q| q["planApproval"] != true));
        assert!(!b.answer(&key, json!({"type": "approve"})));
    }

    #[test]
    fn a_revised_plan_is_not_approved_by_the_old_key() {
        let b = board();
        let (t, agent) = b.ready(0, "Stop dead services");
        let old = b.keys().remove(0);
        b.save_design(0, t, "Another design.");
        let before = b.prompts(&agent).len();
        assert!(!b.answer(&old, json!({"type": "approve"})));
        assert!(!b.answer(&old, json!({"type": "changes", "text": "no"})));
        assert_eq!(b.prompts(&agent).len(), before);
        assert_ne!(b.keys()[0], old);
        assert_eq!(b.phase(0, t), Phase::Ready);
    }

    /// The plan was revised: `old` answers nothing and approves nothing.
    fn assert_stale(b: &Board, ws: usize, id: u32, agent: &str, old: &str) {
        let before = b.prompts(agent).len();
        assert!(!b.answer(old, json!({"type": "approve"})));
        assert!(!b.answer(old, json!({"type": "changes", "text": "no"})));
        assert_eq!(b.prompts(agent).len(), before, "nothing was sent");
        let t = b.eng.with_db(|db| db.ticket(&b.ws[ws], id)).unwrap();
        assert!(t.unwrap().plan_approved_ms.is_none());
    }

    #[test]
    fn a_plan_revised_only_in_its_acceptance_is_not_approved_by_the_old_key() {
        let b = board();
        let (t, agent) = b.ready(0, "Stop dead services");
        let old = b.keys().remove(0);
        let args = json!({"acceptance": "- one more criterion"});
        b.eng
            .plan_call(&agent, "plan_ticket_get", &json!({}))
            .unwrap();
        b.eng
            .plan_call(&agent, "plan_ticket_update", &args)
            .unwrap();
        b.end_turn(&agent);
        assert_stale(&b, 0, t, &agent, &old);
        assert_ne!(b.keys(), [old]);
    }

    #[test]
    fn an_epic_whose_sub_task_changed_is_not_approved_by_the_old_key() {
        let b = board();
        let ws = &b.ws[1];
        let new = |title: &str, kind, parent_id| NewTicket {
            title: title.into(),
            description: "d".into(),
            acceptance: String::new(),
            created_by: CreatedBy::Reviewer(9),
            proposed: false,
            screenshots: Vec::new(),
            starts_after: Vec::new(),
            kind,
            parent_id,
        };
        let epic = b.eng.create(ws, new("Epic", TicketKind::Epic, None));
        let epic = epic.unwrap().id;
        b.eng.idle();
        let agent = b.eng.with_db(|db| db.plan_agent(ws, epic)).unwrap();
        let agent = agent.expect("no planner");
        let sub = b.eng.create(ws, new("Part", TicketKind::Task, Some(epic)));
        let sub = sub.unwrap().id;
        b.save_design(1, epic, "Two parts.");
        b.eng
            .with_db(|db| {
                let mut plan = db.ticket(ws, epic)?.unwrap().plan;
                plan[0].sub = Some(sub);
                db.set_plan(ws, epic, &plan)
            })
            .unwrap();
        b.end_turn(&agent);
        let old = b.keys().remove(0);
        crate::tickets::plan::plan_ticket_update(
            &b.eng,
            ws,
            sub,
            None,
            Some("Something else.".into()),
            None,
        )
        .unwrap();
        b.eng.idle();
        assert_stale(&b, 1, epic, &agent, &old);
        assert_ne!(b.keys(), [old]);
    }

    #[test]
    fn request_changes_sends_the_text_to_the_planner_and_parks() {
        let b = board();
        let (t, agent) = b.ready(0, "Stop dead services");
        let key = b.keys().remove(0);
        assert!(b.answer(&key, json!({"type": "changes", "text": "Smaller."})));
        assert_eq!(b.prompts(&agent).last().unwrap(), "Smaller.");
        let ticket = b.eng.with_db(|db| db.ticket(&b.ws[0], t)).unwrap().unwrap();
        assert!(ticket.proposed, "as the ticket page does");
        assert!(ticket.plan_approved_ms.is_none());
    }

    /// The real ticket host and chat runtime, on a scripted adapter.
    struct Real {
        b: Board,
        rt: AcpRuntime,
        adapter: Fake,
        /// New adapters fail to start.
        broken: Arc<AtomicBool>,
        /// New adapters start and never answer.
        mute: Arc<AtomicBool>,
    }

    fn real() -> Real {
        let dirs = tempfile::tempdir().unwrap();
        let (one, two) = (dirs.path().join("one"), dirs.path().join("two"));
        git_repo(&one);
        git_repo(&two);
        let mut h = host_with(|c| c.local_server = true);
        let (scripted, adapter) = launcher(Script::default());
        let broken = Arc::new(AtomicBool::new(false));
        let mute = Arc::new(AtomicBool::new(false));
        let (fails, silent) = (broken.clone(), mute.clone());
        let held = Mutex::new(Vec::new());
        let l: Launcher = Arc::new(move |agent, cwd, acp| {
            if fails.load(SeqCst) {
                return Err(LaunchError::AdapterMissing("gone".into()));
            }
            if silent.load(SeqCst) {
                let (stdin_end, stdin) = std::io::pipe().unwrap();
                let (stdout, stdout_end) = std::io::pipe().unwrap();
                let (stderr, stderr_end) = std::io::pipe().unwrap();
                // Kept open: the adapter is there and says nothing.
                held.lock()
                    .unwrap()
                    .push((stdin_end, stdout_end, stderr_end));
                return Ok(Spawned {
                    stdin: Box::new(stdin),
                    stdout: Box::new(stdout),
                    stderr: Box::new(stderr),
                    kill: Box::new(|| {}),
                    persistent: false,
                    host_pid: 0,
                });
            }
            scripted(agent, cwd, acp)
        });
        let sink = Arc::new(AppAcpSink(h.clone()));
        let rt = AcpRuntime::new(h.state.core.clone(), sink, l);
        assert!(h.state.acp.set(rt.clone()).is_ok());
        let db = Db::open(&dirs.path().join("board.db")).unwrap();
        let eng = TicketEngine::new(db, Arc::new(AppTicketHost::new(h.clone())));
        h.engine = Some(eng.clone());
        let ws = {
            let mut store = crate::app_state::lock(&h.state.core.store);
            [("one", &one), ("two", &two)].map(|(name, dir)| {
                let id = store.add_workspace(name, dir).unwrap().0;
                store.workspace_mut(&id).unwrap().trusted = true;
                id.0
            })
        };
        let b = Board {
            h,
            agents: Arc::new(FakeHost::new(None, dirs.path().join("unused"))),
            eng,
            ws,
            _dirs: dirs,
        };
        Real {
            b,
            rt,
            adapter,
            broken,
            mute,
        }
    }

    impl Real {
        fn until(&self, what: &str, f: impl Fn() -> bool) {
            let start = std::time::Instant::now();
            while !f() {
                assert!(start.elapsed().as_secs() < 5, "timed out: {what}");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        fn idle(&self, agent: &str) {
            self.until("planner idle", || {
                self.rt.state(agent) == AcpTabState::Ready
            });
        }

        fn delivered(&self, text: &str) {
            self.until(text, || {
                let seen = self.adapter.seen.lock().unwrap();
                seen.prompt_texts.iter().any(|t| t.contains(text))
            });
        }

        fn refused(&self, key: &str, reply: Value) {
            let args = json!({"key": key, "reply": reply});
            assert!(dispatch(&self.b.h, "answer_open_question", args).is_err());
        }

        fn ticket(&self, ws: usize, id: u32) -> crate::tickets::Ticket {
            let t = self.b.eng.with_db(|db| db.ticket(&self.b.ws[ws], id));
            t.unwrap().unwrap()
        }

        fn answers(&self, ws: usize, id: u32) -> usize {
            let events = self.b.eng.with_db(|db| db.events(&self.b.ws[ws], id));
            let events = events.unwrap();
            events.iter().filter(|e| e.kind == "plan_answer").count()
        }
    }

    fn pick() -> Value {
        json!({"type": "fields", "content": {"q0": "0"}})
    }

    #[test]
    fn an_answer_reaches_a_planner_held_since_a_stop() {
        let r = real();
        let (t, agent) = r.b.planned(0, CreatedBy::Chat, "Keep a log");
        r.idle(&agent);
        r.b.ask(&agent, "Where?");
        crate::stop_all::stop_all(&r.b.h).unwrap();
        let key = r.b.keys().remove(0);
        // Still stopped: refused, and nothing is recorded.
        r.refused(&key, pick());
        assert_eq!(r.b.keys(), std::slice::from_ref(&key));
        assert_eq!(r.answers(0, t), 0);
        crate::stop_all::reopened(&r.b.h).unwrap();
        assert!(r.b.h.state.core.holds_agent(&agent));
        assert!(r.b.answer(&key, pick()));
        r.delivered("SQLite");
    }

    #[test]
    fn request_changes_while_stopped_leaves_the_ticket_as_it_was() {
        let r = real();
        let (t, agent) = r.b.ready(1, "Show uptime");
        r.idle(&agent);
        crate::stop_all::stop_all(&r.b.h).unwrap();
        let key = r.b.keys().remove(0);
        r.refused(&key, json!({"type": "changes", "text": "Smaller."}));
        assert!(!r.ticket(1, t).proposed);
        assert_eq!(r.b.keys(), [key]);
    }

    #[test]
    fn a_planner_that_crashed_still_gets_answers_and_changes() {
        let r = real();
        r.broken.store(true, SeqCst);
        let (_, one) = r.b.planned(0, CreatedBy::Chat, "Keep a log");
        let (_, two) = r.b.ready(1, "Show uptime");
        for agent in [&one, &two] {
            assert!(matches!(r.rt.state(agent), AcpTabState::Crashed { .. }));
        }
        r.b.ask(&one, "Where?");
        r.broken.store(false, SeqCst);
        for key in r.b.keys() {
            let reply = match key.starts_with("plan:") {
                true => pick(),
                false => json!({"type": "changes", "text": "Smaller."}),
            };
            assert!(r.b.answer(&key, reply));
        }
        r.delivered("SQLite");
        r.delivered("Smaller.");
    }

    #[test]
    fn a_plan_is_not_approvable_while_its_planner_starts_on_the_changes() {
        let r = real();
        let (t, agent) = r.b.ready(0, "Stop dead services");
        r.idle(&agent);
        r.rt.stop(&agent);
        r.mute.store(true, SeqCst);
        let key = r.b.keys().remove(0);
        let changes = json!({"type": "changes", "text": "Smaller."});
        assert!(r.b.answer(&key, changes.clone()));
        assert_eq!(r.rt.state(&agent), AcpTabState::Starting);
        assert!(r.b.list().is_empty());
        assert!(!r.b.answer(&key, json!({"type": "approve"})));
        assert!(!r.b.answer(&key, changes));
        assert!(r.ticket(0, t).plan_approved_ms.is_none());
    }

    #[test]
    fn a_plan_stays_listed_while_its_chat_is_only_opened() {
        let r = real();
        let (_, agent) = r.b.ready(0, "Stop dead services");
        r.idle(&agent);
        r.rt.stop(&agent);
        r.mute.store(true, SeqCst);
        assert!(r.rt.resume(&agent));
        assert_eq!(r.rt.state(&agent), AcpTabState::Starting);
        assert_eq!(r.b.keys().len(), 1);
    }
}

/// [`host`] whose store saves fail as on a full disk.
fn host_disk_full() -> TestHost {
    let h = host();
    h.state
        .store
        .lock()
        .unwrap()
        .fail_saves(Some(std::io::ErrorKind::StorageFull));
    h
}

fn saved_agents(h: &TestHost) -> usize {
    let s = Store::load(&h.state.paths.store).unwrap();
    s.workspaces.iter().map(|w| w.agents.len()).sum()
}

#[test]
fn a_terminal_opens_and_runs_while_saving_fails() {
    let h = host_disk_full();
    let ws = first_ws_id(&h);
    let a = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "kind": "shell", "name": "sh"}),
    )
    .expect("opens although nothing can be saved");
    let id = a["id"].as_str().unwrap().to_string();
    let session = {
        let store = h.state.store.lock().unwrap();
        store
            .agent(&hmux_core::ids::AgentId(id.clone()))
            .unwrap()
            .session
            .clone()
    };
    assert!(
        h.state.tmux.has_session(&session).unwrap(),
        "its shell runs"
    );
    let st = dispatch(&h, "get_state", json!({})).unwrap();
    assert_eq!(st["unsaved"], true);
    let agents = st["workspaces"][0]["agents"].as_array().unwrap();
    assert!(agents.iter().any(|x| x["id"] == id.as_str()));
    assert_eq!(saved_agents(&h), 0);
}

#[test]
fn rename_select_stop_restart_and_close_work_too() {
    let h = host_disk_full();
    let ws = first_ws_id(&h);
    let id = dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "kind": "shell", "name": "sh"}),
    )
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    dispatch(&h, "rename_agent", json!({"agentId": id, "name": "r"})).unwrap();
    dispatch(
        &h,
        "rename_workspace",
        json!({"workspaceId": ws, "name": "W"}),
    )
    .unwrap();
    dispatch(&h, "select_workspace", json!({"workspaceId": ws})).unwrap();
    dispatch(&h, "stop_agent", json!({"agentId": id})).unwrap();
    dispatch(&h, "restart_agent", json!({"agentId": id})).unwrap();
    dispatch(&h, "remove_agent", json!({"agentId": id})).unwrap();
    let st = dispatch(&h, "get_state", json!({})).unwrap();
    assert_eq!(st["workspaces"][0]["name"], "W");
    assert!(st["workspaces"][0]["agents"].as_array().unwrap().is_empty());
    assert_eq!(st["unsaved"], true);
}

#[test]
fn one_event_when_it_starts_and_one_when_saved() {
    let h = host_disk_full();
    let ws = first_ws_id(&h);
    dispatch(
        &h,
        "create_agent",
        json!({"workspaceId": ws, "kind": "shell", "name": "sh"}),
    )
    .unwrap();
    crate::unsaved::tick(&h);
    crate::unsaved::tick(&h);
    assert_eq!(emitted(&h, crate::unsaved::EVENT), 1);
    h.state.store.lock().unwrap().fail_saves(None);
    crate::unsaved::tick(&h);
    crate::unsaved::tick(&h);
    assert_eq!(emitted(&h, crate::unsaved::EVENT), 2);
    let saved: Vec<Value> = h
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|(e, _)| e == crate::unsaved::EVENT)
        .map(|(_, v)| v["saved"].clone())
        .collect();
    assert_eq!(saved, vec![json!(false), json!(true)]);
    assert_eq!(saved_agents(&h), 1, "the tab is in store.json now");
    let st = dispatch(&h, "get_state", json!({})).unwrap();
    assert!(st.get("unsaved").is_none(), "left out when saved");
}
