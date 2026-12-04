//! System clipboard for terminal panes: OSC 52 copies (tmux selections,
//! apps that set the clipboard) and ⌘C/⌘V. Goes through the native
//! pasteboard from Rust; WKWebView's `navigator.clipboard` refuses writes
//! that do not come straight from a user gesture, which OSC 52 never does.

use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

/// Largest text a pane may put on the clipboard (bytes of UTF-8).
pub const MAX_CLIPBOARD_BYTES: usize = 1024 * 1024;

/// `Err` when `text` is over [`MAX_CLIPBOARD_BYTES`]; empty text is a no-op.
pub fn check_size(text: &str) -> Result<(), String> {
    if text.len() > MAX_CLIPBOARD_BYTES {
        return Err(format!(
            "clipboard text too large ({} bytes, max {MAX_CLIPBOARD_BYTES})",
            text.len()
        ));
    }
    Ok(())
}

#[tauri::command]
pub fn clipboard_write_text(app: AppHandle, text: String) -> Result<(), String> {
    check_size(&text)?;
    if text.is_empty() {
        return Ok(());
    }
    app.clipboard().write_text(text).map_err(|e| e.to_string())
}

/// Clipboard text for ⌘V; empty when the clipboard holds no text.
#[tauri::command]
pub fn clipboard_read_text(app: AppHandle) -> String {
    app.clipboard().read_text().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_cap_allows_up_to_one_megabyte() {
        assert!(check_size("").is_ok());
        assert!(check_size(&"a".repeat(MAX_CLIPBOARD_BYTES)).is_ok());
        assert!(check_size(&"a".repeat(MAX_CLIPBOARD_BYTES + 1)).is_err());
    }
}
