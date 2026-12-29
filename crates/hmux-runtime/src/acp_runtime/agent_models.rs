//! The models Cursor offers a new session, for the Cursor settings page.
//!
//! `cursor-agent models` lists ~350 variant names whose ids are not the ids
//! the ACP adapter accepts (`composer-2.5` vs `composer-2.5[fast=true]`), so
//! the list is read from the adapter itself: a throwaway `cursor-agent acp`
//! session (`initialize`, `session/new`) whose model options are parsed and
//! dropped. Nothing it prints is logged.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

use serde::Serialize;
use serde_json::Value;

use super::launch::{find_cursor_agent, scrub_env};
use super::model_probe;
pub use super::model_probe::ModelsError;

/// One model Cursor offers: the id the adapter accepts and a display name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CursorModel {
    pub id: String,
    pub name: String,
}

/// The models in a `session/new` result: the `model` config option, else the
/// older top-level `models.availableModels`. Cursor's own "Auto"
/// (`default[]`) is left out: the settings page offers Auto itself, as "no pick".
pub fn parse(result: &Value) -> Vec<CursorModel> {
    let from_config: Vec<CursorModel> = result["configOptions"]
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

fn model(id: &str, name: Option<&str>) -> Option<CursorModel> {
    let id = id.trim();
    if id.is_empty() || id.contains(char::is_whitespace) || id == "default[]" {
        return None;
    }
    let name = name.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(id);
    Some(CursorModel {
        id: id.to_string(),
        name: name.to_string(),
    })
}

fn session(path_env: Option<&OsStr>, bin: &Path) -> Result<Vec<CursorModel>, ModelsError> {
    let mut env = scrub_env(std::env::vars_os());
    env.retain(|(k, _)| k != "PATH");
    if let Some(p) = path_env {
        env.push(("PATH".into(), p.to_os_string()));
    }
    let mut cmd = Command::new(bin);
    cmd.arg("acp")
        .current_dir(std::env::temp_dir())
        .env_clear()
        .envs(env);
    let models = parse(&model_probe::new_session(cmd)?);
    if models.is_empty() {
        Err(ModelsError::Failed)
    } else {
        Ok(models)
    }
}

/// The models a new Cursor session offers.
pub fn list(
    path_env: Option<&OsStr>,
    home: Option<&Path>,
) -> Result<Vec<CursorModel>, ModelsError> {
    let bin = find_cursor_agent(path_env, home).ok_or(ModelsError::NotInstalled)?;
    session(path_env, &bin)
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
                {"value": "default[]", "name": "Auto"},
                {"value": "composer-2.5[fast=true]", "name": "composer-2.5"},
                {"value": "gpt-5.2[reasoning=medium,fast=false]", "name": "gpt-5.2"}]}]});
        let m = parse(&r);
        assert_eq!(m.len(), 2, "Cursor's own Auto row is left out");
        assert_eq!(m[0].id, "composer-2.5[fast=true]");
        assert_eq!(m[0].name, "composer-2.5");
    }

    #[test]
    fn parse_falls_back_to_available_models() {
        let r = json!({"models": {"availableModels": [{"modelId": "default[]", "name": "Auto"}, {"modelId": "gpt-5.2[]", "name": "GPT 5.2"}]}});
        assert_eq!(
            parse(&r),
            vec![CursorModel {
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

    #[test]
    fn list_without_cursor_agent_is_not_installed() {
        assert_eq!(
            list(
                Some(OsStr::new("/nonexistent")),
                Some(Path::new("/nowhere"))
            ),
            Err(ModelsError::NotInstalled)
        );
        assert_eq!(ModelsError::NotInstalled.kind(), "not_installed");
        assert_eq!(ModelsError::NotLoggedIn.kind(), "not_logged_in");
    }

    /// A stand-in `cursor-agent` that answers `initialize` and `session/new`.
    fn fake(dir: &Path, new_reply: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("cursor-agent");
        let script = format!(
            "#!/bin/sh\nwhile read -r line; do\n id=$(printf '%s' \"$line\" | sed 's/.*\"id\":\\([0-9]*\\).*/\\1/')\n case \"$line\" in\n  *'\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n  *'\"session/new\"'*) printf '%s\\n' '{new_reply}' | sed \"s/__ID__/$id/\" ;;\n esac\ndone\n"
        );
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn list_reads_models_from_a_session() {
        let d = tempfile::tempdir().unwrap();
        fake(
            d.path(),
            r#"{"jsonrpc":"2.0","id":__ID__,"result":{"configOptions":[{"id":"model","category":"model","options":[{"value":"m1[x=1]","name":"M1"}]}]}}"#,
        );
        let path = format!("{}:/usr/bin:/bin", d.path().display());
        let m = list(Some(OsStr::new(&path)), Some(Path::new("/nowhere"))).unwrap();
        assert_eq!(
            m,
            vec![CursorModel {
                id: "m1[x=1]".into(),
                name: "M1".into()
            }]
        );
    }

    #[test]
    fn list_maps_auth_required_to_not_logged_in() {
        let d = tempfile::tempdir().unwrap();
        fake(
            d.path(),
            r#"{"jsonrpc":"2.0","id":__ID__,"error":{"code":-32000,"message":"Authentication required"}}"#,
        );
        let path = format!("{}:/usr/bin:/bin", d.path().display());
        assert_eq!(
            list(Some(OsStr::new(&path)), Some(Path::new("/nowhere"))),
            Err(ModelsError::NotLoggedIn)
        );
    }
}
