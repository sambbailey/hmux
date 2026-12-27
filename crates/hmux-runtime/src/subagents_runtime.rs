//! Background subagents of a lead agent, shown as quiet chips in its tray
//! (see `docs/superpowers/specs/2026-11-30-hmux-subagent-tabs-research.md`).
//! Runtime only: fed by hooks carrying `sub` and by `subagents/*.meta.json`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::host::Host;
use hmux_core::hook_event::{HookEvent, SubRef};
use hmux_core::status::Status;
use serde::Serialize;

use crate::app_state::{lock, now_ms, CoreState};
use crate::hooks_runtime::{AppSink, EventSink};

/// A chip appears only once its agent has run this long.
const SHOW_AFTER_MS: u64 = 2_000;
/// A running agent with no hook or transcript activity for this long is done
/// (killed or abandoned agents never get `finished`).
const STALE_MS: u64 = 120_000;
/// A tool call silent for longer than this was abandoned (see [`is_busy`]).
const LONG_TOOL_MS: u64 = 2 * 60 * 60 * 1000;
/// One that went silent with no tool call open is shown this long, then goes.
const SILENT_SHOW_MS: u64 = 600_000;
const LAST_MESSAGE_CAP: usize = 500;
/// A lead turn counts as having seen a subagent's result only if it came
/// this long after the subagent finished.
const SEEN_AFTER_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subagent {
    /// Claude's `agent_id`.
    pub id: String,
    pub agent_type: String,
    /// `meta.json` `description`: the chip text.
    pub label: Option<String>,
    pub started_ms: u64,
    pub running: bool,
    pub last_tool: Option<String>,
    pub last_message: Option<String>,
    #[serde(skip)]
    pub background: bool,
    #[serde(skip)]
    pub last_activity_ms: u64,
    #[serde(skip)]
    pub finished_ms: Option<u64>,
    #[serde(skip)]
    pub transcript: Option<String>,
    /// Marked done only because it went quiet (not stopped, not `finished`):
    /// a later hook from it revives it (a long tool call). The UI still shows
    /// it as at work, gone quiet.
    #[serde(rename = "silent")]
    pub stale_done: bool,
    /// The lead did something of its own since this one went silent: still
    /// shown, but no longer counted as the lead's work (see [`is_busy`]).
    #[serde(skip)]
    pub lead_moved_on: bool,
    /// It asks for permission: the lead's needs-you is its doing. Set on the
    /// shown copy only, from [`LeadSubs::prompting`].
    pub needs_you: bool,
    /// Tool calls started and not finished.
    #[serde(skip)]
    pub open_tools: u32,
}

/// Everything tracked for one lead, and the part of it the UI shows.
#[derive(Debug, Default)]
pub struct LeadSubs {
    /// The Claude session these belong to; a different one clears them.
    pub session: String,
    pub all: Vec<Subagent>,
    pub shown: Vec<Subagent>,
    /// Ids the lead has moved past (finished chips cleared): never rediscovered.
    pub dismissed: std::collections::HashSet<String>,
    /// The subagent whose permission prompt currently has the lead at needs-you.
    pub prompting: Option<String>,
    /// The lead's current turn was woken by a synthetic `<task-notification>`
    /// (a subagent finished), not by the owner: it must not clear done chips.
    /// Reset by the owner's next real prompt.
    pub synthetic_turn: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    pub description: Option<String>,
    pub background: bool,
    pub finished: bool,
}

/// `agent-<id>.meta.json` (undocumented: every field optional, wrong types ignored).
pub fn read_meta(path: &Path) -> Option<Meta> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    Some(Meta {
        description: v
            .get("description")
            .and_then(|d| d.as_str())
            .filter(|d| !d.is_empty())
            .map(String::from),
        background: v.get("requestShape").and_then(|d| d.as_str()) == Some("background"),
        finished: v.get("finished").and_then(|d| d.as_bool()).unwrap_or(false),
    })
}

fn blank(sub: &SubRef, now: u64) -> Subagent {
    Subagent {
        id: sub.id.clone(),
        agent_type: sub.agent_type.clone(),
        label: None,
        started_ms: now,
        running: true,
        last_tool: None,
        last_message: None,
        background: false,
        last_activity_ms: now,
        finished_ms: None,
        transcript: None,
        stale_done: false,
        lead_moved_on: false,
        needs_you: false,
        open_tools: 0,
    }
}

fn cap(s: &str) -> String {
    s.chars().take(LAST_MESSAGE_CAP).collect()
}

/// Whether this lead has a subagent still working (not finished, not stale).
pub fn has_running(core: &CoreState, agent_id: &str, now: u64) -> bool {
    lock(&core.subagents).get(agent_id).is_some_and(|l| {
        l.all
            .iter()
            .any(|s| s.running && now.saturating_sub(s.last_activity_ms) <= STALE_MS)
    })
}

/// Whether this lead has a subagent at work, a long silent tool call included.
pub fn is_busy(core: &CoreState, agent_id: &str, now: u64) -> bool {
    lock(&core.subagents).get(agent_id).is_some_and(|l| {
        l.all.iter().any(|s| {
            let quiet = now.saturating_sub(s.last_activity_ms);
            (s.running && quiet <= STALE_MS)
                || (s.open_tools > 0
                    && (s.running || (s.stale_done && !s.lead_moved_on))
                    && quiet <= LONG_TOOL_MS)
        })
    })
}

/// Recompute what the UI shows; emit when it changed.
fn publish(l: &mut LeadSubs, agent_id: &str, now: u64, sink: &mut impl EventSink) {
    let mut shown: Vec<Subagent> = l
        .all
        .iter()
        .filter(|s| {
            s.background && (!s.running || now.saturating_sub(s.started_ms) >= SHOW_AFTER_MS)
        })
        .cloned()
        .map(|s| Subagent {
            needs_you: l.prompting.as_ref() == Some(&s.id),
            ..s
        })
        .collect();
    shown.sort_by_key(|s| {
        let working = s.running || s.stale_done;
        (
            !working,
            if working {
                s.started_ms
            } else {
                u64::MAX - s.finished_ms.unwrap_or(0)
            },
        )
    });
    if shown != l.shown {
        l.shown = shown;
        sink.subagents_changed(agent_id, &l.shown);
    }
}

/// A hook that ran inside subagent `sub` of lead `agent_id`.
pub fn apply_event(
    core: &CoreState,
    agent_id: &str,
    sub: &SubRef,
    event: &HookEvent,
    now: u64,
    sink: &mut impl EventSink,
) {
    let mut map = lock(&core.subagents);
    let l = map.entry(agent_id.to_string()).or_default();
    let i = match l.all.iter().position(|s| s.id == sub.id) {
        Some(i) => i,
        None => {
            l.all.push(blank(sub, now));
            l.all.len() - 1
        }
    };
    let s = &mut l.all[i];
    if s.agent_type.is_empty() {
        s.agent_type = sub.agent_type.clone();
    }
    s.last_activity_ms = now;
    if s.stale_done && !matches!(event, HookEvent::SubagentStopped { .. }) {
        s.running = true;
        s.finished_ms = None;
        s.stale_done = false;
        s.lead_moved_on = false;
    }
    match event {
        HookEvent::SubagentStarted if s.finished_ms.is_none() => s.running = true,
        HookEvent::ToolStarting { tool_name } => {
            s.last_tool = Some(tool_name.clone());
            s.open_tools += 1;
        }
        HookEvent::ToolFinished => s.open_tools = s.open_tools.saturating_sub(1),
        HookEvent::SubagentStopped {
            last_message,
            transcript_path,
        } => {
            s.running = false;
            s.stale_done = false;
            s.open_tools = 0;
            s.finished_ms = Some(now);
            s.last_message = last_message.as_deref().map(cap);
            s.transcript = transcript_path.clone();
        }
        _ => {}
    }
    publish(l, agent_id, now, sink);
}

/// The lead did something of its own: a new prompt, a tool start, or the end
/// of a turn after the subagent finished. Finished chips go away; running
/// ones stay.
pub fn lead_activity(
    core: &CoreState,
    agent_id: &str,
    event: &HookEvent,
    now: u64,
    sink: &mut impl EventSink,
) {
    if !matches!(
        event,
        HookEvent::PromptSubmitted
            | HookEvent::TaskNotification
            | HookEvent::ToolStarting { .. }
            | HookEvent::Stopped { .. }
    ) {
        return;
    }
    let mut map = lock(&core.subagents);
    if matches!(event, HookEvent::TaskNotification) {
        map.entry(agent_id.to_string()).or_default().synthetic_turn = true;
        return;
    }
    let Some(l) = map.get_mut(agent_id) else {
        return;
    };
    if matches!(event, HookEvent::PromptSubmitted) {
        l.synthetic_turn = false;
    } else if l.synthetic_turn {
        // The lead reacting to a task-notification is not the owner moving on.
        return;
    }
    let before = l.all.len();
    // A chip that finished only just now belongs to the turn already ending.
    let moved_past = |s: &Subagent| {
        !s.running
            && !(s.stale_done && s.background)
            && s.finished_ms
                .is_none_or(|f| now.saturating_sub(f) >= SEEN_AFTER_MS)
    };
    // One that only went silent may still be at work: it stays, unless hidden anyway.
    for s in l.all.iter_mut().filter(|s| s.stale_done && s.background) {
        s.lead_moved_on = true;
    }
    let dismissed: Vec<String> = l
        .all
        .iter()
        .filter(|s| moved_past(s))
        .map(|s| s.id.clone())
        .collect();
    l.dismissed.extend(dismissed);
    l.all.retain(|s| !moved_past(s));
    if l.all.len() != before {
        publish(l, agent_id, now, sink);
    }
}

fn mtime_ms(p: &Path) -> Option<u64> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// `<projects>/*/<session>/subagents`, if it exists.
fn subagents_dir(projects: &Path, session: &str) -> Option<PathBuf> {
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|p| p.path().join(session).join("subagents"))
        .find(|d| d.is_dir())
}

/// One poll (every 2 s): labels and `finished` from `meta.json`, running
/// background agents found on disk, liveness, and clearing for leads whose
/// session ended or changed.
pub fn tick(core: &CoreState, projects: &Path, now: u64, sink: &mut impl EventSink) {
    let leads: Vec<(String, String)> = lock(&core.store)
        .workspaces
        .iter()
        .flat_map(|w| w.agents.iter())
        .filter(|a| a.status != Status::Stopped)
        .filter_map(|a| Some((a.id.0.clone(), a.claude_session_id.clone()?)))
        .collect();
    let mut map = lock(&core.subagents);
    let gone: Vec<String> = map
        .keys()
        .filter(|k| !leads.iter().any(|(id, _)| id == *k))
        .cloned()
        .collect();
    for k in gone {
        if let Some(mut l) = map.remove(&k) {
            l.all.clear();
            publish(&mut l, &k, now, sink);
        }
    }
    for (id, session) in leads {
        let sdir = subagents_dir(projects, &session);
        let l = map.entry(id.clone()).or_default();
        if l.session != session {
            if !l.session.is_empty() {
                l.all.clear();
                l.dismissed.clear();
                l.prompting = None;
            }
            l.session = session.clone();
        }
        if let Some(dir) = &sdir {
            for s in l.all.iter_mut() {
                if let Some(m) = read_meta(&dir.join(format!("agent-{}.meta.json", s.id))) {
                    s.label = m.description.or(s.label.take());
                    s.background = m.background;
                    if m.finished && (s.running || s.stale_done) {
                        s.running = false;
                        s.stale_done = false;
                        s.finished_ms = Some(now);
                    }
                }
                if let Some(t) = mtime_ms(&dir.join(format!("agent-{}.jsonl", s.id))) {
                    s.last_activity_ms = s.last_activity_ms.max(t);
                }
            }
            // Running background agents started before hmux saw them.
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let Some(agent) = name
                    .strip_prefix("agent-")
                    .and_then(|n| n.strip_suffix(".meta.json"))
                else {
                    continue;
                };
                if l.all.iter().any(|s| s.id == agent) || l.dismissed.contains(agent) {
                    continue;
                }
                let Some(m) = read_meta(&e.path()) else {
                    continue;
                };
                let fresh = mtime_ms(&dir.join(format!("agent-{agent}.jsonl")))
                    .is_some_and(|t| now.saturating_sub(t) < STALE_MS);
                if m.background && !m.finished && fresh {
                    let mut s = blank(
                        &SubRef {
                            id: agent.to_string(),
                            agent_type: String::new(),
                        },
                        now,
                    );
                    s.label = m.description;
                    s.background = true;
                    l.all.push(s);
                }
            }
        }
        for s in l.all.iter_mut() {
            if s.running && now.saturating_sub(s.last_activity_ms) > STALE_MS {
                s.running = false;
                s.finished_ms = Some(now);
                s.stale_done = true;
            }
        }
        // Killed ones never say so: a silent one is shown for a while, then goes.
        let given_up = |s: &Subagent| {
            let limit = if s.open_tools > 0 {
                LONG_TOOL_MS
            } else {
                SILENT_SHOW_MS
            };
            s.stale_done && now.saturating_sub(s.last_activity_ms) > limit
        };
        let gone: Vec<String> = l
            .all
            .iter()
            .filter(|s| given_up(s))
            .map(|s| s.id.clone())
            .collect();
        l.all.retain(|s| !gone.contains(&s.id));
        l.dismissed.extend(gone);
        publish(l, &id, now, sink);
    }
}

/// Poll every 2 s on a background thread.
pub fn start<H: Host>(app: H) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        let state = app.state();
        let Some(dir) = crate::claude_skill_setup::real_claude_dir().map(|d| d.join("projects"))
        else {
            continue;
        };
        tick(&state.core, &dir, now_ms(), &mut AppSink(app.clone()));
    });
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use hmux_core::hook_event::{HookEvent, SubRef};
    use hmux_core::ids::AgentId;
    use hmux_core::paths::Paths;
    use hmux_core::status::Status;
    use hmux_core::store::{AgentKind, Store};

    use super::*;
    use crate::app_state::CoreState;
    use crate::hooks_runtime::EventSink;
    use crate::notify::{Banner, Notifier};

    struct NoNotifier;
    impl Notifier for NoNotifier {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    #[derive(Default)]
    struct Rec(Vec<Vec<Subagent>>);
    impl EventSink for Rec {
        fn agent_status(&mut self, _: &str, _: Status, _: bool) {}
        fn subagents_changed(&mut self, _agent_id: &str, s: &[Subagent]) {
            self.0.push(s.to_vec());
        }
    }

    struct World {
        dir: tempfile::TempDir,
        projects: PathBuf,
        core: CoreState,
        agent: String,
    }

    fn world() -> World {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("W", dir.path()).unwrap().0;
        let id = store
            .add_agent(&ws, Some("lead"), AgentKind::Claude)
            .unwrap();
        store.agent_mut(&id).unwrap().claude_session_id = Some("sess".into());
        let core = CoreState::new(store, paths, Box::new(NoNotifier));
        let projects = dir.path().join("projects");
        World {
            dir,
            projects,
            core,
            agent: id.0,
        }
    }

    fn subs_dir(w: &World) -> PathBuf {
        let d = w.projects.join("p1").join("sess").join("subagents");
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_meta(w: &World, id: &str, body: &str) {
        let d = subs_dir(w);
        std::fs::write(d.join(format!("agent-{id}.meta.json")), body).unwrap();
        std::fs::write(d.join(format!("agent-{id}.jsonl")), "{}\n").unwrap();
    }

    const BG: &str = r#"{"agentType":"general-purpose","description":"Review the branch","requestShape":"background"}"#;
    const FG: &str =
        r#"{"agentType":"Explore","description":"Look around","requestShape":"foreground"}"#;

    fn real_now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    }
    fn sref(id: &str) -> SubRef {
        SubRef {
            id: id.into(),
            agent_type: "general-purpose".into(),
        }
    }
    fn shown(w: &World) -> Vec<Subagent> {
        w.core
            .subagents
            .lock()
            .unwrap()
            .get(&w.agent)
            .map(|l| l.shown.clone())
            .unwrap_or_default()
    }

    #[test]
    fn meta_label_and_background_are_read_tolerantly() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("m.json");
        std::fs::write(&p, BG).unwrap();
        assert_eq!(
            read_meta(&p),
            Some(Meta {
                description: Some("Review the branch".into()),
                background: true,
                finished: false
            })
        );
        std::fs::write(&p, r#"{"finished":true,"requestShape":5,"description":7}"#).unwrap();
        assert_eq!(
            read_meta(&p),
            Some(Meta {
                description: None,
                background: false,
                finished: true
            })
        );
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(read_meta(&p), None);
        assert_eq!(read_meta(&dir.path().join("missing.json")), None);
    }

    #[test]
    fn the_subagent_that_asks_is_marked() {
        let w = world();
        write_meta(&w, "a1", BG);
        write_meta(&w, "a2", BG);
        let t0 = real_now();
        let look = |at: u64| {
            tick(&w.core, &w.projects, at, &mut Rec::default());
            let mut s: Vec<_> = shown(&w).into_iter().map(|s| (s.id, s.needs_you)).collect();
            s.sort();
            s
        };
        let is = |a1, a2| vec![("a1".to_string(), a1), ("a2".to_string(), a2)];
        tick(&w.core, &w.projects, t0, &mut Rec::default());
        let t1 = t0 + SHOW_AFTER_MS;
        assert_eq!(look(t1), is(false, false));
        let ask = |id: Option<&str>| {
            lock(&w.core.subagents).get_mut(&w.agent).unwrap().prompting = id.map(String::from);
        };
        ask(Some("a2"));
        assert_eq!(look(t1), is(false, true));
        ask(None);
        assert_eq!(look(t1), is(false, false));
    }

    #[test]
    fn a_silent_tool_call_is_busy_until_it_ends_or_two_hours_pass() {
        const MIN: u64 = 60_000;
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        let start = || HookEvent::ToolStarting {
            tool_name: "Bash".into(),
        };
        let mut hook =
            |e: HookEvent, at: u64| apply_event(&w.core, &w.agent, &sref("a1"), &e, at, &mut rec);
        // Two calls at once; the short one ending leaves the long one going.
        hook(start(), t0);
        hook(start(), t0);
        hook(HookEvent::ToolFinished, t0);
        tick(&w.core, &w.projects, t0 + 10 * MIN, &mut Rec::default());
        assert!(!has_running(&w.core, &w.agent, t0 + 10 * MIN));
        assert!(is_busy(&w.core, &w.agent, t0 + 10 * MIN));
        assert!(!is_busy(&w.core, &w.agent, t0 + 121 * MIN), "abandoned");
        hook(HookEvent::ToolFinished, t0 + 10 * MIN);
        assert!(is_busy(&w.core, &w.agent, t0 + 11 * MIN));
        assert!(!is_busy(&w.core, &w.agent, t0 + 13 * MIN), "no tool open");
        hook(start(), t0 + 13 * MIN);
        let end = HookEvent::SubagentStopped {
            last_message: None,
            transcript_path: None,
        };
        hook(end, t0 + 14 * MIN);
        assert!(!is_busy(&w.core, &w.agent, t0 + 14 * MIN));
    }

    #[test]
    fn chip_appears_after_two_seconds_with_its_label() {
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::SubagentStarted,
            t0,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 1_000, &mut rec);
        assert!(shown(&w).is_empty(), "hidden for the first 2 s");
        tick(&w.core, &w.projects, t0 + 2_500, &mut rec);
        let s = shown(&w);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].label.as_deref(), Some("Review the branch"));
        assert!(s[0].running);
        assert_eq!(rec.0.last().unwrap().len(), 1);
    }

    #[test]
    fn foreground_subagents_are_not_listed() {
        let w = world();
        write_meta(&w, "f1", FG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("f1"),
            &HookEvent::SubagentStarted,
            t0,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 5_000, &mut rec);
        assert!(shown(&w).is_empty());
    }

    #[test]
    fn running_background_agents_on_disk_are_found_without_hooks() {
        let w = world();
        write_meta(&w, "d1", BG);
        write_meta(
            &w,
            "d2",
            r#"{"description":"done one","requestShape":"background","finished":true}"#,
        );
        let t0 = real_now();
        let mut rec = Rec::default();
        tick(&w.core, &w.projects, t0, &mut rec);
        tick(&w.core, &w.projects, t0 + 3_000, &mut rec);
        let s = shown(&w);
        assert_eq!(
            s.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
            ["d1"],
            "finished-on-disk agents are not resurrected"
        );
    }

    #[test]
    fn stop_hook_marks_done_and_caps_the_last_message() {
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::SubagentStarted,
            t0,
            &mut rec,
        );
        let long = "x".repeat(2000);
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::SubagentStopped {
                last_message: Some(long),
                transcript_path: Some("/p/a.jsonl".into()),
            },
            t0 + 3_000,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_500, &mut rec);
        let s = shown(&w);
        assert!(!s[0].running);
        assert_eq!(s[0].last_message.as_ref().unwrap().chars().count(), 500);
    }

    #[test]
    fn stop_before_start_still_makes_a_finished_chip() {
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::SubagentStopped {
                last_message: None,
                transcript_path: None,
            },
            t0,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_000, &mut rec);
        assert!(!shown(&w)[0].running);
    }

    #[test]
    fn tool_events_track_the_current_tool() {
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::ToolStarting {
                tool_name: "Bash".into(),
            },
            t0,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_000, &mut rec);
        assert_eq!(shown(&w)[0].last_tool.as_deref(), Some("Bash"));
    }

    #[test]
    fn an_agent_with_no_finished_flag_and_no_writes_for_120s_is_done() {
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::SubagentStarted,
            t0,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_000, &mut rec);
        assert!(shown(&w)[0].running);
        tick(&w.core, &w.projects, t0 + 130_000, &mut rec);
        assert!(!shown(&w)[0].running, "abandoned: treated as finished");
    }

    const SEC: u64 = 1_000;
    const MIN: u64 = 60 * SEC;

    fn hook(w: &World, id: &str, e: HookEvent, at: u64) {
        apply_event(&w.core, &w.agent, &sref(id), &e, at, &mut Rec::default());
    }
    fn look(w: &World, at: u64) {
        tick(&w.core, &w.projects, at, &mut Rec::default());
    }
    fn tool() -> HookEvent {
        HookEvent::ToolStarting {
            tool_name: "Bash".into(),
        }
    }
    /// One background subagent that started at the returned time and went silent.
    fn silent_world() -> (World, u64) {
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        hook(&w, "a1", HookEvent::SubagentStarted, t0);
        look(&w, t0 + 121 * SEC);
        (w, t0)
    }

    #[test]
    fn silent_subagent_stays_shown() {
        let (w, t0) = silent_world();
        let s = shown(&w);
        assert_eq!(s.len(), 1);
        assert!(!s[0].running);
        assert!(s[0].stale_done);
        assert!(!has_running(&w.core, &w.agent, t0 + 121 * SEC));
        assert_eq!(serde_json::to_value(&s[0]).unwrap()["silent"], true);
    }

    #[test]
    fn silent_subagent_goes_after_ten_minutes() {
        let (w, t0) = silent_world();
        look(&w, t0 + 590 * SEC);
        assert_eq!(shown(&w).len(), 1);
        look(&w, t0 + 602 * SEC);
        assert!(shown(&w).is_empty());
        let map = w.core.subagents.lock().unwrap();
        assert!(map[&w.agent].all.is_empty());
        assert!(map[&w.agent].dismissed.contains("a1"));
    }

    #[test]
    fn silent_with_open_tool_stays_two_hours() {
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        hook(&w, "a1", tool(), t0);
        look(&w, t0 + 3 * MIN);
        look(&w, t0 + 60 * MIN);
        assert_eq!(shown(&w).len(), 1);
        look(&w, t0 + 121 * MIN);
        assert!(shown(&w).is_empty());
    }

    #[test]
    fn finish_after_silence_is_not_silent() {
        let (w, t0) = silent_world();
        let end = HookEvent::SubagentStopped {
            last_message: None,
            transcript_path: None,
        };
        hook(&w, "a1", end, t0 + 3 * MIN);
        assert!(!shown(&w)[0].stale_done, "stopped");

        let (w, t0) = silent_world();
        write_meta(&w, "a1", r#"{"requestShape":"background","finished":true}"#);
        look(&w, t0 + 3 * MIN);
        assert!(!shown(&w)[0].stale_done, "finished on disk");
    }

    #[test]
    fn lead_activity_keeps_silent_ones() {
        let (w, t0) = silent_world();
        let lead = |at| lead_activity(&w.core, &w.agent, &tool(), at, &mut Rec::default());
        lead(t0 + 3 * MIN);
        assert_eq!(shown(&w).len(), 1);
        // One the lead moved past never keeps the lead busy, shown or not.
        hook(&w, "a1", tool(), t0 + 4 * MIN);
        look(&w, t0 + 7 * MIN);
        assert!(is_busy(&w.core, &w.agent, t0 + 7 * MIN));
        lead(t0 + 8 * MIN);
        assert_eq!(shown(&w).len(), 1);
        assert!(!is_busy(&w.core, &w.agent, t0 + 8 * MIN));
        // Once it really finishes, it clears like any other.
        let end = HookEvent::SubagentStopped {
            last_message: None,
            transcript_path: None,
        };
        hook(&w, "a1", end, t0 + 9 * MIN);
        lead(t0 + 10 * MIN);
        assert!(shown(&w).is_empty());
    }

    #[test]
    fn late_hook_revives_a_removed_one() {
        let (w, t0) = silent_world();
        look(&w, t0 + 11 * MIN);
        assert!(shown(&w).is_empty());
        hook(&w, "a1", HookEvent::ToolFinished, t0 + 12 * MIN);
        look(&w, t0 + 12 * MIN + 3 * SEC);
        assert!(shown(&w)[0].running);
    }

    #[test]
    fn finished_chips_clear_on_the_leads_next_own_event_but_running_ones_stay() {
        let w = world();
        write_meta(&w, "run", BG);
        write_meta(&w, "fin", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        for id in ["run", "fin"] {
            apply_event(
                &w.core,
                &w.agent,
                &sref(id),
                &HookEvent::SubagentStarted,
                t0,
                &mut rec,
            );
        }
        apply_event(
            &w.core,
            &w.agent,
            &sref("fin"),
            &HookEvent::SubagentStopped {
                last_message: None,
                transcript_path: None,
            },
            t0 + 3_000,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_500, &mut rec);
        assert_eq!(shown(&w).len(), 2);
        // The subagents' own tool events are not "the lead did something".
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::ToolStarting {
                tool_name: "Bash".into(),
            },
            t0 + 4_000,
            &mut rec,
        );
        assert_eq!(shown(&w).len(), 1);
        assert_eq!(shown(&w)[0].id, "run");
        // Lead events that are not a prompt or tool start do not clear.
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::Stopped { last_message: None },
            t0 + 5_000,
            &mut rec,
        );
        assert_eq!(shown(&w).len(), 1);
    }

    #[test]
    fn a_stale_done_agent_comes_back_when_it_acts_again_but_a_stopped_one_does_not() {
        let w = world();
        write_meta(&w, "slow", BG);
        write_meta(&w, "stopped", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        for id in ["slow", "stopped"] {
            apply_event(
                &w.core,
                &w.agent,
                &sref(id),
                &HookEvent::SubagentStarted,
                t0,
                &mut rec,
            );
        }
        apply_event(
            &w.core,
            &w.agent,
            &sref("stopped"),
            &HookEvent::SubagentStopped {
                last_message: None,
                transcript_path: None,
            },
            t0 + 1_000,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 130_000, &mut rec);
        let running = |id: &str| shown(&w).iter().find(|s| s.id == id).map(|s| s.running);
        assert_eq!(
            running("slow"),
            Some(false),
            "no activity for 120 s: done (a long tool call)"
        );
        apply_event(
            &w.core,
            &w.agent,
            &sref("slow"),
            &HookEvent::ToolFinished,
            t0 + 131_000,
            &mut rec,
        );
        apply_event(
            &w.core,
            &w.agent,
            &sref("stopped"),
            &HookEvent::ToolFinished,
            t0 + 131_000,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 132_000, &mut rec);
        assert_eq!(running("slow"), Some(true), "it was only slow");
        assert_eq!(
            running("stopped"),
            Some(false),
            "a late event after SubagentStop must not revive it"
        );
    }

    #[test]
    fn a_dismissed_chip_is_not_rediscovered_from_disk() {
        let w = world();
        write_meta(&w, "a1", BG); // meta has no `finished` yet
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::SubagentStarted,
            t0,
            &mut rec,
        );
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::SubagentStopped {
                last_message: None,
                transcript_path: None,
            },
            t0 + 3_000,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_500, &mut rec);
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::PromptSubmitted,
            t0 + 4_000,
            &mut rec,
        );
        assert!(shown(&w).is_empty());
        tick(&w.core, &w.projects, t0 + 6_000, &mut rec);
        tick(&w.core, &w.projects, t0 + 9_000, &mut rec);
        assert!(
            shown(&w).is_empty(),
            "the finished agent must not reappear as running"
        );
    }

    #[test]
    fn a_task_notification_wake_up_does_not_clear_done_chips_but_a_real_prompt_does() {
        let w = world();
        write_meta(&w, "fin", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("fin"),
            &HookEvent::SubagentStarted,
            t0,
            &mut rec,
        );
        apply_event(
            &w.core,
            &w.agent,
            &sref("fin"),
            &HookEvent::SubagentStopped {
                last_message: None,
                transcript_path: None,
            },
            t0 + 3_000,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_500, &mut rec);
        assert_eq!(shown(&w).len(), 1);
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::TaskNotification,
            t0 + 10_000,
            &mut rec,
        );
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::ToolStarting {
                tool_name: "Read".into(),
            },
            t0 + 11_000,
            &mut rec,
        );
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::Stopped { last_message: None },
            t0 + 12_000,
            &mut rec,
        );
        assert_eq!(
            shown(&w).len(),
            1,
            "synthetic wake-up turn keeps the done chip"
        );
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::PromptSubmitted,
            t0 + 20_000,
            &mut rec,
        );
        assert!(shown(&w).is_empty());
    }

    #[test]
    fn a_finished_chip_clears_when_the_lead_finishes_a_turn_after_it_but_not_one_that_ended_just_before(
    ) {
        let w = world();
        write_meta(&w, "fin", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("fin"),
            &HookEvent::SubagentStarted,
            t0,
            &mut rec,
        );
        apply_event(
            &w.core,
            &w.agent,
            &sref("fin"),
            &HookEvent::SubagentStopped {
                last_message: None,
                transcript_path: None,
            },
            t0 + 3_000,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_100, &mut rec);
        assert_eq!(shown(&w).len(), 1);
        // The lead's Stop right at the finish is the turn that was already ending.
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::Stopped { last_message: None },
            t0 + 3_200,
            &mut rec,
        );
        assert_eq!(shown(&w).len(), 1);
        // The lead answered the result and stopped: nothing left to show.
        lead_activity(
            &w.core,
            &w.agent,
            &HookEvent::Stopped { last_message: None },
            t0 + 9_000,
            &mut rec,
        );
        assert!(shown(&w).is_empty());
    }

    #[test]
    fn tick_clears_when_the_agent_stops_or_its_session_changes() {
        let w = world();
        write_meta(&w, "a1", BG);
        let t0 = real_now();
        let mut rec = Rec::default();
        apply_event(
            &w.core,
            &w.agent,
            &sref("a1"),
            &HookEvent::SubagentStarted,
            t0,
            &mut rec,
        );
        tick(&w.core, &w.projects, t0 + 3_000, &mut rec);
        assert_eq!(shown(&w).len(), 1);
        w.core
            .store
            .lock()
            .unwrap()
            .agent_mut(&AgentId(w.agent.clone()))
            .unwrap()
            .claude_session_id = Some("new".into());
        tick(&w.core, &w.projects, t0 + 4_000, &mut rec);
        assert!(shown(&w).is_empty());
        assert!(rec.0.last().unwrap().is_empty());
        let _ = (&w.dir, Path::new(""));
    }
}
