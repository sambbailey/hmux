//! Holds off the Mac's idle sleep while local agents or the ticket board work, or always (Settings › General). The decision is
//! [`super::wanted`]'s; the screen may still turn off, and closing the lid still
//! sleeps. macOS drops the hold when this process exits, even a crash.
//! Started by the process that runs the agents: the app, or its local server.

use crate::host::Host;

/// Something that can hold off sleep.
#[cfg(any(target_os = "macos", test))]
pub trait Hold {
    fn start(&mut self);
    fn end(&mut self);
}

/// Start or end the hold when `want` differs from `held`. Whether it changed.
#[cfg(any(target_os = "macos", test))]
pub fn apply(hold: &mut impl Hold, held: &mut bool, want: bool) -> bool {
    if *held == want {
        return false;
    }
    if want {
        hold.start();
    } else {
        hold.end();
    }
    *held = want;
    true
}

/// Watch the agents from a thread of its own.
#[cfg(target_os = "macos")]
pub fn start<H: Host>(host: H) {
    use super::{wanted, Gate, TICK};
    use crate::app_state::now_ms;
    use crate::eventlog;

    let spawned = std::thread::Builder::new()
        .name("hmux-keep-awake".into())
        .spawn(move || {
            let (mut hold, mut held, mut gate) =
                (macos::Activity::default(), false, Gate::default());
            loop {
                let now = now_ms();
                let want = wanted(&host, &mut gate, now);
                if objc2::rc::autoreleasepool(|_| apply(&mut hold, &mut held, want)) {
                    let to = if held { "on" } else { "off" };
                    eventlog::log(format!("keep awake: {to}"));
                }
                std::thread::sleep(TICK);
            }
        });
    if let Err(e) = spawned {
        eventlog::log(format!("keep awake unavailable: {e}"));
    }
}

/// Only macOS is kept awake.
#[cfg(not(target_os = "macos"))]
pub fn start<H: Host>(_host: H) {}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

    /// What `pmset -g assertions` shows.
    const REASON: &str = "hmux: agents working";

    /// The running `NSProcessInfo` activity, if any.
    #[derive(Default)]
    pub struct Activity(Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>);

    impl super::Hold for Activity {
        fn start(&mut self) {
            self.0 = Some(
                NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                    NSActivityOptions::IdleSystemSleepDisabled,
                    &NSString::from_str(REASON),
                ),
            );
        }

        fn end(&mut self) {
            if let Some(token) = self.0.take() {
                // SAFETY: the token came from `beginActivityWithOptions:reason:`.
                unsafe { NSProcessInfo::processInfo().endActivity(&token) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake(Vec<&'static str>);
    impl Hold for Fake {
        fn start(&mut self) {
            self.0.push("start");
        }
        fn end(&mut self) {
            self.0.push("end");
        }
    }

    #[test]
    fn starts_and_ends_once_per_change() {
        let (mut f, mut held) = (Fake::default(), false);
        let changed: Vec<bool> = [false, true, true, false, false]
            .into_iter()
            .map(|want| apply(&mut f, &mut held, want))
            .collect();
        assert_eq!(changed, [false, true, false, true, false]);
        assert_eq!(f.0, ["start", "end"]);
    }
}
