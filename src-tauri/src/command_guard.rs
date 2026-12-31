//! Commands need the runtime, except a few. Without it in this process (a
//! client, or a start that failed or is still going) they are refused:
//! `Manager::state` would panic, and on the main thread that ends the app.

use std::sync::Arc;

use tauri::Manager;

use crate::app_state::AppState;
use crate::usage_poller::Poller;

const WITHOUT_RUNTIME: &[&str] = &[
    "app_flavor",
    "app_install_id",
    "app_version",
    "clipboard_read_text",
    "clipboard_write_text",
    "install_update",
    "open_login_items",
    "open_mock_html",
    "open_url",
    "preview_alert_sound",
    "qa_result",
    "quit_app",
    "remote_add",
    "remote_claude_start",
    "remote_claude_stop",
    "remote_connect",
    "remote_disconnect",
    "remote_remove",
    "remote_status",
    "remote_update",
    "remotes_list",
    "server_connection",
    "server_retry",
    "show_banner",
    "show_server_log",
    "ssh_config_hosts",
    "update_available",
    "updated_to_version",
    "voice_cancel",
    "voice_start",
    "voice_status",
    "voice_stop",
];

/// These only ask where a path is, which a client's server can say.
const WITH_CLIENT: &[&str] = &[
    "reveal_workspace",
    "edit_commands_file",
    "ticket_open_file",
    "ticket_open_mock",
];

fn needs_runtime(command: &str) -> bool {
    !WITHOUT_RUNTIME.contains(&command)
}

/// Why `command` cannot run now. The runtime is its state and the usage
/// poller, which startup manages later.
fn refusal(command: &str, state: bool, poller: bool, client: bool) -> Option<String> {
    let answered = state && poller || client && WITH_CLIENT.contains(&command);
    (needs_runtime(command) && !answered)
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
            // Managed only by a client start.
            webview.try_state::<crate::ClientNotifier>().is_some(),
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
            assert_eq!(refusal("get_usage_status", state, poller, false), why);
        }
        assert_eq!(refusal("get_usage_status", true, true, false), None);
        assert_eq!(refusal("app_version", false, false, false), None);
        // A client has no runtime to give them.
        assert_eq!(refusal("get_usage_status", false, false, true), why);
    }

    #[test]
    fn opening_a_path_takes_a_runtime_or_a_client() {
        for name in [
            "reveal_workspace",
            "edit_commands_file",
            "ticket_open_file",
            "ticket_open_mock",
        ] {
            assert_eq!(refusal(name, true, true, false), None, "{name}");
            assert_eq!(refusal(name, false, false, true), None, "{name}");
            assert!(refusal(name, false, false, false).is_some(), "{name}");
        }
    }

    /// With a client there is no `AppState` for them to take.
    #[test]
    fn commands_a_client_answers_do_not_require_the_runtime() {
        let sources = [include_str!("commands.rs"), include_str!("ticket_cmds.rs")].concat();
        for name in WITH_CLIENT {
            let at = sources
                .find(&format!("pub async fn {name}("))
                .unwrap_or_else(|| panic!("{name} is not an async command"));
            let body = &sources[at..];
            let body = &body[..body.find("\n}\n").unwrap()];
            for bad in ["State<'_", ".state::<"] {
                assert!(!body.contains(bad), "{name} uses {bad}");
            }
        }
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
            include_str!("ticket_cmds.rs"),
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
