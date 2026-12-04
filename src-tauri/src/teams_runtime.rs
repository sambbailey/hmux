//! Agent teams at runtime: teammates are panes of a lead agent's tmux
//! session, discovered from Claude's team config and checked against tmux
//! (see `docs/agent-teams-spike.md`). Never persisted.

use std::path::Path;
use std::time::Duration;

use hmux_core::ids::AgentId;
use hmux_core::status::Status;
use hmux_core::store::AgentKind;
use hmux_core::teams::{find_team, find_team_by_pid, Team};
use hmux_core::tmux::PaneInfo;
use serde::Serialize;
use tauri::{AppHandle, Manager};

use crate::app_state::{lock, AppState, CoreState};
use crate::eventlog;
use crate::hooks_runtime::{AppSink, EventSink};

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
    /// The team config's `isActive` as last seen (not sent to the UI); a
    /// `done` mark is cleared only when this flips inactive → active.
    #[serde(skip)]
    pub active: bool,
}

/// Whether any of this lead's teammates is actively working (idle or done
/// teammates are waiting, not working).
pub fn has_running(core: &CoreState, agent_id: &str) -> bool {
    lock(&core.teammates)
        .get(agent_id)
        .is_some_and(|l| l.iter().any(|t| t.status == Status::Running && !t.done))
}

/// The lead's teammates now: members of `team` whose pane is live in tmux.
/// `previous` carries `done` across ticks until the member is active again.
pub fn reconcile(team: Option<&Team>, live: &[PaneInfo], previous: &[Teammate]) -> Vec<Teammate> {
    let Some(team) = team else { return vec![] };
    team.members
        .iter()
        .filter(|m| live.iter().any(|p| p.id == m.pane_id && !p.dead))
        .map(|m| {
            let prev = previous.iter().find(|p| p.pane_id == m.pane_id);
            let flipped_active = m.is_active && !prev.is_some_and(|p| p.active);
            let done = prev.is_some_and(|p| p.done) && !flipped_active;
            Teammate {
                pane_id: m.pane_id.clone(),
                name: m.name.clone(),
                color: m.color.clone(),
                status: if m.is_active && !done {
                    Status::Running
                } else {
                    Status::Idle
                },
                done,
                active: m.is_active,
            }
        })
        .collect()
}

/// Which pane to show: a known teammate or, for `None`, the lead. Always
/// zoomed, so the terminal view shows one pane at a time (the teammates are
/// separate tabs, not splits). Returns `(pane id, zoom)`.
pub fn resolve_focus(
    known: &[Teammate],
    lead_pane: Option<&str>,
    requested: Option<&str>,
) -> Result<(String, bool), String> {
    match requested {
        Some(p) if known.iter().any(|t| t.pane_id == p) => Ok((p.to_string(), true)),
        Some(p) => Err(format!("{p} is not a teammate of this agent")),
        None => lead_pane
            .map(|l| (l.to_string(), true))
            .ok_or_else(|| "the lead's pane is unknown".to_string()),
    }
}

/// One poll: for every running Claude agent with a known session id, find
/// its team, check the panes in tmux and publish changes. With the setting
/// off everything is cleared (once).
pub fn tick(
    core: &CoreState,
    teams_dir: &Path,
    list_panes: &dyn Fn(&str) -> Vec<PaneInfo>,
    sink: &mut impl EventSink,
) {
    let enabled = lock(&core.settings).agent_teams;
    // (agent id, tmux session, claude session id, lead pane). An agent without
    // a known lead pane (made before it was recorded) has no way back to the
    // lead, so it gets no teammate tabs.
    let candidates: Vec<(String, String, Option<String>, String)> = if enabled {
        lock(&core.store)
            .workspaces
            .iter()
            .flat_map(|w| w.agents.iter())
            .filter(|a| {
                (a.kind == AgentKind::Claude || a.claude_active) && a.status != Status::Stopped
            })
            .filter_map(|a| {
                Some((
                    a.id.0.clone(),
                    a.session.clone(),
                    a.claude_session_id.clone(),
                    a.lead_pane.clone()?,
                ))
            })
            .collect()
    } else {
        vec![]
    };
    // File and tmux reads happen before the teammates lock is taken. A team is
    // found by the stored session id, else by the lead pane's process id (the
    // stored id can be stale); a team found the second way repairs the id.
    let mut observed: Vec<(String, Option<Team>, Vec<PaneInfo>)> = Vec::new();
    let mut heals: Vec<(String, String)> = Vec::new();
    for (id, session, sid, lead_pane) in &candidates {
        let live = list_panes(session);
        let team = sid
            .as_deref()
            .and_then(|s| find_team(teams_dir, s))
            .or_else(|| {
                let pid = live.iter().find(|p| &p.id == lead_pane)?.pid;
                find_team_by_pid(teams_dir, pid)
            });
        if let Some(t) = &team {
            if sid.as_deref() != Some(t.lead_session_id.as_str()) {
                heals.push((id.clone(), t.lead_session_id.clone()));
            }
        }
        observed.push((id.clone(), team, live));
    }
    if !heals.is_empty() {
        let mut store = lock(&core.store);
        for (id, sid) in &heals {
            if let Some(a) = store.agent_mut(&AgentId(id.clone())) {
                eventlog::log(format!(
                    "claude session id of {id} repaired from its team: {sid}"
                ));
                a.claude_session_id = Some(sid.clone());
            }
        }
        if let Err(e) = store.save() {
            eventlog::log(format!("store save failed: {e:#}"));
        }
    }
    let mut map = lock(&core.teammates);
    let stale: Vec<String> = map
        .keys()
        .filter(|k| !candidates.iter().any(|c| &c.0 == *k))
        .cloned()
        .collect();
    for k in stale {
        map.remove(&k);
        sink.teammates_changed(&k, &[]);
    }
    for (id, team, live) in observed {
        let prev = map.get(&id).cloned().unwrap_or_default();
        let new = reconcile(team.as_ref(), &live, &prev);
        if new != prev {
            if new.is_empty() {
                map.remove(&id);
            } else {
                map.insert(id.clone(), new.clone());
            }
            sink.teammates_changed(&id, &new);
        }
    }
}

/// Poll every 2 s on a background thread.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        let state = app.state::<AppState>();
        let Some(dir) = crate::claude_skill_setup::real_claude_dir().map(|d| d.join("teams"))
        else {
            continue;
        };
        let list = |session: &str| state.tmux.list_panes(session).unwrap_or_default();
        tick(&state.core, &dir, &list, &mut AppSink(app.clone()));
    });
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
        Team {
            name: "t".into(),
            lead_session_id: "s".into(),
            lead_pid: None,
            members,
        }
    }
    fn pane(id: &str, dead: bool) -> PaneInfo {
        PaneInfo {
            id: id.into(),
            dead,
            zoomed: false,
            pid: 4242,
        }
    }

    #[test]
    fn done_survives_a_config_that_still_says_active_until_it_flips_inactive_to_active() {
        let live = [pane("%1", false)];
        let done = [Teammate {
            pane_id: "%1".into(),
            name: "alpha".into(),
            color: None,
            status: Status::Idle,
            done: true,
            active: true,
        }];
        // Stop hook set done; config still active on the next tick: stay done/idle.
        let still_active = team(vec![member("alpha", "%1", true)]);
        let got = reconcile(Some(&still_active), &live, &done);
        assert!(got[0].done);
        assert_eq!(got[0].status, Status::Idle);
        // Config goes inactive, then active again: that transition clears done.
        let inactive = team(vec![member("alpha", "%1", false)]);
        let mid = reconcile(Some(&inactive), &live, &got);
        assert!(mid[0].done && !mid[0].active);
        let again = reconcile(Some(&still_active), &live, &mid);
        assert!(!again[0].done);
        assert_eq!(again[0].status, Status::Running);
    }

    #[test]
    fn tick_matches_by_lead_process_and_repairs_a_corrupted_session_id() {
        // Stored session id is wrong (a teammate's SessionStart overwrote it);
        // the team still belongs to the lead because its process is the lead pane's.
        let w = world(Some("not-the-leads"), true);
        let cfg = CONFIG.replace("\"members\"", "\"leadProcess\":{\"pid\":4242},\"members\"");
        std::fs::write(w.teams.join("session-1/config.json"), cfg).unwrap();
        let mut rec = Rec::default();
        let lead_pane_first =
            |_: &str| vec![pane("%0", false), pane("%1", false), pane("%2", false)];
        tick(&w.core, &w.teams, &lead_pane_first, &mut rec);
        assert_eq!(rec.0.len(), 1, "team found via pid");
        let store = w.core.store.lock().unwrap();
        assert_eq!(
            store
                .agent(&AgentId(w.agent.clone()))
                .unwrap()
                .claude_session_id
                .as_deref(),
            Some("sess"),
            "session id healed from the team config"
        );
    }

    #[test]
    fn tick_skips_agents_without_a_lead_pane() {
        let w = world(Some("sess"), true);
        w.core
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(w.agent.clone()))
            .unwrap()
            .lead_pane = None;
        let mut rec = Rec::default();
        tick(&w.core, &w.teams, &panes, &mut rec);
        assert!(
            rec.0.is_empty(),
            "no lead pane: no way back to the lead, so no teammate tabs"
        );
    }

    #[test]
    fn resolve_focus_only_accepts_known_teammates_or_the_lead() {
        let known = [Teammate {
            pane_id: "%1".into(),
            name: "a".into(),
            color: None,
            status: Status::Idle,
            done: false,
            active: false,
        }];
        assert_eq!(
            resolve_focus(&known, Some("%0"), Some("%1")),
            Ok(("%1".to_string(), true))
        );
        assert_eq!(
            resolve_focus(&known, Some("%0"), None),
            Ok(("%0".to_string(), true))
        );
        assert!(
            resolve_focus(&known, Some("%0"), Some("%7")).is_err(),
            "not a teammate"
        );
        assert!(
            resolve_focus(&known, None, None).is_err(),
            "lead pane unknown"
        );
    }

    #[test]
    fn reconcile_requires_a_live_pane() {
        let t = team(vec![
            member("alpha", "%1", false),
            member("beta", "%2", false),
        ]);
        let got = reconcile(Some(&t), &[pane("%0", false), pane("%1", false)], &[]);
        assert_eq!(
            got.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            ["alpha"]
        );
    }

    #[test]
    fn reconcile_maps_activity_to_status() {
        let t = team(vec![
            member("alpha", "%1", false),
            member("beta", "%2", true),
        ]);
        let live = [pane("%1", false), pane("%2", false)];
        let got = reconcile(Some(&t), &live, &[]);
        assert_eq!(got[0].status, Status::Idle);
        assert_eq!(got[1].status, Status::Running);
        assert_eq!(got[1].color.as_deref(), Some("blue"));
        assert_eq!(got[1].pane_id, "%2");
    }

    #[test]
    fn reconcile_none_team_clears() {
        let prev = [Teammate {
            pane_id: "%1".into(),
            name: "a".into(),
            color: None,
            status: Status::Idle,
            done: false,
            active: false,
        }];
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
        let done = [Teammate {
            pane_id: "%1".into(),
            name: "alpha".into(),
            color: None,
            status: Status::Idle,
            done: true,
            active: false,
        }];
        assert!(reconcile(Some(&t), &live, &done)[0].done);
        let t2 = team(vec![member("alpha", "%1", true)]);
        assert!(!reconcile(Some(&t2), &live, &done)[0].done);
    }

    // ---- tick ----

    use hmux_core::paths::Paths;
    use hmux_core::store::{AgentKind, Store};
    use std::path::Path;

    use crate::app_state::CoreState;
    use crate::hooks_runtime::EventSink;
    use crate::notify::{Banner, Notifier};

    struct NoNotifier;
    impl Notifier for NoNotifier {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    #[derive(Default)]
    struct Rec(Vec<(String, Vec<Teammate>)>);
    impl EventSink for Rec {
        fn agent_status(&mut self, _: &str, _: Status, _: bool) {}
        fn teammates_changed(&mut self, agent_id: &str, t: &[Teammate]) {
            self.0.push((agent_id.to_string(), t.to_vec()));
        }
    }

    const CONFIG: &str = r#"{"name":"session-1","leadSessionId":"sess","members":[
      {"name":"alpha","color":"blue","tmuxPaneId":"%1","backendType":"tmux","isActive":true},
      {"name":"beta","tmuxPaneId":"%2","backendType":"tmux","isActive":false}]}"#;

    struct World {
        dir: tempfile::TempDir,
        teams: std::path::PathBuf,
        core: CoreState,
        agent: String,
    }

    fn world(session_id: Option<&str>, enabled: bool) -> World {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("W", dir.path()).unwrap().0;
        let id = store
            .add_agent(&ws, Some("lead"), AgentKind::Claude)
            .unwrap();
        store.agent_mut(&id).unwrap().claude_session_id = session_id.map(String::from);
        store.agent_mut(&id).unwrap().lead_pane = Some("%0".into());
        let core = CoreState::new(store, paths, Box::new(NoNotifier));
        core.settings.lock().unwrap().agent_teams = enabled;
        let teams = dir.path().join("teams");
        std::fs::create_dir_all(teams.join("session-1")).unwrap();
        std::fs::write(teams.join("session-1/config.json"), CONFIG).unwrap();
        World {
            dir,
            teams,
            core,
            agent: id.0,
        }
    }

    fn panes(_session: &str) -> Vec<PaneInfo> {
        vec![pane("%0", false), pane("%1", false), pane("%2", false)]
    }

    #[test]
    fn tick_emits_once_then_stays_quiet() {
        let w = world(Some("sess"), true);
        let mut rec = Rec::default();
        tick(&w.core, &w.teams, &panes, &mut rec);
        assert_eq!(rec.0.len(), 1);
        assert_eq!(rec.0[0].0, w.agent);
        let names: Vec<_> = rec.0[0].1.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["alpha", "beta"]);
        tick(&w.core, &w.teams, &panes, &mut rec);
        assert_eq!(rec.0.len(), 1, "unchanged list must not re-emit");
        assert_eq!(
            w.core
                .teammates
                .lock()
                .unwrap()
                .get(&w.agent)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn tick_clears_when_the_agent_is_stopped() {
        let w = world(Some("sess"), true);
        let mut rec = Rec::default();
        tick(&w.core, &w.teams, &panes, &mut rec);
        w.core
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(w.agent.clone()))
            .unwrap()
            .status = Status::Stopped;
        tick(&w.core, &w.teams, &panes, &mut rec);
        assert_eq!(rec.0.len(), 2);
        assert!(rec.0[1].1.is_empty());
    }

    #[test]
    fn tick_ignores_agents_without_a_claude_session_id() {
        let w = world(None, true);
        let mut rec = Rec::default();
        tick(&w.core, &w.teams, &panes, &mut rec);
        assert!(rec.0.is_empty());
    }

    #[test]
    fn tick_survives_an_unreadable_teams_dir() {
        let w = world(Some("sess"), true);
        let mut rec = Rec::default();
        tick(&w.core, Path::new("/nonexistent/teams"), &panes, &mut rec);
        assert!(rec.0.is_empty());
        let _ = &w.dir;
    }

    #[test]
    fn tick_clears_everything_when_the_setting_is_turned_off() {
        let w = world(Some("sess"), true);
        let mut rec = Rec::default();
        tick(&w.core, &w.teams, &panes, &mut rec);
        w.core.settings.lock().unwrap().agent_teams = false;
        tick(&w.core, &w.teams, &panes, &mut rec);
        assert_eq!(rec.0.len(), 2);
        assert!(rec.0[1].1.is_empty());
        tick(&w.core, &w.teams, &panes, &mut rec);
        assert_eq!(rec.0.len(), 2, "off and already clear: quiet");
    }
}
