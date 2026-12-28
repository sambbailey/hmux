//! Whether the owner is at this Mac: its screen is unlocked. How long ago they
//! touched it does not matter, they may be watching TV beside it.

use std::time::Duration;

use crate::host::Host;

/// The Mac app passes both on to the other machines.
pub const HERE: &str = "owner_here";
pub const LEFT: &str = "owner_left";

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LOOK: Duration = Duration::from_secs(15);

/// What to say after a look; `last`: whether it was locked at the one before.
/// "Here" is repeated, since silence means a Mac that sleeps or is off. "Left"
/// is not: the owner may be at another Mac of theirs.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn says(last: Option<bool>, locked: bool) -> Option<&'static str> {
    match (last, locked) {
        (_, false) => Some(HERE),
        (Some(true), true) => None,
        (_, true) => Some(LEFT),
    }
}

#[cfg(target_os = "macos")]
pub fn start<H: Host>(host: H) {
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            std::thread::sleep(LOOK);
            let locked = macos::locked();
            let said = says(last, locked);
            last = Some(locked);
            let Some(event) = said else { continue };
            let alerts = &host.state().phone_alerts;
            if event == HERE {
                alerts.owner_here();
            } else {
                alerts.owner_left();
            }
            host.emit(event, serde_json::Value::Null);
        }
    });
}

/// Nobody sits at a server.
#[cfg(not(target_os = "macos"))]
pub fn start<H: Host>(_host: H) {}

#[cfg(target_os = "macos")]
pub mod macos {
    use objc2::rc::Retained;
    use objc2_foundation::{NSDictionary, NSNumber, NSString};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSessionCopyCurrentDictionary() -> *mut NSDictionary;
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

    /// However long ago they last touched it.
    #[test]
    fn an_unlocked_mac_is_the_owner_every_time() {
        assert_eq!(says(None, false), Some(HERE));
        assert_eq!(says(Some(false), false), Some(HERE));
        assert_eq!(says(Some(true), false), Some(HERE));
    }

    /// Once: another Mac of theirs may be in use.
    #[test]
    fn locking_it_is_said_once() {
        assert_eq!(says(None, true), Some(LEFT));
        assert_eq!(says(Some(false), true), Some(LEFT));
        assert_eq!(says(Some(true), true), None);
    }
}
