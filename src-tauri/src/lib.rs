//! hmux Tauri app: wires hmux-core into commands, events, the hook
//! runtime and native notifications.

pub mod acp_runtime;
pub mod agent_model;
pub mod app_state;
pub mod claude_skill_setup;
pub mod cli_link;
pub mod clipboard;
pub mod commands;
pub mod eventlog;
pub mod git_panel;
pub mod hooks_runtime;
pub mod hooks_setup;
pub mod host;
pub mod lifecycle;
pub mod notify;
#[cfg(feature = "qa")]
pub mod qa_driver;
pub mod statusline_setup;
pub mod subagent_transcript;
pub mod subagents_runtime;
pub mod tab_mcp;
pub mod teams_runtime;
pub mod term_ops;
pub mod tickets;
pub mod updater;
pub mod usage_history;
pub mod usage_poller;
pub mod window_theme;
mod writing_tools;

use std::path::PathBuf;
use std::sync::Arc;

use hmux_core::flavor::Flavor;
use hmux_core::migrate;
use hmux_core::paths::Paths;
use hmux_core::settings::Settings;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use tauri::{App, AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use app_state::{autotest_command, lock, AppState, CoreState};
use hooks_runtime::{AgentIdEvent, AppSink};
use host::TauriHost;
use notify::{platform_notifier, BannerClick, ClickFn, LogFn};

/// This build's flavour: cargo feature `dev` → hmux Dev, else prod.
#[cfg(all(feature = "dev", feature = "qa"))]
compile_error!("features `dev` and `qa` are mutually exclusive");

pub const FLAVOR: Flavor = if cfg!(feature = "qa") {
    Flavor::Qa
} else if cfg!(feature = "dev") {
    Flavor::Dev
} else {
    Flavor::Prod
};

/// Bring the main window forward focused on `agent_id` (banner click).
pub fn focus_agent(app: &AppHandle, agent_id: String) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    if let Some(state) = app.try_state::<AppState>() {
        state.set_focused_agent(Some(agent_id.clone()), &mut AppSink(TauriHost(app.clone())));
    }
    eventlog::log(format!("focus-agent {agent_id}"));
    let _ = app.emit("focus-agent", AgentIdEvent { agent_id });
}

/// A banner was clicked: a ticket alert opens the ticket on its board (the
/// UI does the switching); any other opens the agent's tab.
fn on_banner_click(app: &AppHandle, click: BannerClick) {
    let Some(t) = click.ticket else {
        return focus_agent(app, click.agent_id);
    };
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
    eventlog::log(format!("open-ticket {} T-{}", t.workspace_id, t.ticket_id));
    let _ = app.emit(
        "open-ticket",
        hooks_runtime::OpenTicketEvent {
            workspace_id: t.workspace_id,
            ticket_id: t.ticket_id,
        },
    );
}

fn startup(app: &mut App) -> anyhow::Result<()> {
    // Mavvy (or Agmen) -> hmux data dir, before anything creates the new one. Skipped
    // when the data dir is overridden (tests, e2e), and always in dev.
    let data_migration = match (
        std::env::var_os("HMUX_DATA_DIR").filter(|d| !d.is_empty()),
        dirs::data_dir(),
    ) {
        (None, Some(base)) if FLAVOR.runs_legacy_migration() => migrate::migrate_data_dir(&base),
        _ => vec![],
    };
    let paths = Paths::from_env_for(FLAVOR)?;
    paths.ensure()?;
    eventlog::init(paths.event_log.clone());
    updater::note_launch(app.handle(), &paths.data_dir);
    // `hmux` for agents: link it next to the data, never fatal.
    match std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.to_path_buf()))
    {
        Some(dir) => {
            if let Err(e) = cli_link::ensure(&paths.data_dir, &dir) {
                eventlog::log(format!("hmux cli link skipped: {e}"));
            }
        }
        None => eventlog::log("hmux cli link skipped: no executable dir"),
    }
    eventlog::log(format!(
        "startup data_dir {} flavor {}",
        paths.data_dir.display(),
        FLAVOR.as_str()
    ));
    for line in data_migration {
        eventlog::log(line);
    }

    let socket_override = std::env::var_os("HMUX_TMUX_SOCKET");
    let mut socket = hmux_core::paths::tmux_socket_name_for(socket_override.clone(), FLAVOR);
    let mut tmux = Tmux::new(&socket, paths.tmux_conf.clone())?;
    if FLAVOR.runs_legacy_migration()
        && socket_override.is_none_or(|s| s.to_string_lossy().trim().is_empty())
    {
        // Carry a live Mavvy (or Agmen) tmux server over to the `hmux` socket name.
        let dir = migrate::tmux_socket_dir(std::env::var_os("TMUX_TMPDIR"));
        let m = migrate::migrate_tmux_socket(&dir, |p| migrate::tmux_answers(tmux.bin(), p));
        for line in m.log {
            eventlog::log(line);
        }
        if m.name != socket {
            socket = m.name;
            tmux = Tmux::new(&socket, paths.tmux_conf.clone())?;
        }
    }
    eventlog::log(format!("tmux ok socket {socket}"));
    // An already-running server may have inherited another terminal's
    // identity (TERM_PROGRAM=ghostty, TERMINFO, ...) from whoever started it.
    match tmux.scrub_global_env() {
        Ok(removed) if !removed.is_empty() => {
            eventlog::log(format!("tmux global env scrubbed: {}", removed.join(" ")))
        }
        Ok(_) => {}
        Err(e) => eventlog::log(format!("tmux global env scrub skipped: {e:#}")),
    }

    let mut store = Store::load(&paths.store)?;
    match tmux.live_sessions() {
        Ok(live) => {
            let orphans = store.reconcile(&live);
            for o in &orphans {
                eventlog::log(format!("orphan tmux session {o} (no store record)"));
            }
            store.save()?;
            eventlog::log(format!("reconciled {} live session(s)", live.len()));
        }
        Err(e) => eventlog::log(format!("reconcile skipped: {e:#}")),
    }
    let line = ensure_home_step(&mut store, dirs::home_dir().as_deref());
    if !line.is_empty() {
        eventlog::log(line);
    }

    install_hooks_step();

    let handle = app.handle().clone();
    let on_click: ClickFn = Arc::new(move |click: BannerClick| {
        let h = handle.clone();
        let _ = handle.run_on_main_thread(move || on_banner_click(&h, click));
    });
    let log: LogFn = Arc::new(|line: String| eventlog::log(line));
    let notifier = platform_notifier(on_click, log);

    // Missing/corrupt settings → defaults; never blocks startup.
    let settings = Settings::load(&paths.settings);
    eventlog::log(format!("settings loaded {settings:?}"));
    // Setting on but our statusLine missing or at an old path (app moved
    // or updated): put it back. Dev never touches Claude Code's settings.
    let _ =
        statusline_setup::repair_for(FLAVOR, &paths.statusline_backup, settings.hmux_statusline);
    // Skill opted in: keep it in place (prod only; failures are not fatal).
    if settings.hmux_skill {
        let _ = claude_skill_setup::apply_for(FLAVOR, true);
    }
    // Native appearance + background follow the theme before the window is shown.
    window_theme::apply(app.handle(), &settings.theme);
    let core = Arc::new(CoreState::new(store, paths, notifier).with_settings(settings));
    core.set_system_dark(window_theme::system_is_dark(app.handle()));
    // Claude tabs live in tmux on the same socket as terminal tabs, so they outlive hmux.
    let hook = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("hmux-hook")))
        .filter(|p| p.is_file());
    // Terminal Claude tabs run the same sidecar as their board tools server.
    *core.board_hook.lock().unwrap_or_else(|e| e.into_inner()) = hook.clone();
    let host = hook.as_ref().map(|h| {
        Arc::new(acp_runtime::host::Host::new(
            tmux.clone(),
            core.paths.data_dir.join("acp"),
            h.clone(),
        ))
    });
    let launcher = match &host {
        Some(h) => acp_runtime::host::host_launcher(h.clone(), FLAVOR),
        None => {
            eventlog::log("acp host unavailable: hmux-hook missing");
            acp_runtime::app::real_launcher(FLAVOR)
        }
    };
    core.start_usage_history();
    app.manage(AppState::new(core.clone(), tmux));
    let _ = app
        .state::<AppState>()
        .acp
        .set(acp_runtime::AcpRuntime::new(
            core,
            Arc::new(acp_runtime::app::AppAcpSink(TauriHost(
                app.handle().clone(),
            ))),
            launcher,
        ));
    if let Some(rt) = app.state::<AppState>().acp.get() {
        // Subagent tools for Claude tabs need the hmux-hook sidecar next to the executable.
        if let Some(hook) = hook {
            let socket = app
                .state::<AppState>()
                .core
                .paths
                .socket
                .to_string_lossy()
                .into_owned();
            rt.enable_mcp(socket, hook.to_string_lossy().into_owned());
        }
        if let Some(h) = host {
            let attach = h.clone();
            rt.set_attacher(Arc::new(move |id: &str| attach.attach(id)));
            let kill = h.clone();
            rt.set_killer(Arc::new(move |id: &str| kill.kill(id)));
            let n = rt.reconnect_all();
            // Hosts nothing reconnected to (dead, unknown agent, not answering) and
            // their files are left over: end them.
            let swept = h.sweep(&|id| rt.connected(id));
            eventlog::log(format!("acp reconnected {n} tab(s), swept {swept} host(s)"));
        }
        start_ticket_board(app, rt);
        // A Claude tab saved busy whose host died while hmux was closed isn't running anything.
        rt.idle_unreconnected();
        rt.set_worktree_root(
            app.state::<AppState>()
                .core
                .paths
                .data_dir
                .join("worktrees"),
        );
        // A subagent finished before the last quit and its lead was never told.
        rt.deliver_pending_all();
    }
    #[cfg(feature = "qa")]
    app.manage(Arc::new(qa_driver::QaResults::new()));

    hooks_runtime::start(TauriHost(app.handle().clone()))?;
    let mut poller = usage_poller::Poller::new(app.state::<AppState>().core.clone());
    if let Some(p) = hmux_core::usage_desktop::default_path() {
        poller = poller.with_desktop_path(p);
    }
    let poller = Arc::new(poller);
    app.manage(poller.clone());
    usage_poller::start(TauriHost(app.handle().clone()), poller);
    teams_runtime::start(TauriHost(app.handle().clone()));
    subagents_runtime::start(TauriHost(app.handle().clone()));
    start_session_watch(app.handle().clone());

    autotest_step(app.handle());

    app.state::<AppState>().notifier.request_permission();
    eventlog::log("startup complete");
    Ok(())
}

/// Open the ticket database and hand the engine to the Claude tabs (their
/// `ticket_*` tools and events). A database that will not open leaves the
/// board off; it never blocks startup.
fn start_ticket_board(app: &tauri::App, rt: &acp_runtime::AcpRuntime) {
    let path = app.state::<AppState>().core.paths.data_dir.join("hmux.db");
    match tickets::db::Db::open(&path) {
        Ok(db) => {
            let host = Arc::new(tickets::host::AppTicketHost::new(TauriHost(
                app.handle().clone(),
            )));
            let engine = tickets::engine::TicketEngine::new(db, host);
            // After ACP reconnect (`tab_alive` must see the reconnected tabs) and
            // before anything can reach the engine (tools, commands, events), so
            // reconcile never races a live call.
            engine.reconcile_all();
            rt.set_ticket_tools(Arc::new(engine.clone()));
            let probe = engine.clone();
            *lock(&app.state::<AppState>().core.is_ticket_tab) = Some(Arc::new(move |id: &str| {
                acp_runtime::TicketTools::has_ticket_history(&probe, id)
            }));
            app.manage(engine);
        }
        Err(e) => eventlog::log(format!("ticket board off: {e:#}")),
    }
}

/// How often agent tmux sessions are checked for a live pane.
const SESSION_WATCH_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// Background reconcile: an agent whose session was killed externally or
/// whose process exited (dead pane, kept by remain-on-exit) becomes Stopped
/// while the app runs, not only at the next launch.
fn start_session_watch(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("hmux-session-watch".into())
        .spawn(move || loop {
            std::thread::sleep(SESSION_WATCH_INTERVAL);
            if let Some(state) = app.try_state::<AppState>() {
                state.reconcile_sessions(&mut AppSink(TauriHost(app.clone())));
            }
        });
    if let Err(e) = spawned {
        eventlog::log(format!("session watch not started: {e}"));
    }
}

/// Startup install: leaves an already-correct install alone; failures are
/// logged (Settings shows the status and offers a reinstall).
/// The built-in Home workspace at ~ (adopts an existing ~ project), saved
/// when it changed. Never fails startup: returns the line to log (empty when
/// nothing changed); the first-run card stays the fallback.
fn ensure_home_step(store: &mut Store, home: Option<&std::path::Path>) -> String {
    let Some(home) = home else {
        return "home workspace skipped: no home dir".into();
    };
    match store.ensure_home(home) {
        Ok(true) => match store.save() {
            Ok(()) => "home workspace ensured".into(),
            Err(e) => format!("home workspace save failed: {e:#}"),
        },
        Ok(false) => String::new(),
        Err(e) => format!("home workspace skipped: {e:#}"),
    }
}

fn install_hooks_step() {
    let _ = hooks_setup::install_for(FLAVOR, false);
}

/// `HMUX_AUTOTEST_WORKSPACE=<dir>`: ensure workspace `autotest` at that dir
/// and one live agent running `HMUX_AUTOTEST_AGENT_CMD` (default claude).
fn autotest_step(app: &AppHandle) {
    let Some(dir) = std::env::var_os("HMUX_AUTOTEST_WORKSPACE").filter(|d| !d.is_empty()) else {
        return;
    };
    let dir = PathBuf::from(dir);
    // Workspace paths are stored canonical.
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    let state = app.state::<AppState>();
    let ws = {
        let mut store = lock(&state.store);
        let existing = store
            .workspaces
            .iter()
            .find(|w| w.name == "autotest" && w.path == dir)
            .map(|w| {
                (
                    w.id.clone(),
                    w.agents
                        .iter()
                        .any(|a| a.status != hmux_core::status::Status::Stopped),
                )
            });
        match existing {
            Some(found) => Ok(found),
            None => store
                .add_workspace("autotest", &dir)
                .and_then(|(id, _)| store.save().map(|_| (id, false))),
        }
    };
    let (ws, has_live) = match ws {
        Ok(v) => v,
        Err(e) => {
            eventlog::log(format!("autotest workspace failed: {e:#}"));
            return;
        }
    };
    eventlog::log(format!("autotest workspace {ws} {}", dir.display()));
    if has_live {
        return;
    }
    let cmd = autotest_command(std::env::var("HMUX_AUTOTEST_AGENT_CMD").ok());
    match state.spawn_agent(&ws, Some("autotest"), Some(cmd)) {
        Ok(id) => eventlog::log(format!("autotest agent {id}")),
        Err(e) => eventlog::log(format!("autotest agent failed: {e:#}")),
    }
}

/// Tauri's default app menu, with the About panel showing the git commit
/// as the build number ("Version 0.1.0 (abc1234)"). The version lives here
/// rather than as a footer in the sidebar.
fn app_menu(app: &AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let menu = tauri::menu::Menu::default(app)?;
    #[cfg(target_os = "macos")]
    if let Some(tauri::menu::MenuItemKind::Submenu(app_sub)) = menu.items()?.into_iter().next() {
        use tauri::menu::{AboutMetadata, PredefinedMenuItem};
        let pkg = app.package_info();
        let about = AboutMetadata {
            name: Some(pkg.name.clone()),
            version: Some(pkg.version.to_string()),
            short_version: option_env!("HMUX_GIT_SHA")
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            copyright: app.config().bundle.copyright.clone(),
            ..Default::default()
        };
        app_sub.remove_at(0)?;
        app_sub.insert(&PredefinedMenuItem::about(app, None, Some(about))?, 0)?;
    }
    Ok(menu)
}

fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    if lifecycle::on_window_event(window, event) {
        return;
    }
    if window.label() != "main" {
        return;
    }
    if let WindowEvent::Focused(focused) = event {
        let app = window.app_handle();
        if let Some(state) = app.try_state::<AppState>() {
            state.set_app_active(*focused, &mut AppSink(TauriHost(app.clone())));
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Must be the first plugin registered.
        .plugin(tauri_plugin_single_instance::init(
            lifecycle::on_second_instance,
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            #[cfg(feature = "qa")]
            commands::qa_result,
            commands::get_state,
            tickets::commands::cmds::board_state,
            tickets::commands::cmds::ticket_create,
            tickets::commands::cmds::ticket_update,
            tickets::commands::cmds::ticket_ready,
            tickets::commands::cmds::ticket_reorder,
            tickets::commands::cmds::ticket_start,
            tickets::commands::cmds::ticket_move,
            tickets::commands::cmds::ticket_answer,
            tickets::commands::cmds::ticket_resume,
            tickets::commands::cmds::ticket_send_back,
            tickets::commands::cmds::ticket_approve,
            tickets::commands::cmds::ticket_reset,
            tickets::commands::cmds::ticket_delete,
            tickets::commands::cmds::ticket_archive_done,
            tickets::commands::cmds::ticket_detail,
            tickets::commands::cmds::ticket_changes,
            tickets::commands::cmds::ticket_commits,
            tickets::commands::cmds::ticket_commit_changes,
            tickets::commands::cmds::board_git_init,
            tickets::commands::cmds::board_config_get,
            tickets::commands::cmds::board_config_set,
            tickets::commands::cmds::board_confirms,
            tickets::commands::cmds::board_confirm_respond,
            commands::focus_teammate,
            commands::subagent_transcript,
            commands::prefill_lead,
            commands::acp_prompt,
            commands::acp_cancel,
            commands::acp_queue,
            commands::acp_unqueue,
            commands::acp_send_now,
            commands::acp_permission,
            commands::acp_answer_question,
            commands::acp_blocks,
            commands::acp_state,
            commands::acp_subagents,
            commands::acp_bg_tasks,
            commands::acp_bg_task_output,
            commands::acp_bg_task_stop,
            commands::acp_remove_subagent,
            commands::acp_team_tasks,
            commands::acp_commands,
            commands::acp_config,
            commands::acp_set_config,
            commands::acp_resume,
            commands::acp_reload,
            commands::acp_last_reply,
            commands::acp_rollover,
            commands::acp_hold_auto_compact,
            commands::acp_login,
            commands::cursor_auth_status,
            commands::cursor_models,
            commands::acp_auth_status,
            commands::acp_auth_login,
            commands::acp_auth_logout,
            commands::create_workspace,
            commands::select_workspace,
            commands::rename_workspace,
            commands::set_groups,
            commands::reorder_workspaces,
            commands::remove_workspace,
            commands::reveal_workspace,
            commands::open_url,
            commands::save_pasted_image,
            commands::image_preview,
            commands::create_agent,
            commands::attach_pane,
            commands::write_pane,
            commands::resize_pane,
            commands::detach_pane,
            commands::set_focused_agent,
            commands::set_overlay_open,
            commands::stop_agent,
            commands::remove_agent,
            commands::rename_agent,
            commands::set_model_choice,
            commands::restart_agent,
            commands::app_version,
            commands::app_flavor,
            commands::set_system_dark,
            commands::get_settings,
            commands::get_usage,
            commands::get_usage_history,
            commands::git_status,
            commands::git_log,
            commands::git_graph,
            commands::git_commit_files,
            commands::git_last_commit,
            commands::git_undo_commit,
            commands::git_redo_commit,
            commands::git_amend,
            commands::git_fetch,
            commands::git_pull,
            commands::git_switch_branch,
            commands::git_delete_branch,
            commands::git_delete_branches,
            commands::git_delete_remote_branch,
            commands::git_rename_branch,
            commands::git_merge_preview,
            commands::git_merge_branch,
            commands::git_merge_status,
            commands::git_merge_abort,
            commands::git_stash_list,
            commands::git_stash_apply,
            commands::git_stash_drop,
            commands::git_restore_branch,
            commands::git_suggest_message,
            commands::git_file_diff,
            commands::git_commit,
            commands::git_push,
            commands::get_usage_status,
            commands::refresh_usage,
            commands::set_usage_card_open,
            commands::update_settings,
            commands::hooks_status,
            commands::reinstall_hooks,
            clipboard::clipboard_write_text,
            clipboard::clipboard_read_text,
            updater::update_available,
            updater::install_update,
            updater::updated_to_version,
        ])
        .setup(|app| {
            updater::start(app.handle());
            if let Err(e) = startup(app).and_then(|_| lifecycle::setup(app)) {
                let msg = format!("{} could not start:\n\n{e:#}", FLAVOR.product_name());
                eventlog::log(format!("startup failed: {e:#}"));
                let h = app.handle().clone();
                app.dialog()
                    .message(msg)
                    .title(FLAVOR.product_name())
                    .kind(MessageDialogKind::Error)
                    .show(move |_| h.exit(1));
            }
            Ok(())
        })
        .menu(app_menu)
        .on_window_event(on_window_event)
        // The WryWebView class only exists once a webview has been created.
        .on_page_load(|webview, _payload| {
            static DONE: std::sync::Once = std::sync::Once::new();
            DONE.call_once(|| {
                let _ = webview.with_webview(|wv| {
                    #[cfg(target_os = "macos")]
                    let ptr = wv.inner();
                    #[cfg(not(target_os = "macos"))]
                    let ptr = {
                        let _ = &wv;
                        std::ptr::null_mut()
                    };
                    match writing_tools::disable_affordance(ptr) {
                        Ok(c) => eventlog::log(format!("writing tools affordance disabled on {c}")),
                        Err(e) => eventlog::log(format!("writing tools affordance: {e}")),
                    }
                });
            });
        })
        .build(tauri::generate_context!())
        .expect("error while building hmux")
        .run(|app, event| lifecycle::on_run_event(app, &event));
}

#[cfg(test)]
mod flavor_tests {
    use super::*;

    #[test]
    fn flavor_follows_the_dev_feature() {
        assert_eq!(FLAVOR == Flavor::Dev, cfg!(feature = "dev"));
        assert_eq!(FLAVOR == Flavor::Qa, cfg!(feature = "qa"));
        assert_eq!(
            FLAVOR == Flavor::Prod,
            !cfg!(feature = "dev") && !cfg!(feature = "qa")
        );
    }

    /// The hook relaunches whatever `HMUX_APP_ID` names, so each flavour
    /// must stamp its own bundle id (and its own socket/spool) on agents.
    #[test]
    fn agents_carry_this_flavours_app_id() {
        use hmux_core::ids::AgentId;
        let paths = Paths::at(std::path::Path::new("/x"));
        let env = app_state::agent_env(&paths, &AgentId("a1".into()));
        let get = |k: &str| env.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        // Spelled out from the cargo features, not from FLAVOR itself.
        let want = if cfg!(feature = "qa") {
            "com.hmux.app.qa"
        } else if cfg!(feature = "dev") {
            "com.hmux.app.dev"
        } else {
            "com.hmux.app"
        };
        assert_eq!(get("HMUX_APP_ID").as_deref(), Some(want));
        assert_eq!(get("HMUX_SOCKET").as_deref(), Some("/x/hmux.sock"));
        assert_eq!(get("HMUX_SPOOL").as_deref(), Some("/x/spool.jsonl"));
        assert!(
            get("PATH").unwrap().starts_with("/x/bin:"),
            "hmux's bin dir leads PATH: {:?}",
            get("PATH")
        );
    }
}

#[cfg(test)]
mod home_step_tests {
    use super::*;

    #[test]
    fn home_step_logs_save_failure_and_carries_on() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let blocker = d.path().join("blocker");
        let mut store = Store::load(&blocker.join("store.json")).unwrap();
        // The store's parent is now a file, so save() must fail.
        std::fs::write(&blocker, "").unwrap();
        let line = ensure_home_step(&mut store, Some(&home));
        assert!(line.starts_with("home workspace save failed:"), "{line}");
        assert!(store.home_id().is_some(), "Home still shown this run");
    }

    #[test]
    fn home_step_saves_only_on_change() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let path = d.path().join("store.json");
        let mut store = Store::load(&path).unwrap();
        assert_eq!(
            ensure_home_step(&mut store, Some(&home)),
            "home workspace ensured"
        );
        assert!(path.exists());
        assert_eq!(ensure_home_step(&mut store, Some(&home)), "");
        assert_eq!(
            ensure_home_step(&mut store, None),
            "home workspace skipped: no home dir"
        );
    }
}
