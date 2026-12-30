//! Tabs that wait for the plan's usage limit to lift.
//!
//! At the limit Claude Code holds the turn open until the reset (see
//! `launch::adapter_spec`). The adapter passes the refusal on, with its reset,
//! except for a session's first request: a turn that is silent with no tool
//! running, while the limit is known to be hit, is taken as waiting too.
//!
//! A `run_on` tab is signed in with another Mac's account: what it says of
//! limits stays with its connection, and this machine's say nothing of it.

use std::time::{Duration, Instant};

use hmux_core::usage::{Usage, UsageSource, UsageWindow};

use super::*;

/// Silence before a turn counts as waiting.
pub(super) const QUIET: Duration = Duration::from_secs(60);

/// What Claude last said about the plan's limit on one connection.
#[derive(Default)]
pub(super) struct PlanLimit {
    /// Its last request was refused, and the limit lifts then (Unix seconds).
    refused: Option<u64>,
    /// Its requests run on usage credits.
    on_credits: bool,
}

impl AcpRuntime {
    /// Learn from session update `u` whether the plan's limit stops this tab.
    /// Returns how much of this machine's plan is used, if `u` says.
    pub(super) fn note_plan_limit(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        u: &Value,
    ) -> Option<Usage> {
        use std::sync::atomic::Ordering::Relaxed;
        // A replay tells of the past.
        if tab.quiet {
            return None;
        }
        let conn = tab.conn.as_mut()?;
        let (plan, core) = (&mut conn.plan, &self.0.core);
        // None when the account is not this machine's.
        let shared = self.run_on(agent_id).is_none().then_some(core);
        match u["sessionUpdate"].as_str() {
            Some("usage_update") => {
                let info = u.pointer("/_meta/_claude~1rateLimit")?;
                plan.on_credits = info["isUsingOverage"] == true;
                plan.refused = info["resetsAt"]
                    .as_u64()
                    .filter(|_| info["status"] == "rejected" && !plan.on_credits);
                let core = shared?;
                core.credits_ms
                    .store(if plan.on_credits { now_ms() } else { 0 }, Relaxed);
                // A per-model limit leaves the other models running.
                let whole_plan = matches!(
                    info["rateLimitType"].as_str(),
                    Some("five_hour" | "seven_day")
                );
                match plan.refused {
                    Some(at) if whole_plan => core.refused_until.store(at, Relaxed),
                    Some(_) => {}
                    None => core.refused_until.store(0, Relaxed),
                }
                return plan_usage(&info["unifiedWindows"]);
            }
            // Claude answered.
            Some("agent_message_chunk" | "agent_thought_chunk" | "tool_call") => {
                plan.refused = None;
                if let Some(core) = shared.filter(|_| plan.on_credits) {
                    core.credits_ms.store(now_ms(), Relaxed);
                }
            }
            _ => {}
        }
        None
    }

    /// Note which tabs wait for the usage limit, and tell the UI on a change.
    /// A wait that began holds until the tab is heard from, its turn ends or the
    /// reset passes: the usage reading itself may grow too old meanwhile.
    pub(super) fn limit_poll(&self, quiet: Duration) {
        let now = now_ms();
        let limited = self.0.core.limited_until(now);
        let changed = {
            let tabs = self.tabs();
            let mut waits = lock(&self.0.core.limit_waits);
            let next: HashMap<String, u64> = tabs
                .iter()
                .filter(|(id, tab)| self.is_claude(id) && is_idle_mid_turn(tab))
                .filter_map(|(id, tab)| {
                    let refused = tab.conn.as_ref().and_then(|c| c.plan.refused);
                    if let Some(at) = refused.filter(|&at| at > now / 1000) {
                        return Some((id.clone(), at));
                    }
                    // Only this machine's limit can explain a silence.
                    if self.run_on(id).is_some()
                        || tab.heard.is_none_or(|at: Instant| at.elapsed() < quiet)
                    {
                        return None;
                    }
                    let began = waits.get(id).copied().filter(|&at| at > now / 1000);
                    Some((id.clone(), limited.or(began)?))
                })
                .collect();
            let changed = *waits != next;
            *waits = next;
            changed
        };
        if changed {
            self.0.sink.limit_waits_changed();
        }
    }
}

/// The plan's windows as Claude's reply names them.
fn plan_usage(windows: &Value) -> Option<Usage> {
    let window = |name: &str| {
        let w = &windows[name];
        // Shares come rounded: only a refusal means the window is full.
        let pct = match w["status"].as_str() {
            Some("rejected") => 100.0,
            _ => (w["utilization"].as_f64()? * 100.0)
                .round()
                .clamp(0.0, 99.0),
        };
        Some(UsageWindow {
            poll_only: false,
            pct,
            resets_at: w["resetsAt"].as_u64(),
        })
    };
    let (five_hour, seven_day) = (window("five_hour"), window("seven_day"));
    (five_hour.is_some() || seven_day.is_some()).then(|| Usage {
        five_hour,
        seven_day,
        observed_ms: now_ms(),
        source: UsageSource::ClaudeTab,
        no_session: false,
    })
}

/// Mid-turn, with no tool running.
fn is_idle_mid_turn(tab: &Tab) -> bool {
    tab.state() == AcpTabState::Running && !tab.quiet && !tab.conv.tool_running_from(tab.turn_from)
}
