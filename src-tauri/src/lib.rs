//! hmux Tauri app: wires hmux-core into commands, events, the hook
//! runtime and native notifications.

pub mod clipboard;
pub use hmux_remotes::{remotes, ssh_tunnel};
pub use hmux_runtime::{
    acp_runtime, agent_model, app_state, boot, claude_skill_setup, cli_link, eventlog, git_panel,
    hooks_runtime, hooks_setup, host, ollama, statusline_setup, subagent_transcript,
    subagents_runtime, tab_mcp, teams_runtime, term_ops, tickets, usage_history, usage_poller,
};
mod api_coverage;
mod command_guard;
pub mod commands;
pub mod lifecycle;
#[cfg(target_os = "macos")]
pub mod mac_alert;
pub mod notify;
#[cfg(feature = "qa")]
pub mod qa_driver;
pub mod remote_cmds;
#[cfg(target_os = "macos")]
pub mod server_agent;
#[cfg(target_os = "macos")]
pub mod server_link;
#[cfg(target_os = "macos")]
pub mod start_error;
pub mod tauri_host;
pub mod ticket_cmds;
pub mod updater;
pub mod voice;
pub mod window_state;
pub mod window_theme;
mod writing_tools;

use std::path::PathBuf;
use std::sync::Arc;

use hmux_core::paths::Paths;
use hmux_core::settings::Settings;
use hmux_core::store::Store;
use tauri::{App, AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use app_state::{autotest_command, lock, AppState, CoreState};
use command_guard::guard_commands;
use hooks_runtime::{AgentIdEvent, AppSink};
use notify::{platform_notifier, BannerClick, ClickFn, LogFn};
use tauri_host::TauriHost;

pub use hmux_runtime::FLAVOR;

fn show_main_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Bring the main window forward focused on `agent_id` (banner click).
pub fn focus_agent(app: &AppHandle, agent_id: String) {
    show_main_window(app);
    if let Some(state) = app.try_state::<AppState>() {
        state.set_focused_agent(Some(agent_id.clone()), &mut AppSink(TauriHost(app.clone())));
    }
    eventlog::log(format!("focus-agent {agent_id}"));
    let _ = app.emit("focus-agent", AgentIdEvent { agent_id });
}

/// A banner was clicked: a ticket alert opens the ticket on its board (the
/// UI does the switching), one about no agent only shows hmux, any other opens the
/// agent's tab.
fn on_banner_click(app: &AppHandle, click: BannerClick) {
    let Some(t) = click.ticket else {
        if click.agent_id.is_empty() {
            return show_main_window(app);
        }
        return focus_agent(app, click.agent_id);
    };
    show_main_window(app);
    eventlog::log(format!("open-ticket {} T-{}", t.workspace_id, t.ticket_id));
    let _ = app.emit(
        "open-ticket",
        hooks_runtime::OpenTicketEvent {
            workspace_id: t.workspace_id,
            ticket_id: t.ticket_id,
        },
    );
}

/// The notifier when there is no `AppState` to hold it (client mode).
pub type ClientNotifier = Arc<dyn notify::Notifier>;

/// This platform's notifier, its clicks handled on the main thread.
fn app_notifier(app: &AppHandle) -> Box<dyn notify::Notifier> {
    let handle = app.clone();
    let on_click: ClickFn = Arc::new(move |click: BannerClick| {
        let h = handle.clone();
        let _ = handle.run_on_main_thread(move || on_banner_click(&h, click));
    });
    let log: LogFn = Arc::new(|line: String| eventlog::log(line));
    platform_notifier(on_click, log)
}

/// The saved remotes, and the Claudes run here for them.
fn manage_remotes(app: &App, data_dir: &std::path::Path) {
    let remotes = Arc::new(remotes::Remotes::load(
        data_dir.join("remotes.json"),
        remotes::default_secrets(),
        ssh_tunnel::ssh_spawn(),
        ssh_tunnel::tcp_probe(),
    ));
    app.manage(remote_cmds::claude_here(
        app.handle(),
        remotes.clone(),
        data_dir,
    ));
    app.manage(remotes);
}

/// Tell the server the owner opened hmux. Not on the link's thread, which
/// reads the answer.
#[cfg(target_os = "macos")]
fn reopen_detached(app: &AppHandle) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("hmux-server-reopened".into())
        .spawn(move || loop {
            // The link can be up before the client is managed.
            if let Some(client) = app.try_state::<Arc<server_link::Client>>() {
                return client.reopen();
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        });
    if let Err(e) = spawned {
        eventlog::log(format!("server: reopened not sent: {e}"));
    }
}

/// Start as a client of the server: no runtime in this process, and nothing
/// of the server's data is opened.
#[cfg(target_os = "macos")]
fn startup_client(app: &mut App, method: server_agent::Method) -> anyhow::Result<()> {
    use server_link::{Client, Launch, Link, LinkEvent};

    let args: Vec<String> = std::env::args().collect();
    let hidden = lifecycle::is_background(&args);
    app.manage(Launch::new(hidden, std::time::Instant::now()));

    let paths = Paths::from_env_for(FLAVOR)?;
    // launchd starts the server in another folder.
    let data_dir = std::path::absolute(&paths.data_dir)?;
    eventlog::log(format!(
        "startup as a client ({method:?}) data_dir {} flavor {}",
        data_dir.display(),
        FLAVOR.as_str()
    ));
    window_state::restore(app.handle(), &data_dir);
    updater::note_launch(app.handle(), &data_dir);
    let at_start = Settings::load(&paths.settings);
    window_theme::apply(app.handle(), &at_start);
    let notifier: ClientNotifier = app_notifier(app.handle()).into();
    app.manage(notifier.clone());
    manage_remotes(app, &data_dir);
    app.manage(voice::VoiceState::new());

    let exe = std::env::current_exe()?;
    let spec = server_link::spec(
        exe.with_file_name("hmux-daemon"),
        &data_dir,
        server_link::Run::this().test,
        std::env::var("HMUX_TMUX_SOCKET").ok(),
    );
    // Once: after an update in place this app is still the old one.
    let build = hmux_core::build_id::of(&spec.bin).unwrap_or_else(|e| {
        eventlog::log(format!("server build id unknown: {e}"));
        String::new()
    });
    let (handle, banners) = (app.handle().clone(), notifier.clone());
    // The sound picked in Settings, which the server may have changed.
    let settings = paths.settings.clone();
    let use_picked_sound = move || notify::set_alert_sound(&Settings::load(&settings).alert_sound);
    // What the window shows now.
    let applied = std::sync::Mutex::new(at_start);
    let link = Link::start(
        spec.port,
        server_link::token_file_in(&data_dir),
        build,
        move |event| match event {
            LinkEvent::Up { version } => {
                eventlog::log(format!("server up, version {version}"));
                handle.state::<Launch>().linked(std::time::Instant::now());
                reopen_detached(&handle);
            }
            LinkEvent::Down => {
                eventlog::log("server down");
                lifecycle::set_server_count(&handle, 0);
                lifecycle::set_server_working(&handle, None);
            }
            LinkEvent::Counts { needs_you, working } => {
                lifecycle::set_server_count(&handle, needs_you);
                lifecycle::set_server_working(&handle, Some(working));
            }
            LinkEvent::Banner(banner) => objc2::rc::autoreleasepool(|_| {
                use_picked_sound();
                banners.notify(banner);
            }),
            LinkEvent::Settings(settings) => {
                notify::set_alert_sound(&settings.alert_sound);
                let mut applied = applied.lock().unwrap_or_else(|e| e.into_inner());
                if !window_theme::theme_changed(&applied, &settings) {
                    return;
                }
                // Posted, not waited for: this is the link's thread.
                let (app, new) = (handle.clone(), settings.clone());
                match handle.run_on_main_thread(move || window_theme::apply(&app, &new)) {
                    Ok(()) => *applied = settings,
                    Err(e) => eventlog::log(format!("window-theme: {e}")),
                }
            }
            LinkEvent::Sound(tone) => {
                use_picked_sound();
                notify::play_alert_sound(tone);
            }
        },
    );
    // The bundled plist cannot name a log file; the server's own is all there is.
    let log = match method {
        server_agent::Method::Plist => spec.log.clone(),
        server_agent::Method::SmApp => data_dir.join("events.log"),
    };
    let client = Arc::new(Client::new(link, spec.port, log));
    let installed = Arc::new(server_link::Installed { method, spec });
    // Before the client: whoever finds that one needs both.
    app.manage(installed.clone());
    app.manage(client.clone());
    // No focus event comes when the window is already active at launch. Not the
    // link's thread: asking waits for the main thread.
    let (handle, watcher) = (app.handle().clone(), client.clone());
    std::thread::Builder::new()
        .name("hmux-window-active".into())
        .spawn(move || loop {
            let since = watcher.focus_events();
            watcher.polled_active(since, lifecycle::window_active(&handle));
            std::thread::sleep(std::time::Duration::from_secs(1));
        })?;
    std::thread::Builder::new()
        .name("hmux-server-install".into())
        .spawn(move || client.install(|| server_link::install(method, &installed.spec)))?;
    notifier.request_permission();
    eventlog::log("startup complete");
    Ok(())
}

fn startup(app: &mut App) -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    let mode_note = {
        let data_dir = Paths::from_env_for(FLAVOR)?.data_dir;
        let env = std::env::var(server_link::MODE_ENV).ok();
        let mode = server_link::choose_mode(env.as_deref(), &data_dir, server_link::Run::this())?;
        if let Some(method) = mode.method {
            // The new folder would hide an old one from the server's own look.
            let overridden = std::env::var_os("HMUX_DATA_DIR").is_some_and(|d| !d.is_empty());
            let data_migration = boot::migrate_data(FLAVOR, overridden);
            std::fs::create_dir_all(&data_dir)?;
            // events.log is the server's.
            eventlog::init(data_dir.join("app.log"));
            data_migration.into_iter().for_each(eventlog::log);
            mode.note.into_iter().for_each(eventlog::log);
            return startup_client(app, method);
        }
        mode.note
    };
    let overridden = std::env::var_os("HMUX_DATA_DIR").is_some_and(|d| !d.is_empty());
    let data_migration = boot::migrate_data(FLAVOR, overridden);
    let paths = Paths::from_env_for(FLAVOR)?;
    // Before anything is read or written: a second hmux must do no damage. A
    // refusal is not logged: events.log belongs to the other one.
    let claim = boot::claim(&paths)?;
    app.manage(claim.lock);
    paths.ensure()?;
    eventlog::init(paths.event_log.clone());
    #[cfg(target_os = "macos")]
    {
        mode_note.into_iter().for_each(eventlog::log);
        // Left behind by a server that was turned off but not removed.
        server_link::disown(&paths.data_dir);
    }
    window_state::restore(app.handle(), &paths.data_dir);
    updater::note_launch(app.handle(), &paths.data_dir);
    let exe_dir = boot::exe_dir();
    boot::link_command(&paths, &exe_dir);
    eventlog::log(format!(
        "startup data_dir {} flavor {}",
        paths.data_dir.display(),
        FLAVOR.as_str()
    ));
    for line in data_migration {
        eventlog::log(line);
    }

    let tmux = boot::open_tmux(&paths, FLAVOR, std::env::var_os("HMUX_TMUX_SOCKET"))?;

    let mut store = Store::load(&paths.store)?;
    let death = boot::reconcile_store(&mut store, &tmux)?;

    let notifier = app_notifier(app.handle());

    // Missing/corrupt settings → defaults; never blocks startup.
    let settings = Settings::load(&paths.settings);
    boot::claude_setup(FLAVOR, &paths, &settings, &exe_dir);
    // Native appearance + background follow the theme before the window is shown.
    window_theme::apply(app.handle(), &settings);
    let core = Arc::new(CoreState::new(store, paths, notifier).with_settings(settings));
    core.arm_recovery(death);
    core.set_system_dark(window_theme::system_is_dark(app.handle()));
    boot::start_about_you(TauriHost(app.handle().clone()), &core, FLAVOR);
    boot::start_servers(TauriHost(app.handle().clone()), &core);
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
    acp_runtime::claude_models::init(FLAVOR);
    let launcher = match &host {
        Some(h) => acp_runtime::host::host_launcher(h.clone(), FLAVOR, core.paths.data_dir.clone()),
        None => {
            eventlog::log("acp host unavailable: hmux-hook missing");
            acp_runtime::app::real_launcher(FLAVOR, core.paths.data_dir.clone())
        }
    };
    core.start_usage_history();
    manage_remotes(app, &core.paths.data_dir);
    app.manage(AppState::new(core.clone(), tmux));
    app.manage(voice::VoiceState::new());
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
    let tauri_host = TauriHost(app.handle().clone());
    boot::finish_acp(&tauri_host, hook, host, |engine| {
        app.manage(engine);
    });
    #[cfg(feature = "qa")]
    app.manage(Arc::new(qa_driver::QaResults::new()));

    hooks_runtime::start(TauriHost(app.handle().clone()), claim.hooks)?;
    let mut poller = usage_poller::Poller::new(app.state::<AppState>().core.clone())
        .with_min_interval(hmux_runtime::FLAVOR.usage_min_interval_ms());
    if let Some(p) = hmux_core::usage_desktop::default_path() {
        poller = poller.with_desktop_path(p);
    }
    let poller = Arc::new(poller);
    app.manage(poller.clone());
    usage_poller::start(TauriHost(app.handle().clone()), poller);
    teams_runtime::start(TauriHost(app.handle().clone()));
    subagents_runtime::start(TauriHost(app.handle().clone()));
    hmux_runtime::heat::start(TauriHost(app.handle().clone()));
    boot::start_session_watch(TauriHost(app.handle().clone()));
    hmux_runtime::keep_awake::hold::start(TauriHost(app.handle().clone()));
    hmux_runtime::agent_setup::fill_at_start(&TauriHost(app.handle().clone()));

    autotest_step(app.handle());

    app.state::<AppState>().notifier.request_permission();
    eventlog::log("startup complete");
    Ok(())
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
        #[cfg(target_os = "macos")]
        if let Some(client) = app.try_state::<Arc<server_link::Client>>() {
            client.set_active(*focused);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Before the app exists: nothing else may open the data folder.
    #[cfg(target_os = "macos")]
    if std::env::var(server_link::MODE_ENV).is_ok_and(|w| w.trim() == server_link::REMOVE) {
        std::process::exit(server_link::run_remove());
    }
    tauri::Builder::default()
        // Must be the first plugin registered.
        .plugin(tauri_plugin_single_instance::init(
            lifecycle::on_second_instance,
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(guard_commands(tauri::generate_handler![
            #[cfg(feature = "qa")]
            commands::qa_result,
            commands::get_state,
            voice::voice_status,
            voice::voice_start,
            voice::voice_stop,
            voice::voice_cancel,
            commands::fs_list,
            commands::show_banner,
            commands::preview_alert_sound,
            remote_cmds::remotes_list,
            remote_cmds::remote_add,
            remote_cmds::remote_update,
            remote_cmds::remote_remove,
            remote_cmds::remote_connect,
            remote_cmds::remote_disconnect,
            remote_cmds::remote_status,
            remote_cmds::app_install_id,
            remote_cmds::remote_claude_start,
            remote_cmds::remote_claude_stop,
            remote_cmds::ssh_config_hosts,
            ticket_cmds::board_state,
            ticket_cmds::ticket_create,
            ticket_cmds::ticket_update,
            ticket_cmds::ticket_plan_open,
            ticket_cmds::ticket_plan_undo,
            ticket_cmds::ticket_pick_model,
            ticket_cmds::ticket_plan_approve,
            ticket_cmds::ticket_ready,
            ticket_cmds::ticket_park,
            ticket_cmds::ticket_reorder,
            ticket_cmds::ticket_start,
            ticket_cmds::ticket_move,
            ticket_cmds::ticket_answer,
            ticket_cmds::ticket_open_ask,
            ticket_cmds::ticket_ask_picture,
            ticket_cmds::ticket_open_file,
            ticket_cmds::ticket_open_mock,
            ticket_cmds::ticket_mock_html,
            ticket_cmds::open_mock_html,
            ticket_cmds::ticket_plan_change_approve,
            ticket_cmds::ticket_resume,
            ticket_cmds::ticket_send_back,
            ticket_cmds::ticket_approve,
            ticket_cmds::ticket_reset,
            ticket_cmds::ticket_delete,
            ticket_cmds::ticket_archive_done,
            ticket_cmds::ticket_detail,
            ticket_cmds::ticket_proof_get,
            ticket_cmds::ticket_proof_picture,
            ticket_cmds::ticket_proof_checks,
            ticket_cmds::ticket_proof_looked,
            ticket_cmds::proof_browser_state,
            ticket_cmds::proof_browser_install,
            ticket_cmds::ticket_stops,
            ticket_cmds::ticket_debug_report,
            ticket_cmds::ticket_merge_get,
            ticket_cmds::ticket_merge_accept,
            ticket_cmds::ticket_merge_send_back,
            ticket_cmds::ticket_merge_undo,
            ticket_cmds::ticket_changes,
            ticket_cmds::ticket_commits,
            ticket_cmds::ticket_commit_changes,
            ticket_cmds::board_git_init,
            ticket_cmds::board_config_get,
            ticket_cmds::board_config_set,
            ticket_cmds::board_confirms,
            ticket_cmds::board_confirm_respond,
            ticket_cmds::trigger_list,
            ticket_cmds::trigger_create,
            ticket_cmds::trigger_update,
            ticket_cmds::trigger_delete,
            ticket_cmds::trigger_run_now,
            ticket_cmds::trigger_preview,
            commands::focus_teammate,
            commands::subagent_transcript,
            commands::agent_activity,
            commands::prefill_lead,
            commands::acp_prompt,
            commands::acp_cancel,
            commands::acp_queue,
            commands::acp_unqueue,
            commands::acp_begin_edit,
            commands::acp_end_edit,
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
            commands::acp_set_start_pick,
            commands::acp_resume,
            commands::acp_reload,
            commands::claude_wanted,
            commands::claude_here_failed,
            commands::claude_here_reload,
            commands::acp_restart_when_done,
            commands::acp_cancel_restart,
            commands::acp_restart_waits,
            commands::acp_last_reply,
            commands::acp_rollover,
            commands::acp_hold_auto_compact,
            commands::acp_login,
            commands::codex_auth_status,
            commands::agents_setup,
            commands::agent_add,
            commands::agent_install,
            commands::agent_install_cancel,
            commands::agent_remove,
            commands::codex_models,
            commands::grok_auth_status,
            commands::grok_models,
            commands::local_models,
            commands::open_ollama,
            commands::claude_models,
            commands::acp_auth_status,
            commands::acp_auth_login,
            commands::acp_auth_logout,
            commands::create_workspace,
            commands::select_workspace,
            commands::rename_workspace,
            commands::trust_workspace,
            commands::set_groups,
            commands::list_simulators,
            commands::open_simulator,
            commands::switch_simulator,
            commands::close_simulator,
            commands::boot_simulator,
            commands::shutdown_simulator,
            commands::repair_simulator,
            commands::take_over_simulator,
            commands::hand_back_simulator,
            commands::link_terminal,
            commands::unlink_terminal,
            commands::set_terminal_guide,
            commands::take_over_terminal,
            commands::hand_back_terminal,
            commands::terminal_not_a_password,
            commands::terminal_uses,
            commands::simulator_screenshot,
            commands::set_simulator_choice,
            commands::set_favorite,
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
            commands::pane_colors,
            commands::detach_pane,
            commands::set_focused_agent,
            commands::set_overlay_open,
            commands::stop_agent,
            commands::close_teammate,
            commands::remove_agent,
            commands::rename_agent,
            commands::set_agent_job,
            commands::new_agent_look,
            commands::set_model_choice,
            commands::restart_agent,
            commands::list_commands,
            commands::run_command,
            commands::add_command,
            commands::edit_commands_file,
            commands::commands_file,
            commands::servers_list,
            commands::servers_add,
            commands::servers_edit,
            commands::servers_remove,
            commands::servers_try_again,
            commands::servers_open,
            commands::app_version,
            commands::server_connection,
            commands::server_retry,
            commands::open_login_items,
            commands::show_server_log,
            commands::quit_app,
            commands::app_flavor,
            commands::set_system_dark,
            commands::about_you_get,
            commands::about_you_set_enabled,
            commands::about_you_answer,
            commands::about_you_update_rule,
            commands::about_you_find,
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
            commands::files_list,
            commands::files_search,
            commands::chat_copy,
            commands::file_read,
            commands::file_version,
            commands::file_write,
            commands::git_commit,
            commands::git_push,
            commands::get_usage_status,
            commands::get_context_windows,
            commands::get_full_runs,
            commands::set_full_runs,
            commands::refresh_usage,
            commands::get_agent_limits,
            commands::machine_stats,
            commands::refresh_agent_limits,
            commands::set_usage_card_open,
            commands::update_settings,
            commands::hooks_status,
            commands::reinstall_hooks,
            clipboard::clipboard_write_text,
            clipboard::clipboard_read_text,
            updater::update_available,
            updater::install_update,
            updater::updated_to_version,
        ]))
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
    use hmux_core::flavor::Flavor;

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
mod qa_bundle_config {
    use hmux_core::flavor::Flavor;

    fn config(name: &str) -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// As Tauri does it (RFC 7396): null removes, an array replaces.
    fn merge(into: &mut serde_json::Value, patch: serde_json::Value) {
        let serde_json::Value::Object(patch) = patch else {
            *into = patch;
            return;
        };
        if !into.is_object() {
            *into = serde_json::json!({});
        }
        let map = into.as_object_mut().unwrap();
        for (k, v) in patch {
            if v.is_null() {
                map.remove(&k);
            } else {
                merge(map.entry(k).or_insert(serde_json::Value::Null), v);
            }
        }
    }

    /// The config each flavour's Mac build ends up with.
    fn mac(flavor: Flavor) -> serde_json::Value {
        let mut c = config("tauri.conf.json");
        merge(&mut c, config("tauri.macos.conf.json"));
        match flavor {
            Flavor::Prod => {}
            Flavor::Dev => merge(&mut c, config("tauri.dev.conf.json")),
            Flavor::Qa => merge(&mut c, config("tauri.qa.conf.json")),
        }
        c
    }

    const ALL: [Flavor; 3] = [Flavor::Prod, Flavor::Dev, Flavor::Qa];

    /// Only a Mac has the server in the bundle.
    #[test]
    fn every_mac_bundle_has_the_daemon() {
        let mut want = config("tauri.conf.json")["bundle"]["externalBin"].clone();
        want.as_array_mut()
            .unwrap()
            .extend(["binaries/hmux-sim".into(), "binaries/hmux-daemon".into()]);
        for flavor in ALL {
            let c = mac(flavor);
            assert_eq!(c["bundle"]["externalBin"], want, "{flavor:?}");
            assert_eq!(c["bundle"]["macOS"]["minimumSystemVersion"], "13.0");
        }
    }

    #[test]
    fn each_flavour_ships_only_its_own_launch_agent() {
        for flavor in ALL {
            let label = flavor.server_label();
            let source = format!("launchd/{label}.plist");
            let mut want = serde_json::json!({});
            want[format!("Library/LaunchAgents/{label}.plist")] = source.clone().into();
            assert_eq!(mac(flavor)["bundle"]["macOS"]["files"], want);
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(source);
            let plist = std::fs::read_to_string(path).unwrap();
            for text in [label, flavor.server_port().to_string()] {
                let line = format!("<string>{text}</string>");
                assert_eq!(plist.matches(&line).count(), 1, "{flavor:?}: {line}");
            }
        }
    }
}

/// Removing the server must not start anything: no plugin, window or runtime.
#[cfg(test)]
mod server_removal {
    #[test]
    fn happens_before_the_app_is_built() {
        let src = include_str!("lib.rs");
        let run = &src[src.find("pub fn run() {").unwrap()..];
        let remove = run
            .find("server_link::run_remove()")
            .expect("no remove mode");
        assert!(remove < run.find("tauri::Builder::default()").unwrap());
    }
}

#[cfg(test)]
mod server_ports {
    use hmux_core::flavor::Flavor;

    /// The page may only connect to ports its CSP names.
    #[test]
    fn every_csp_allows_the_server_ports() {
        const TEST_RUNS: u16 = 47603;
        let ports = [Flavor::Prod, Flavor::Dev, Flavor::Qa].map(Flavor::server_port);
        for name in [
            "tauri.conf.json",
            "tauri.dev.conf.json",
            "tauri.qa.conf.json",
        ] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(name);
            let config: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            let csp = config["app"]["security"]["csp"].as_str().unwrap();
            let connect = csp
                .split(';')
                .find(|d| d.trim().starts_with("connect-src"))
                .unwrap();
            for port in ports.into_iter().chain([TEST_RUNS]) {
                let source = format!("ws://127.0.0.1:{port}");
                assert!(
                    connect.split_whitespace().any(|s| s == source),
                    "{name} lacks {source}"
                );
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod client_mode {
    /// The server owns the data folder's store, board and tmux.
    #[test]
    fn client_mode_never_opens_the_data() {
        let src = include_str!("lib.rs");
        let start = src.find("\nfn startup_client(").expect("startup_client");
        let body = &src[start..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert!(body.contains("Link::start"), "found the wrong function");
        for bad in [
            "Store::load",
            "Tmux::new",
            "Db::open",
            "boot::",
            "AppState",
            "keep_awake",
            "event_log",
        ] {
            assert!(!body.contains(bad), "startup_client uses {bad}");
        }
    }
}

#[cfg(test)]
mod shared_startup {
    /// `src` from `start` to the end of that function.
    fn body<'a>(src: &'a str, start: &str) -> &'a str {
        let body = &src[src.find(start).unwrap_or_else(|| panic!("no {start}"))..];
        &body[..body.find("\n}\n").unwrap()]
    }

    /// Before the claim a server could still hold the folder.
    #[test]
    fn a_runtime_in_the_app_disowns_the_server_once_the_folder_is_its_own() {
        let app = body(include_str!("lib.rs"), "\nfn startup(");
        let claim = app.find("boot::claim(").expect("claim");
        let disown = app.find("server_link::disown(").expect("no disown");
        assert!(claim < disown);
    }

    #[test]
    fn app_and_server_share_the_startup_steps() {
        let app = body(include_str!("lib.rs"), "\nfn startup(");
        let server = body(
            include_str!("../../crates/hmux-daemon/src/run.rs"),
            "\npub fn start(",
        );
        for (name, src) in [("app", app), ("server", server)] {
            let mut from = 0;
            // The same steps, in the same order.
            for step in [
                "boot::migrate_data(",
                "boot::claim(",
                "boot::link_command(",
                "boot::open_tmux(",
                "boot::reconcile_store(",
                "boot::claude_setup(",
                "keep_awake::hold::start(",
            ] {
                let at = src[from..].find(step);
                from += at.unwrap_or_else(|| panic!("{name}: no {step} in its place"));
            }
            for own in ["cli_link::", "statusline_setup::", "claude_skill_setup::"] {
                assert!(!src.contains(own), "{name} calls {own} itself");
            }
        }
    }
}
