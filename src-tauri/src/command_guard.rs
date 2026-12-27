//! Commands need the runtime, except a few. Without it in this process (a
//! client, or a start that failed or is still going) they are refused:
//! `Manager::state` would panic, and on the main thread that ends the app.

use std::sync::Arc;

use tauri::Manager;

use crate::app_state::AppState;
use crate::usage_poller::Poller;

const WITHOUT_RUNTIME: &[&str] = &[
    "app_flavor",
    "app_version",
    "clipboard_read_text",
    "clipboard_write_text",
    "install_update",
    "open_url",
    "preview_alert_sound",
    "qa_result",
    "remote_add",
    "remote_connect",
    "remote_disconnect",
    "remote_remove",
    "remote_status",
    "remote_update",
    "remotes_list",
    "server_connection",
    "show_banner",
    "update_available",
    "updated_to_version",
    "voice_cancel",
    "voice_start",
    "voice_status",
    "voice_stop",
];

fn needs_runtime(command: &str) -> bool {
    !WITHOUT_RUNTIME.contains(&command)
}

/// Why `command` cannot run now. The runtime is its state and the usage
/// poller, which startup manages later.
fn refusal(command: &str, state: bool, poller: bool) -> Option<String> {
    (needs_runtime(command) && !(state && poller))
        .then(|| format!("{command}: the runtime is not in this app"))
}

pub fn guard_commands(
    handler: impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    move |invoke| {
        let webview = invoke.message.webview_ref();
        let why = refusal(
            invoke.message.command(),
            webview.try_state::<AppState>().is_some(),
            webview.try_state::<Arc<Poller>>().is_some(),
        );
        if let Some(why) = why {
            invoke.resolver.reject(why);
            return true;
        }
        handler(invoke)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_needs_both_the_state_and_the_poller() {
        let why = Some("get_usage_status: the runtime is not in this app".to_string());
        for (state, poller) in [(false, false), (true, false), (false, true)] {
            assert_eq!(refusal("get_usage_status", state, poller), why);
        }
        assert_eq!(refusal("get_usage_status", true, true), None);
        assert_eq!(refusal("app_version", false, false), None);
    }

    #[test]
    fn every_build_guards_every_command() {
        let lib = include_str!("lib.rs");
        let lib = &lib[..lib.find("\n#[cfg(test)]").unwrap()];
        let handlers: Vec<&str> = lib.split(".invoke_handler(").skip(1).collect();
        assert_eq!(handlers.len(), 1);
        assert!(handlers[0].starts_with("guard_commands(tauri::generate_handler!["));
        let guard = include_str!("command_guard.rs");
        let guard = &guard[..guard.find("\n#[cfg(test)]").unwrap()];
        assert!(
            !guard.contains("cfg("),
            "the guard is left out of some build"
        );
        assert!(lib.contains("\nmod command_guard;"));
        assert!(lib.contains("\nuse command_guard::guard_commands;"));
    }

    /// A listed command that reached for the runtime would panic.
    #[test]
    fn commands_let_through_do_not_use_the_runtime() {
        let sources = [
            include_str!("commands.rs"),
            include_str!("clipboard.rs"),
            include_str!("updater.rs"),
            include_str!("remote_cmds.rs"),
            include_str!("voice/mod.rs"),
        ]
        .concat();
        for name in WITHOUT_RUNTIME {
            let at = [format!("pub fn {name}("), format!("pub async fn {name}(")]
                .iter()
                .find_map(|f| sources.find(f.as_str()))
                .unwrap_or_else(|| panic!("{name} is not a command"));
            let body = &sources[at..];
            let body = &body[..body.find("\n}\n").unwrap()];
            for bad in ["TauriHost", "State<'_, AppState>", ".state::<AppState>"] {
                assert!(!body.contains(bad), "{name} uses {bad}");
            }
            assert!(!needs_runtime(name));
            assert!(!hmux_runtime::api::METHODS.contains(name), "{name}");
        }
        for name in ["get_state", "attach_pane", "reveal_workspace", "new_one"] {
            assert!(needs_runtime(name), "{name}");
        }
    }
}
