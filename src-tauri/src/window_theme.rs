//! Native window appearance and background follow the UI theme, so the title
//! bar, traffic lights and the pre-paint background match before the web view
//! draws (no flash).

use tauri::{AppHandle, Manager, Theme};

use crate::eventlog;

const DARK_BG: (u8, u8, u8) = (0x0a, 0x0a, 0x0b);
const LIGHT_BG: (u8, u8, u8) = (0xff, 0xff, 0xff);
const NORD_BG: (u8, u8, u8) = (0x2e, 0x34, 0x40);

/// The native appearance override (`None` = follow the system) and window
/// background for a theme setting. `system_dark` is the current system
/// appearance, used for `system`'s background only.
///
/// Keep in sync with `--pane-bg` in ui/src/styles.css.
pub fn chrome_for(theme: &str, system_dark: bool) -> (Option<Theme>, (u8, u8, u8)) {
    match theme {
        "system" => (None, if system_dark { DARK_BG } else { LIGHT_BG }),
        "light" => (Some(Theme::Light), LIGHT_BG),
        "nord" => (Some(Theme::Dark), NORD_BG),
        _ => (Some(Theme::Dark), DARK_BG),
    }
}

/// Apply `theme` to the main window. Errors are ignored (logged by the caller's
/// settings log); a missing window is fine early in startup.
pub fn apply(app: &AppHandle, theme: &str) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    // `system` clears the override first so `theme()` reports the OS appearance.
    if theme == "system" {
        let _ = win.set_theme(None);
    }
    let system_dark = !matches!(win.theme(), Ok(Theme::Light));
    let (appearance, (r, g, b)) = chrome_for(theme, system_dark);
    if appearance.is_some() {
        let _ = win.set_theme(appearance);
    }
    let _ = win.set_background_color(Some(tauri::window::Color(r, g, b, 255)));
    eventlog::log(format!("window-theme {theme}"));
}

/// Whether the main window currently reports a dark system appearance
/// (dark when unknown).
pub fn system_is_dark(app: &AppHandle) -> bool {
    app.get_webview_window("main")
        .and_then(|w| w.theme().ok())
        .map(|t| t != Theme::Light)
        .unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_matches_pane_bg() {
        assert_eq!(
            chrome_for("dark", true),
            (Some(Theme::Dark), (0x0a, 0x0a, 0x0b))
        );
        assert_eq!(
            chrome_for("light", true),
            (Some(Theme::Light), (0xff, 0xff, 0xff))
        );
        assert_eq!(
            chrome_for("nord", false),
            (Some(Theme::Dark), (0x2e, 0x34, 0x40))
        );
    }

    #[test]
    fn system_follows_the_os_with_no_override() {
        assert_eq!(chrome_for("system", true), (None, (0x0a, 0x0a, 0x0b)));
        assert_eq!(chrome_for("system", false), (None, (0xff, 0xff, 0xff)));
    }

    #[test]
    fn unknown_theme_gets_dark_chrome() {
        assert_eq!(chrome_for("x", false), chrome_for("dark", false));
    }
}
