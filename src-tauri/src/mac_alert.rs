//! A native alert with the app's own words and buttons.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, Sender};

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

/// One at a time.
static SHOWING: AtomicBool = AtomicBool::new(false);

/// Show `a` and wait for the answer: true for the action button. Not from the
/// main thread, which has to run the alert while the caller waits.
pub fn ask(app: &AppHandle, a: Alert) -> bool {
    if MainThreadMarker::new().is_some() {
        eventlog::log("alert: asked from the main thread");
        return false;
    }
    if SHOWING.swap(true, SeqCst) {
        return false;
    }
    let (tx, rx) = channel();
    let posted = app.run_on_main_thread(move || show_from_run_loop(a, tx));
    let answer = posted.is_ok() && rx.recv().unwrap_or(false);
    SHOWING.store(false, SeqCst);
    answer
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
