//! When a Claude tab counts as Running although no prompt of hmux's is out:
//! its background commands are still going, or Claude Code started a turn by
//! itself because one ended. The tab gets one Finished, when all of it is over.
//!
//! A turn Claude starts itself is never answered like a prompt. It shows as
//! output while no prompt is out, and ends with a `usage_update` that names
//! what started it (`_claude/origin`). Known only for the adapter hmux ships.
//!
//! The adapter also compacts a tab left idle for long with a big context. That
//! is no turn: it has no end marker, and the tab stays at rest through it.

use std::time::{Duration, Instant};

use super::*;

/// How long after the last background command ended Claude gets to start the
/// turn that reads its result, before the tab counts as finished.
pub(super) const WAKE_GRACE: Duration = Duration::from_secs(10);
/// Output this soon after a stopped turn is that turn's, not a new one's.
const CANCEL_TAIL: Duration = Duration::from_secs(2);

/// See the module docs.
#[derive(Debug, Default)]
pub(super) struct After {
    /// Finished is held back until the background commands (and the turn that
    /// follows them) are over.
    waiting: bool,
    /// A turn Claude started itself is running.
    own_turn: bool,
    /// When a check first found no background command left.
    quiet_since: Option<Instant>,
    /// When the owner last stopped a turn.
    cancelled: Option<Instant>,
    /// The owner pressed Stop and no prompt has gone to the tab since.
    pub(super) stopped: bool,
}

impl After {
    /// Nothing of before is waited for. A Stop holds until the next prompt.
    pub(super) fn reset(&mut self) {
        *self = After {
            stopped: self.stopped,
            ..After::default()
        };
    }
}

impl After {
    pub(super) fn own_turn(&self) -> bool {
        self.own_turn
    }

    pub(super) fn waiting(&self) -> bool {
        self.waiting
    }

    /// Background commands of before are still to be waited for.
    pub(super) fn wait(&mut self) {
        self.waiting = true;
        self.quiet_since = None;
    }

    /// More is due although the last prompt was answered.
    pub(super) fn pending(&self) -> bool {
        self.waiting || self.own_turn
    }
}

/// The tab is live and none of hmux's prompts is out.
fn no_prompt_out(tab: &Tab) -> bool {
    !tab.quiet
        && !tab.reattaching
        && tab.conn.as_ref().is_some_and(|c| {
            !c.pending
                .values()
                .any(|k| matches!(k, Pending::Prompt | Pending::Queued(_) | Pending::Load))
        })
}

/// A compaction's own tool call, as the adapter reports it.
fn is_compaction(u: &Value) -> bool {
    u["sessionUpdate"] == "tool_call"
        && u.pointer("/_meta/claudeCode/toolName")
            .and_then(Value::as_str)
            == Some("compact")
}

/// The last thing Claude said, for the Finished alert.
pub(super) fn last_text(tab: &Tab) -> Option<String> {
    tab.conv
        .blocks_from(0)
        .iter()
        .rev()
        .find_map(|b| match &b.block {
            // hmux's own words, not Claude's.
            Block::Text { text } if text != titles::NO_CLEAR => Some(text.clone()),
            _ => None,
        })
}

impl AcpRuntime {
    /// How long ago this tab's agent last said something; None when it never has.
    pub fn silent_ms(&self, agent_id: &str) -> Option<u64> {
        let heard = self.tabs().get(agent_id)?.heard?;
        Some(heard.elapsed().as_millis() as u64)
    }

    /// The newest tool call or thinking in this tab, in a few words.
    pub fn last_action(&self, agent_id: &str) -> Option<String> {
        let tabs = self.tabs();
        let blocks = tabs.get(agent_id)?.conv.blocks_from(0);
        crate::heat::last_action_of(blocks.iter().map(|b| &b.block))
    }

    /// Whether the tab itself is working on a turn. Its status says Running for
    /// more: background commands, and subagents that work while it rests. Nor
    /// does a turn count that only waits for a subagent, which has its own tab.
    pub fn in_turn(&self, agent_id: &str) -> bool {
        let busy = self.tabs().get(agent_id).is_some_and(|t| match t.state() {
            AcpTabState::Starting | AcpTabState::Running => true,
            AcpTabState::Ready => t.after.own_turn,
            _ => false,
        });
        busy && !self.waits_for_subagent(agent_id)
    }

    /// Claude has finished its turn and the tab only counts as Running for its
    /// background commands: nothing more is due from it.
    pub fn only_waits_for_bg(&self, agent_id: &str) -> bool {
        self.tabs().get(agent_id).is_some_and(|t| {
            t.after.waiting
                && !t.after.own_turn
                && t.state() == AcpTabState::Ready
                && no_prompt_out(t)
        })
    }

    /// A prompt's turn ended: true when its Finished waits for background commands.
    pub(super) fn wait_for_bg(&self, agent_id: &str, tab: &mut Tab) -> bool {
        if tab.parent.is_some() || tab.bg.running() == 0 {
            return false;
        }
        tab.after.waiting = true;
        tab.after.quiet_since = None;
        self.set_status(agent_id, Status::Running, "background command", true);
        true
    }

    /// The owner stopped the turn. One Claude started itself ends here: nothing answers it.
    /// Whether the tab's turn was stopped and no prompt has gone out since.
    pub(super) fn stopped(&self, agent_id: &str) -> bool {
        self.tabs().get(agent_id).is_some_and(|t| t.after.stopped)
    }

    pub(super) fn own_turn_cancelled(&self, agent_id: &str, tab: &mut Tab) {
        tab.after.cancelled = Some(Instant::now());
        tab.after.stopped = true;
        // Nor is what an earlier restart cut off to be told any more.
        self.forget_lost(agent_id);
        if tab.after.own_turn && no_prompt_out(tab) {
            self.own_turn_over(agent_id, tab);
        } else {
            self.end_if_nothing_out(agent_id, tab);
        }
    }

    /// The last card of a tab is settled. With no prompt out and no turn of Claude's
    /// own (a request can come late, after Stop), nothing else would ever end Running.
    pub(super) fn end_if_nothing_out(&self, agent_id: &str, tab: &mut Tab) {
        // A card can also come while the session is still starting; that sets Ready itself.
        let starting = |c: &Conn| {
            c.pending.values().any(|k| {
                matches!(
                    k,
                    Pending::Initialize
                        | Pending::Authenticate
                        | Pending::New
                        | Pending::ApplyConfig
                )
            })
        };
        if tab.state() == AcpTabState::Running
            && !tab.after.own_turn
            && no_prompt_out(tab)
            && !tab.conn.as_ref().is_some_and(starting)
        {
            self.own_turn_over(agent_id, tab);
        }
    }

    /// Look at a live `session/update` for the start or the end of a turn Claude started itself.
    pub(super) fn note_own_turn(&self, agent_id: &str, tab: &mut Tab, u: &Value) {
        if tab.parent.is_some() || !no_prompt_out(tab) || !self.is_claude(agent_id) {
            return;
        }
        match u["sessionUpdate"].as_str() {
            Some("usage_update") if tab.after.own_turn => {
                if u.pointer("/_meta/_claude~1origin").is_some() {
                    self.own_turn_over(agent_id, tab);
                }
            }
            Some("agent_message_chunk" | "agent_thought_chunk" | "tool_call")
                if !tab.after.own_turn
                    && tab.state() == AcpTabState::Ready
                    && !is_compaction(u) =>
            {
                if tab
                    .after
                    .cancelled
                    .is_some_and(|t| t.elapsed() < CANCEL_TAIL)
                {
                    return;
                }
                tab.after.own_turn = true;
                tab.after.quiet_since = None;
                self.set_status(agent_id, Status::Running, "own turn", true);
            }
            _ => {}
        }
    }

    fn own_turn_over(&self, agent_id: &str, tab: &mut Tab) {
        tab.after.own_turn = false;
        if tab.state() == AcpTabState::Running {
            // An answered card left it Running, and no prompt's answer will end that.
            self.set_state(agent_id, tab, AcpTabState::Ready);
            let hold = std::mem::take(&mut tab.hold_queue);
            if !hold && self.send_next(agent_id, tab) {
                return;
            }
        }
        if !self.wait_for_bg(agent_id, tab) {
            self.finished(agent_id, tab);
        }
    }

    /// Nothing is left to wait for: the one Finished.
    fn finished(&self, agent_id: &str, tab: &mut Tab) {
        // The board hears of this end too: the one it heard of (a turn that left
        // a command running) was dropped, and a turn of Claude's own has no other.
        let tell_board = tab.parent.is_none() && !tab.owner_stopped && !tab.after.stopped;
        tab.after.reset();
        let last_message = last_text(tab);
        let turn_over = |rt: &Self| {
            if tell_board {
                rt.effect(Effect::Ticket(TicketNote::TurnEnded {
                    agent_id: agent_id.to_string(),
                    cancelled: false,
                }));
            }
        };
        if self.defer_stop(agent_id, last_message.clone()) {
            self.reeval_roll(agent_id);
            turn_over(self);
            return;
        }
        if !tab.owner_stopped && self.wake_owed(agent_id) {
            self.set_status(agent_id, Status::Idle, "turn done, wake owed", false);
            return;
        }
        self.hook(agent_id, HookEvent::Stopped { last_message });
        turn_over(self);
    }

    /// After a check of the background commands: a tab at rest with one going is
    /// Running (also after hmux restarted); one whose last ended is finished,
    /// unless Claude starts a turn within [`WAKE_GRACE`].
    pub(super) fn settle_after_bg(&self, grace: Duration) {
        let mut tabs = self.tabs();
        for (agent_id, tab) in tabs.iter_mut() {
            if tab.state() != AcpTabState::Ready || !no_prompt_out(tab) || tab.after.own_turn {
                continue;
            }
            if tab.bg.running() > 0 {
                tab.after.quiet_since = None;
                if !tab.after.waiting {
                    self.wait_for_bg(agent_id, tab);
                }
            } else if tab.after.waiting {
                let since = *tab.after.quiet_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= grace {
                    self.finished(agent_id, tab);
                }
            }
        }
    }
}
