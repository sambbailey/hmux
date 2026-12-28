//! Whether the owner uses this Mac: any input, in any app, on an unlocked screen.

use std::time::Duration;

use crate::host::Host;

/// The Mac app passes it on to the other machines.
pub const HERE: &str = "owner_here";

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LOOK: Duration = Duration::from_secs(15);

/// `idle`: since the last input. `since_last`: since the last look.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn used(idle: Duration, locked: bool, since_last: Duration) -> bool {
    !locked && idle < since_last
}

/// Say so while the owner uses this Mac. Silence means they do not.
#[cfg(target_os = "macos")]
pub fn start<H: Host>(host: H) {
    std::thread::spawn(move || {
        let mut last = std::time::Instant::now();
        loop {
            std::thread::sleep(LOOK);
            let since = last.elapsed();
            last = std::time::Instant::now();
            if used(macos::idle(), macos::locked(), since) {
                host.state().phone_alerts.owner_here();
                host.emit(HERE, serde_json::Value::Null);
            }
        }
    });
}

/// Nobody sits at a server.
#[cfg(not(target_os = "macos"))]
pub fn start<H: Host>(_host: H) {}

#[cfg(target_os = "macos")]
pub mod macos {
    use std::time::Duration;

    use objc2::rc::Retained;
    use objc2_foundation::{NSDictionary, NSNumber, NSString};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
        fn CGSessionCopyCurrentDictionary() -> *mut NSDictionary;
    }
    /// `kCGEventSourceStateHIDSystemState`: the devices, not what apps post.
    const HARDWARE: i32 = 1;
    /// `kCGAnyInputEventType`.
    const ANY: u32 = !0;

    /// Since the last key, click, scroll or move.
    pub fn idle() -> Duration {
        // SAFETY: a plain query; both constants are the system's own.
        let s = unsafe { CGEventSourceSecondsSinceLastEventType(HARDWARE, ANY) };
        Duration::try_from_secs_f64(s).unwrap_or(Duration::MAX)
    }

    /// Locked, signed out, or another user's turn at the screen.
    pub fn locked() -> bool {
        objc2::rc::autoreleasepool(|_| {
            // SAFETY: "Copy": the caller owns the dictionary, or gets null. A
            // CFDictionary is an NSDictionary.
            let Some(d) = (unsafe { Retained::from_raw(CGSessionCopyCurrentDictionary()) }) else {
                return true;
            };
            let flag = |key: &str| {
                d.objectForKey(&NSString::from_str(key))
                    .and_then(|v| v.downcast::<NSNumber>().ok())
                    .is_some_and(|n| n.as_bool())
            };
            flag("CGSSessionScreenIsLocked") || !flag("kCGSSessionOnConsoleKey")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn input_since_the_last_look_is_the_owner() {
        assert!(used(s(3), false, s(15)));
        assert!(!used(s(16), false, s(15)));
    }

    /// Someone brushing past the desk, or the screen saver being woken.
    #[test]
    fn input_on_a_locked_screen_is_not() {
        assert!(!used(s(0), true, s(15)));
    }
}
