//! Each agent's current Claude model, from the statusline usage lines
//! (`hmux-hook usage`/`statusline` run inside the agent, so they know
//! `HMUX_AGENT_ID`). Stored on the agent (in memory and in the store) and
//! published as `agent-model {agentId, model, modelId, modelChoice}`, along
//! with the user's model choice ([`set_choice`]), which the statusline
//! can't report: it only knows the resolved model, not whether it is the
//! default.
//!
//! Usage itself stays account-wide: [`handle`] hands it to
//! [`crate::hooks_runtime::handle_usage`] unchanged.

use hmux_core::ids::AgentId;
use hmux_core::ipc::UsageMessage;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::app_state::{lock, CoreState};
use crate::eventlog;
use crate::hooks_runtime::{handle_usage, AppSink};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelEvent {
    pub agent_id: String,
    /// Display name, e.g. "Opus 5.5".
    pub model: Option<String>,
    /// Full id, e.g. `claude-opus-5-5`.
    pub model_id: Option<String>,
    /// The user's choice (alias or id); `None` = Claude Code's default.
    pub model_choice: Option<String>,
}

impl AgentModelEvent {
    fn of(a: &hmux_core::store::Agent) -> AgentModelEvent {
        AgentModelEvent {
            agent_id: a.id.0.clone(),
            model: a.model.clone(),
            model_id: a.model_id.clone(),
            model_choice: a.model_choice.clone(),
        }
    }
}

/// Record the user's model choice for `agent_id` (`None`/`"default"` =
/// Claude Code's default), persist it when it changed, and return the
/// event to emit. Errors for an unknown agent or an invalid model.
pub fn set_choice(state: &CoreState, agent_id: &str, choice: Option<&str>) -> anyhow::Result<AgentModelEvent> {
    let id = AgentId(agent_id.to_string());
    let mut store = lock(&state.store);
    if store.set_model_choice(&id, choice)? {
        store.save()?;
    }
    let ev = AgentModelEvent::of(store.agent(&id).expect("just set"));
    drop(store);
    eventlog::log(format!("model choice {agent_id} {:?}", ev.model_choice));
    Ok(ev)
}

/// Record the model `msg` reports for its agent. Persists and returns the
/// event to emit only when it changed (the statusline repeats itself on
/// every refresh); unknown agents and model-less lines give `None`.
pub fn apply_model(state: &CoreState, msg: &UsageMessage) -> Option<AgentModelEvent> {
    let (agent_id, model_id, display) = msg.agent_model()?;
    let id = AgentId(agent_id.to_string());
    let mut store = lock(&state.store);
    if !store.set_agent_model(&id, model_id, display) {
        return None;
    }
    let ev = AgentModelEvent::of(store.agent(&id).expect("just updated"));
    if let Err(e) = store.save() {
        eventlog::log(format!("store save failed: {e:#}"));
    }
    drop(store);
    eventlog::log(format!("model {agent_id} {:?} ({:?})", ev.model, ev.model_id));
    Some(ev)
}

/// One usage line from the hook server: the agent's model (if any), then
/// the plan usage (if any).
pub fn handle(state: &CoreState, msg: UsageMessage, app: &AppHandle) {
    if let Some(ev) = apply_model(state, &msg) {
        if let Err(e) = app.emit("agent-model", ev) {
            eventlog::log(format!("emit agent-model failed: {e}"));
        }
    }
    if let Some(u) = msg.usage {
        handle_usage(state, u, &mut AppSink(app.clone()));
    }
}

#[cfg(test)]
mod tests {
    use hmux_core::paths::Paths;
    use hmux_core::store::{AgentKind, Store};

    use super::*;
    use crate::notify::{Banner, Notifier};

    struct NoBanners;
    impl Notifier for NoBanners {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    fn line(agent: &str, id: Option<&str>, display: Option<&str>) -> UsageMessage {
        UsageMessage {
            agent_id: Some(agent.into()),
            model_id: id.map(Into::into),
            model_display: display.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn model_recorded_persisted_and_emitted_once() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let a = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let state = CoreState::new(store, paths.clone(), Box::new(NoBanners));

        let ev = apply_model(&state, &line(&a.0, Some("claude-opus-5-5"), Some("Opus 5.5"))).unwrap();
        assert_eq!(
            serde_json::to_value(&ev).unwrap(),
            serde_json::json!({"agentId": a.0, "model": "Opus 5.5", "modelId": "claude-opus-5-5", "modelChoice": null})
        );
        assert_eq!(
            apply_model(&state, &line(&a.0, Some("claude-opus-5-5"), Some("Opus 5.5"))),
            None,
            "repeat: no event"
        );
        let reloaded = Store::load(&paths.store).unwrap();
        assert_eq!(reloaded.agent(&a).unwrap().model.as_deref(), Some("Opus 5.5"));
        assert_eq!(reloaded.agent(&a).unwrap().model_id.as_deref(), Some("claude-opus-5-5"));

        let ev = apply_model(&state, &line(&a.0, Some("claude-haiku-4-5"), Some("Haiku 4.5"))).unwrap();
        assert_eq!(ev.model.as_deref(), Some("Haiku 4.5"));

        assert_eq!(apply_model(&state, &line("nope", Some("x"), None)), None, "unknown agent");
        assert_eq!(apply_model(&state, &UsageMessage::default()), None, "usage-only line");
    }

    #[test]
    fn choice_set_persisted_and_carried_by_model_events() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let a = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let state = CoreState::new(store, paths.clone(), Box::new(NoBanners));

        let ev = set_choice(&state, &a.0, Some("claude-haiku-4-5")).unwrap();
        assert_eq!(ev.model_choice.as_deref(), Some("claude-haiku-4-5"));
        assert_eq!(
            Store::load(&paths.store).unwrap().agent(&a).unwrap().model_choice.as_deref(),
            Some("claude-haiku-4-5")
        );
        let ev = apply_model(&state, &line(&a.0, Some("claude-haiku-4-5"), Some("Haiku 4.5"))).unwrap();
        assert_eq!(ev.model_choice.as_deref(), Some("claude-haiku-4-5"), "statusline keeps the choice");

        let ev = set_choice(&state, &a.0, Some("default")).unwrap();
        assert_eq!(ev.model_choice, None);
        assert_eq!(ev.model.as_deref(), Some("Haiku 4.5"));
        assert_eq!(Store::load(&paths.store).unwrap().agent(&a).unwrap().model_choice, None);

        assert!(set_choice(&state, &a.0, Some("bad model")).is_err());
        assert!(set_choice(&state, "nope", None).is_err());
    }
}
