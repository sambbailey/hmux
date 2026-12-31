//! Tray, hide-on-close, `--background`, single instance, dock badge.
//!
//! Quitting (tray `Quit hmux`, ⌘Q, `osascript quit`) only detaches the
//! attached PTYs; agent tmux sessions keep running on the `hmux` socket.

use std::path::Path;

use hmux_core::status::Status;
use hmux_core::store::Store;
use tauri::image::Image;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{App, AppHandle, Listener, Manager, RunEvent, WindowEvent, Wry};

use crate::app_state::{lock, AppState};
use crate::eventlog;

pub const TRAY_ID: &str = "hmux-tray";
pub const BACKGROUND_ARG: &str = "--background";
// Tauri sends every menu's clicks to the tray's handler, the UI's context menus
// too: the prefix keeps these ids apart from theirs.
const MENU_OPEN: &str = "tray-open";
/// Mac only: the display goes dark, the agents work on.
const MENU_SCREEN_OFF: &str = "tray-screen-off";
const SCREEN_OFF_TEXT: &str = "Turn screen off";
const MENU_QUIT: &str = "tray-quit";
const MENU_STOP: &str = "tray-stop";
/// Our own ⌘Q item, in client mode.
const MENU_QUIT_KEY: &str = "tray-quit-key";
/// In the data folder once the owner has read that agents keep running.
const NOTE_FILE: &str = "quit-note-shown";

/// Number of agents whose status is NeedsYou.
pub fn needs_you_count(store: &Store) -> usize {
    store
        .workspaces
        .iter()
        .flat_map(|w| w.agents.iter())
        .filter(|a| a.status == Status::NeedsYou)
        .count()
}

/// Tray title for a needs-you count: `None` at zero, else the number.
pub fn tray_title(count: usize) -> Option<String> {
    (count > 0).then(|| count.to_string())
}

/// Whether launch args ask for a hidden (background) start.
pub fn is_background<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().any(|a| a.as_ref() == BACKGROUND_ARG)
}

/// Show, unminimize and focus the main window.
pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Whether the main window is visible and focused. Off the main thread this
/// waits for it.
pub fn window_active(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false))
}

/// Second launch (single-instance callback): bring the existing window
/// forward unless the new launch asked for `--background`.
pub fn on_second_instance(app: &AppHandle, args: Vec<String>, _cwd: String) {
    if is_background(&args) {
        eventlog::log("second instance (--background): ignored");
        return;
    }
    eventlog::log("second instance: focusing existing window");
    show_main(app);
}

/// Why hmux is about to quit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The menu bar item or ⌘Q.
    Asked,
    /// "Quit" on the page's screen for a server that does not start.
    Screen,
    Update,
    Stop,
    /// A Dock quit, a logout or a shutdown. AppKit ends the app without
    /// asking us, and they cannot be told apart here: nothing to hold up.
    #[allow(dead_code)]
    System,
}

/// Whether to say first that agents keep running.
pub fn should_note(reason: Reason, shown: bool) -> bool {
    reason == Reason::Asked && !shown
}

/// Whether a stop under way holds back a quit: half-way through it would leave
/// the server installed. The stop quits by itself, or says why it could not.
fn held_by_stop(reason: Reason, stopping: bool) -> bool {
    stopping && matches!(reason, Reason::Asked | Reason::Screen)
}

/// Where to remember the note, if it is due. `client_dir` is the data folder
/// of a client, None in the modes whose agents end with the app.
fn note_due(client_dir: Option<&Path>, reason: Reason) -> Option<&Path> {
    client_dir.filter(|d| should_note(reason, d.join(NOTE_FILE).exists()))
}

/// What the owner chose. Whether to quit.
#[cfg(any(test, target_os = "macos"))]
fn answered(dir: &Path, quit: bool) -> bool {
    if quit {
        if let Err(e) = std::fs::write(dir.join(NOTE_FILE), "") {
            eventlog::log(format!("quit note not remembered: {e}"));
        }
    }
    quit
}

/// The menu bar item and ⌘Q.
pub fn quit_asked(app: &AppHandle) {
    quit(app, Reason::Asked);
}

/// Quit, saying first what keeps running if `reason` calls for it.
pub fn quit(app: &AppHandle, reason: Reason) {
    #[cfg(target_os = "macos")]
    {
        if held_by_stop(reason, stop_holds_quits(app)) {
            return eventlog::log("quit ignored: hmux is stopping everything");
        }
        let installed = app.try_state::<std::sync::Arc<crate::server_link::Installed>>();
        let dir = installed.as_ref().map(|i| i.spec.data_dir.as_path());
        if let Some(dir) = note_due(dir, reason) {
            return note::ask(app, dir.to_path_buf());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (note_due(None, reason), held_by_stop(reason, false));
    app.exit(0);
}

/// A stop of everything is under way.
#[cfg(target_os = "macos")]
pub fn is_stopping(app: &AppHandle) -> bool {
    app.try_state::<std::sync::Arc<crate::server_link::Client>>()
        .is_some_and(|c| c.stopping())
}

/// Only an app with a server can stop everything.
#[cfg(not(target_os = "macos"))]
pub fn is_stopping(_app: &AppHandle) -> bool {
    false
}

/// As [`is_stopping`], but not for one that is stuck.
#[cfg(target_os = "macos")]
fn stop_holds_quits(app: &AppHandle) -> bool {
    app.try_state::<std::sync::Arc<crate::server_link::Client>>()
        .is_some_and(|c| c.holds_quits(std::time::Instant::now()))
}

/// Where Quit is among the names of a menu's predefined items, empty for the
/// others. Unbundled apps get "&Quit", without the app's name.
#[cfg(target_os = "macos")]
fn quit_at(names: impl Iterator<Item = String>) -> Option<usize> {
    names
        .map(|n| n.trim_start_matches('&').to_string())
        .position(|n| n == "Quit" || n.starts_with("Quit "))
}

/// The app menu's Quit ends the app in AppKit, past us: ours takes its place.
#[cfg(target_os = "macos")]
fn own_quit_item(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::MenuItemKind;
    let Some(menu) = app.menu() else {
        return Ok(());
    };
    let Some(MenuItemKind::Submenu(sub)) = menu.items()?.into_iter().next() else {
        return Ok(());
    };
    let items = sub.items()?;
    let names = items.iter().map(|i| match i {
        MenuItemKind::Predefined(p) => p.text().unwrap_or_default(),
        _ => String::new(),
    });
    let Some(at) = quit_at(names) else {
        eventlog::log("app menu: no Quit item to replace");
        return Ok(());
    };
    sub.remove_at(at)?;
    let text = format!("Quit {}", crate::FLAVOR.product_name());
    let key = Some("CmdOrCtrl+Q");
    let quit = MenuItem::with_id(app, MENU_QUIT_KEY, text, true, key)?;
    sub.insert(&quit, at)
}

/// The note before the first quit.
#[cfg(target_os = "macos")]
mod note {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

    use tauri::AppHandle;

    use crate::mac_alert::{self, Alert, Button};
    use crate::{eventlog, FLAVOR};

    pub fn quit_note(working: Option<usize>) -> Alert {
        let name = FLAVOR.product_name();
        let still = match working {
            Some(1) => "1 agent is still working, and schedules".into(),
            Some(n) if n > 1 => format!("{n} agents are still working, and schedules"),
            _ => "Schedules".into(),
        };
        Alert {
            title: "Your agents will keep running".into(),
            paragraphs: vec![
                format!("Quitting {name} only closes the window. {still} still run."),
                format!("To stop them, open {name}, click its icon in the menu bar and choose “Stop {name} and all agents…”."),
            ],
            cancel: "Cancel".into(),
            action: format!("Quit {name}"),
            default: Button::Action,
            destructive: false,
        }
    }

    /// The note is open, or waits for another alert.
    static ASKING: AtomicBool = AtomicBool::new(false);

    /// Ask off the main thread, and quit if told to.
    pub fn ask(app: &AppHandle, data_dir: PathBuf) {
        if ASKING.swap(true, SeqCst) {
            return;
        }
        let app = app.clone();
        let spawned = std::thread::Builder::new()
            .name("hmux-quit-note".into())
            .spawn(move || {
                // A stop may have begun while another alert was open.
                let quit = mac_alert::ask_if(&app, || {
                    (!super::stop_holds_quits(&app)).then(|| quit_note(super::working_count()))
                });
                ASKING.store(false, SeqCst);
                if super::answered(&data_dir, quit) {
                    app.exit(0);
                }
            });
        if let Err(e) = spawned {
            ASKING.store(false, SeqCst);
            eventlog::log(format!("quit note: {e}"));
        }
    }
}

/// Setup step: tray, badge listener, initial window visibility.
pub fn setup(app: &mut App) -> anyhow::Result<()> {
    // tauri.conf.json's window title is prod's; the overlay can't patch one
    // element of the windows array, so the flavour sets it here.
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_title(crate::FLAVOR.product_name());
    }
    build_tray(app)?;
    #[cfg(target_os = "macos")]
    if is_client(app.handle()) {
        own_quit_item(app.handle())?;
    }

    let handle = app.handle().clone();
    app.listen_any("agent-status", move |_| refresh_counts_detached(&handle));
    let handle = app.handle().clone();
    app.listen_any("agent-removed", move |_| refresh_counts_detached(&handle));
    let handle = app.handle().clone();
    app.listen_any("workspace-removed", move |_| {
        refresh_counts_detached(&handle)
    });
    refresh_counts(app.handle());

    let args: Vec<String> = std::env::args().collect();
    if is_background(&args) {
        eventlog::log("launched with --background: window stays hidden");
    } else {
        show_main(app.handle());
    }
    Ok(())
}

/// One row of the menu bar menu.
#[derive(Debug, PartialEq)]
pub enum Row {
    /// Disabled: how many agents are working.
    Status(String),
    Line,
    Open(String),
    ScreenOff,
    Quit(String),
    Stop(String),
}

fn status_text(working: Option<usize>) -> String {
    match working {
        Some(0) => "No agents working".into(),
        Some(1) => "1 agent working".into(),
        Some(n) => format!("{n} agents working"),
        None => "Reconnecting…".into(),
    }
}

/// `client`: the agents run in a server, so quitting and stopping differ.
/// `working` is None while the link to it is down.
pub fn menu_rows(client: bool, working: Option<usize>) -> Vec<Row> {
    let name = crate::FLAVOR.product_name();
    let open = Row::Open(format!("Open {name}"));
    let mut rows = Vec::new();
    if client {
        rows.extend([Row::Status(status_text(working)), Row::Line]);
    }
    rows.push(open);
    if cfg!(target_os = "macos") {
        rows.push(Row::ScreenOff);
    }
    if client {
        rows.extend([
            Row::Quit(format!("Quit {name}, keep agents running")),
            Row::Line,
            Row::Stop(format!("Stop {name} and all agents…")),
        ]);
    } else {
        rows.push(Row::Quit(format!("Quit {name}")));
    }
    rows
}

/// The disabled row, kept to change its text.
struct StatusRow(MenuItem<Wry>);

/// The Stop row, kept to disable it during a stop.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct StopRow(MenuItem<Wry>);

/// Agents at work, as the server last said; `usize::MAX` while unknown.
static SERVER_WORKING: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(usize::MAX);

/// How many agents are working; None while the link to the server is down.
pub fn working_count() -> Option<usize> {
    let n = SERVER_WORKING.load(std::sync::atomic::Ordering::SeqCst);
    (n != usize::MAX).then_some(n)
}

/// Show `working` in the menu. The text is set on the main thread, which the
/// caller does not wait for.
pub fn set_server_working(app: &AppHandle, working: Option<usize>) {
    SERVER_WORKING.store(
        working.unwrap_or(usize::MAX),
        std::sync::atomic::Ordering::SeqCst,
    );
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(row) = handle.try_state::<StatusRow>() {
            let _ = row.0.set_text(status_text(working_count()));
        }
    });
}

fn is_client(app: &AppHandle) -> bool {
    #[cfg(target_os = "macos")]
    return app
        .try_state::<std::sync::Arc<crate::server_link::Client>>()
        .is_some();
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        false
    }
}

fn build_tray(app: &mut App) -> anyhow::Result<TrayIcon> {
    let name = crate::FLAVOR.product_name();
    let mut items: Vec<Box<dyn IsMenuItem<Wry>>> = Vec::new();
    for row in menu_rows(is_client(app.handle()), working_count()) {
        let (id, text) = match row {
            Row::Line => {
                items.push(Box::new(PredefinedMenuItem::separator(app)?));
                continue;
            }
            Row::Status(text) => {
                let item = MenuItem::new(app, text, false, None::<&str>)?;
                app.manage(StatusRow(item.clone()));
                items.push(Box::new(item));
                continue;
            }
            Row::Open(text) => (MENU_OPEN, text),
            Row::ScreenOff => (MENU_SCREEN_OFF, SCREEN_OFF_TEXT.into()),
            Row::Quit(text) => (MENU_QUIT, text),
            Row::Stop(text) => {
                let item = MenuItem::with_id(app, MENU_STOP, text, true, None::<&str>)?;
                app.manage(StopRow(item.clone()));
                items.push(Box::new(item));
                continue;
            }
        };
        items.push(Box::new(MenuItem::with_id(
            app,
            id,
            text,
            true,
            None::<&str>,
        )?));
    }
    let items: Vec<&dyn IsMenuItem<Wry>> = items.iter().map(|i| i.as_ref()).collect();
    let menu = Menu::with_items(app, &items)?;
    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(tray_icon())
        .icon_as_template(true)
        .menu(&menu)
        .tooltip(name)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            MENU_OPEN => show_main(app),
            MENU_SCREEN_OFF => turn_screen_off(),
            MENU_QUIT => {
                eventlog::log("quit requested from tray");
                quit_asked(app);
            }
            // From the app menu, which this handler hears too.
            MENU_QUIT_KEY => {
                eventlog::log("quit requested with the keyboard");
                quit_asked(app);
            }
            #[cfg(target_os = "macos")]
            MENU_STOP => stop::asked(app),
            _ => {}
        })
        .build(app)?;
    #[cfg(target_os = "macos")]
    moon_when_opened();
    Ok(tray)
}

/// The system's moon beside "Turn screen off". Set on the native item: Tauri's
/// own menu icons keep their colour, this one follows the menu's. The native
/// menu is out of reach until it opens, so it is set as it does.
#[cfg(target_os = "macos")]
fn moon_when_opened() {
    use objc2_app_kit::{NSImage, NSMenu, NSMenuDidBeginTrackingNotification};
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSString};

    let opened = block2::RcBlock::new(|note: std::ptr::NonNull<NSNotification>| {
        // SAFETY: the notification is valid for the length of the call.
        let menu = unsafe { note.as_ref() }
            .object()
            .and_then(|o| o.downcast::<NSMenu>().ok());
        let Some(item) = menu.and_then(|m| m.itemWithTitle(&NSString::from_str(SCREEN_OFF_TEXT)))
        else {
            return;
        };
        if item.image().is_none() {
            let moon = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("moon"),
                None,
            );
            item.setImage(moon.as_deref());
        }
    });
    // SAFETY: AppKit posts this on the main thread, where the block runs. The
    // observer is never removed: the menu lives as long as the app.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSMenuDidBeginTrackingNotification),
            None,
            None,
            &opened,
        );
    }
}

/// Turn the display off now. Whether the Mac then stays awake is up to
/// "Keep this Mac awake" (`hmux_runtime::keep_awake`).
fn turn_screen_off() {
    run_detached(|| {
        let ran = std::process::Command::new("/usr/bin/pmset")
            .arg("displaysleepnow")
            .status();
        eventlog::log(match ran {
            Ok(s) if s.success() => "screen turned off from tray".into(),
            Ok(s) => format!("screen off failed: {s}"),
            Err(e) => format!("screen off failed: {e}"),
        });
    });
}

/// "Stop hmux and all agents…": the words, and the steps behind them.
#[cfg(target_os = "macos")]
mod stop {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use tauri::{AppHandle, Manager};

    use crate::mac_alert::{self, Alert, Button};
    use crate::server_link::{self, Client, Installed, Steps, Stop};
    use crate::{eventlog, server_agent, FLAVOR};

    /// How long the server's job may take to go.
    const GONE_WAIT: Duration = Duration::from_secs(10);

    pub fn stop_note(working: Option<usize>) -> Alert {
        let name = FLAVOR.product_name();
        let agents = working.map(|n| match n {
            0 => "No agents are working right now.".into(),
            1 => "1 agent is working. It will stop in the middle of what it’s doing.".into(),
            n => format!(
                "{n} agents are working. They will stop in the middle of what they’re doing."
            ),
        });
        let rest = format!(
            "Terminals and schedules stop too. Conversations are kept, and nothing starts again until you open {name}."
        );
        Alert {
            title: format!("Stop {name} and all agents?"),
            paragraphs: agents.into_iter().chain([rest]).collect(),
            cancel: "Cancel".into(),
            action: "Stop everything".into(),
            default: Button::Cancel,
            destructive: true,
        }
    }

    pub fn stop_failed(why: String) -> Alert {
        Alert {
            title: format!("{} couldn’t stop everything", FLAVOR.product_name()),
            paragraphs: vec![why],
            cancel: String::new(),
            action: "OK".into(),
            default: Button::Action,
            destructive: false,
        }
    }

    struct AppSteps {
        app: AppHandle,
        client: Arc<Client>,
        installed: Arc<Installed>,
    }

    impl Steps for AppSteps {
        fn server(&self) -> Result<(), String> {
            let report =
                self.client
                    .call("stop_all", serde_json::json!({}), server_link::STOP_WAIT)?;
            server_link::stop_report(&report)
        }

        fn uninstall(&self) -> Result<(), String> {
            let i = &self.installed;
            server_agent::uninstall(i.method, &i.spec).map_err(|e| format!("{e:#}"))?;
            server_link::disown(&i.spec.data_dir);
            Ok(())
        }

        fn gone(&self) -> Result<(), String> {
            let label = &self.installed.spec.label;
            let end = Instant::now() + GONE_WAIT;
            while !server_agent::gone(label) {
                if Instant::now() >= end {
                    return Err(format!("{label} is still there"));
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(())
        }

        fn quit(&self) {
            eventlog::log("stop: everything stopped, quitting");
            super::quit(&self.app, super::Reason::Stop);
        }
    }

    /// The menu bar item: ask, then stop, off the main thread.
    pub fn asked(app: &AppHandle) {
        let (Some(client), Some(installed)) = (
            app.try_state::<Arc<Client>>(),
            app.try_state::<Arc<Installed>>(),
        ) else {
            return;
        };
        let steps = AppSteps {
            app: app.clone(),
            client: client.inner().clone(),
            installed: installed.inner().clone(),
        };
        let spawned = std::thread::Builder::new()
            .name("hmux-stop".into())
            .spawn(move || run(steps));
        if let Err(e) = spawned {
            eventlog::log(format!("stop: {e}"));
        }
    }

    /// The menu item follows the stop. Posted, as in [`super::set_server_working`].
    fn show_running(app: &AppHandle) {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(row) = handle.try_state::<super::StopRow>() {
                let _ = row.0.set_enabled(!super::is_stopping(&handle));
            }
        });
    }

    /// Shows in the menu that the stop is over, also after a panic.
    struct ShowOver<'a>(&'a AppHandle);

    impl Drop for ShowOver<'_> {
        fn drop(&mut self) {
            show_running(self.0);
        }
    }

    fn run(steps: AppSteps) {
        let app = &steps.app;
        let confirm = || {
            show_running(app);
            let yes = mac_alert::ask_if(app, || Some(stop_note(super::working_count())));
            if yes {
                eventlog::log("stop: asked from the menu bar");
            }
            yes
        };
        let over = ShowOver(app);
        let end = steps.client.stop(confirm, &steps);
        drop(over);
        match end {
            Stop::Quitting | Stop::Cancelled => {}
            Stop::Busy => eventlog::log("stop ignored: one is under way"),
            Stop::Failed(why) => {
                eventlog::log(format!("stop failed: {why}"));
                mac_alert::ask(app, stop_failed(why));
            }
        }
    }
}

/// Menu bar glyph: the "A" monogram as a black-on-transparent template
/// (18pt @2x). macOS tints templates for light/dark menu bars.
pub fn tray_icon() -> Image<'static> {
    tauri::include_image!("icons/tray/tray@2x.png")
}

/// Run `f` on its own thread and return at once.
fn run_detached(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("hmux-tray-refresh".into())
        .spawn(f);
}

/// Runs one work function at a time on a background thread, re-running it once more if it
/// was asked again while running: the last request always sees the latest state, however
/// the requests interleave (two threads applying counts out of order would leave a stale badge).
#[derive(Default)]
struct Coalescer {
    pending: std::sync::atomic::AtomicBool,
    running: std::sync::atomic::AtomicBool,
}

impl Coalescer {
    fn kick(self: &std::sync::Arc<Self>, work: std::sync::Arc<dyn Fn() + Send + Sync>) {
        use std::sync::atomic::Ordering::SeqCst;
        self.pending.store(true, SeqCst);
        if self.running.swap(true, SeqCst) {
            return; // the running worker will run once more for this request
        }
        let me = self.clone();
        run_detached(move || loop {
            me.pending.store(false, SeqCst);
            work();
            if me.pending.load(SeqCst) {
                continue;
            }
            me.running.store(false, SeqCst);
            // A request that arrived between the check and the release: take over again.
            if me.pending.load(SeqCst) && !me.running.swap(true, SeqCst) {
                continue;
            }
            break;
        });
    }

    #[cfg(test)]
    fn busy(&self) -> bool {
        self.running.load(std::sync::atomic::Ordering::SeqCst)
    }
}

static TRAY_REFRESH: std::sync::LazyLock<std::sync::Arc<Coalescer>> =
    std::sync::LazyLock::new(Default::default);

/// [`refresh_counts`] off the calling thread: setting the tray title waits for the main
/// thread, and event emitters can hold locks the main thread is waiting for.
fn refresh_counts_detached(app: &AppHandle) {
    let app = app.clone();
    TRAY_REFRESH.kick(std::sync::Arc::new(move || refresh_counts(&app)));
}

/// The needs-you count when the runtime, and so the store, is in a server.
static SERVER_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Show `count` from the server, off the calling thread.
pub fn set_server_count(app: &AppHandle, count: usize) {
    SERVER_COUNT.store(count, std::sync::atomic::Ordering::SeqCst);
    refresh_counts_detached(app);
}

/// The count shown last; none before the first.
static SHOWN_COUNT: std::sync::Mutex<Option<usize>> = std::sync::Mutex::new(None);

/// The log line for `count`, when it is not what `shown` holds.
fn badge_line(shown: &mut Option<usize>, count: usize) -> Option<String> {
    (shown.replace(count) != Some(count)).then(|| format!("badge {count}"))
}

/// Recompute the needs-you count and push it to the tray title and dock badge.
pub fn refresh_counts(app: &AppHandle) {
    let count = match app.try_state::<AppState>() {
        Some(state) => needs_you_count(&lock(&state.store)),
        None => SERVER_COUNT.load(std::sync::atomic::Ordering::SeqCst),
    };
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_title(tray_title(count));
    }
    #[cfg(target_os = "macos")]
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_badge_count((count > 0).then_some(count as i64));
    }
    if let Some(line) = badge_line(&mut lock(&SHOWN_COUNT), count) {
        eventlog::log(line);
    }
}

/// Main window close → hide instead (agents and app keep running).
/// Returns true when the event was handled.
pub fn on_window_event(window: &tauri::Window, event: &WindowEvent) -> bool {
    if window.label() != "main" {
        return false;
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        api.prevent_close();
        crate::window_state::save(window.app_handle());
        let _ = window.hide();
        eventlog::log("main window hidden (close)");
        return true;
    }
    false
}

/// App run-loop events: detach all PTYs on exit (tmux untouched) and let go
/// of every Claude (ACP) tab's tmux-hosted adapter, still running (the next
/// open reconnects to it; only a plain child adapter ends); show the window
/// when the dock icon is clicked while hidden.
pub fn on_run_event(app: &AppHandle, event: &RunEvent) {
    match event {
        RunEvent::Exit => {
            crate::window_state::save(app);
            // No Claude run for a remote is left behind.
            if let Some(here) = app.try_state::<std::sync::Arc<crate::remote_cmds::ClaudeHere>>() {
                here.quit();
            }
            // No ssh -L is left running after the app quits.
            if let Some(remotes) = app.try_state::<std::sync::Arc<crate::remotes::Remotes>>() {
                remotes.shutdown();
            }
            let Some(state) = app.try_state::<AppState>() else {
                return eventlog::log("exit: no runtime in this process");
            };
            state.detach_all();
            if let Some(rt) = state.acp.get() {
                rt.detach_all();
            }
            eventlog::log(
                "exit: panes detached, tmux sessions left running, Claude tabs left running",
            );
            hmux_runtime::unsaved::last_try(&state.core);
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            #[cfg(feature = "qa")]
            if let Some(launch) = app.try_state::<crate::server_link::Launch>() {
                if !launch.shows(std::time::Instant::now()) {
                    return eventlog::log("asked to open again while starting hidden: ignored");
                }
            }
            show_main(app)
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    /// The tray's handler hears every menu, so a tab menu's "stop" once asked
    /// to stop all agents.
    #[test]
    fn our_menu_ids_are_not_used_by_the_ui_menus() {
        let ui = [
            include_str!("../../ui/src/app/agent-menu.service.ts"),
            include_str!("../../ui/src/app/workspace-menu.service.ts"),
        ];
        for id in [
            super::MENU_OPEN,
            super::MENU_QUIT,
            super::MENU_STOP,
            super::MENU_QUIT_KEY,
        ] {
            assert!(id.starts_with("tray-"), "{id} needs the tray- prefix");
        }
        for src in ui {
            for quote in ['\'', '"', '`'] {
                assert!(!src.contains(&format!("{quote}tray-")));
            }
        }
    }

    #[test]
    fn the_badge_is_logged_only_when_it_changes() {
        let mut shown = None;
        let mut line = |count| badge_line(&mut shown, count);
        assert_eq!(line(0).as_deref(), Some("badge 0"));
        assert_eq!(line(0), None);
        assert_eq!(line(1).as_deref(), Some("badge 1"));
        assert_eq!(line(1), None);
        assert_eq!(line(0).as_deref(), Some("badge 0"));
    }

    #[test]
    fn coalesced_refresh_always_ends_on_the_latest_state() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        for _ in 0..50 {
            let latest = Arc::new(AtomicUsize::new(0));
            let applied = Arc::new(AtomicUsize::new(0));
            let co = Arc::new(Coalescer::default());
            let mut hs = Vec::new();
            for n in 1..=20 {
                let (co, latest, applied) = (co.clone(), latest.clone(), applied.clone());
                hs.push(std::thread::spawn(move || {
                    latest.store(n, Ordering::SeqCst);
                    let (l, a) = (latest.clone(), applied.clone());
                    co.kick(Arc::new(move || {
                        let v = l.load(Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_micros(200));
                        a.store(v, Ordering::SeqCst);
                    }));
                }));
            }
            for h in hs {
                h.join().unwrap();
            }
            let t = std::time::Instant::now();
            while co.busy() && t.elapsed() < std::time::Duration::from_secs(2) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert_eq!(
                applied.load(Ordering::SeqCst),
                latest.load(Ordering::SeqCst),
                "the badge ended on a stale count"
            );
        }
    }

    /// The tray refresh waits for the main thread. Event listeners run on whichever thread
    /// emitted the event, often with the Claude runtime's tabs lock held, while main-thread
    /// commands wait for that lock: a listener that refreshes inline deadlocks the app.
    #[test]
    fn event_listeners_never_refresh_the_tray_inline() {
        let src = include_str!("lifecycle.rs");
        let bad: Vec<&str> = src
            .lines()
            .filter(|l| {
                l.contains("listen_any")
                    && l.contains("refresh_counts(")
                    && !l.contains("refresh_counts_detached")
            })
            .collect();
        assert!(bad.is_empty(), "inline refresh in a listener: {bad:?}");
    }

    #[test]
    fn run_detached_does_not_wait_for_the_work() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        run_detached(move || {
            let _ = rx.recv();
            let _ = done_tx.send(());
        });
        // We got here although the work is still blocked.
        tx.send(()).unwrap();
        done_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
    }

    #[test]
    fn the_menu_rows_for_0_1_2_and_unknown() {
        let name = crate::FLAVOR.product_name();
        for (working, first) in [
            (Some(0), "No agents working"),
            (Some(1), "1 agent working"),
            (Some(2), "2 agents working"),
            (None, "Reconnecting…"),
        ] {
            assert_eq!(
                menu_rows(true, working),
                [
                    Row::Status(first.into()),
                    Row::Line,
                    Row::Open(format!("Open {name}")),
                    #[cfg(target_os = "macos")]
                    Row::ScreenOff,
                    Row::Quit(format!("Quit {name}, keep agents running")),
                    Row::Line,
                    Row::Stop(format!("Stop {name} and all agents…")),
                ]
            );
            assert_eq!(
                menu_rows(false, working),
                [
                    Row::Open(format!("Open {name}")),
                    #[cfg(target_os = "macos")]
                    Row::ScreenOff,
                    Row::Quit(format!("Quit {name}")),
                ]
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_stop_text_for_0_1_2_and_unknown() {
        use super::stop::{stop_failed, stop_note};
        use crate::mac_alert::Button;
        let name = crate::FLAVOR.product_name();
        let rest = format!("Terminals and schedules stop too. Conversations are kept, and nothing starts again until you open {name}.");
        for (working, first) in [
            (Some(0), Some("No agents are working right now.")),
            (
                Some(1),
                Some("1 agent is working. It will stop in the middle of what it’s doing."),
            ),
            (
                Some(2),
                Some("2 agents are working. They will stop in the middle of what they’re doing."),
            ),
            (None, None),
        ] {
            let a = stop_note(working);
            assert_eq!(a.title, format!("Stop {name} and all agents?"));
            let mut want: Vec<String> = first.map(String::from).into_iter().collect();
            want.push(rest.clone());
            assert_eq!(a.paragraphs, want);
            assert_eq!(
                (a.cancel.as_str(), a.action.as_str()),
                ("Cancel", "Stop everything")
            );
            assert_eq!(a.default, Button::Cancel);
            assert!(a.destructive);
        }
        let a = stop_failed("tmux is gone".into());
        assert_eq!(a.title, format!("{name} couldn’t stop everything"));
        assert_eq!(a.paragraphs, ["tmux is gone"]);
        assert_eq!((a.cancel.as_str(), a.action.as_str()), ("", "OK"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_quit_note_for_0_1_2_and_unknown() {
        use super::note::quit_note;
        use crate::mac_alert::Button;
        let name = crate::FLAVOR.product_name();
        let closes = format!("Quitting {name} only closes the window.");
        let none = format!("{closes} Schedules still run.");
        let how = format!("To stop them, open {name}, click its icon in the menu bar and choose “Stop {name} and all agents…”.");
        for (working, first) in [
            (None, none.clone()),
            (Some(0), none.clone()),
            (
                Some(1),
                format!("{closes} 1 agent is still working, and schedules still run."),
            ),
            (
                Some(2),
                format!("{closes} 2 agents are still working, and schedules still run."),
            ),
        ] {
            let a = quit_note(working);
            assert_eq!(a.title, "Your agents will keep running");
            assert_eq!(a.paragraphs, [first, how.clone()]);
            assert_eq!(
                (a.cancel, a.action),
                ("Cancel".to_string(), format!("Quit {name}"))
            );
            assert_eq!(a.default, Button::Action);
            assert!(!a.destructive);
        }
    }

    #[test]
    fn shown_once_and_not_after_cancel() {
        let data = tempfile::tempdir().unwrap();
        let due = || note_due(Some(data.path()), Reason::Asked).is_some();
        assert!(due());
        // Cancel: not quit, and nothing kept.
        assert!(!answered(data.path(), false));
        assert!(due());
        assert!(answered(data.path(), true));
        assert!(data.path().join("quit-note-shown").is_file());
        assert!(!due());
    }

    #[test]
    fn an_update_a_stop_and_a_logout_never_ask() {
        for reason in [Reason::Update, Reason::Stop, Reason::Screen, Reason::System] {
            assert!(!should_note(reason, false), "{reason:?}");
            assert!(!should_note(reason, true), "{reason:?}");
        }
        assert!(should_note(Reason::Asked, false));
        assert!(!should_note(Reason::Asked, true));
    }

    #[test]
    fn a_stop_holds_back_only_what_the_owner_asks() {
        for (reason, held) in [
            (Reason::Asked, true),
            (Reason::Screen, true),
            (Reason::Stop, false),
            (Reason::Update, false),
            (Reason::System, false),
        ] {
            assert_eq!(held_by_stop(reason, true), held, "{reason:?}");
            assert!(!held_by_stop(reason, false), "{reason:?}");
        }
    }

    /// The names tauri's default menu gives them, on their own and in a bundle.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_quit_item_is_found_by_its_name() {
        let found = |names: &[&str]| quit_at(names.iter().map(|n| n.to_string()));
        assert_eq!(
            found(&["About hmux QA", "", "Hide", "Quit hmux QA"]),
            Some(3)
        );
        assert_eq!(found(&["&About", "&Quit", "&Hide"]), Some(1));
        assert_eq!(found(&["About Quitter", "Hide"]), None);
    }

    /// Only a client has a data folder to give.
    #[test]
    fn other_modes_never_ask() {
        assert_eq!(note_due(None, Reason::Asked), None);
    }

    use super::*;
    use hmux_core::paths::Paths;
    use hmux_core::status::Status;
    use hmux_core::store::AgentKind;

    #[test]
    fn needs_you_count_counts_needs_you_agents() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("Scran", dir.path()).unwrap().0;
        for st in [Status::NeedsYou, Status::Done, Status::NeedsYou] {
            let a = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
            store.agent_mut(&a).unwrap().status = st;
        }
        assert_eq!(needs_you_count(&store), 2);
        assert_eq!(tray_title(2).as_deref(), Some("2"));
        assert_eq!(tray_title(0), None);
    }

    #[test]
    fn tray_icon_is_a_36px_black_template_glyph() {
        let icon = tray_icon();
        assert_eq!((icon.width(), icon.height()), (36, 36));
        let rgba = icon.rgba();
        // Template images must be pure black; only alpha carries the shape.
        assert!(rgba
            .chunks(4)
            .all(|p| p[3] == 0 || (p[0], p[1], p[2]) == (0, 0, 0)));
        let opaque = rgba.chunks(4).filter(|p| p[3] > 128).count();
        assert!(opaque > 100 && opaque < 36 * 36 / 2, "opaque px: {opaque}");
    }

    #[test]
    fn background_arg_detected() {
        assert!(is_background(&["/x/hmux", "--background"]));
        assert!(!is_background(&["/x/hmux"]));
    }
}
