//! Notification types shared by the app and the daemon: banners, click
//! payloads and the `Notifier` trait. The platform implementations live in
//! the desktop app (`src-tauri/src/notify`).

use std::sync::Arc;

use hmux_core::status::Alert;

/// The board ticket an alert is about: a click opens its drawer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketRef {
    pub workspace_id: String,
    pub ticket_id: u32,
}

/// Who a banner says needs the owner.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum About {
    Agent(String),
    Ticket(TicketRef),
    /// All agents at once ("Agents stopped"): never out of date.
    Everyone,
}

/// What an alert is about, as its sound tells it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tone {
    /// Agents, tickets and usage: the sound picked in Settings.
    #[default]
    Agent,
    /// A saved command ended.
    Command,
}

impl Tone {
    /// Reads a payload's `tone`; absent or unknown (another version) is [`Tone::Agent`].
    pub fn read(v: &serde_json::Value) -> Tone {
        serde::Deserialize::deserialize(v).unwrap_or_default()
    }

    pub fn is_agent(&self) -> bool {
        *self == Tone::Agent
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Banner {
    /// Empty: about no agent (plan usage); a click only brings hmux forward.
    pub agent_id: String,
    pub title: String,
    pub body: String,
    /// Play the sound of `tone` (Settings → Play sound).
    pub sound: bool,
    pub tone: Tone,
    /// A ticket alert: a click opens the ticket rather than the tab.
    pub ticket: Option<TicketRef>,
    /// Set when the owner is needed: a server opens hmux for it. None for news.
    pub needs_owner: Option<About>,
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

/// The alert sound picked in Settings (`pop`, `knock` or `system`), for the
/// banner and toast code that has no settings at hand. Set at startup and
/// whenever settings change.
static ALERT_SOUND: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_alert_sound(name: &str) {
    *ALERT_SOUND.write().unwrap_or_else(|p| p.into_inner()) = name.to_string();
}

/// hmux's own sound file for `name` (`hmux-pop.wav`), or None for the macOS sounds.
pub fn alert_sound_file(name: &str) -> Option<&'static str> {
    match name {
        "knock" => Some("hmux-knock.wav"),
        "system" => None,
        // Pop is the default, also before settings are read.
        _ => Some("hmux-pop.wav"),
    }
}

/// The file `tone` plays from (None: the macOS default).
pub fn sound_file(tone: Tone) -> Option<&'static str> {
    match tone {
        Tone::Command => Some("hmux-command.wav"),
        Tone::Agent => alert_sound_file(&ALERT_SOUND.read().unwrap_or_else(|p| p.into_inner())),
    }
}

/// Where a bundled sound lives: the app's Resources folder, else (a dev
/// run outside the bundle) the source tree.
#[cfg(target_os = "macos")]
fn sound_path(file: &str) -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bundled = exe.parent()?.parent()?.join("Resources").join(file);
    if bundled.exists() {
        return Some(bundled);
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../src-tauri/sounds")
        .join(file);
    src.exists().then_some(src)
}

/// Play the sound of `tone` for an in-app toast (a banner plays its own),
/// without blocking. macOS only; elsewhere nothing.
pub fn play_alert_sound(tone: Tone) {
    play_file(sound_file(tone));
}

/// Play `name` (`pop`, `knock`, `system`) now: Settings previews a pick with it.
pub fn play_sound(name: &str) {
    play_file(alert_sound_file(name));
}

/// None plays the macOS sound.
fn play_file(_file: Option<&str>) {
    #[cfg(target_os = "macos")]
    {
        let path = _file
            .and_then(sound_path)
            .unwrap_or_else(|| std::path::PathBuf::from("/System/Library/Sounds/Glass.aiff"));
        let _ = std::process::Command::new("/usr/bin/afplay")
            .arg(path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

/// A headless host has no screen: it raises its banners as this event and
/// the app that is connected shows them natively.
pub const REMOTE_BANNER_EVENT: &str = "remote-banner";

/// `alert_id`: a server's name for an alert it sends until the app has shown
/// it, and which the app shows once.
pub fn banner_payload(b: &Banner, alert_id: Option<&str>) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "agentId": b.agent_id,
        "title": b.title,
        "body": b.body,
        "sound": b.sound,
        "ticket": b.ticket,
    });
    if !b.tone.is_agent() {
        payload["tone"] = serde_json::json!(b.tone);
    }
    if let Some(about) = &b.needs_owner {
        payload["needsOwner"] = serde_json::json!(about);
    }
    if let Some(id) = alert_id {
        payload["alertId"] = id.into();
    }
    payload
}

pub trait Notifier: Send + Sync {
    fn request_permission(&self);
    fn notify(&self, b: Banner);
    /// `b` needs the owner and is no banner, as the app is in front: it is a
    /// toast there, or the owner is looking at it.
    fn in_app(&self, _b: Banner) {}
}

/// What a banner click opens: the agent's tab, or its ticket when set, or just
/// hmux when the agent id is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerClick {
    pub agent_id: String,
    pub ticket: Option<TicketRef>,
}

/// Callback invoked when the user clicks a banner.
pub type ClickFn = Arc<dyn Fn(BannerClick) + Send + Sync>;

/// The string pairs a banner carries to its click (macOS `userInfo`):
/// `agentId`, plus `workspaceId` and `ticketId` for a ticket alert.
pub fn banner_info(b: &Banner) -> Vec<(&'static str, String)> {
    let mut v = vec![("agentId", b.agent_id.clone())];
    if let Some(t) = &b.ticket {
        v.push(("workspaceId", t.workspace_id.clone()));
        v.push(("ticketId", t.ticket_id.to_string()));
    }
    v
}

/// Read back what [`banner_info`] wrote. None without an agent id (an empty one is
/// an alert about no agent); a missing
/// or unreadable ticket key drops just the ticket.
pub fn click_from_info(get: impl Fn(&str) -> Option<String>) -> Option<BannerClick> {
    let agent_id = get("agentId")?;
    let ticket = match (
        get("workspaceId"),
        get("ticketId").and_then(|s| s.parse::<u32>().ok()),
    ) {
        (Some(workspace_id), Some(ticket_id)) if !workspace_id.is_empty() => Some(TicketRef {
            workspace_id,
            ticket_id,
        }),
        _ => None,
    };
    Some(BannerClick { agent_id, ticket })
}
/// Callback receiving human-readable log lines (written to `events.log`).
pub type LogFn = Arc<dyn Fn(String) + Send + Sync>;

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

    fn info_map(b: &Banner) -> std::collections::HashMap<String, String> {
        banner_info(b)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect()
    }

    fn banner(ticket: Option<TicketRef>) -> Banner {
        Banner {
            agent_id: "a1".into(),
            title: "T-4 needs you".into(),
            body: "Fix".into(),
            sound: false,
            tone: Tone::Agent,
            ticket,
            needs_owner: None,
        }
    }

    #[test]
    fn a_payload_says_who_needs_the_owner_and_which_alert_it_is() {
        let news = banner_payload(&banner(None), None);
        assert!(news.get("needsOwner").is_none() && news.get("alertId").is_none());
        let t = TicketRef {
            workspace_id: "w2".into(),
            ticket_id: 4,
        };
        for (about, json) in [
            (
                About::Agent("a1".into()),
                serde_json::json!({ "agent": "a1" }),
            ),
            (
                About::Ticket(t),
                serde_json::json!({ "ticket": { "workspaceId": "w2", "ticketId": 4 } }),
            ),
            (About::Everyone, serde_json::json!("everyone")),
        ] {
            let b = Banner {
                needs_owner: Some(about),
                ..banner(None)
            };
            let p = banner_payload(&b, Some("7-1"));
            assert_eq!(p["needsOwner"], json);
            assert_eq!(p["alertId"], "7-1");
        }
    }

    #[test]
    fn a_command_has_its_own_sound_whatever_is_picked_for_agents() {
        for picked in ["pop", "system"] {
            set_alert_sound(picked);
            assert_eq!(sound_file(Tone::Command), Some("hmux-command.wav"));
        }
        #[cfg(target_os = "macos")]
        assert!(sound_path("hmux-command.wav").is_some());
    }

    #[test]
    fn a_payload_without_a_known_tone_is_an_agents() {
        let command = Banner {
            tone: Tone::Command,
            ..banner(None)
        };
        let p = banner_payload(&command, None);
        assert_eq!(p["tone"], "command");
        assert_eq!(Tone::read(&p["tone"]), Tone::Command);
        assert!(banner_payload(&banner(None), None).get("tone").is_none());
        for other in [serde_json::Value::Null, "bell".into(), 3.into()] {
            assert_eq!(Tone::read(&other), Tone::Agent);
        }
    }

    #[test]
    fn banner_info_round_trips_a_ticket() {
        let t = TicketRef {
            workspace_id: "w2".into(),
            ticket_id: 4,
        };
        let m = info_map(&banner(Some(t.clone())));
        let click = click_from_info(|k| m.get(k).cloned()).unwrap();
        assert_eq!(
            click,
            BannerClick {
                agent_id: "a1".into(),
                ticket: Some(t)
            }
        );
    }

    #[test]
    fn click_without_ticket_keys_has_none() {
        let m = info_map(&banner(None));
        assert_eq!(m.len(), 1, "{m:?}");
        let click = click_from_info(|k| m.get(k).cloned()).unwrap();
        assert_eq!(
            click,
            BannerClick {
                agent_id: "a1".into(),
                ticket: None
            }
        );
        assert_eq!(click_from_info(|_| None), None, "no agent id: no click");
    }

    /// A usage alert belongs to no agent; its click still brings hmux forward.
    #[test]
    fn banner_without_an_agent_still_clicks() {
        let m = info_map(&Banner {
            agent_id: String::new(),
            ..banner(None)
        });
        let click = click_from_info(|k| m.get(k).cloned());
        assert_eq!(click.map(|c| c.agent_id).as_deref(), Some(""));
    }

    #[test]
    fn bad_ticket_id_is_ignored_not_fatal() {
        let get = |k: &str| match k {
            "agentId" => Some("a1".to_string()),
            "workspaceId" => Some("w2".to_string()),
            "ticketId" => Some("x".to_string()),
            _ => None,
        };
        assert_eq!(
            click_from_info(get),
            Some(BannerClick {
                agent_id: "a1".into(),
                ticket: None
            })
        );
    }

    #[test]
    fn one_sound_per_window() {
        let g = SoundGate::default();
        let t0 = Instant::now();
        assert!(g.allow(t0));
        assert!(!g.allow(t0 + Duration::from_millis(500)));
        assert!(!g.allow(t0 + Duration::from_millis(1999)));
        assert!(g.allow(t0 + SOUND_GAP));
        assert!(
            !g.allow(t0 + SOUND_GAP + Duration::from_millis(100)),
            "the window starts again at the sound that played"
        );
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
