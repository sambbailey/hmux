//! Alerts on the iPhone: permission, this phone's address at Apple, the badge.

use std::path::Path;

use serde::Serialize;

/// What a server needs to alert this phone.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertsInfo {
    pub phone_id: String,
    pub name: String,
    /// Where Apple finds this app on this phone. Never logged.
    pub token: String,
    /// The token is one of Apple's development server.
    pub sandbox: bool,
}

/// `None` when the owner does not allow alerts. Asks them the first time, and
/// waits for the answer.
#[tauri::command]
pub async fn alerts_info(app: tauri::AppHandle) -> Result<Option<AlertsInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || info(&app))
        .await
        .map_err(|e| e.to_string())?
}

/// The owner has the list in front of them, with `count` questions.
#[tauri::command]
pub fn alerts_seen(app: tauri::AppHandle, count: u32) -> Result<(), String> {
    #[cfg(target_os = "ios")]
    app.run_on_main_thread(move || ios::seen(count))
        .map_err(|e| e.to_string())?;
    #[cfg(not(target_os = "ios"))]
    let _ = (app, count);
    Ok(())
}

#[cfg(target_os = "ios")]
fn info(app: &tauri::AppHandle) -> Result<Option<AlertsInfo>, String> {
    use tauri::Manager;
    let allowed = ios::ask()?;
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let Some(phone_id) = phone_id(&dir, allowed).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let (name, token) = ios::register(app)?;
    let sandbox = cfg!(target_abi = "sim") || sandbox_of(ios::profile().as_deref());
    Ok(Some(AlertsInfo {
        phone_id,
        name,
        token: hex(&token),
        sandbox,
    }))
}

#[cfg(not(target_os = "ios"))]
fn info(_: &tauri::AppHandle) -> Result<Option<AlertsInfo>, String> {
    Ok(None)
}

/// `profile`: the app's `embedded.mobileprovision`, which TestFlight leaves out.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn sandbox_of(profile: Option<&[u8]>) -> bool {
    let Some(p) = profile else { return false };
    let text = String::from_utf8_lossy(p);
    text.split_once("<key>aps-environment</key>")
        .and_then(|(_, rest)| rest.split_once("<string>"))
        .is_some_and(|(_, v)| v.starts_with("development</string>"))
}

#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// This phone's name for itself. Not allowing alerts ends it: allowed again it
/// is a new phone, also to a Mac that removed the old one.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn phone_id(dir: &Path, allowed: bool) -> std::io::Result<Option<String>> {
    let file = dir.join("phone-id");
    let kept = match std::fs::read_to_string(&file) {
        Ok(id) => Some(id),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    match (allowed, kept) {
        (true, Some(id)) if id.len() == 32 => Ok(Some(id)),
        (true, _) => {
            let mut b = [0u8; 16];
            getrandom::fill(&mut b).map_err(|e| std::io::Error::other(e.to_string()))?;
            let id = hex(&b);
            std::fs::write(&file, &id)?;
            Ok(Some(id))
        }
        (false, Some(_)) => std::fs::remove_file(&file).map(|()| None),
        (false, None) => Ok(None),
    }
}

#[cfg(target_os = "ios")]
pub use ios::prepare;

#[cfg(target_os = "ios")]
mod ios {
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Mutex;
    use std::time::Duration;

    use block2::{DynBlock, RcBlock};
    use objc2::ffi::class_addMethod;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, NSObject, ProtocolObject, Sel};
    use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass, MainThreadMarker};
    use objc2_foundation::{NSBundle, NSData, NSError, NSObjectProtocol};
    use objc2_ui_kit::{UIApplication, UIDevice};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNNotification, UNNotificationPresentationOptions,
        UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    use tauri::{AppHandle, Emitter};

    type Token = Result<Vec<u8>, String>;

    /// Who waits for the token: UIKit gives it to the app's delegate.
    static WAITING: Mutex<Option<Sender<Token>>> = Mutex::new(None);

    fn arrived(t: Token) {
        let w = WAITING.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(w) = w {
            let _ = w.send(t);
        }
    }

    extern "C-unwind" fn registered(_: &AnyObject, _: Sel, _: &AnyObject, token: &NSData) {
        arrived(Ok(token.to_vec()));
    }

    extern "C-unwind" fn not_registered(_: &AnyObject, _: Sel, _: &AnyObject, e: &NSError) {
        arrived(Err(e.localizedDescription().to_string()));
    }

    struct Taps {
        app: AppHandle,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "HmuxAlertTaps"]
        #[ivars = Taps]
        struct AlertTaps;

        unsafe impl NSObjectProtocol for AlertTaps {}

        unsafe impl UNUserNotificationCenterDelegate for AlertTaps {
            /// With hmux on screen too: the list may not be connected.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn arrives(
                &self,
                _: &UNUserNotificationCenter,
                _: &UNNotification,
                show: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                show.call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List
                    | UNNotificationPresentationOptions::Sound,));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn tapped(
                &self,
                _: &UNUserNotificationCenter,
                _: &UNNotificationResponse,
                done: &DynBlock<dyn Fn()>,
            ) {
                let _ = self.ivars().app.emit("alert-tapped", ());
                done.call(());
            }
        }
    );

    /// On the main thread, once the app is up: Tao's delegate class knows
    /// nothing of push, so the two answers are added to it.
    pub fn prepare(app: &AppHandle) {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        let Some(class) = AnyClass::get(c"AppDelegate") else {
            return;
        };
        let class = class as *const AnyClass as *mut AnyClass;
        // SAFETY: both functions have the arguments their selector is called
        // with: two objects, nothing returned.
        unsafe {
            let ok: Imp = std::mem::transmute(
                registered as extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSData),
            );
            let failed: Imp = std::mem::transmute(
                not_registered as extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSError),
            );
            class_addMethod(
                class,
                sel!(application:didRegisterForRemoteNotificationsWithDeviceToken:),
                ok,
                c"v@:@@".as_ptr(),
            );
            class_addMethod(
                class,
                sel!(application:didFailToRegisterForRemoteNotificationsWithError:),
                failed,
                c"v@:@@".as_ptr(),
            );
            // UIKit looks once at what a delegate answers: when it is set. It
            // frees the one it made itself when that is cleared, so keep it.
            let ui = UIApplication::sharedApplication(main);
            let delegate: Option<Retained<AnyObject>> = msg_send![&*ui, delegate];
            if let Some(delegate) = delegate {
                let _: () = msg_send![&*ui, setDelegate: std::ptr::null_mut::<AnyObject>()];
                let _: () = msg_send![&*ui, setDelegate: &*delegate];
                std::mem::forget(delegate);
            }
        }
        let taps = AlertTaps::alloc().set_ivars(Taps { app: app.clone() });
        let taps: Retained<AlertTaps> = unsafe { msg_send![super(taps), init] };
        UNUserNotificationCenter::currentNotificationCenter()
            .setDelegate(Some(ProtocolObject::from_ref(&*taps)));
        // The center only holds it weakly; it is there as long as the app.
        std::mem::forget(taps);
    }

    /// Whether alerts are allowed. iOS shows its question only the first time.
    pub fn ask() -> Result<bool, String> {
        let (tx, rx) = channel();
        let done = RcBlock::new(move |granted: Bool, _: *mut NSError| {
            let _ = tx.send(granted.as_bool());
        });
        let what = UNAuthorizationOptions::Alert
            | UNAuthorizationOptions::Sound
            | UNAuthorizationOptions::Badge;
        #[cfg(debug_assertions)]
        let what = if crate::sim::quiet_alerts() {
            what | UNAuthorizationOptions::Provisional
        } else {
            what
        };
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(what, &done);
        rx.recv().map_err(|e| e.to_string())
    }

    /// The phone's name and token.
    pub fn register(app: &AppHandle) -> Result<(String, Vec<u8>), String> {
        let (tx, rx) = channel();
        *WAITING.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
        let (name_tx, name_rx) = channel();
        app.run_on_main_thread(move || {
            if let Some(main) = MainThreadMarker::new() {
                let _ = name_tx.send(UIDevice::currentDevice(main).name().to_string());
                UIApplication::sharedApplication(main).registerForRemoteNotifications();
            }
        })
        .map_err(|e| e.to_string())?;
        let token = rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| "Apple gave this iPhone no address for alerts".to_string())??;
        let name = name_rx.recv().map_err(|e| e.to_string())?;
        Ok((name, token))
    }

    pub fn profile() -> Option<Vec<u8>> {
        let dir = NSBundle::mainBundle().bundlePath().to_string();
        std::fs::read(format!("{dir}/embedded.mobileprovision")).ok()
    }

    pub fn seen(count: u32) {
        let Some(main) = MainThreadMarker::new() else {
            return;
        };
        #[allow(deprecated)] // Its successor needs iOS 16.
        UIApplication::sharedApplication(main).setApplicationIconBadgeNumber(count as isize);
        UNUserNotificationCenter::currentNotificationCenter().removeAllDeliveredNotifications();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(env: &str) -> Vec<u8> {
        let mut p = vec![0x30, 0x82, 0xff, 0x00];
        p.extend_from_slice(
            format!("<dict><key>aps-environment</key>\n\t\t<string>{env}</string></dict>")
                .as_bytes(),
        );
        p.push(0xfe);
        p
    }

    #[test]
    fn the_profile_says_which_of_apples_servers_knows_the_phone() {
        assert!(sandbox_of(Some(&profile("development"))));
        assert!(!sandbox_of(Some(&profile("production"))));
        // TestFlight leaves the profile out.
        assert!(!sandbox_of(None));
    }

    #[test]
    fn a_token_is_written_in_hex() {
        assert_eq!(hex(&[0x0a, 0xff]), "0aff");
    }

    #[test]
    fn a_phone_keeps_its_id_until_alerts_are_turned_off() {
        let d = tempfile::tempdir().unwrap();
        let a = phone_id(d.path(), true).unwrap().unwrap();
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(phone_id(d.path(), true).unwrap(), Some(a.clone()));
        assert_eq!(phone_id(d.path(), false).unwrap(), None);
        assert_ne!(phone_id(d.path(), true).unwrap().unwrap(), a);
    }
}
