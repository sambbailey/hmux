//! Push-to-talk dictation: a speech engine behind a trait, four commands and
//! the `voice:event` event. Runs in the desktop app only (the mic is here).

pub mod protocol;
pub mod sidecar;

use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

pub use protocol::VoiceEvent;

/// Where an engine sends its events.
pub type Sink = Box<dyn Fn(VoiceEvent) + Send + Sync>;

/// A speech-to-text engine. One session at a time; `start` while a session
/// is live is the engine's to refuse.
pub trait VoiceEngine: Send {
    fn start(&mut self, lang: &str, sink: Sink) -> Result<(), String>;
    fn stop(&mut self) -> Result<(), String>;
    fn cancel(&mut self) -> Result<(), String>;
}

/// This platform's engine, or `None` where dictation is unsupported.
fn make_engine() -> Option<Box<dyn VoiceEngine>> {
    #[cfg(target_os = "macos")]
    if let Some(p) = sidecar::sidecar_path() {
        return Some(Box::new(sidecar::SidecarEngine::new(p)));
    }
    None
}

/// The app's engine (managed Tauri state).
pub struct VoiceState(Mutex<Option<Box<dyn VoiceEngine>>>);

impl VoiceState {
    pub fn new() -> Self {
        Self::with_engine(make_engine())
    }

    pub fn with_engine(engine: Option<Box<dyn VoiceEngine>>) -> Self {
        Self(Mutex::new(engine))
    }

    pub fn supported(&self) -> bool {
        self.0.lock().unwrap().is_some()
    }

    pub fn start(&self, lang: &str, sink: Sink) -> Result<(), String> {
        self.with(|e| e.start(lang, sink))
    }

    pub fn stop(&self) -> Result<(), String> {
        self.with(|e| e.stop())
    }

    pub fn cancel(&self) -> Result<(), String> {
        self.with(|e| e.cancel())
    }

    fn with<T>(
        &self,
        f: impl FnOnce(&mut dyn VoiceEngine) -> Result<T, String>,
    ) -> Result<T, String> {
        match self.0.lock().unwrap().as_mut() {
            Some(e) => f(e.as_mut()),
            None => Err("unsupported".to_string()),
        }
    }
}

impl Default for VoiceState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Serialize)]
pub struct VoiceStatus {
    pub supported: bool,
}

#[tauri::command]
pub fn voice_status(state: State<'_, VoiceState>) -> VoiceStatus {
    VoiceStatus {
        supported: state.supported(),
    }
}

#[tauri::command]
pub fn voice_start(
    app: AppHandle,
    state: State<'_, VoiceState>,
    lang: Option<String>,
) -> Result<(), String> {
    let lang = lang
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "en-US".to_string());
    state.start(
        &lang,
        Box::new(move |ev| {
            let _ = app.emit("voice:event", ev);
        }),
    )
}

#[tauri::command]
pub fn voice_stop(state: State<'_, VoiceState>) -> Result<(), String> {
    state.stop()
}

#[tauri::command]
pub fn voice_cancel(state: State<'_, VoiceState>) -> Result<(), String> {
    state.cancel()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_without_engine_errors_unsupported() {
        let s = VoiceState::with_engine(None);
        assert_eq!(
            s.start("en-US", Box::new(|_| {})),
            Err("unsupported".to_string())
        );
    }
}
