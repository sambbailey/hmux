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

use crate::app_state::{lock, CoreState};
use crate::eventlog;
use crate::hooks_runtime::{handle_usage, AppSink};
use crate::host::Host;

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
    /// Effort the agent is reporting now (`low` … `max`); `None` when its
    /// model has none or it has not reported yet.
    pub effort: Option<String>,
    /// Context window used, whole percent; `None` when not reported.
    pub context_pct: Option<u8>,
}

impl AgentModelEvent {
    fn of(a: &hmux_core::store::Agent) -> AgentModelEvent {
        AgentModelEvent {
            agent_id: a.id.0.clone(),
            model: a.model.clone(),
            model_id: a.model_id.clone(),
            model_choice: a.model_choice.clone(),
            effort: a.live_effort().map(str::to_string),
            context_pct: a.context_pct,
        }
    }
}

/// Record the user's model choice for `agent_id` (`None`/`"default"` =
/// Claude Code's default), persist it when it changed, and return the
/// event to emit. Errors for an unknown agent or an invalid model.
pub fn set_choice(
    state: &CoreState,
    agent_id: &str,
    choice: Option<&str>,
) -> anyhow::Result<AgentModelEvent> {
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

/// Record the model and effort `msg` reports for its agent. Persists and
/// returns the event to emit only when either changed (the statusline
/// repeats itself on every refresh); unknown agents and lines with neither
/// give `None`. Also remembers the model's context window, for ACP tabs.
pub fn apply_model(state: &CoreState, msg: &UsageMessage) -> Option<AgentModelEvent> {
    if let Some((model_id, window)) = msg.model_window() {
        state.learn_context_window(model_id, window);
    }
    let mut store = lock(&state.store);
    let mut agent = None;
    let mut changed = false;
    if let Some((agent_id, model_id, display)) = msg.agent_model() {
        let id = AgentId(agent_id.to_string());
        changed |= store.set_agent_model(&id, model_id, display);
        agent = Some(id);
    }
    if let Some((agent_id, level)) = msg.agent_effort() {
        let id = AgentId(agent_id.to_string());
        changed |= store.set_agent_effort(&id, level);
        agent = Some(id);
    } else if let (Some((agent_id, ..)), None) = (msg.agent_model(), msg.agent_effort()) {
        // A model line without effort: that model has none, so hide the pill.
        let id = AgentId(agent_id.to_string());
        changed |= store.clear_agent_effort_live(&id);
    }
    if let Some((agent_id, pct)) = msg.agent_context() {
        let id = AgentId(agent_id.to_string());
        changed |= store.set_agent_context(&id, pct);
        agent = Some(id);
    }
    let id = agent.filter(|_| changed)?;
    let ev = AgentModelEvent::of(store.agent(&id).expect("just updated"));
    if let Err(e) = store.save() {
        eventlog::log(format!("store save failed: {e:#}"));
    }
    drop(store);
    eventlog::log(format!(
        "model {id} {:?} ({:?}) effort {:?}",
        ev.model, ev.model_id, ev.effort
    ));
    Some(ev)
}

/// Record an ACP tab's context usage (`pct` is unrounded); the event to
/// emit when the stored whole percent changed. Not persisted, not saved.
pub fn apply_context(state: &CoreState, agent_id: &str, pct: f64) -> Option<AgentModelEvent> {
    let id = AgentId(agent_id.to_string());
    let mut store = lock(&state.store);
    if !store.set_agent_context(&id, Some(pct)) {
        return None;
    }
    Some(AgentModelEvent::of(store.agent(&id)?))
}

/// One usage line from the hook server: the agent's model (if any), then
/// the plan usage (if any).
pub fn handle<H: Host>(state: &CoreState, msg: UsageMessage, app: &H) {
    if let Some(ev) = apply_model(state, &msg) {
        match serde_json::to_value(ev) {
            Ok(v) => app.emit("agent-model", v),
            Err(e) => eventlog::log(format!("emit agent-model failed: {e}")),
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
    fn statusline_window_is_remembered_per_model() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let store = Store::load(&paths.store).unwrap();
        let state = CoreState::new(store, paths, Box::new(NoBanners));
        let mut msg = line("a1", Some("claude-opus-5-5-20261101"), None);
        msg.context_window = Some(400_000);
        apply_model(&state, &msg);
        assert_eq!(state.context_window("claude-opus-5-5"), Some(400_000));
        assert_eq!(state.context_window("claude-opus-5-5[1m]"), None);
        msg.context_window = None;
        apply_model(&state, &msg);
        assert_eq!(
            state.context_window("claude-opus-5-5"),
            Some(400_000),
            "kept"
        );
    }

    #[test]
    fn model_recorded_persisted_and_emitted_once() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let a = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let state = CoreState::new(store, paths.clone(), Box::new(NoBanners));

        let ev = apply_model(
            &state,
            &line(&a.0, Some("claude-opus-5-5"), Some("Opus 5.5")),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&ev).unwrap(),
            serde_json::json!({"agentId": a.0, "model": "Opus 5.5", "modelId": "claude-opus-5-5", "modelChoice": null, "effort": null, "contextPct": null})
        );
        assert_eq!(
            apply_model(
                &state,
                &line(&a.0, Some("claude-opus-5-5"), Some("Opus 5.5"))
            ),
            None,
            "repeat: no event"
        );
        let reloaded = Store::load(&paths.store).unwrap();
        assert_eq!(
            reloaded.agent(&a).unwrap().model.as_deref(),
            Some("Opus 5.5")
        );
        assert_eq!(
            reloaded.agent(&a).unwrap().model_id.as_deref(),
            Some("claude-opus-5-5")
        );

        let ev = apply_model(
            &state,
            &line(&a.0, Some("claude-haiku-4-5"), Some("Haiku 4.5")),
        )
        .unwrap();
        assert_eq!(ev.model.as_deref(), Some("Haiku 4.5"));

        assert_eq!(
            apply_model(&state, &line("nope", Some("x"), None)),
            None,
            "unknown agent"
        );
        assert_eq!(
            apply_model(&state, &UsageMessage::default()),
            None,
            "usage-only line"
        );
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
            Store::load(&paths.store)
                .unwrap()
                .agent(&a)
                .unwrap()
                .model_choice
                .as_deref(),
            Some("claude-haiku-4-5")
        );
        let ev = apply_model(
            &state,
            &line(&a.0, Some("claude-haiku-4-5"), Some("Haiku 4.5")),
        )
        .unwrap();
        assert_eq!(
            ev.model_choice.as_deref(),
            Some("claude-haiku-4-5"),
            "statusline keeps the choice"
        );

        let ev = set_choice(&state, &a.0, Some("default")).unwrap();
        assert_eq!(ev.model_choice, None);
        assert_eq!(ev.model.as_deref(), Some("Haiku 4.5"));
        assert_eq!(
            Store::load(&paths.store)
                .unwrap()
                .agent(&a)
                .unwrap()
                .model_choice,
            None
        );

        assert!(set_choice(&state, &a.0, Some("bad model")).is_err());
        assert!(set_choice(&state, "nope", None).is_err());
    }

    fn effort_line(agent: &str, level: &str) -> UsageMessage {
        UsageMessage {
            agent_id: Some(agent.into()),
            effort: Some(level.into()),
            ..Default::default()
        }
    }

    fn state_with_agent() -> (tempfile::TempDir, CoreState, String, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let a = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
        let state = CoreState::new(store, paths.clone(), Box::new(NoBanners));
        (dir, state, a.0, paths)
    }

    #[test]
    fn effort_report_is_stored_and_emitted_once() {
        let (_d, state, a, paths) = state_with_agent();
        let ev = apply_model(&state, &effort_line(&a, "high")).unwrap();
        assert_eq!(ev.effort.as_deref(), Some("high"));
        assert_eq!(serde_json::to_value(&ev).unwrap()["effort"], "high");
        assert_eq!(
            apply_model(&state, &effort_line(&a, "high")),
            None,
            "repeat: no event"
        );
        let reloaded = Store::load(&paths.store).unwrap();
        assert_eq!(
            reloaded
                .agent(&AgentId(a.clone()))
                .unwrap()
                .effort
                .as_deref(),
            Some("high")
        );
    }

    #[test]
    fn effort_only_change_emits_and_model_events_carry_it() {
        let (_d, state, a, _p) = state_with_agent();
        apply_model(&state, &effort_line(&a, "low")).unwrap();
        let mut both = line(&a, Some("claude-opus-5-5"), Some("Opus 5.5"));
        both.effort = Some("low".into());
        let ev = apply_model(&state, &both).unwrap();
        assert_eq!(ev.model.as_deref(), Some("Opus 5.5"));
        assert_eq!(
            ev.effort.as_deref(),
            Some("low"),
            "model event carries the stored effort"
        );
        let ev = apply_model(&state, &effort_line(&a, "max")).unwrap();
        assert_eq!(
            (ev.effort.as_deref(), ev.model.as_deref()),
            (Some("max"), Some("Opus 5.5"))
        );
    }

    #[test]
    fn unknown_effort_not_stored() {
        let (_d, state, a, _p) = state_with_agent();
        assert_eq!(apply_model(&state, &effort_line(&a, "ultracode")), None);
        assert_eq!(
            apply_model(&state, &effort_line("nope", "high")),
            None,
            "unknown agent"
        );
        assert_eq!(lock(&state.store).agent(&AgentId(a)).unwrap().effort, None);
    }

    #[test]
    fn model_line_without_effort_hides_it_but_keeps_it_for_restart() {
        let (_d, state, a, _p) = state_with_agent();
        apply_model(&state, &effort_line(&a, "high")).unwrap();
        // Model switched to one without effort: its line carries a model and no effort.
        let ev = apply_model(
            &state,
            &line(&a, Some("claude-haiku-4-5"), Some("Haiku 4.5")),
        )
        .unwrap();
        assert_eq!(ev.effort, None, "the pill must go");
        assert_eq!(
            serde_json::to_value(&ev).unwrap()["effort"],
            serde_json::Value::Null
        );
        assert_eq!(
            apply_model(
                &state,
                &line(&a, Some("claude-haiku-4-5"), Some("Haiku 4.5"))
            ),
            None,
            "repeat: no event"
        );
        let store = lock(&state.store);
        assert_eq!(
            store.agent(&AgentId(a.clone())).unwrap().effort.as_deref(),
            Some("high"),
            "kept for restart"
        );
        drop(store);
        // A model with effort again: shown again.
        let mut both = line(&a, Some("claude-opus-5-5"), Some("Opus 5.5"));
        both.effort = Some("high".into());
        assert_eq!(
            apply_model(&state, &both).unwrap().effort.as_deref(),
            Some("high")
        );
    }

    #[test]
    fn usage_only_lines_do_not_change_effort() {
        let (_d, state, a, _p) = state_with_agent();
        apply_model(&state, &effort_line(&a, "high")).unwrap();
        assert_eq!(apply_model(&state, &UsageMessage::default()), None);
        assert_eq!(
            lock(&state.store).agent(&AgentId(a)).unwrap().live_effort(),
            Some("high")
        );
    }

    fn ctx_line(agent: &str, display: Option<&str>, pct: Option<f64>) -> UsageMessage {
        UsageMessage {
            agent_id: Some(agent.into()),
            model_display: display.map(Into::into),
            context_pct: pct,
            ..Default::default()
        }
    }

    #[test]
    fn context_report_is_stored_and_emitted_once() {
        let (_d, state, a, paths) = state_with_agent();
        let ev = apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), Some(6.4))).unwrap();
        assert_eq!(ev.context_pct, Some(6));
        assert_eq!(serde_json::to_value(&ev).unwrap()["contextPct"], 6);
        assert_eq!(
            apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), Some(6.4))),
            None,
            "repeat: no event"
        );
        assert_eq!(
            apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), Some(6.2))),
            None,
            "same whole percent: no event"
        );
        assert_eq!(
            apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), Some(7.0)))
                .unwrap()
                .context_pct,
            Some(7)
        );
        let reloaded = Store::load(&paths.store).unwrap();
        assert_eq!(
            reloaded.agent(&AgentId(a)).unwrap().context_pct,
            None,
            "not persisted"
        );
    }

    #[test]
    fn model_line_with_null_context_clears_it() {
        let (_d, state, a, _p) = state_with_agent();
        apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), Some(50.0))).unwrap();
        let ev = apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), None)).unwrap();
        assert_eq!(
            ev.context_pct, None,
            "after /clear the statusline sends null"
        );
        assert_eq!(
            serde_json::to_value(&ev).unwrap()["contextPct"],
            serde_json::Value::Null
        );
        assert_eq!(
            apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), None)),
            None,
            "already clear"
        );
    }

    #[test]
    fn usage_only_line_does_not_touch_context() {
        let (_d, state, a, _p) = state_with_agent();
        apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), Some(33.0))).unwrap();
        assert_eq!(apply_model(&state, &UsageMessage::default()), None);
        assert_eq!(
            lock(&state.store).agent(&AgentId(a)).unwrap().context_pct,
            Some(33)
        );
    }

    #[test]
    fn unknown_agent_context_ignored() {
        let (_d, state, _a, _p) = state_with_agent();
        assert_eq!(
            apply_model(&state, &ctx_line("nope", Some("Opus"), Some(5.0))),
            None
        );
    }

    #[test]
    fn context_rides_along_on_model_and_effort_events() {
        let (_d, state, a, _p) = state_with_agent();
        apply_model(&state, &ctx_line(&a, Some("Opus 5.5"), Some(10.0))).unwrap();
        let ev = apply_model(&state, &effort_line(&a, "high")).unwrap();
        assert_eq!(
            (ev.effort.as_deref(), ev.context_pct),
            (Some("high"), Some(10))
        );
    }
}
