//! Tray, hide-on-close, `--background`, single instance, dock badge.
//!
//! Quitting (tray `Quit hmux`, ⌘Q, `osascript quit`) only detaches the
//! attached PTYs; agent tmux sessions keep running on the `hmux` socket.

use hmux_core::status::Status;
use hmux_core::store::Store;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{App, AppHandle, Listener, Manager, RunEvent, WindowEvent};

use crate::app_state::{lock, AppState};
use crate::eventlog;

pub const TRAY_ID: &str = "hmux-tray";
pub const BACKGROUND_ARG: &str = "--background";
const MENU_OPEN: &str = "open";
const MENU_QUIT: &str = "quit";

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

/// Setup step: tray, badge listener, initial window visibility.
pub fn setup(app: &mut App) -> anyhow::Result<()> {
    // tauri.conf.json's window title is prod's; the overlay can't patch one
    // element of the windows array, so the flavour sets it here.
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.set_title(crate::FLAVOR.product_name());
    }
    build_tray(app)?;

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

fn build_tray(app: &mut App) -> anyhow::Result<TrayIcon> {
    let name = crate::FLAVOR.product_name();
    let open = MenuItem::with_id(app, MENU_OPEN, format!("Open {name}"), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, format!("Quit {name}"), true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let tray = TrayIconBuilder::with_id(TRAY_ID)
        .icon(tray_icon())
        .icon_as_template(true)
        .menu(&menu)
        .tooltip(name)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            MENU_OPEN => show_main(app),
            MENU_QUIT => {
                eventlog::log("quit requested from tray");
                app.exit(0);
            }
            _ => {}
        })
        .build(app)?;
    Ok(tray)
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
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main(app),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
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
