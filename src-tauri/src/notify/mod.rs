//! Native notifications with click-to-focus. Implemented in Task 10.

use std::sync::Arc;

use agmen_core::status::Alert;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub agent_id: String,
    pub title: String,
    pub body: String,
}

pub trait Notifier: Send + Sync {
    fn request_permission(&self);
    fn notify(&self, b: Banner);
}

pub fn platform_notifier(
    _on_click: Arc<dyn Fn(String) + Send + Sync>,
    _log: Arc<dyn Fn(String) + Send + Sync>,
) -> Box<dyn Notifier> {
    todo!("Task 10: platform_notifier")
}

/// `(title, body)` for a banner, e.g. `("Scran · agent 2", "Finished — All tests pass")`.
pub fn banner_for(_ws: &str, _agent: &str, _alert: &Alert) -> (String, String) {
    todo!("Task 10: banner_for")
}
