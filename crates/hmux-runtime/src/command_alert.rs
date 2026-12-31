//! The alerts about a terminal: a saved command ended on its own, a linked one
//! asks for a password.

use hmux_core::ids::AgentId;
use hmux_core::status::{alert_surface, AlertSurface, ViewCtx};
use hmux_core::store::RunEnd;

use crate::app_state::{lock, EndedCommand};
use crate::eventlog;
use crate::hooks_runtime::{refresh_app_active, AgentToastEvent, AppSink, EventSink};
use crate::host::Host;
use crate::notify::{Banner, Tone};

/// The alert's body and toast kind; None when the owner stopped the command:
/// Ctrl-C (130) or a plain kill (143), as the tab's own mark has it.
fn text(end: RunEnd) -> Option<(String, &'static str)> {
    let took = took(end.took_ms);
    match end.code {
        0 => Some((format!("Finished in {took}"), "done")),
        130 | 143 => None,
        code => Some((format!("Failed (exit {code}) after {took}"), "failed")),
    }
}

/// `42s`, `4m 12s`, `1h 5m`.
fn took(ms: u64) -> String {
    let s = ms / 1000;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s}s"),
        (h, m, _) => format!("{h}h {m}m"),
    }
}

/// Tell the owner, unless its tab is on screen.
pub(crate) fn raise<H: Host>(host: &H, ended: &EndedCommand) {
    let Some((body, kind)) = text(ended.end) else {
        return;
    };
    tell_owner(host, &ended.agent_id, body, kind, Tone::Command);
}

/// A linked terminal asks for a password, which only the owner may type.
pub(crate) fn password<H: Host>(host: &H, id: &AgentId) {
    let name = {
        let store = lock(&host.state().store);
        let Some(a) = store.agent(id) else {
            return;
        };
        a.name.clone()
    };
    let body = format!("Type your password in {name}");
    tell_owner(host, &id.0, body, "needs-you", Tone::Agent);
}

/// An alert about tab `id`, unless it is on screen.
fn tell_owner<H: Host>(host: &H, id: &str, body: String, kind: &str, tone: Tone) {
    let core = &host.state().core;
    let title = {
        let store = lock(&core.store);
        let Some(a) = store.agent(&AgentId(id.into())) else {
            return;
        };
        let ws = store.workspace(&a.workspace_id);
        format!("{} · {}", ws.map_or("", |w| w.name.as_str()), a.name)
    };
    refresh_app_active(host, core);
    let surface = {
        let v = lock(&core.view);
        alert_surface(ViewCtx {
            pane_focused: v.pane_focused(id),
            app_active: v.app_active,
        })
    };
    if surface == AlertSurface::None {
        return eventlog::log(format!("terminal alert suppressed {id} (pane focused)"));
    }
    let settings = core.settings();
    let sound =
        settings.banners && settings.sound && core.sound_gate.allow(std::time::Instant::now());
    let toast = settings.banners && surface == AlertSurface::Toast;
    eventlog::log(format!(
        "terminal alert {id} \"{body}\" banners={} toast={toast} sound={sound}",
        settings.banners
    ));
    if settings.banners && !toast {
        core.notifier.notify(Banner {
            agent_id: id.into(),
            title: title.clone(),
            body: body.clone(),
            sound,
            tone,
            ticket: None,
            needs_owner: None,
        });
    }
    AppSink(host.clone()).agent_toast(AgentToastEvent {
        agent_id: Some(id.into()),
        title,
        body,
        kind: kind.into(),
        // A banner plays its own.
        sound: sound && toast,
        tone,
        toast,
        ticket: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_says_how_it_ended_and_a_stopped_command_has_none() {
        let of = |code, took_ms| text(RunEnd { code, took_ms });
        let some = |b: &str, k| Some((b.to_string(), k));
        assert_eq!(of(0, 252_900), some("Finished in 4m 12s", "done"));
        assert_eq!(of(0, 3_900_000), some("Finished in 1h 5m", "done"));
        assert_eq!(of(1, 3_000), some("Failed (exit 1) after 3s", "failed"));
        assert_eq!(of(130, 3_000), None);
        assert_eq!(of(143, 3_000), None);
    }
}
