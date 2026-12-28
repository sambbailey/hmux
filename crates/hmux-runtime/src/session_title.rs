//! Names a Claude Code terminal tab after its session's title, which Claude
//! Code writes into the session file. (Chat tabs get theirs from the adapter.)

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hmux_core::hook_event::{HookEvent, HookMessage};
use hmux_core::ids::AgentId;
use hmux_core::store::AgentKind;

use crate::app_state::{lock, CoreState};
use crate::hooks_runtime::EventSink;

/// How much of the end of a session file is read. Claude Code writes the title
/// again as the session goes on, so a recent copy is near the end.
const TAIL: u64 = 1024 * 1024;

/// The last title in session `session`'s file under `projects`: one set with
/// `/rename`, else the one Claude generated.
pub fn read_title(projects: &Path, session: &str) -> Option<String> {
    let mut file = std::fs::File::open(session_file(projects, session)?).ok()?;
    let from = file.metadata().ok()?.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut generated = None;
    // From the end; a line cut at either edge does not parse and is skipped.
    for line in text.lines().rev().filter(|l| l.contains("-title\"")) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let title = |key: &str| v[key].as_str().map(str::to_string);
        match v["type"].as_str() {
            Some("custom-title") => {
                if let Some(t) = title("customTitle") {
                    return Some(t);
                }
            }
            Some("ai-title") if generated.is_none() => generated = title("aiTitle"),
            _ => {}
        }
    }
    generated
}

/// `<projects>/*/<session>.jsonl` if it is a real file inside `projects`.
fn session_file(projects: &Path, session: &str) -> Option<PathBuf> {
    if !crate::subagent_transcript::safe_name(session) {
        return None;
    }
    let root = projects.canonicalize().ok()?;
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .filter_map(|p| {
            let file = p.path().join(format!("{session}.jsonl"));
            file.canonicalize().ok()
        })
        .find(|p| p.starts_with(&root) && p.is_file())
}

/// The session a `/clear` sent to a chat tab at `since` started. The adapter
/// keeps reporting the old one, `session`, so it is looked for beside that:
/// the first file made since then that opens with a `/clear`.
pub fn cleared_session(projects: &Path, session: &str, since: SystemTime) -> Option<String> {
    // Some file systems stamp files with a clock a tick behind.
    let since = since - Duration::from_millis(20);
    std::fs::read_dir(session_file(projects, session)?.parent()?)
        .ok()?
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.created().ok()?, e.path())))
        .filter(|(made, p)| {
            *made >= since && p.extension().is_some_and(|x| x == "jsonl") && opens_with_clear(p)
        })
        .min()
        .and_then(|(_, p)| Some(p.file_stem()?.to_str()?.to_string()))
}

fn opens_with_clear(file: &Path) -> bool {
    let mut head = Vec::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(64 * 1024).read_to_end(&mut head))
        .is_ok()
        && String::from_utf8_lossy(&head).contains("<command-name>/clear</command-name>")
}

/// Whether [`on_hook`] has anything to do for `event`.
pub fn wants(event: &HookEvent) -> bool {
    match event {
        HookEvent::Stopped { .. } => true,
        HookEvent::SessionEnded { reason } => reason == "clear",
        _ => false,
    }
}

/// A turn's end names the tab after its session; `/clear` takes the name back.
/// Hooks of subagents and of teammates in other panes are not the tab's own.
pub fn on_hook(core: &CoreState, projects: &Path, msg: &HookMessage, sink: &mut impl EventSink) {
    if !wants(&msg.event) || msg.sub.is_some() {
        return;
    }
    let session = {
        let store = lock(&core.store);
        let Some(a) = store
            .agent(&AgentId(msg.agent_id.clone()))
            .filter(|a| a.kind == AgentKind::Claude && a.default_name.is_some())
        else {
            return;
        };
        if matches!((&a.lead_pane, &msg.pane), (Some(lead), Some(pane)) if lead != pane) {
            return;
        }
        a.claude_session_id.clone()
    };
    // The file is read without the store lock held.
    let name = if matches!(msg.event, HookEvent::SessionEnded { .. }) {
        core.reset_auto_name(&msg.agent_id)
    } else {
        session
            .and_then(|s| read_title(projects, &s))
            .and_then(|t| core.auto_name_agent(&msg.agent_id, &t))
    };
    if let Some(name) = name {
        sink.agent_renamed(&msg.agent_id, &name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::{Banner, Notifier};
    use hmux_core::hook_event::SubRef;
    use hmux_core::paths::Paths;
    use hmux_core::status::Status;
    use hmux_core::store::Store;

    struct No;
    impl Notifier for No {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    #[derive(Default)]
    struct Renames(Vec<(String, String)>);
    impl EventSink for Renames {
        fn agent_status(&mut self, _: &str, _: Status, _: bool) {}
        fn agent_renamed(&mut self, agent_id: &str, name: &str) {
            self.0.push((agent_id.into(), name.into()));
        }
    }

    const FILLER: &str = "{\"type\":\"user\",\"message\":\"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"}\n";

    fn ai(title: &str) -> String {
        format!("{{\"type\":\"ai-title\",\"aiTitle\":\"{title}\",\"sessionId\":\"s\"}}\n")
    }
    fn custom(title: &str) -> String {
        format!("{{\"type\":\"custom-title\",\"customTitle\":\"{title}\",\"sessionId\":\"s\"}}\n")
    }

    /// A projects dir whose session "s" holds `text`.
    fn projects(text: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("-p")).unwrap();
        std::fs::write(d.path().join("-p/s.jsonl"), text).unwrap();
        d
    }
    fn title_of(text: &str) -> Option<String> {
        read_title(projects(text).path(), "s")
    }

    #[test]
    fn reads_the_last_title() {
        let text = [&ai("Fix login"), FILLER, &ai("Fix logout"), FILLER].concat();
        assert_eq!(title_of(&text).as_deref(), Some("Fix logout"));
    }

    #[test]
    fn a_rename_beats_a_generated_title() {
        let text = custom("mine") + &ai("Fix login");
        assert_eq!(title_of(&text).as_deref(), Some("mine"));
    }

    #[test]
    fn skips_a_half_written_last_line() {
        let text = ai("Fix login") + "{\"type\":\"ai-title\",\"aiTi";
        assert_eq!(title_of(&text).as_deref(), Some("Fix login"));
    }

    #[test]
    fn no_file_or_no_title_is_none() {
        assert_eq!(title_of(FILLER), None);
        assert_eq!(read_title(projects("").path(), "other"), None);
        assert_eq!(read_title(Path::new("/nonexistent"), "s"), None);
    }

    #[test]
    fn reads_only_the_end_of_a_big_file() {
        let filler = FILLER.repeat(3 * 1024 * 1024 / FILLER.len());
        let last = title_of(&(filler.clone() + &ai("Fix login")));
        assert_eq!(last.as_deref(), Some("Fix login"));
        assert_eq!(title_of(&(ai("Fix login") + &filler)), None);
    }

    #[test]
    fn refuses_a_session_id_with_a_path() {
        let d = projects(&ai("Fix login"));
        std::fs::write(d.path().join("x.jsonl"), ai("Outside")).unwrap();
        assert_eq!(read_title(d.path(), "../x"), None);
    }

    #[test]
    fn finds_the_session_a_clear_started() {
        const CLEAR: &str = "{\"message\":{\"content\":\"<command-name>/clear</command-name>\"}}\n";
        let d = projects(FILLER);
        let write = |name: &str, text: &str| {
            std::fs::write(d.path().join("-p").join(name), text).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(60));
        };
        write("earlier.jsonl", CLEAR);
        let since = SystemTime::now();
        assert_eq!(cleared_session(d.path(), "s", since), None);
        write("another-tab.jsonl", FILLER);
        write("mine.jsonl", CLEAR);
        write("later.jsonl", CLEAR);
        let found = cleared_session(d.path(), "s", since);
        assert_eq!(found.as_deref(), Some("mine"));
    }

    struct Fx {
        _dir: tempfile::TempDir,
        projects: tempfile::TempDir,
        core: CoreState,
        id: String,
        sink: Renames,
    }

    fn fx(kind: AgentKind) -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let id = store.add_agent(&ws, None, kind).unwrap();
        let a = store.agent_mut(&id).unwrap();
        a.claude_session_id = Some("s".into());
        a.lead_pane = Some("%1".into());
        Fx {
            core: CoreState::new(store, paths, Box::new(No)),
            projects: projects(&ai("Fix login")),
            _dir: dir,
            id: id.0,
            sink: Renames::default(),
        }
    }

    impl Fx {
        fn msg(&self, event: HookEvent) -> HookMessage {
            HookMessage {
                agent_id: self.id.clone(),
                event,
                ts_ms: 1,
                pane: Some("%1".into()),
                sub: None,
                origin: None,
            }
        }
        fn hook(&mut self, msg: HookMessage) {
            on_hook(&self.core, self.projects.path(), &msg, &mut self.sink);
        }
        fn stop(&mut self) {
            self.hook(self.msg(stopped()));
        }
    }

    fn stopped() -> HookEvent {
        HookEvent::Stopped { last_message: None }
    }
    fn cleared() -> HookEvent {
        HookEvent::SessionEnded {
            reason: "clear".into(),
        }
    }

    #[test]
    fn stop_names_the_tab() {
        let mut f = fx(AgentKind::Claude);
        f.stop();
        assert_eq!(f.sink.0, [(f.id.clone(), "Fix login".to_string())]);
        f.stop();
        assert_eq!(f.sink.0.len(), 1, "the same title is not announced again");
    }

    #[test]
    fn a_plain_terminal_keeps_its_name() {
        let mut f = fx(AgentKind::Shell);
        f.stop();
        assert!(f.sink.0.is_empty());
    }

    #[test]
    fn others_in_the_tab_do_not_name_it() {
        let mut f = fx(AgentKind::Claude);
        f.hook(HookMessage {
            sub: Some(SubRef {
                id: "a1".into(),
                agent_type: "general-purpose".into(),
            }),
            ..f.msg(stopped())
        });
        f.hook(HookMessage {
            pane: Some("%2".into()),
            ..f.msg(stopped())
        });
        assert!(f.sink.0.is_empty());
    }

    #[test]
    fn clear_restores_the_default() {
        let mut f = fx(AgentKind::Claude);
        f.stop();
        f.hook(HookMessage {
            pane: Some("%2".into()),
            ..f.msg(cleared())
        });
        f.hook(f.msg(HookEvent::SessionEnded {
            reason: "other".into(),
        }));
        assert_eq!(f.sink.0.len(), 1, "a teammate's clear, or Claude exiting");
        f.hook(f.msg(cleared()));
        assert_eq!(f.sink.0[1], (f.id.clone(), "agent 1".to_string()));
    }
}
