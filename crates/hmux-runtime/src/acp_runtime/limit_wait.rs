//! Tabs that wait for the plan's usage limit to lift.
//!
//! At the limit Claude Code holds the turn open until the reset (see
//! `launch::adapter_spec`) and says nothing meanwhile. So a turn that is silent
//! with no tool running, while the limit is hit, is taken as waiting.

use std::time::{Duration, Instant};

use super::*;

/// Silence before a turn counts as waiting.
pub(super) const QUIET: Duration = Duration::from_secs(60);

impl AcpRuntime {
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
                .filter(|(id, tab)| self.is_claude(id) && is_silent(tab, quiet))
                .filter_map(|(id, _)| {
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

/// Mid-turn, with nothing running and nothing heard for `quiet`.
fn is_silent(tab: &Tab, quiet: Duration) -> bool {
    tab.state() == AcpTabState::Running
        && !tab.quiet
        && tab.heard.is_some_and(|at: Instant| at.elapsed() >= quiet)
        && !tab.conv.tool_running_from(tab.turn_from)
}
