//! The models the user's own Claude Code offers, for every model picker
//! (terminal Claude Code tabs, Settings → Default model, the board's
//! planner). Read from the bundled adapter's `session/new` (the same list
//! Claude Code's `/model` shows), so a new model appears as soon as Claude
//! Code knows it, without an hmux release.
//!
//! The list is cached for [`FRESH_FOR`]; a failed probe keeps serving the
//! last good list.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use hmux_core::flavor::Flavor;
use serde::Serialize;
use serde_json::Value;

use super::model_probe::{self, ModelsError};
use super::LaunchError;

/// One model Claude Code offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClaudeModel {
    /// What `/model` and `--model` get: an alias (`opus`) or a full id.
    pub value: String,
    /// Display name, e.g. "Opus 5.6".
    pub name: String,
    /// Claude Code's one-line description, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// How long a probed list is served before the next call probes again.
pub const FRESH_FOR: Duration = Duration::from_secs(10 * 60);

static FLAVOR: OnceLock<Flavor> = OnceLock::new();
static CACHE: Mutex<Option<(Instant, Vec<ClaudeModel>)>> = Mutex::new(None);

/// Which build this is (the Dev/QA adapter override is honoured there
/// only). Call once at startup; unset means Prod.
pub fn init(flavor: Flavor) {
    let _ = FLAVOR.set(flavor);
}

/// The models in a `session/new` result: the `model` config option, else
/// the older top-level `models.availableModels`. Claude Code's own
/// "Default" row is left out (the UI has its own), and so is anything
/// `--model` couldn't safely be given.
pub fn parse(result: &Value) -> Vec<ClaudeModel> {
    let from_config: Vec<ClaudeModel> = result["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["category"] == "model")
        .and_then(|o| o["options"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| {
            model(
                c["value"].as_str()?,
                c["name"].as_str(),
                c["description"].as_str(),
            )
        })
        .collect();
    if !from_config.is_empty() {
        return from_config;
    }
    result["models"]["availableModels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            model(
                m["modelId"].as_str()?,
                m["name"].as_str(),
                m["description"].as_str(),
            )
        })
        .collect()
}

fn model(value: &str, name: Option<&str>, description: Option<&str>) -> Option<ClaudeModel> {
    let value = value.trim();
    if !hmux_core::models::valid_model(value) {
        return None;
    }
    let name = name
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(value);
    Some(ClaudeModel {
        value: value.to_string(),
        name: name.to_string(),
        description: description
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(String::from),
    })
}

fn probe() -> Result<Vec<ClaudeModel>, ModelsError> {
    let flavor = FLAVOR.get().copied().unwrap_or(Flavor::Prod);
    let spec = super::app::build_spec(flavor, &std::env::temp_dir()).map_err(|e| match e {
        LaunchError::ClaudeNotInstalled => ModelsError::NotInstalled,
        _ => ModelsError::Failed,
    })?;
    let models = parse(&model_probe::new_session(spec.command())?);
    if models.is_empty() {
        Err(ModelsError::Failed)
    } else {
        Ok(models)
    }
}

/// `cache` when it is younger than [`FRESH_FOR`]; else `probe`'s list
/// (remembered), or the last good list when the probe fails.
fn cached_or(
    cache: &Mutex<Option<(Instant, Vec<ClaudeModel>)>>,
    probe: impl FnOnce() -> Result<Vec<ClaudeModel>, ModelsError>,
) -> Result<Vec<ClaudeModel>, ModelsError> {
    if let Some((at, list)) = &*crate::app_state::lock(cache) {
        if at.elapsed() < FRESH_FOR {
            return Ok(list.clone());
        }
    }
    match probe() {
        Ok(list) => {
            *crate::app_state::lock(cache) = Some((Instant::now(), list.clone()));
            Ok(list)
        }
        Err(e) => crate::app_state::lock(cache)
            .as_ref()
            .map(|(_, list)| list.clone())
            .ok_or(e),
    }
}

/// The models the user's Claude Code offers. Blocks for the probe (well
/// under a second) when the cached list is stale.
pub fn list() -> Result<Vec<ClaudeModel>, ModelsError> {
    cached_or(&CACHE, probe)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn m(value: &str, name: &str) -> ClaudeModel {
        ClaudeModel {
            value: value.into(),
            name: name.into(),
            description: None,
        }
    }

    #[test]
    fn parse_reads_the_model_option_without_default() {
        let r = json!({"configOptions": [
            {"id": "mode", "category": "mode", "options": [{"value": "auto", "name": "Auto"}]},
            {"id": "model", "category": "model", "currentValue": "opus", "options": [
                {"value": "default", "name": "Default (recommended)", "description": "Opus 5.6"},
                {"value": "opus", "name": "Opus 5.6", "description": "For complex work"},
                {"value": "fable", "name": "Fable 5.2"},
                {"value": "claude-haiku-4-5-20251001", "name": "Haiku 4.5", "description": " "}]}]});
        assert_eq!(
            parse(&r),
            vec![
                ClaudeModel {
                    value: "opus".into(),
                    name: "Opus 5.6".into(),
                    description: Some("For complex work".into())
                },
                m("fable", "Fable 5.2"),
                m("claude-haiku-4-5-20251001", "Haiku 4.5"),
            ]
        );
    }

    #[test]
    fn parse_falls_back_to_available_models_and_skips_unsendable() {
        let r = json!({"models": {"availableModels": [
            {"modelId": "default", "name": "Default"},
            {"modelId": "claude-x;rm", "name": "Bad"},
            {"modelId": "gpt-5", "name": "Not Claude"},
            {"modelId": "claude-sonnet-5-6"}]}});
        assert_eq!(parse(&r), vec![m("claude-sonnet-5-6", "claude-sonnet-5-6")]);
        assert!(parse(&json!({})).is_empty());
    }

    #[test]
    fn parse_reads_the_recorded_adapter_reply() {
        let line = include_str!("../../tests/fixtures/acp/load.jsonl")
            .lines()
            .filter_map(|l| l.strip_prefix("<< "))
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .find(|v| v["result"]["configOptions"].is_array())
            .expect("a session reply with config options");
        let got = parse(&line["result"]);
        assert_eq!(
            got[0],
            ClaudeModel {
                value: "opus".into(),
                name: "Opus 5.5".into(),
                description: Some("For complex work and everyday tasks".into())
            }
        );
        assert!(got.iter().all(|m| m.value != "default"));
        assert!(got.iter().any(|m| m.value == "claude-opus-4-6"));
    }

    #[test]
    fn cache_serves_fresh_lists_and_the_last_good_one_on_failure() {
        let cache = Mutex::new(None);
        assert_eq!(
            cached_or(&cache, || Err(ModelsError::NotLoggedIn)),
            Err(ModelsError::NotLoggedIn)
        );
        assert_eq!(
            cached_or(&cache, || Ok(vec![m("opus", "Opus 5.6")])),
            Ok(vec![m("opus", "Opus 5.6")])
        );
        // Fresh: not probed again.
        assert_eq!(
            cached_or(&cache, || panic!("probed while fresh")),
            Ok(vec![m("opus", "Opus 5.6")])
        );
        // Stale and the probe fails: the last good list.
        lock_age(&cache, FRESH_FOR + Duration::from_secs(1));
        assert_eq!(
            cached_or(&cache, || Err(ModelsError::Failed)),
            Ok(vec![m("opus", "Opus 5.6")])
        );
        // Stale and the probe works: the new list.
        lock_age(&cache, FRESH_FOR + Duration::from_secs(1));
        assert_eq!(
            cached_or(&cache, || Ok(vec![m("sonnet", "Sonnet 5.6")])),
            Ok(vec![m("sonnet", "Sonnet 5.6")])
        );
    }

    fn lock_age(cache: &Mutex<Option<(Instant, Vec<ClaudeModel>)>>, age: Duration) {
        let mut c = crate::app_state::lock(cache);
        let (at, _) = c.as_mut().unwrap();
        *at = Instant::now().checked_sub(age).unwrap();
    }

    /// Against the real adapter and the user's own Claude Code:
    /// `HMUX_ACP_ADAPTER=/Applications/hmux.app/Contents/MacOS/claude-agent-acp
    /// cargo test -p hmux-runtime live_claude_models -- --ignored --nocapture`
    #[test]
    #[ignore = "needs the adapter and a logged-in Claude Code"]
    fn live_claude_models() {
        init(Flavor::Dev);
        let list = list().expect("models");
        for m in &list {
            println!("{} | {}", m.value, m.name);
        }
        assert!(list.iter().any(|m| m.value == "opus"));
    }
}
