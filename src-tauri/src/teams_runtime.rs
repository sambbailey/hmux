//! Agent teams at runtime: teammates are panes of a lead agent's tmux
//! session, discovered from Claude's team config and checked against tmux
//! (see `docs/agent-teams-spike.md`). Never persisted.

use hmux_core::status::Status;
use hmux_core::teams::Team;
use hmux_core::tmux::PaneInfo;
use serde::Serialize;

/// A teammate shown under its lead's tab. Runtime only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Teammate {
    /// tmux pane id (`%1`), unique on the server while the pane lives.
    pub pane_id: String,
    pub name: String,
    pub color: Option<String>,
    /// `Running` or `Idle`.
    pub status: Status,
    /// Finished its work (a Stop was seen) and not active since.
    pub done: bool,
}

/// The lead's teammates now: members of `team` whose pane is live in tmux.
/// `previous` carries `done` across ticks until the member is active again.
pub fn reconcile(team: Option<&Team>, live: &[PaneInfo], previous: &[Teammate]) -> Vec<Teammate> {
    let Some(team) = team else { return vec![] };
    team.members
        .iter()
        .filter(|m| live.iter().any(|p| p.id == m.pane_id && !p.dead))
        .map(|m| Teammate {
            pane_id: m.pane_id.clone(),
            name: m.name.clone(),
            color: m.color.clone(),
            status: if m.is_active { Status::Running } else { Status::Idle },
            done: !m.is_active && previous.iter().any(|p| p.pane_id == m.pane_id && p.done),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hmux_core::teams::Member;

    fn member(name: &str, pane: &str, active: bool) -> Member {
        Member {
            name: name.into(),
            color: Some("blue".into()),
            pane_id: pane.into(),
            is_active: active,
            agent_type: None,
            model: None,
        }
    }
    fn team(members: Vec<Member>) -> Team {
        Team { name: "t".into(), lead_session_id: "s".into(), members }
    }
    fn pane(id: &str, dead: bool) -> PaneInfo {
        PaneInfo { id: id.into(), dead, zoomed: false }
    }

    #[test]
    fn reconcile_requires_a_live_pane() {
        let t = team(vec![member("alpha", "%1", false), member("beta", "%2", false)]);
        let got = reconcile(Some(&t), &[pane("%0", false), pane("%1", false)], &[]);
        assert_eq!(got.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["alpha"]);
    }

    #[test]
    fn reconcile_maps_activity_to_status() {
        let t = team(vec![member("alpha", "%1", false), member("beta", "%2", true)]);
        let live = [pane("%1", false), pane("%2", false)];
        let got = reconcile(Some(&t), &live, &[]);
        assert_eq!(got[0].status, Status::Idle);
        assert_eq!(got[1].status, Status::Running);
        assert_eq!(got[1].color.as_deref(), Some("blue"));
        assert_eq!(got[1].pane_id, "%2");
    }

    #[test]
    fn reconcile_none_team_clears() {
        let prev = [Teammate { pane_id: "%1".into(), name: "a".into(), color: None, status: Status::Idle, done: false }];
        assert!(reconcile(None, &[pane("%1", false)], &prev).is_empty());
    }

    #[test]
    fn reconcile_dead_pane_dropped() {
        let t = team(vec![member("alpha", "%1", true)]);
        assert!(reconcile(Some(&t), &[pane("%1", true)], &[]).is_empty());
    }

    #[test]
    fn reconcile_keeps_done_until_the_member_is_active_again() {
        let t = team(vec![member("alpha", "%1", false)]);
        let live = [pane("%1", false)];
        let done = [Teammate { pane_id: "%1".into(), name: "alpha".into(), color: None, status: Status::Idle, done: true }];
        assert!(reconcile(Some(&t), &live, &done)[0].done);
        let t2 = team(vec![member("alpha", "%1", true)]);
        assert!(!reconcile(Some(&t2), &live, &done)[0].done);
    }
}
