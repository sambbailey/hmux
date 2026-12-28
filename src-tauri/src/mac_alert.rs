//! A native alert with the app's own words and buttons.

use std::cell::Cell;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSApplication, NSButtonCell};
use objc2_foundation::{NSString, NSTimer};
use tauri::AppHandle;

use crate::eventlog;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Cancel,
    Action,
}

pub struct Alert {
    pub title: String,
    pub paragraphs: Vec<String>,
    /// Empty for an alert with one button.
    pub cancel: String,
    pub action: String,
    /// The one Return presses. Esc always cancels.
    pub default: Button,
    pub destructive: bool,
}

/// One alert at a time; the others wait.
static TURN: Mutex<()> = Mutex::new(());

fn in_turn(turn: &Mutex<()>, show: impl FnOnce() -> bool) -> bool {
    let _one = turn.lock().unwrap_or_else(|e| e.into_inner());
    show()
}

/// Show `a`, after any alert that is open, and wait for the answer: true for
/// the action button. Not from the main thread, which has to run the alert
/// while the caller waits.
pub fn ask(app: &AppHandle, a: Alert) -> bool {
    ask_if(app, || Some(a))
}

/// [`ask`] with an alert made when its turn comes, or none if it is no longer
/// wanted: then false.
pub fn ask_if(app: &AppHandle, make: impl FnOnce() -> Option<Alert>) -> bool {
    if MainThreadMarker::new().is_some() {
        eventlog::log("alert: asked from the main thread");
        return false;
    }
    in_turn(&TURN, || {
        let Some(a) = make() else {
            return false;
        };
        let (tx, rx) = channel();
        let posted = app.run_on_main_thread(move || show_from_run_loop(a, tx));
        posted.is_ok() && rx.recv().unwrap_or(false)
    })
}

/// The alert runs from a timer of its own: tao holds a lock while it calls us,
/// and takes it again for a terminate or a Dock click. A modal inside our call
/// would hang there, and hold up a logout.
fn show_from_run_loop(a: Alert, answer: Sender<bool>) {
    let waiting = Cell::new(Some((a, answer)));
    let block = RcBlock::new(move |_| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if let Some((a, answer)) = waiting.take() {
            let _ = answer.send(run_modal(mtm, &a));
        }
    });
    // SAFETY: the timer is on the main run loop, so the block stays on this thread.
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(0.0, false, &block) };
}

fn run_modal(mtm: MainThreadMarker, a: &Alert) -> bool {
    // The window is often hidden when the menu bar asks.
    #[allow(deprecated)]
    NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(&a.title));
    alert.setInformativeText(&NSString::from_str(&a.paragraphs.join("\n\n")));
    // The first button gets Return, and one titled Cancel gets Esc.
    let action = alert.addButtonWithTitle(&NSString::from_str(&a.action));
    action.setHasDestructiveAction(a.destructive);
    let cancel = (!a.cancel.is_empty()).then(|| {
        let cancel = alert.addButtonWithTitle(&NSString::from_str(&a.cancel));
        cancel.setKeyEquivalent(&NSString::from_str("\u{1b}"));
        cancel
    });
    alert.layout();
    let window = alert.window();
    if let (Button::Cancel, Some(cancel)) = (a.default, &cancel) {
        // Its own key stays Esc; the window's default button takes Return.
        action.setKeyEquivalent(&NSString::from_str(""));
        let cell = cancel
            .cell()
            .and_then(|c| c.downcast::<NSButtonCell>().ok());
        window.setDefaultButtonCell(cell.as_deref());
    }
    // A logout or a restart must not wait for an answer.
    window.setPreventsApplicationTerminationWhenModal(false);
    alert.runModal() == NSAlertFirstButtonReturn
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    use std::time::Duration;

    #[test]
    fn an_alert_waits_its_turn_and_is_made_then() {
        let turn = Mutex::new(());
        let first_open = AtomicBool::new(false);
        let made = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                in_turn(&turn, || {
                    first_open.store(true, SeqCst);
                    std::thread::sleep(Duration::from_millis(200));
                    assert!(!made.load(SeqCst), "two alerts at once");
                    false
                })
            });
            while !first_open.load(SeqCst) {
                std::thread::yield_now();
            }
            assert!(in_turn(&turn, || {
                made.store(true, SeqCst);
                true
            }));
        });
    }
}
