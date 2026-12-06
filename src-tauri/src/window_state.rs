//! Remember the main window's size across launches.
//!
//! Saved (logical pixels) when the window is closed and when the app exits;
//! restored in setup, before the window is shown.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, LogicalSize, Manager};

const FILE: &str = "window-state.json";
/// Matches the sizes below which the UI is unusable; also rejects junk.
const MIN: f64 = 400.0;
const MAX: f64 = 20000.0;

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: f64,
    pub height: f64,
}

impl WindowSize {
    fn valid(&self) -> bool {
        (MIN..=MAX).contains(&self.width) && (MIN..=MAX).contains(&self.height)
    }
}

pub fn load(dir: &Path) -> Option<WindowSize> {
    let raw = std::fs::read_to_string(dir.join(FILE)).ok()?;
    serde_json::from_str::<WindowSize>(&raw)
        .ok()
        .filter(WindowSize::valid)
}

pub fn store(dir: &Path, size: WindowSize) -> std::io::Result<()> {
    if !size.valid() {
        return Ok(());
    }
    let json = serde_json::to_string(&size).map_err(std::io::Error::other)?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, json)?;
    std::fs::rename(tmp, dir.join(FILE))
}

/// Remember where state lives and apply the saved size to the main window.
pub fn restore(app: &AppHandle, data_dir: &Path) {
    let _ = DATA_DIR.set(data_dir.to_path_buf());
    if let (Some(size), Some(w)) = (load(data_dir), app.get_webview_window("main")) {
        let _ = w.set_size(LogicalSize::new(size.width, size.height));
    }
}

/// Persist the main window's current size. Skipped while minimized or
/// fullscreen, whose sizes aren't the user's chosen one.
pub fn save(app: &AppHandle) {
    let (Some(dir), Some(w)) = (DATA_DIR.get(), app.get_webview_window("main")) else {
        return;
    };
    if w.is_minimized().unwrap_or(false) || w.is_fullscreen().unwrap_or(false) {
        return;
    }
    let (Ok(px), Ok(scale)) = (w.inner_size(), w.scale_factor()) else {
        return;
    };
    let l = px.to_logical::<f64>(scale);
    let _ = store(
        dir,
        WindowSize {
            width: l.width,
            height: l.height,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let d = tempfile::tempdir().unwrap();
        let s = WindowSize {
            width: 1500.0,
            height: 900.5,
        };
        store(d.path(), s).unwrap();
        assert_eq!(load(d.path()), Some(s));
    }

    #[test]
    fn missing_or_corrupt_is_none() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load(d.path()), None);
        std::fs::write(d.path().join(FILE), "nope").unwrap();
        assert_eq!(load(d.path()), None);
    }

    #[test]
    fn absurd_sizes_are_ignored() {
        let d = tempfile::tempdir().unwrap();
        store(
            d.path(),
            WindowSize {
                width: 10.0,
                height: 10.0,
            },
        )
        .unwrap();
        assert_eq!(load(d.path()), None);
        std::fs::write(d.path().join(FILE), r#"{"width":99999,"height":800}"#).unwrap();
        assert_eq!(load(d.path()), None);
    }
}
