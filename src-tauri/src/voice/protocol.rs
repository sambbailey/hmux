//! The JSONL protocol spoken with the `hmux-voice` sidecar.
//!
//! Out (sidecar -> app), one JSON object per line:
//! `{"t":"text","settled":"…","volatile":"…"}` (the whole session so far),
//! `{"t":"level","rms":0.0-1.0}`, `{"t":"error","code":"…","msg":"…"}`,
//! `{"t":"ended"}`. In: `{"cmd":"start","lang":"…"}`, `stop`, `cancel`.

use serde::{Deserialize, Serialize};

/// One message from the engine; also the `voice:event` payload sent to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum VoiceEvent {
    Text { settled: String, volatile: String },
    Level { rms: f32 },
    Error { code: String, msg: String },
    Ended,
}

/// One command to the engine.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "cmd", rename_all = "lowercase")]
pub enum VoiceCmd {
    Start { lang: String },
    Stop,
    Cancel,
}

/// Parses one stdout line; `None` for blank lines and anything unknown.
pub fn parse_line(line: &str) -> Option<VoiceEvent> {
    serde_json::from_str(line.trim()).ok()
}

/// One stdin line for `cmd`, newline included.
pub fn command_line(cmd: &VoiceCmd) -> String {
    let mut s = serde_json::to_string(cmd).expect("VoiceCmd serialises");
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_text() {
        assert_eq!(
            parse_line(r#"{"t":"text","settled":"a b","volatile":"c"}"#),
            Some(VoiceEvent::Text {
                settled: "a b".into(),
                volatile: "c".into()
            })
        );
    }

    #[test]
    fn parse_level_error_ended() {
        assert_eq!(
            parse_line(r#"{"t":"level","rms":0.5}"#),
            Some(VoiceEvent::Level { rms: 0.5 })
        );
        assert_eq!(
            parse_line(r#"{"t":"error","code":"denied","msg":"no"}"#),
            Some(VoiceEvent::Error {
                code: "denied".into(),
                msg: "no".into()
            })
        );
        assert_eq!(parse_line(r#"{"t":"ended"}"#), Some(VoiceEvent::Ended));
    }

    #[test]
    fn parse_garbage_is_none() {
        assert_eq!(parse_line(""), None);
        assert_eq!(parse_line("nope"), None);
        assert_eq!(parse_line(r#"{"t":"zzz"}"#), None);
    }

    #[test]
    fn command_lines() {
        assert_eq!(
            command_line(&VoiceCmd::Start {
                lang: "en-US".into()
            }),
            "{\"cmd\":\"start\",\"lang\":\"en-US\"}\n"
        );
        assert_eq!(command_line(&VoiceCmd::Stop), "{\"cmd\":\"stop\"}\n");
        assert_eq!(command_line(&VoiceCmd::Cancel), "{\"cmd\":\"cancel\"}\n");
    }
}
