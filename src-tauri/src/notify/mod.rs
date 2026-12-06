//! Native notifications with click-to-focus: the platform notifiers. The
//! shared types live in `hmux_runtime::notify`.

pub use hmux_runtime::notify::*;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;

/// The notifier for the current platform. `on_click` may be called from any
/// thread; callers must hop to the main thread themselves if needed.
pub fn platform_notifier(on_click: ClickFn, log: LogFn) -> Box<dyn Notifier> {
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacNotifier::new(on_click, log))
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxNotifier::new(on_click, log))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = on_click;
        Box::new(NoopNotifier { log })
    }
}

/// Fallback for unsupported platforms: logs instead of showing a banner.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
struct NoopNotifier {
    log: LogFn,
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl Notifier for NoopNotifier {
    fn request_permission(&self) {
        (self.log)("notifications unavailable: unsupported platform".into());
    }
    fn notify(&self, b: Banner) {
        (self.log)(format!(
            "banner failed unsupported platform ({})",
            b.agent_id
        ));
    }
}
