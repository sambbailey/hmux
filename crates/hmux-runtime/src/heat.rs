//! How long each working agent has been silent
//! (see `docs/superpowers/specs/2026-12-27-agent-heat-design.md`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use hmux_core::status::Status;
use hmux_core::store::AgentKind;
use serde::Serialize;

use crate::acp_runtime::AcpRuntime;
use crate::app_state::{lock, now_ms, CoreState};
use crate::host::Host;
use crate::subagent_transcript::Block;

/// How often to look.
pub const TICK: Duration = Duration::from_secs(2);
/// Silent this long: slow (thinking, or a command with nothing to show).
const SLOW_MS: u64 = 15_000;
/// Silent this long: quiet. It may be stuck or on a long build; nobody can tell.
const QUIET_MS: u64 = 180_000;
/// How often to search every project for a session's transcript once it is
/// known: resuming in another folder starts a second file.
const SEARCH_MS: u64 = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Heat {
    Active,
    Slow,
    Quiet,
}

pub fn heat_of(silent_ms: u64) -> Heat {
    match silent_ms {
        ms if ms < SLOW_MS => Heat::Active,
        ms if ms < QUIET_MS => Heat::Slow,
        _ => Heat::Quiet,
    }
}

/// `sub` is a terminal tab's subagent id; None is the agent itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HeatKey {
    pub agent_id: String,
    pub sub: Option<String>,
}

impl HeatKey {
    fn agent(id: &str) -> HeatKey {
        HeatKey {
            agent_id: id.to_string(),
            sub: None,
        }
    }
}

/// How long each working agent has been silent. Not working or limit-waiting: absent.
/// `projects` is Claude's folder of session transcripts.
pub fn silences(
    state: &CoreState,
    acp: Option<&AcpRuntime>,
    projects: &Path,
    transcripts: &mut Transcripts,
    now_ms: u64,
) -> HashMap<HeatKey, u64> {
    let resting = |id: &str| acp.is_some_and(|a| a.only_waits_for_bg(id));
    let heard = |id: &str| acp?.silent_ms(id);
    silences_with(state, &heard, &resting, projects, transcripts, now_ms)
}

/// One agent's (or terminal subagent's) heat, as the UI gets it. It carries how
/// long the silence is, not since when: a remote's clock may differ.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeatDto {
    pub agent_id: String,
    pub sub: Option<String>,
    /// None: no longer working.
    pub heat: Option<Heat>,
    pub silent_ms: u64,
}

impl HeatDto {
    fn new(key: &HeatKey, silent_ms: Option<u64>) -> HeatDto {
        HeatDto {
            agent_id: key.agent_id.clone(),
            sub: key.sub.clone(),
            heat: silent_ms.map(heat_of),
            silent_ms: silent_ms.unwrap_or(0),
        }
    }
}

/// Every heat as of the last look.
pub fn current(state: &CoreState) -> Vec<HeatDto> {
    lock(&state.heats)
        .iter()
        .map(|(k, ms)| HeatDto::new(k, Some(*ms)))
        .collect()
}

/// What the UI must hear when the silences go from `was` to `now`.
fn changes(was: &HashMap<HeatKey, u64>, now: &HashMap<HeatKey, u64>) -> Vec<HeatDto> {
    let changed = now
        .iter()
        .filter(|(k, ms)| was.get(k).map(|w| heat_of(*w)) != Some(heat_of(**ms)))
        .map(|(k, ms)| HeatDto::new(k, Some(*ms)));
    let ended = was
        .keys()
        .filter(|k| !now.contains_key(k))
        .map(|k| HeatDto::new(k, None));
    changed.chain(ended).collect()
}

/// Look every [`TICK`] on a background thread; `agent-heat` tells each change.
pub fn start<H: Host>(host: H) {
    let mut transcripts = Transcripts::default();
    std::thread::spawn(move || loop {
        std::thread::sleep(TICK);
        let state = host.state();
        let projects = crate::claude_skill_setup::real_claude_dir()
            .map(|d| d.join("projects"))
            .unwrap_or_default();
        let now = silences(
            state,
            state.acp.get(),
            &projects,
            &mut transcripts,
            now_ms(),
        );
        let was = std::mem::replace(&mut *lock(&state.heats), now.clone());
        for e in changes(&was, &now) {
            match serde_json::to_value(e) {
                Ok(v) => host.emit("agent-heat", v),
                Err(e) => crate::eventlog::log(format!("emit agent-heat failed: {e}")),
            }
        }
    });
}

/// One working plain subagent of a lead, for the list its burners open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityRow {
    pub id: String,
    pub silent_ms: u64,
    pub last_action: Option<String>,
}

/// The working plain subagents of `lead`. Only reads: nothing is resumed.
pub fn activity(state: &CoreState, acp: Option<&AcpRuntime>, lead: &str) -> Vec<ActivityRow> {
    activity_with(state, &|id| acp?.last_action(id), lead)
}

fn activity_with(
    state: &CoreState,
    acp_action: &dyn Fn(&str) -> Option<String>,
    lead: &str,
) -> Vec<ActivityRow> {
    let heats = lock(&state.heats).clone();
    let children: Vec<String> = lock(&state.store)
        .workspaces
        .iter()
        .flat_map(|w| w.agents.iter())
        .filter(|a| {
            a.acp
                .as_ref()
                .is_some_and(|i| i.parent_id.as_deref() == Some(lead) && !i.teammate)
        })
        .map(|a| a.id.0.clone())
        .collect();
    let mut rows: Vec<ActivityRow> = lock(&state.subagents)
        .get(lead)
        .map(|l| l.all.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|s| {
            let key = HeatKey {
                agent_id: lead.to_string(),
                sub: Some(s.id.clone()),
            };
            Some(ActivityRow {
                id: s.id.clone(),
                silent_ms: *heats.get(&key)?,
                last_action: s.last_tool.clone(),
            })
        })
        .collect();
    rows.extend(children.into_iter().filter_map(|id| {
        Some(ActivityRow {
            silent_ms: *heats.get(&HeatKey::agent(&id))?,
            last_action: acp_action(&id),
            id,
        })
    }));
    rows
}

/// What a chat tab did last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastAction {
    pub agent_id: String,
    pub action: String,
}

/// Every chat tab that has done something. Only reads: nothing is resumed.
pub fn last_actions(state: &CoreState, acp: Option<&AcpRuntime>) -> Vec<LastAction> {
    last_actions_with(state, &|id| acp?.last_action(id))
}

fn last_actions_with(
    state: &CoreState,
    acp_action: &dyn Fn(&str) -> Option<String>,
) -> Vec<LastAction> {
    // Copied out first: the store and the tabs are never locked together.
    let chats: Vec<String> = lock(&state.store)
        .workspaces
        .iter()
        .flat_map(|w| w.agents.iter())
        .filter(|a| a.kind == AgentKind::Acp)
        .map(|a| a.id.0.clone())
        .collect();
    chats
        .into_iter()
        .filter_map(|agent_id| {
            Some(LastAction {
                action: acp_action(&agent_id)?,
                agent_id,
            })
        })
        .collect()
}

/// The newest tool call ("Bash cargo test") or "Thinking".
pub(crate) fn last_action_of<'a>(
    blocks: impl DoubleEndedIterator<Item = &'a Block>,
) -> Option<String> {
    const ARG_CAP: usize = 120;
    blocks.rev().find_map(|b| match b {
        Block::Thinking { .. } => Some("Thinking".to_string()),
        Block::ToolUse { name, arg, .. } => {
            let arg: String = arg
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(ARG_CAP)
                .collect();
            Some(format!("{name} {arg}").trim_end().to_string())
        }
        _ => None,
    })
}

/// One agent, copied out so that no lock is held while files are read.
struct Row {
    id: String,
    kind: AgentKind,
    running: bool,
    /// Since its status last changed: a new turn never starts out silent.
    since_ms: u64,
    session: Option<String>,
    parent: Option<String>,
}

fn silences_with(
    state: &CoreState,
    acp_silent: &dyn Fn(&str) -> Option<u64>,
    acp_resting: &dyn Fn(&str) -> bool,
    projects: &Path,
    transcripts: &mut Transcripts,
    now_ms: u64,
) -> HashMap<HeatKey, u64> {
    let store = lock(&state.store);
    let agents = || store.workspaces.iter().flat_map(|w| w.agents.iter());
    let known: HashSet<String> = agents().map(|a| a.id.0.clone()).collect();
    let rows: Vec<Row> = agents()
        .filter(|a| a.status != Status::Stopped)
        .filter(|a| a.kind != AgentKind::Shell || a.claude_active)
        .map(|a| Row {
            id: a.id.0.clone(),
            kind: a.kind,
            running: a.status == Status::Running,
            since_ms: now_ms.saturating_sub(a.status_changed_ms),
            session: a.claude_session_id.clone(),
            parent: a.acp.as_ref().and_then(|i| i.parent_id.clone()),
        })
        .collect();
    drop(store);
    let waiting: HashSet<String> = lock(&state.limit_waits).keys().cloned().collect();
    let heard = {
        let mut heard = lock(&state.lead_heard);
        heard.retain(|id, _| known.contains(id));
        heard.clone()
    };

    let mut out = HashMap::new();
    // The freshest subagent of each lead.
    let mut below: HashMap<String, u64> = HashMap::new();
    let mut freshen = |lead: &str, ms: u64| {
        below
            .entry(lead.to_string())
            .and_modify(|m| *m = ms.min(*m))
            .or_insert(ms);
    };
    for (lead, l) in lock(&state.subagents).iter() {
        for s in l.all.iter().filter(|s| s.running || s.stale_done) {
            let ms = now_ms.saturating_sub(s.last_activity_ms);
            freshen(lead, ms);
            if s.background {
                let sub = Some(s.id.clone());
                out.insert(
                    HeatKey {
                        agent_id: lead.clone(),
                        sub,
                    },
                    ms,
                );
            }
        }
    }
    let mut own = |r: &Row| {
        let last = if r.kind == AgentKind::Acp {
            acp_silent(&r.id)
        } else {
            let written = r
                .session
                .as_deref()
                .and_then(|s| transcripts.written_ms(projects, s, now_ms));
            let at = heard.get(&r.id).copied().max(written);
            at.map(|at| now_ms.saturating_sub(at))
        };
        last.map_or(r.since_ms, |ms| ms.min(r.since_ms))
    };
    // Subagents first, so that their leads can take the freshest.
    let (children, leads): (Vec<Row>, Vec<Row>) =
        rows.into_iter().partition(|r| r.parent.is_some());
    // Leads with a subagent that waits for the usage limit: that wait isn't silence.
    let mut held: HashSet<String> = HashSet::new();
    for r in children.iter().filter(|r| r.running) {
        let lead = r.parent.clone().unwrap_or_default();
        if waiting.contains(&r.id) {
            held.insert(lead);
            continue;
        }
        let ms = own(r);
        freshen(&lead, ms);
        out.insert(HeatKey::agent(&r.id), ms);
    }
    for r in &leads {
        let sub = below.get(&r.id).copied();
        if waiting.contains(&r.id) || !(r.running || sub.is_some()) {
            continue;
        }
        if held.contains(&r.id) && sub.is_none() {
            continue;
        }
        // An idle lead has no silence of its own, only its subagents'. Nor has
        // one that is done but for a background command (a dev server).
        let rests = r.kind == AgentKind::Acp && acp_resting(&r.id);
        let mine = (r.running && !rests).then(|| own(r));
        if let Some(ms) = mine.into_iter().chain(sub).min() {
            out.insert(HeatKey::agent(&r.id), ms);
        }
    }
    out
}

/// Where the sessions' transcripts are, so that not every look goes through
/// every project's folder.
#[derive(Default)]
pub struct Transcripts {
    /// Session id: its newest file, and when all folders were last searched.
    found: HashMap<String, (PathBuf, u64)>,
}

impl Transcripts {
    /// When Claude Code last wrote session `id`'s transcript (Unix ms).
    fn written_ms(&mut self, projects: &Path, id: &str, now_ms: u64) -> Option<u64> {
        self.found
            .retain(|_, (_, at)| now_ms.saturating_sub(*at) <= 2 * SEARCH_MS);
        if let Some((path, at)) = self.found.get(id) {
            if now_ms.saturating_sub(*at) < SEARCH_MS {
                if let Some(ms) = modified_ms(path) {
                    return Some(ms);
                }
            }
        }
        let (ms, path) = newest_transcript(projects, id)?;
        self.found.insert(id.to_string(), (path, now_ms));
        Some(ms)
    }
}

fn modified_ms(path: &Path) -> Option<u64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    let since = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(since.as_millis() as u64)
}

/// Session `id`'s transcript, the newest one if several projects have it.
fn newest_transcript(projects: &Path, id: &str) -> Option<(u64, PathBuf)> {
    let name = format!("{id}.jsonl");
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|d| d.path().join(&name))
        .filter_map(|p| Some((modified_ms(&p)?, p)))
        .max()
}

#[cfg(test)]
mod tests {
    use hmux_core::ids::{AgentId, WorkspaceId};
    use hmux_core::paths::Paths;
    use hmux_core::store::{AcpAgentInfo, Store};

    use super::*;
    use crate::notify::{Banner, Notifier};
    use crate::subagents_runtime::{LeadSubs, Subagent};

    const NOW: u64 = 1_800_000_000_000;
    const S: u64 = 1_000;
    const MIN: u64 = 60 * S;

    struct NoNotify;
    impl Notifier for NoNotify {
        fn request_permission(&self) {}
        fn notify(&self, _: Banner) {}
    }

    struct World {
        dir: tempfile::TempDir,
        core: CoreState,
        ws: WorkspaceId,
    }

    fn world() -> World {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let core = CoreState::new(store, paths, Box::new(NoNotify));
        World { dir, core, ws }
    }

    impl World {
        fn projects(&self) -> PathBuf {
            self.dir.path().join("projects")
        }
        /// An agent whose status changed `ago` ms ago.
        fn agent(&self, kind: AgentKind, status: Status, ago: u64) -> String {
            let mut store = lock(&self.core.store);
            let id = store.add_agent(&self.ws, Some("a"), kind).unwrap();
            let a = store.agent_mut(&id).unwrap();
            a.status = status;
            a.status_changed_ms = NOW - ago;
            a.claude_session_id = Some(format!("sess-{}", id.0));
            id.0
        }
        fn child_of(&self, lead: &str, ago: u64) -> String {
            let id = self.agent(AgentKind::Acp, Status::Running, ago);
            let mut store = lock(&self.core.store);
            let a = store.agent_mut(&AgentId(id.clone())).unwrap();
            a.acp.get_or_insert_with(AcpAgentInfo::default).parent_id = Some(lead.into());
            id
        }
        fn heard(&self, id: &str, ago: u64) {
            lock(&self.core.lead_heard).insert(id.into(), NOW - ago);
        }
        fn subs(&self, lead: &str, subs: Vec<Subagent>) {
            let l = LeadSubs {
                all: subs.clone(),
                shown: subs,
                ..Default::default()
            };
            lock(&self.core.subagents).insert(lead.into(), l);
        }
        /// Silences with the chat tabs last heard from as in `acp`.
        fn look(&self, acp: &[(&str, u64)]) -> HashMap<HeatKey, u64> {
            self.look_resting(acp, "")
        }
        /// The same, with chat tab `rests` only waiting for background commands.
        fn look_resting(&self, acp: &[(&str, u64)], rests: &str) -> HashMap<HeatKey, u64> {
            let heard = |id: &str| acp.iter().find(|(i, _)| *i == id).map(|(_, ms)| *ms);
            let resting = |id: &str| id == rests;
            silences_with(
                &self.core,
                &heard,
                &resting,
                &self.projects(),
                &mut Transcripts::default(),
                NOW,
            )
        }
    }

    fn sub(id: &str, ago: u64, running: bool) -> Subagent {
        Subagent {
            id: id.into(),
            agent_type: "t".into(),
            label: None,
            started_ms: 0,
            running,
            last_tool: None,
            last_message: None,
            background: true,
            last_activity_ms: NOW - ago,
            finished_ms: None,
            transcript: None,
            stale_done: !running,
            lead_moved_on: false,
            needs_you: false,
            open_tools: 0,
        }
    }
    fn of(id: &str) -> HeatKey {
        HeatKey {
            agent_id: id.into(),
            sub: None,
        }
    }
    fn of_sub(id: &str, sub: &str) -> HeatKey {
        HeatKey {
            sub: Some(sub.into()),
            ..of(id)
        }
    }

    #[test]
    fn thresholds() {
        assert_eq!(heat_of(14_999), Heat::Active);
        assert_eq!(heat_of(15_000), Heat::Slow);
        assert_eq!(heat_of(179_999), Heat::Slow);
        assert_eq!(heat_of(180_000), Heat::Quiet);
    }

    #[test]
    fn lead_takes_its_freshest_subagent() {
        let w = world();
        let term = w.agent(AgentKind::Claude, Status::Running, 60 * MIN);
        w.heard(&term, 20 * MIN);
        w.subs(&term, vec![sub("x", 2 * S, true), sub("y", 5 * MIN, false)]);
        let chat = w.agent(AgentKind::Acp, Status::Running, 60 * MIN);
        let (c1, c2) = (w.child_of(&chat, 30 * MIN), w.child_of(&chat, 30 * MIN));
        let h = w.look(&[(&chat, 20 * MIN), (&c1, 2 * S), (&c2, 5 * MIN)]);
        assert_eq!(h[&of(&term)], 2 * S);
        assert_eq!(h[&of_sub(&term, "x")], 2 * S);
        assert_eq!(h[&of_sub(&term, "y")], 5 * MIN, "silent_terminal_subagent");
        assert_eq!(h[&of(&chat)], 2 * S);
        assert_eq!(h[&of(&c1)], 2 * S);
        assert_eq!(h[&of(&c2)], 5 * MIN);
    }

    #[test]
    fn terminal_lead_counts_its_transcript() {
        let w = world();
        let id = w.agent(AgentKind::Claude, Status::Running, 60 * MIN);
        w.heard(&id, 5 * MIN);
        assert_eq!(w.look(&[])[&of(&id)], 5 * MIN);
        let dir = w.projects().join("p1");
        std::fs::create_dir_all(&dir).unwrap();
        let f = std::fs::File::create(dir.join(format!("sess-{id}.jsonl"))).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(NOW - 3 * S))
            .unwrap();
        assert_eq!(w.look(&[])[&of(&id)], 3 * S);
    }

    #[test]
    fn a_found_transcript_is_not_searched_for_on_every_look() {
        let dir = tempfile::tempdir().unwrap();
        let write = |project: &str, at: u64| {
            let d = dir.path().join(project);
            std::fs::create_dir_all(&d).unwrap();
            let f = std::fs::File::create(d.join("s.jsonl")).unwrap();
            f.set_modified(std::time::UNIX_EPOCH + Duration::from_millis(at))
                .unwrap();
        };
        let mut t = Transcripts::default();
        let mut look = |at: u64| t.written_ms(dir.path(), "s", at);
        assert_eq!(look(NOW), None);
        write("a", NOW - 9 * S);
        assert_eq!(look(NOW), Some(NOW - 9 * S), "a new one shows at once");
        write("a", NOW - 5 * S);
        assert_eq!(look(NOW + S), Some(NOW - 5 * S), "its writes are seen");
        write("b", NOW - S);
        assert_eq!(look(NOW + S), Some(NOW - 5 * S), "no new search yet");
        assert_eq!(look(NOW + MIN), Some(NOW - S), "resumed in another folder");
        std::fs::remove_dir_all(dir.path().join("b")).unwrap();
        assert_eq!(look(NOW + MIN + S), Some(NOW - 5 * S), "searched again");
        t.written_ms(dir.path(), "other", NOW + 10 * MIN);
        assert!(t.found.is_empty(), "sessions nobody asks for are dropped");
    }

    #[test]
    fn a_removed_agent_is_forgotten() {
        let w = world();
        let id = w.agent(AgentKind::Claude, Status::Idle, MIN);
        w.heard(&id, S);
        w.heard("gone", S);
        w.look(&[]);
        let heard = lock(&w.core.lead_heard).clone();
        assert_eq!(heard.into_keys().collect::<Vec<_>>(), [id]);
    }

    #[test]
    fn new_turn_starts_active() {
        let w = world();
        let term = w.agent(AgentKind::Claude, Status::Running, S);
        w.heard(&term, 600 * MIN);
        let chat = w.agent(AgentKind::Acp, Status::Running, S);
        let h = w.look(&[(&chat, 600 * MIN)]);
        assert_eq!((h[&of(&term)], h[&of(&chat)]), (S, S));
    }

    #[test]
    fn limit_wait_has_no_heat() {
        let w = world();
        let id = w.agent(AgentKind::Acp, Status::Running, 60 * MIN);
        assert!(w.look(&[]).contains_key(&of(&id)));
        lock(&w.core.limit_waits).insert(id.clone(), NOW / 1000 + 600);
        assert!(w.look(&[]).is_empty());
    }

    #[test]
    fn a_lead_of_a_limit_waiting_subagent_is_not_quiet() {
        let w = world();
        let lead = w.agent(AgentKind::Acp, Status::Running, 60 * MIN);
        let c = w.child_of(&lead, 60 * MIN);
        lock(&w.core.limit_waits).insert(c, NOW / 1000 + 600);
        assert!(w.look(&[]).is_empty());
    }

    #[test]
    fn a_tab_waiting_for_background_commands_has_only_its_subagents_heat() {
        let w = world();
        let id = w.agent(AgentKind::Acp, Status::Running, 60 * MIN);
        let heard = [(id.as_str(), 60 * MIN)];
        assert_eq!(w.look(&heard)[&of(&id)], 60 * MIN);
        assert!(w.look_resting(&heard, &id).is_empty());
        w.child_of(&id, 20 * S);
        assert_eq!(w.look_resting(&heard, &id)[&of(&id)], 20 * S);
    }

    #[test]
    fn idle_done_and_needs_you_have_no_heat() {
        let w = world();
        for s in [
            Status::Idle,
            Status::Done,
            Status::NeedsYou,
            Status::Stopped,
        ] {
            w.agent(AgentKind::Claude, s, MIN);
            w.agent(AgentKind::Acp, s, MIN);
        }
        assert!(w.look(&[]).is_empty());
    }

    #[test]
    fn an_idle_lead_with_working_subagents_has_heat() {
        let w = world();
        let id = w.agent(AgentKind::Claude, Status::Idle, 60 * MIN);
        w.subs(&id, vec![sub("x", 20 * S, true)]);
        assert_eq!(w.look(&[])[&of(&id)], 20 * S);
    }

    #[test]
    fn one_event_per_change() {
        let mut was = HashMap::new();
        let mut sent = Vec::new();
        for ms in [1, 3, 16, 18, 181].map(|s| s * S) {
            let next = HashMap::from([(of_sub("a", "x"), ms)]);
            sent.extend(changes(&was, &next));
            was = next;
        }
        sent.extend(changes(&was, &HashMap::new()));
        let heats: Vec<_> = sent.iter().map(|e| (e.heat, e.silent_ms)).collect();
        assert_eq!(
            heats,
            [
                (Some(Heat::Active), S),
                (Some(Heat::Slow), 16 * S),
                (Some(Heat::Quiet), 181 * S),
                (None, 0)
            ]
        );
        assert_eq!(
            serde_json::to_value(&sent[1]).unwrap(),
            serde_json::json!({"agentId": "a", "sub": "x", "heat": "slow", "silentMs": 16_000})
        );
    }

    #[test]
    fn activity_rows_name_the_last_action() {
        let w = world();
        let term = w.agent(AgentKind::Claude, Status::Running, 60 * MIN);
        let bash = Subagent {
            last_tool: Some("Bash".into()),
            ..sub("x", 2 * S, true)
        };
        w.subs(&term, vec![bash]);
        let chat = w.agent(AgentKind::Acp, Status::Running, 60 * MIN);
        let (c, mate) = (w.child_of(&chat, 30 * MIN), w.child_of(&chat, 30 * MIN));
        lock(&w.core.store)
            .agent_mut(&AgentId(mate.clone()))
            .unwrap()
            .acp
            .as_mut()
            .unwrap()
            .teammate = true;
        *lock(&w.core.heats) = w.look(&[(&c, 4 * S), (&mate, S)]);
        let did = |_: &str| Some("Read a.rs".to_string());
        let row = |id: &str, silent_ms, act: &str| ActivityRow {
            id: id.into(),
            silent_ms,
            last_action: Some(act.into()),
        };
        assert_eq!(
            activity_with(&w.core, &did, &term),
            [row("x", 2 * S, "Bash")]
        );
        assert_eq!(
            activity_with(&w.core, &did, &chat),
            [row(&c, 4 * S, "Read a.rs")],
            "a teammate has its own tab"
        );
        assert!(activity_with(&w.core, &did, "gone").is_empty());
    }

    #[test]
    fn last_actions_lists_chat_tabs_only() {
        let w = world();
        let chat = w.agent(AgentKind::Acp, Status::Running, MIN);
        let silent = w.agent(AgentKind::Acp, Status::Idle, MIN);
        w.agent(AgentKind::Shell, Status::Running, MIN);
        let did = |id: &str| (id != silent).then(|| "Bash cargo test".to_string());
        assert_eq!(
            last_actions_with(&w.core, &did),
            [LastAction {
                agent_id: chat,
                action: "Bash cargo test".into()
            }]
        );
    }

    #[test]
    fn the_last_action_is_the_newest_tool_or_thinking() {
        let tool = Block::ToolUse {
            id: "1".into(),
            name: "Bash".into(),
            arg: "cargo test\n--all".into(),
            ts_ms: None,
        };
        let text = |t: &str| Block::Text { text: t.into() };
        let think = Block::Thinking { text: "hm".into() };
        let last = |b: &[Block]| last_action_of(b.iter());
        assert_eq!(last(&[]), None);
        assert_eq!(last(&[text("hi")]), None);
        assert_eq!(
            last(&[think.clone(), tool.clone(), text("ok")]).as_deref(),
            Some("Bash cargo test")
        );
        assert_eq!(last(&[tool, think]).as_deref(), Some("Thinking"));
    }

    #[test]
    fn plain_shell_has_no_heat() {
        let w = world();
        let id = w.agent(AgentKind::Shell, Status::Running, MIN);
        assert!(w.look(&[]).is_empty());
        lock(&w.core.store)
            .agent_mut(&AgentId(id.clone()))
            .unwrap()
            .claude_active = true;
        assert!(w.look(&[]).contains_key(&of(&id)));
    }
}
