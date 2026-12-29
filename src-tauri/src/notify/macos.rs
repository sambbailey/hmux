//! macOS notifier backed by `UNUserNotificationCenter`, with a delegate so
//! banner clicks call back into the app (`on_click(agent_id)`).
//!
//! `UNUserNotificationCenter` raises an Objective-C exception (i.e. aborts)
//! when the process is not running from an app bundle, so every entry point
//! is guarded by a `bundleIdentifier` check and degrades to a log line.

use std::time::{SystemTime, UNIX_EPOCH};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass};
use objc2_foundation::{NSBundle, NSDictionary, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationDismissActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use hmux_runtime::notify::{
    banner_info, click_from_info, Banner, BannerClick, ClickFn, LogFn, Notifier,
};

/// `userInfo` key carrying the agent id on every banner.
const AGENT_ID_KEY: &str = "agentId";

pub struct DelegateIvars {
    on_click: ClickFn,
    log: LogFn,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = AllocAnyThread]
    #[name = "HmuxNotificationDelegate"]
    #[ivars = DelegateIvars]
    pub struct HmuxNotificationDelegate;

    unsafe impl NSObjectProtocol for HmuxNotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for HmuxNotificationDelegate {
        /// Show banners even while hmux is frontmost; suppression of banners
        /// for the focused pane happens before `notify` is ever called.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion_handler: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            completion_handler.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion_handler: &DynBlock<dyn Fn()>,
        ) {
            let ivars = self.ivars();
            let action = response.actionIdentifier();
            // SAFETY: framework-provided constant string.
            let dismiss = unsafe { UNNotificationDismissActionIdentifier };
            if !action.isEqualToString(dismiss) {
                match click_of(response) {
                    Some(click) => {
                        let ticket = click
                            .ticket
                            .as_ref()
                            .map(|t| format!(" ticket T-{}", t.ticket_id));
                        (ivars.log)(format!(
                            "banner clicked {}{}",
                            click.agent_id,
                            ticket.unwrap_or_default()
                        ));
                        (ivars.on_click)(click);
                    }
                    None => (ivars.log)("banner clicked without agentId".into()),
                }
            }
            completion_handler.call(());
        }
    }
);

impl HmuxNotificationDelegate {
    fn new(on_click: ClickFn, log: LogFn) -> Retained<Self> {
        let this = Self::alloc().set_ivars(DelegateIvars { on_click, log });
        // SAFETY: NSObject's designated initialiser.
        unsafe { msg_send![super(this), init] }
    }
}

/// Reads the click back from `userInfo` (see [`banner_info`]), falling back
/// to the thread identifier (also the agent id) when `agentId` is missing.
fn click_of(response: &UNNotificationResponse) -> Option<BannerClick> {
    let content = response.notification().request().content();
    let info = content.userInfo();
    let thread = content.threadIdentifier().to_string();
    click_from_info(|k| {
        let v = info
            .objectForKey(&NSString::from_str(k))
            .and_then(|obj| obj.downcast::<NSString>().ok())
            .map(|s| s.to_string());
        if k == AGENT_ID_KEY {
            v.or_else(|| (!thread.is_empty()).then(|| thread.clone()))
        } else {
            v.filter(|s| !s.is_empty())
        }
    })
}

/// Holds the delegate alive (the centre's `delegate` property is weak).
struct DelegateHandle {
    _delegate: Retained<HmuxNotificationDelegate>,
}

// SAFETY: the delegate is immutable after construction; its ivars are
// `Send + Sync` closures, and Objective-C retain/release is thread-safe.
unsafe impl Send for DelegateHandle {}
unsafe impl Sync for DelegateHandle {}

pub struct MacNotifier {
    log: LogFn,
    /// `None` when not running from an app bundle — every call is a no-op.
    delegate: Option<DelegateHandle>,
}

fn running_from_bundle() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

impl MacNotifier {
    pub fn new(on_click: ClickFn, log: LogFn) -> Self {
        if !running_from_bundle() {
            log("notifications unavailable: not running from app bundle".into());
            return Self {
                log,
                delegate: None,
            };
        }
        let delegate = HmuxNotificationDelegate::new(on_click, log.clone());
        let center = UNUserNotificationCenter::currentNotificationCenter();
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        Self {
            log,
            delegate: Some(DelegateHandle {
                _delegate: delegate,
            }),
        }
    }

    fn available(&self) -> bool {
        if self.delegate.is_none() {
            (self.log)("notifications unavailable: not running from app bundle".into());
            return false;
        }
        true
    }
}

fn error_text(err: *mut NSError) -> Option<String> {
    // SAFETY: the framework passes either null or a valid NSError.
    unsafe { err.as_ref() }.map(|e| e.localizedDescription().to_string())
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

impl Notifier for MacNotifier {
    fn request_permission(&self) {
        if !self.available() {
            return;
        }
        let log = self.log.clone();
        let handler = RcBlock::new(move |granted: Bool, err: *mut NSError| {
            let mut line = format!("authorization granted={}", granted.as_bool());
            if let Some(e) = error_text(err) {
                line.push_str(&format!(" error={e}"));
            }
            log(line);
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert
                    | UNAuthorizationOptions::Sound
                    | UNAuthorizationOptions::Badge,
                &handler,
            );
    }

    fn notify(&self, b: Banner) {
        if !self.available() {
            return;
        }
        let identifier = format!("{}-{}", b.agent_id, now_ms());

        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&b.title));
        content.setBody(&NSString::from_str(&b.body));
        content.setThreadIdentifier(&NSString::from_str(&b.agent_id));
        if b.sound {
            // hmux's own sounds: the banner stays silent and hmux plays the
            // file itself (macOS falls back to its default sound when it can't
            // find a named one). The macOS choice keeps the system sound.
            match hmux_runtime::notify::sound_file(b.tone) {
                Some(_) => hmux_runtime::notify::play_alert_sound(b.tone),
                None => content.setSound(Some(&UNNotificationSound::defaultSound())),
            }
        }
        let pairs = banner_info(&b);
        let keys: Vec<Retained<NSString>> =
            pairs.iter().map(|(k, _)| NSString::from_str(k)).collect();
        let values: Vec<Retained<NSString>> =
            pairs.iter().map(|(_, v)| NSString::from_str(v)).collect();
        let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
        let value_refs: Vec<&NSString> = values.iter().map(|v| &**v).collect();
        let info: Retained<NSDictionary<NSString, NSString>> =
            NSDictionary::from_slices(&key_refs, &value_refs);
        // SAFETY: userInfo must be a plist-compatible dictionary; string keys
        // and values are. The cast only erases the generic parameters.
        unsafe { content.setUserInfo(info.cast_unchecked()) };

        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&identifier),
            &content,
            None,
        );

        let log = self.log.clone();
        let id_for_log = identifier.clone();
        let handler = RcBlock::new(move |err: *mut NSError| match error_text(err) {
            None => log(format!("banner posted {id_for_log}")),
            Some(e) => log(format!("banner failed {e}")),
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, Some(&handler));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    /// `cargo test` binaries are not app bundles: the notifier must log and
    /// no-op instead of touching UNUserNotificationCenter (which would abort).
    #[test]
    fn unbundled_notifier_is_a_logged_noop() {
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |l| sink.lock().unwrap().push(l));
        let n = MacNotifier::new(Arc::new(|_| panic!("no clicks expected")), log);
        n.request_permission();
        n.notify(Banner {
            agent_id: "a000001".into(),
            title: "t".into(),
            body: "b".into(),
            sound: true,
            tone: Default::default(),
            ticket: None,
            needs_owner: None,
        });
        let lines = lines.lock().unwrap();
        assert_eq!(lines.len(), 3);
        assert!(lines
            .iter()
            .all(|l| l == "notifications unavailable: not running from app bundle"));
    }
}
