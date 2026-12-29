//! The models an agent offers a new session, for its settings page.

use serde::Serialize;
use serde_json::Value;

/// One model an agent offers: the id the adapter accepts and a display name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentModel {
    pub id: String,
    pub name: String,
}

/// The models in a `session/new` result: the `model` config option, else the
/// older top-level `models.availableModels`.
pub fn parse(result: &Value) -> Vec<AgentModel> {
    let from_config: Vec<AgentModel> = result["configOptions"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|o| o["category"] == "model")
        .and_then(|o| o["options"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|c| model(c["value"].as_str()?, c["name"].as_str()))
        .collect();
    if !from_config.is_empty() {
        return from_config;
    }
    result["models"]["availableModels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| model(m["modelId"].as_str()?, m["name"].as_str()))
        .collect()
}

fn model(id: &str, name: Option<&str>) -> Option<AgentModel> {
    let id = id.trim();
    if id.is_empty() || id.contains(char::is_whitespace) {
        return None;
    }
    let name = name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(id);
    Some(AgentModel {
        id: id.to_string(),
        name: name.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parse_reads_the_model_config_option() {
        let r = json!({"configOptions": [
            {"id": "mode", "category": "mode", "options": [{"value": "agent", "name": "Agent"}]},
            {"id": "model", "category": "model", "options": [
                {"value": "composer-2.5[fast=true]", "name": "composer-2.5"},
                {"value": "gpt-5.2[reasoning=medium,fast=false]", "name": "gpt-5.2"}]}]});
        let m = parse(&r);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].id, "composer-2.5[fast=true]");
        assert_eq!(m[0].name, "composer-2.5");
    }

    #[test]
    fn parse_falls_back_to_available_models() {
        let r =
            json!({"models": {"availableModels": [{"modelId": "gpt-5.2[]", "name": "GPT 5.2"}]}});
        assert_eq!(
            parse(&r),
            vec![AgentModel {
                id: "gpt-5.2[]".into(),
                name: "GPT 5.2".into()
            }]
        );
    }

    #[test]
    fn parse_skips_junk_and_keeps_bracketed_ids() {
        let r = json!({"configOptions": [{"category": "model", "options": [
            {"value": "", "name": "x"}, {"value": "a b", "name": "x"}, {"name": "no value"},
            {"value": "g[a=1,b=2]"}]}]});
        let m = parse(&r);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].id, "g[a=1,b=2]");
        assert_eq!(m[0].name, "g[a=1,b=2]", "no name: the id stands in");
        assert!(parse(&json!({})).is_empty());
    }
}
