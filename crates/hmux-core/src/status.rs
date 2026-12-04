//! Agent status and the hook-driven state machine. `Status` is shared with
//! the store (Task 4); behaviour is implemented in Task 6.

use serde::{Deserialize, Serialize};

use crate::hook_event::{HookEvent, NotificationKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Idle,
    Running,
    NeedsYou,
    Done,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Alert {
    NeedsYou { reason: String },
    Done { summary: Option<String> },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewCtx {
    pub pane_focused: bool,
    pub app_active: bool,
}

pub fn transition(current: Status, ev: &HookEvent, view: ViewCtx) -> (Status, Option<Alert>) {
    let needs = |reason: String| (Status::NeedsYou, Some(Alert::NeedsYou { reason }));
    let (new, alert) = match ev {
        HookEvent::SessionStart { .. } => (Status::Idle, None),
        HookEvent::PromptSubmitted | HookEvent::TaskNotification | HookEvent::ToolFinished => {
            (Status::Running, None)
        }
        HookEvent::ToolStarting { tool_name } if tool_name == "AskUserQuestion" => {
            needs("Has a question for you".to_string())
        }
        HookEvent::ToolStarting { .. } => (Status::Running, None),
        HookEvent::PermissionRequested { tool_name } => {
            needs(format!("Needs permission: {tool_name}"))
        }
        HookEvent::Notification { kind, .. } => match kind {
            NotificationKind::PermissionPrompt => needs("Needs permission".to_string()),
            NotificationKind::NeedsInput => needs("Waiting for your input".to_string()),
            // Claude Code fires no Stop hook when the user interrupts a turn
            // (Esc), so Running would tick forever. It does fire idle_prompt
            // once it has sat at an empty prompt, so that ends the turn
            // quietly (no alert: the user caused it).
            NotificationKind::IdlePrompt if current == Status::Running => (Status::Idle, None),
            NotificationKind::IdlePrompt | NotificationKind::Other(_) => (current, None),
        },
        HookEvent::Stopped { last_message } => {
            if view.pane_focused && view.app_active {
                (Status::Idle, None)
            } else {
                (
                    Status::Done,
                    Some(Alert::Done {
                        summary: last_message.as_deref().and_then(summarize),
                    }),
                )
            }
        }
        // Claude Code ends a session on /clear, /resume, logout and exit;
        // the pane (and often Claude) lives on. Stopped comes only from the
        // tmux session going away or the user's Stop.
        HookEvent::SessionEnded { .. } => (Status::Idle, None),
        // A subagent starting or stopping says nothing about the lead.
        HookEvent::SubagentStarted | HookEvent::SubagentStopped { .. } => (current, None),
    };
    if new == current {
        (new, None)
    } else {
        (new, alert)
    }
}

/// First non-empty line, truncated to 120 chars (including the ellipsis).
fn summarize(m: &str) -> Option<String> {
    let line = m.lines().map(str::trim).find(|l| !l.is_empty())?;
    if line.chars().count() > 120 {
        let mut t: String = line.chars().take(119).collect();
        t.push('\u{2026}');
        Some(t)
    } else {
        Some(line.to_string())
    }
}

/// How an alert reaches the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertSurface {
    /// macOS notification banner (hmux is not the active app).
    Banner,
    /// In-app toast (hmux is active but the agent's pane is not focused).
    Toast,
    /// The user is already looking at the agent.
    None,
}

/// App inactive -> `Banner`; active but pane unfocused -> `Toast`; else `None`.
pub fn alert_surface(view: ViewCtx) -> AlertSurface {
    match (view.pane_focused, view.app_active) {
        (_, false) => AlertSurface::Banner,
        (false, true) => AlertSurface::Toast,
        (true, true) => AlertSurface::None,
    }
}

/// `Done -> Idle`, else unchanged.
pub fn on_viewed(current: Status) -> Status {
    if current == Status::Done {
        Status::Idle
    } else {
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subagent_start_and_stop_leave_the_leads_status_alone() {
        for cur in [
            Status::Idle,
            Status::Running,
            Status::NeedsYou,
            Status::Done,
        ] {
            for ev in [
                HookEvent::SubagentStarted,
                HookEvent::SubagentStopped {
                    last_message: None,
                    transcript_path: None,
                },
            ] {
                assert_eq!(transition(cur, &ev, ViewCtx::default()), (cur, None));
            }
        }
    }

    const AWAY: ViewCtx = ViewCtx {
        pane_focused: false,
        app_active: false,
    };
    const HERE: ViewCtx = ViewCtx {
        pane_focused: true,
        app_active: true,
    };

    fn t(cur: Status, ev: HookEvent) -> (Status, Option<Alert>) {
        transition(cur, &ev, AWAY)
    }
    fn needs(r: &str) -> Option<Alert> {
        Some(Alert::NeedsYou { reason: r.into() })
    }
    fn notif(kind: NotificationKind) -> HookEvent {
        HookEvent::Notification {
            kind,
            message: String::new(),
        }
    }

    #[test]
    fn session_start_idle() {
        assert_eq!(
            t(
                Status::Stopped,
                HookEvent::SessionStart {
                    claude_session_id: "s".into()
                }
            ),
            (Status::Idle, None)
        );
    }
    #[test]
    fn prompt_and_tool_finished_running() {
        assert_eq!(
            t(Status::Idle, HookEvent::PromptSubmitted),
            (Status::Running, None)
        );
        assert_eq!(
            t(Status::NeedsYou, HookEvent::ToolFinished),
            (Status::Running, None)
        );
    }
    #[test]
    fn ask_user_question_needs_you() {
        assert_eq!(
            t(
                Status::Running,
                HookEvent::ToolStarting {
                    tool_name: "AskUserQuestion".into()
                }
            ),
            (Status::NeedsYou, needs("Has a question for you"))
        );
    }
    #[test]
    fn other_tool_running() {
        assert_eq!(
            t(
                Status::Idle,
                HookEvent::ToolStarting {
                    tool_name: "Bash".into()
                }
            ),
            (Status::Running, None)
        );
    }
    #[test]
    fn permission_requested() {
        assert_eq!(
            t(
                Status::Running,
                HookEvent::PermissionRequested {
                    tool_name: "Bash".into()
                }
            ),
            (Status::NeedsYou, needs("Needs permission: Bash"))
        );
    }
    #[test]
    fn notification_permission_prompt() {
        assert_eq!(
            t(Status::Running, notif(NotificationKind::PermissionPrompt)),
            (Status::NeedsYou, needs("Needs permission"))
        );
    }
    #[test]
    fn notification_needs_input() {
        assert_eq!(
            t(Status::Running, notif(NotificationKind::NeedsInput)),
            (Status::NeedsYou, needs("Waiting for your input"))
        );
    }
    #[test]
    fn notification_idle_and_other_unchanged() {
        assert_eq!(
            t(Status::Idle, notif(NotificationKind::Other("x".into()))),
            (Status::Idle, None)
        );
    }
    #[test]
    fn idle_prompt_ends_a_running_turn_after_an_interrupt() {
        assert_eq!(
            t(Status::Running, notif(NotificationKind::IdlePrompt)),
            (Status::Idle, None)
        );
    }
    #[test]
    fn stopped_focused_goes_idle() {
        let ev = HookEvent::Stopped {
            last_message: Some("hi".into()),
        };
        assert_eq!(transition(Status::Running, &ev, HERE), (Status::Idle, None));
    }
    #[test]
    fn stopped_otherwise_done_with_summary() {
        let ev = HookEvent::Stopped {
            last_message: Some("\n  \nAll done\nmore".into()),
        };
        assert_eq!(
            transition(Status::Running, &ev, AWAY),
            (
                Status::Done,
                Some(Alert::Done {
                    summary: Some("All done".into())
                })
            )
        );
        let half = ViewCtx {
            pane_focused: true,
            app_active: false,
        };
        assert_eq!(transition(Status::Running, &ev, half).0, Status::Done);
        let none = HookEvent::Stopped { last_message: None };
        assert_eq!(
            transition(Status::Running, &none, AWAY),
            (Status::Done, Some(Alert::Done { summary: None }))
        );
    }
    #[test]
    fn session_ended_idle_never_stopped() {
        // /clear, /resume, logout end a Claude session while its pane lives
        // on; only the tmux session going away means Stopped.
        for reason in ["clear", "logout", "prompt_input_exit", "other"] {
            let ev = HookEvent::SessionEnded {
                reason: reason.into(),
            };
            assert_eq!(t(Status::Running, ev.clone()), (Status::Idle, None));
            assert_eq!(transition(Status::Done, &ev, HERE), (Status::Idle, None));
        }
    }
    #[test]
    fn no_repeat_alert_when_already_needs_you() {
        assert_eq!(
            t(Status::NeedsYou, notif(NotificationKind::PermissionPrompt)),
            (Status::NeedsYou, None)
        );
    }
    #[test]
    fn idle_prompt_after_done_ignored() {
        assert_eq!(
            t(Status::Done, notif(NotificationKind::IdlePrompt)),
            (Status::Done, None)
        );
    }
    #[test]
    fn summary_truncates_120() {
        let ev = HookEvent::Stopped {
            last_message: Some("a".repeat(300)),
        };
        match transition(Status::Running, &ev, AWAY).1 {
            Some(Alert::Done { summary: Some(s) }) => {
                assert_eq!(s.chars().count(), 120);
                assert!(s.ends_with('\u{2026}'));
            }
            other => panic!("{other:?}"),
        }
    }
    #[test]
    fn alert_surface_toast_only_when_active_and_not_focused() {
        for (f, a, want) in [
            (true, true, AlertSurface::None),
            (true, false, AlertSurface::Banner),
            (false, true, AlertSurface::Toast),
            (false, false, AlertSurface::Banner),
        ] {
            assert_eq!(
                alert_surface(ViewCtx {
                    pane_focused: f,
                    app_active: a
                }),
                want
            );
        }
    }
    #[test]
    fn on_viewed_done_to_idle() {
        assert_eq!(on_viewed(Status::Done), Status::Idle);
        assert_eq!(on_viewed(Status::NeedsYou), Status::NeedsYou);
    }
}
