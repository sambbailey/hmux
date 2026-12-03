//! Native notifications with click-to-focus. Implemented in Task 10.

use std::sync::Arc;

use hmux_core::status::Alert;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;

/// The board ticket an alert is about: a click opens its drawer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketRef {
    pub workspace_id: String,
    pub ticket_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    pub agent_id: String,
    pub title: String,
    pub body: String,
    /// Play the default notification sound (Settings → Play sound).
    pub sound: bool,
    /// A ticket alert: a click opens the ticket rather than the tab.
    pub ticket: Option<TicketRef>,
}

/// Alert sounds closer together than this play once: a burst of alerts (several
/// subagents finishing at once) makes one sound, while every toast or banner still shows.
pub const SOUND_GAP: std::time::Duration = std::time::Duration::from_secs(2);

/// Lets one alert sound through per [`SOUND_GAP`].
#[derive(Debug, Default)]
pub struct SoundGate {
    last: std::sync::Mutex<Option<std::time::Instant>>,
}

impl SoundGate {
    /// Whether an alert at `now` may play its sound; a yes starts a new window.
    pub fn allow(&self, now: std::time::Instant) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|p| p.into_inner());
        match *last {
            Some(t) if now.saturating_duration_since(t) < SOUND_GAP => false,
            _ => {
                *last = Some(now);
                true
            }
        }
    }
}

/// Play the alert sound for an in-app toast (a banner plays its own). macOS: the
/// system "Glass" sound, without blocking; elsewhere nothing.
pub fn play_alert_sound() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg("/System/Library/Sounds/Glass.aiff")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

pub trait Notifier: Send + Sync {
    fn request_permission(&self);
    fn notify(&self, b: Banner);
}

/// Callback invoked with the agent id when the user clicks a banner.
pub type ClickFn = Arc<dyn Fn(String) + Send + Sync>;
/// Callback receiving human-readable log lines (written to `events.log`).
pub type LogFn = Arc<dyn Fn(String) + Send + Sync>;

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

/// `(title, body)` for a banner, e.g. `("Scran · agent 2", "Finished — All tests pass")`.
pub fn banner_for(ws: &str, agent: &str, alert: &Alert) -> (String, String) {
    let title = format!("{ws} · {agent}");
    let body = match alert {
        Alert::NeedsYou { reason } => reason.clone(),
        Alert::Done { summary } => {
            let first = summary
                .as_deref()
                .and_then(|s| s.lines().map(str::trim).find(|l| !l.is_empty()));
            match first {
                Some(line) => format!("Finished — {line}"),
                None => "Finished".to_string(),
            }
        }
    };
    (title, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn one_sound_per_window() {
        let g = SoundGate::default();
        let t0 = Instant::now();
        assert!(g.allow(t0));
        assert!(!g.allow(t0 + Duration::from_millis(500)));
        assert!(!g.allow(t0 + Duration::from_millis(1999)));
        assert!(g.allow(t0 + SOUND_GAP));
        assert!(!g.allow(t0 + SOUND_GAP + Duration::from_millis(100)), "the window starts again at the sound that played");
    }

    #[test]
    fn banner_body_format() {
        let needs = Alert::NeedsYou {
            reason: "Needs permission: Bash".into(),
        };
        assert_eq!(
            banner_for("Scran", "agent 2", &needs),
            (
                "Scran · agent 2".to_string(),
                "Needs permission: Bash".to_string()
            )
        );
        let done = Alert::Done {
            summary: Some("All tests pass".into()),
        };
        assert_eq!(
            banner_for("Scran", "agent 2", &done),
            (
                "Scran · agent 2".to_string(),
                "Finished — All tests pass".to_string()
            )
        );
        let bare = Alert::Done { summary: None };
        assert_eq!(banner_for("Scran", "agent 2", &bare).1, "Finished");
    }
}
