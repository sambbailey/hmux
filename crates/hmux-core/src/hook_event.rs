//! Claude Code hook protocol. Parsing implemented in Task 5.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    PermissionPrompt,
    IdlePrompt,
    /// `elicitation_dialog | elicitation_url_dialog | agent_needs_input`
    NeedsInput,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HookEvent {
    SessionStart {
        claude_session_id: String,
    },
    PromptSubmitted,
    ToolStarting {
        tool_name: String,
    },
    ToolFinished,
    PermissionRequested {
        tool_name: String,
    },
    Notification {
        kind: NotificationKind,
        message: String,
    },
    Stopped {
        last_message: Option<String>,
    },
    SessionEnded {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookMessage {
    pub agent_id: String,
    pub event: HookEvent,
    pub ts_ms: u64,
    /// The tmux pane (`$TMUX_PANE`, e.g. `%0`) the hook ran in. Agent-team
    /// teammates run in their own panes of the lead's session and inherit the
    /// lead's `HMUX_AGENT_ID`, so the pane is what tells them apart. Absent
    /// from older hook binaries and spool files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
}

impl HookEvent {
    /// True for events that need the user's attention (relaunch the app).
    pub fn is_attention(&self) -> bool {
        match self {
            HookEvent::PermissionRequested { .. } | HookEvent::Stopped { .. } => true,
            HookEvent::ToolStarting { tool_name } => tool_name == "AskUserQuestion",
            HookEvent::Notification { kind, .. } => {
                matches!(
                    kind,
                    NotificationKind::PermissionPrompt | NotificationKind::NeedsInput
                )
            }
            _ => false,
        }
    }
}

impl NotificationKind {
    /// Map Claude Code's `notification_type` string to a kind.
    pub fn from_type(t: &str) -> NotificationKind {
        match t {
            "permission_prompt" => NotificationKind::PermissionPrompt,
            "idle_prompt" => NotificationKind::IdlePrompt,
            "elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input" => {
                NotificationKind::NeedsInput
            }
            other => NotificationKind::Other(other.to_string()),
        }
    }
}

/// String field or `""` if missing / not a string.
fn str_field(payload: &serde_json::Value, key: &str) -> String {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

/// Map a Claude Code hook name + JSON payload to an event. Unknown → `None`.
/// Missing or mistyped fields fall back to defaults; never panics.
pub fn parse_hook(event_name: &str, payload: &serde_json::Value) -> Option<HookEvent> {
    let ev = match event_name {
        "SessionStart" => HookEvent::SessionStart {
            claude_session_id: str_field(payload, "session_id"),
        },
        "UserPromptSubmit" => HookEvent::PromptSubmitted,
        "PreToolUse" => HookEvent::ToolStarting {
            tool_name: str_field(payload, "tool_name"),
        },
        "PostToolUse" => HookEvent::ToolFinished,
        "PermissionRequest" => HookEvent::PermissionRequested {
            tool_name: str_field(payload, "tool_name"),
        },
        "Notification" => HookEvent::Notification {
            kind: NotificationKind::from_type(&str_field(payload, "notification_type")),
            message: str_field(payload, "message"),
        },
        "Stop" => HookEvent::Stopped {
            last_message: payload
                .get("last_assistant_message")
                .and_then(|v| v.as_str())
                .map(str::to_string),
        },
        "SessionEnd" => HookEvent::SessionEnded {
            reason: str_field(payload, "reason"),
        },
        _ => return None,
    };
    Some(ev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_session_start() {
        assert_eq!(
            parse_hook("SessionStart", &json!({"session_id": "s-1"})),
            Some(HookEvent::SessionStart {
                claude_session_id: "s-1".into()
            })
        );
    }

    #[test]
    fn parse_permission_request() {
        assert_eq!(
            parse_hook("PermissionRequest", &json!({"tool_name": "Bash"})),
            Some(HookEvent::PermissionRequested {
                tool_name: "Bash".into()
            })
        );
    }

    #[test]
    fn parse_notification_kinds() {
        let cases = [
            ("permission_prompt", NotificationKind::PermissionPrompt),
            ("idle_prompt", NotificationKind::IdlePrompt),
            ("elicitation_dialog", NotificationKind::NeedsInput),
            ("elicitation_url_dialog", NotificationKind::NeedsInput),
            ("agent_needs_input", NotificationKind::NeedsInput),
            (
                "auth_success",
                NotificationKind::Other("auth_success".into()),
            ),
        ];
        for (t, kind) in cases {
            assert_eq!(
                parse_hook(
                    "Notification",
                    &json!({"notification_type": t, "message": "m"})
                ),
                Some(HookEvent::Notification {
                    kind,
                    message: "m".into()
                }),
                "notification_type {t}"
            );
        }
    }

    #[test]
    fn parse_stop_last_message() {
        assert_eq!(
            parse_hook("Stop", &json!({"last_assistant_message": "All done"})),
            Some(HookEvent::Stopped {
                last_message: Some("All done".into())
            })
        );
        assert_eq!(
            parse_hook("Stop", &json!({})),
            Some(HookEvent::Stopped { last_message: None })
        );
    }

    #[test]
    fn parse_other_events() {
        assert_eq!(
            parse_hook("UserPromptSubmit", &json!({"prompt": "hi"})),
            Some(HookEvent::PromptSubmitted)
        );
        assert_eq!(
            parse_hook("PreToolUse", &json!({"tool_name": "Read"})),
            Some(HookEvent::ToolStarting {
                tool_name: "Read".into()
            })
        );
        assert_eq!(
            parse_hook("PostToolUse", &json!({})),
            Some(HookEvent::ToolFinished)
        );
        assert_eq!(
            parse_hook("SessionEnd", &json!({"reason": "logout"})),
            Some(HookEvent::SessionEnded {
                reason: "logout".into()
            })
        );
    }

    #[test]
    fn parse_unknown_is_none() {
        assert_eq!(parse_hook("SubagentStop", &json!({})), None);
        assert_eq!(parse_hook("", &json!({})), None);
    }

    #[test]
    fn parse_missing_fields_no_panic() {
        for name in [
            "SessionStart",
            "UserPromptSubmit",
            "PreToolUse",
            "PostToolUse",
            "PermissionRequest",
            "Notification",
            "Stop",
            "SessionEnd",
        ] {
            assert!(parse_hook(name, &json!({})).is_some(), "{name}");
            assert!(parse_hook(name, &json!(null)).is_some(), "{name} null");
            assert!(
                parse_hook(
                    name,
                    &json!({"tool_name": 5, "session_id": [], "reason": {}})
                )
                .is_some(),
                "{name} wrong types"
            );
        }
        assert_eq!(
            parse_hook("Notification", &json!({})),
            Some(HookEvent::Notification {
                kind: NotificationKind::Other(String::new()),
                message: String::new()
            })
        );
        assert_eq!(
            parse_hook("SessionStart", &json!({})),
            Some(HookEvent::SessionStart {
                claude_session_id: String::new()
            })
        );
    }

    #[test]
    fn is_attention_table() {
        let s = |x: &str| x.to_string();
        let yes = [
            HookEvent::PermissionRequested {
                tool_name: s("Bash"),
            },
            HookEvent::Stopped { last_message: None },
            HookEvent::ToolStarting {
                tool_name: s("AskUserQuestion"),
            },
            HookEvent::Notification {
                kind: NotificationKind::PermissionPrompt,
                message: s(""),
            },
            HookEvent::Notification {
                kind: NotificationKind::NeedsInput,
                message: s(""),
            },
        ];
        let no = [
            HookEvent::SessionStart {
                claude_session_id: s("x"),
            },
            HookEvent::PromptSubmitted,
            HookEvent::ToolStarting {
                tool_name: s("Bash"),
            },
            HookEvent::ToolFinished,
            HookEvent::Notification {
                kind: NotificationKind::IdlePrompt,
                message: s(""),
            },
            HookEvent::Notification {
                kind: NotificationKind::Other(s("auth_success")),
                message: s(""),
            },
            HookEvent::SessionEnded { reason: s("") },
        ];
        for e in yes {
            assert!(e.is_attention(), "{e:?}");
        }
        for e in no {
            assert!(!e.is_attention(), "{e:?}");
        }
    }

    #[test]
    fn hook_message_json_roundtrip() {
        let m = HookMessage {
            agent_id: "a000001".into(),
            event: HookEvent::Notification {
                kind: NotificationKind::Other("x".into()),
                message: "m".into(),
            },
            ts_ms: 42,
            pane: Some("%3".into()),
        };
        let s = serde_json::to_string(&m).unwrap();
        assert!(s.contains("\"type\":\"notification\""), "{s}");
        assert_eq!(serde_json::from_str::<HookMessage>(&s).unwrap(), m);
    }

    #[test]
    fn hook_message_without_pane_still_parses_and_omits_it() {
        // Spool files and older hook binaries have no `pane`.
        let old = r#"{"agent_id":"a1","event":{"type":"prompt_submitted"},"ts_ms":7}"#;
        let m = serde_json::from_str::<HookMessage>(old).unwrap();
        assert_eq!(m.pane, None);
        assert!(!serde_json::to_string(&m).unwrap().contains("pane"));
    }
}
