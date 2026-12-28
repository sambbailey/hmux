//! Native window appearance and background follow the UI theme, so the title
//! bar, traffic lights and the pre-paint background match before the web view
//! draws (no flash).

use hmux_core::settings::{theme_info, Settings, THEMES};
use tauri::{AppHandle, Manager, Theme};

use crate::eventlog;

/// The native appearance override (`None` = follow the system) and window
/// background for the theme settings. `system_dark` is the current system
/// appearance, used for `system`'s background only (via its dark/light pair).
/// Backgrounds come from the theme table, kept in sync with `--pane-bg`.
pub fn chrome_for(s: &Settings, system_dark: bool) -> (Option<Theme>, (u8, u8, u8)) {
    let info = theme_info(s.resolved_theme(system_dark)).unwrap_or(&THEMES[0]);
    let appearance = match s.theme.as_str() {
        "system" => None,
        _ if info.dark => Some(Theme::Dark),
        _ => Some(Theme::Light),
    };
    (appearance, info.bg)
}

/// Whether the window looks different under `new`: only the theme settings count.
pub fn theme_changed(was: &Settings, new: &Settings) -> bool {
    (&was.theme, &was.theme_dark, &was.theme_light)
        != (&new.theme, &new.theme_dark, &new.theme_light)
}

/// Apply the theme settings to the main window. Errors are ignored (logged by the caller's
/// settings log); a missing window is fine early in startup.
pub fn apply(app: &AppHandle, settings: &Settings) {
    let theme = settings.theme.as_str();
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    // `system` clears the override first so `theme()` reports the OS appearance.
    if theme == "system" {
        let _ = win.set_theme(None);
    }
    let system_dark = !matches!(win.theme(), Ok(Theme::Light));
    let (appearance, (r, g, b)) = chrome_for(settings, system_dark);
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

    fn with(theme: &str) -> Settings {
        Settings {
            theme: theme.into(),
            ..Settings::default()
        }
    }

    #[test]
    fn chrome_matches_pane_bg() {
        assert_eq!(
            chrome_for(&with("dark"), true),
            (Some(Theme::Dark), (0x0a, 0x0a, 0x0b))
        );
        assert_eq!(
            chrome_for(&with("light"), true),
            (Some(Theme::Light), (0xff, 0xff, 0xff))
        );
        assert_eq!(
            chrome_for(&with("nord"), false),
            (Some(Theme::Dark), (0x2e, 0x34, 0x40))
        );
        assert_eq!(
            chrome_for(&with("latte"), true),
            (Some(Theme::Light), (0xef, 0xf1, 0xf5))
        );
        assert_eq!(
            chrome_for(&with("rose-pine"), false),
            (Some(Theme::Dark), (0x19, 0x17, 0x24))
        );
    }

    #[test]
    fn system_follows_the_os_with_no_override() {
        assert_eq!(
            chrome_for(&with("system"), true),
            (None, (0x0a, 0x0a, 0x0b))
        );
        assert_eq!(
            chrome_for(&with("system"), false),
            (None, (0xff, 0xff, 0xff))
        );
    }

    #[test]
    fn system_uses_the_pair_background() {
        let s = Settings {
            theme: "system".into(),
            theme_dark: "mocha".into(),
            theme_light: "solarized-light".into(),
            ..Settings::default()
        };
        assert_eq!(chrome_for(&s, true), (None, (0x1e, 0x1e, 0x2e)));
        assert_eq!(chrome_for(&s, false), (None, (0xfd, 0xf6, 0xe3)));
    }

    #[test]
    fn only_the_theme_settings_change_the_window() {
        let was = with("system");
        assert!(!theme_changed(&was, &was));
        let other = Settings {
            alert_sound: "knock".into(),
            font_size: was.font_size + 1,
            ..was.clone()
        };
        assert!(!theme_changed(&was, &other));
        assert!(theme_changed(&was, &with("nord")));
        let dark = Settings {
            theme_dark: "mocha".into(),
            ..was.clone()
        };
        assert!(theme_changed(&was, &dark));
        let light = Settings {
            theme_light: "latte".into(),
            ..was.clone()
        };
        assert!(theme_changed(&was, &light));
    }

    #[test]
    fn unknown_theme_gets_dark_chrome() {
        assert_eq!(
            chrome_for(&with("x"), false),
            chrome_for(&with("dark"), false)
        );
    }
}
