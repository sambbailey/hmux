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
        "qa_result",
        // Streams bytes: the daemon serves it over its pty frames.
        "attach_pane",
    ];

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
            .filter(|m| !names.iter().any(|n| n == *m))
            .collect();
        assert!(
            orphans.is_empty(),
            "api methods the UI never invokes: {orphans:?}"
        );
    }
}
