//! Agmen Tauri app. Wiring lands in Tasks 9–11.

pub mod app_state;
pub mod commands;
pub mod eventlog;
pub mod hooks_runtime;
pub mod lifecycle;
pub mod notify;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Agmen");
}
