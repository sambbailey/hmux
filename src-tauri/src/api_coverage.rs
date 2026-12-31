//! Every `#[tauri::command]` is either in the runtime's dispatch table (so a
//! remote daemon answers it) or named here as belonging to the desktop app.
//! A command added to one side and not the other fails this test.

#[cfg(test)]
mod tests {
    use hmux_runtime::api::METHODS;

    /// Commands that act on the machine the user sits at (window, clipboard,
    /// updater, browser, Finder, the app's own build info) or need a stream.
    const APP_ONLY: &[&str] = &[
        "app_flavor",
        "app_version",
        "clipboard_read_text",
        "clipboard_write_text",
        "install_update",
        "update_available",
        "updated_to_version",
        "open_url",
        "reveal_workspace",
        "edit_commands_file",
        "ticket_open_file",
        "ticket_open_mock",
        // A remote's mock, opened from a sandboxed copy on this Mac.
        "open_mock_html",
        "qa_result",
        // Where this machine's server is, for the page to connect to.
        "server_connection",
        // The screen shown when the server does not start.
        "server_retry",
        "open_login_items",
        "show_server_log",
        "quit_app",
        // A remote's banner, shown by this machine.
        "show_banner",
        // Settings › Sound preview: plays on the machine you are at.
        "preview_alert_sound",
        // Dictation: the mic is on the machine you are at.
        "voice_status",
        "voice_start",
        "voice_stop",
        "voice_cancel",
        // The tunnel and keychain live on this machine.
        "remotes_list",
        "remote_add",
        "remote_update",
        "remote_remove",
        "remote_connect",
        "remote_disconnect",
        "remote_status",
        // Claude run on this machine for a remote's tab, and what that needs.
        "app_install_id",
        "remote_claude_start",
        "remote_claude_stop",
        "ssh_config_hosts",
        // Streams bytes: the daemon serves it over its pty frames.
        "attach_pane",
    ];

    /// Methods the app calls itself, for a path to open; the UI never does.
    const APP_USED: &[&str] = &[
        "workspace_path",
        "home_commands_file",
        "ticket_file_path",
        "ticket_mock_path",
    ];

    /// Only this Mac's own server answers these, and the app asks it itself: they are
    /// neither the UI's nor commands of the app.
    const SERVER_ONLY: &[&str] = &["stop_all", "reopened"];

    /// The UI asks each connected server itself (see the test below for where); not
    /// commands of the app.
    const EACH_SERVER: &[&str] = &[
        "phone_alerts",
        "phone_alerts_sync",
        "phone_test",
        "owner_here",
        "owner_left",
        "last_actions",
        "open_questions",
        "answer_open_question",
        "open_tickets",
        "link_info",
        "link_identity",
        "link_identity_fill",
        "link_remove",
        "link_forget",
        "link_options",
        "link_set",
        "link_fetch",
        "link_send",
        "link_receive",
        "link_tickets",
        "link_state",
        "link_bring_in",
        "link_undo",
        "link_push",
        "link_dismiss",
        "link_fix",
        "link_here",
        "link_changes",
        "link_base_ready",
        "ticket_move_out",
        "ticket_move_file",
        "ticket_move_put",
        "ticket_move_in",
        "ticket_move_end",
        "ticket_moves",
        "board_numbers",
        "set_compaction",
    ];

    /// The iPhone app's: it talks to the server without this app.
    const PHONE_ONLY: &[&str] = &["phone_register"];

    fn command_names(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut lines = src.lines().peekable();
        while let Some(l) = lines.next() {
            if l.trim_start().starts_with("#[tauri::command") {
                for next in lines.by_ref() {
                    let t = next.trim_start();
                    if let Some(rest) = t
                        .strip_prefix("pub async fn ")
                        .or_else(|| t.strip_prefix("pub fn "))
                    {
                        out.push(rest.split('(').next().unwrap().to_string());
                        break;
                    }
                }
            }
        }
        out
    }

    #[test]
    fn every_tauri_command_is_dispatchable_or_app_only() {
        let mut names = Vec::new();
        for src in [
            include_str!("commands.rs"),
            include_str!("ticket_cmds.rs"),
            include_str!("clipboard.rs"),
            include_str!("updater.rs"),
            include_str!("remote_cmds.rs"),
            include_str!("voice/mod.rs"),
        ] {
            names.extend(command_names(src));
        }
        assert!(names.len() > 100, "found only {}", names.len());
        let missing: Vec<_> = names
            .iter()
            .filter(|n| !METHODS.contains(&n.as_str()) && !APP_ONLY.contains(&n.as_str()))
            .collect();
        assert!(
            missing.is_empty(),
            "not in api::METHODS nor APP_ONLY: {missing:?}"
        );
    }

    #[test]
    fn every_dispatchable_method_has_a_tauri_command() {
        let mut names = Vec::new();
        for src in [include_str!("commands.rs"), include_str!("ticket_cmds.rs")] {
            names.extend(command_names(src));
        }
        let orphans: Vec<_> = METHODS
            .iter()
            .filter(|m| {
                !APP_USED.contains(m)
                    && !SERVER_ONLY.contains(m)
                    && !PHONE_ONLY.contains(m)
                    && !EACH_SERVER.contains(m)
            })
            .filter(|m| !names.iter().any(|n| n == *m))
            .collect();
        assert!(
            orphans.is_empty(),
            "api methods the UI never invokes: {orphans:?}"
        );
    }

    #[test]
    fn the_path_methods_are_the_apps_and_not_the_uis() {
        let ui = include_str!("../../ui/src/app/api.service.ts");
        let app = [include_str!("commands.rs"), include_str!("ticket_cmds.rs")].concat();
        for m in APP_USED {
            assert!(METHODS.contains(m), "{m} is not a method");
            assert!(app.contains(&format!("\"{m}\"")), "the app never calls {m}");
            assert!(!ui.contains(&format!("'{m}'")), "the UI calls {m}");
        }
    }

    #[test]
    fn each_server_method_is_called_by_the_ui() {
        let ui = [
            include_str!("../../ui/src/app/phone-alerts.service.ts"),
            include_str!("../../ui/src/app/overview/server-calls.service.ts"),
            include_str!("../../ui/src/app/overview/open-questions.service.ts"),
            include_str!("../../ui/src/app/overview/open-tickets.service.ts"),
            include_str!("../../ui/src/app/link/link.service.ts"),
            include_str!("../../ui/src/app/link/ticket-move.service.ts"),
            include_str!("../../ui/src/app/remotes.service.ts"),
        ]
        .concat();
        for m in EACH_SERVER {
            assert!(METHODS.contains(m), "{m} is not a method");
            assert!(ui.contains(&format!("'{m}'")), "nothing calls {m}");
        }
    }

    #[test]
    fn the_server_only_methods_are_not_the_uis() {
        let ui = include_str!("../../ui/src/app/api.service.ts");
        let lists = include_str!("../../ui/src/app/transport-server.ts");
        for m in SERVER_ONLY.iter().chain(PHONE_ONLY) {
            assert!(METHODS.contains(m), "{m} is not a method");
            assert!(!ui.contains(&format!("'{m}'")), "the UI calls {m}");
            assert!(!ts_set(lists, "APP_METHODS").contains(m), "{m} is listed");
        }
    }

    /// Events only the desktop app raises (window, updater, banner clicks).
    const APP_ONLY_EVENTS: &[&str] = &[
        "focus-agent",
        "open-ticket",
        "update-available",
        "voice:event",
        "remote-claude-ended",
    ];

    fn rust_sources(dir: &std::path::Path, out: &mut String) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rust_sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push_str(&std::fs::read_to_string(&p).unwrap());
            }
        }
    }

    /// The UI subscribes by name; a name the runtime never emits is a dead
    /// subscription, and a renamed event would silently break remotes.
    #[test]
    fn every_event_the_ui_listens_for_is_emitted_by_the_runtime() {
        let ui = include_str!("../../ui/src/app/api.service.ts");
        let mut names = Vec::new();
        for l in ui.lines() {
            if let Some(i) = l.find("this.on") {
                let rest = &l[i..];
                if let Some(q) = rest.find("('") {
                    let n = &rest[q + 2..];
                    names.push(n[..n.find('\'').unwrap()].to_string());
                }
            }
        }
        assert!(names.len() >= 25, "found only {names:?}");
        let mut runtime = String::new();
        rust_sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/hmux-runtime/src"),
            &mut runtime,
        );
        let dead: Vec<_> = names
            .iter()
            .filter(|n| !APP_ONLY_EVENTS.contains(&n.as_str()))
            .filter(|n| !runtime.contains(&format!("\"{n}\"")))
            .collect();
        assert!(dead.is_empty(), "UI listens, runtime never emits: {dead:?}");
    }

    /// The quoted names in `export const <name> ... new Set([...])`.
    fn ts_set<'a>(src: &'a str, name: &str) -> std::collections::BTreeSet<&'a str> {
        let decl = src
            .find(&format!("export const {name}"))
            .unwrap_or_else(|| panic!("no {name}"));
        let list = &src[decl..];
        let list = &list[list.find('[').unwrap() + 1..list.find(']').unwrap()];
        list.split('\'').skip(1).step_by(2).collect()
    }

    /// In client mode the UI keeps these for the app and sends the server the rest.
    #[test]
    fn the_ui_client_mode_lists_match() {
        let ts = include_str!("../../ui/src/app/transport-server.ts");
        let methods = APP_ONLY
            .iter()
            .copied()
            .filter(|m| *m != "attach_pane")
            .collect();
        assert_eq!(ts_set(ts, "APP_METHODS"), methods);
        let events = APP_ONLY_EVENTS.iter().copied().collect();
        assert_eq!(ts_set(ts, "APP_EVENTS"), events);
    }
}
