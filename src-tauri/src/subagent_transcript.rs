//! Read-only view of a background subagent's transcript
//! (`~/.claude/projects/<proj>/<session>/subagents/agent-<id>.jsonl`).
//! Transcript text is returned to the window only: never logged.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Longest line parsed; bigger ones (whole prompts, blobs) are skipped.
const MAX_LINE: usize = 64 * 1024;
/// Most bytes read per call.
const CHUNK: u64 = 4 * 1024 * 1024;
/// Longest text kept per row.
const MAX_TEXT: usize = 2000;
/// Record types that carry whole prompts or tool schemas: skipped unparsed.
const HEAVY: [&[u8]; 3] = [b"{\"type\":\"api-request", b"{\"type\":\"data-flow", b"{\"type\":\"attachment"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// `user`, `assistant`, `tool_use` or `tool_result`.
    pub kind: String,
    pub text: String,
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_TEXT).collect()
}

fn text_of(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|x| x.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn tool_summary(name: &str, input: &serde_json::Value) -> String {
    let arg = ["command", "file_path", "path", "pattern", "query", "url", "description", "prompt"]
        .iter()
        .find_map(|k| input.get(*k).and_then(|v| v.as_str()))
        .unwrap_or("");
    if arg.is_empty() { name.to_string() } else { format!("{name}: {arg}") }
}

fn rows_of(line: &[u8]) -> Vec<Row> {
    if HEAVY.iter().any(|h| line.starts_with(h)) || line.len() > MAX_LINE {
        return vec![];
    }
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { return vec![] };
    let content = v.get("message").and_then(|m| m.get("content"));
    let mut out = vec![];
    match v.get("type").and_then(|t| t.as_str()) {
        Some("user") => match content {
            Some(serde_json::Value::String(t)) if !t.is_empty() => out.push(Row { kind: "user".into(), text: clip(t) }),
            Some(serde_json::Value::Array(items)) => {
                for it in items {
                    match it.get("type").and_then(|t| t.as_str()) {
                        Some("tool_result") => {
                            let t = text_of(it.get("content").unwrap_or(&serde_json::Value::Null));
                            out.push(Row { kind: "tool_result".into(), text: clip(&t) });
                        }
                        Some("text") => {
                            if let Some(t) = it.get("text").and_then(|t| t.as_str()) {
                                out.push(Row { kind: "user".into(), text: clip(t) });
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        },
        Some("assistant") => {
            for it in content.and_then(|c| c.as_array()).into_iter().flatten() {
                match it.get("type").and_then(|t| t.as_str()) {
                    Some("text") => {
                        if let Some(t) = it.get("text").and_then(|t| t.as_str()) {
                            out.push(Row { kind: "assistant".into(), text: clip(t) });
                        }
                    }
                    Some("tool_use") => {
                        let name = it.get("name").and_then(|n| n.as_str()).unwrap_or("tool");
                        let input = it.get("input").unwrap_or(&serde_json::Value::Null);
                        out.push(Row { kind: "tool_use".into(), text: clip(&tool_summary(name, input)) });
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

/// Rows of complete lines from byte `from` on, at most `max_rows` (the offset
/// then stops right after the line that filled them), and the offset to
/// continue from. An unfinished last line is left for the next call.
pub fn read_rows(path: &Path, from: u64, max_rows: usize) -> (Vec<Row>, u64) {
    let Ok(mut f) = std::fs::File::open(path) else { return (vec![], from) };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = from.min(len);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return (vec![], from);
    }
    let mut buf = Vec::new();
    if f.take(CHUNK).read_to_end(&mut buf).is_err() {
        return (vec![], from);
    }
    let mut rows = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let Some(nl) = buf[pos..].iter().position(|b| *b == b'\n') else {
            // No newline: unfinished, unless the chunk is full (one giant line): skip it.
            if buf.len() as u64 >= CHUNK {
                pos = buf.len();
            }
            break;
        };
        let line = &buf[pos..pos + nl];
        let new_rows = rows_of(line);
        if !rows.is_empty() && rows.len() + new_rows.len() > max_rows {
            break;
        }
        rows.extend(new_rows);
        pos += nl + 1;
        if rows.len() >= max_rows {
            break;
        }
    }
    (rows, from + pos as u64)
}

fn safe_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Debug, Clone, Serialize)]
pub struct Chunk {
    pub rows: Vec<Row>,
    /// Byte offset to pass back for the next call.
    pub offset: u64,
}

/// The transcript path of subagent `sub_id` of lead `agent_id`, only for a
/// subagent hmux is tracking (never a path from the UI).
pub fn resolve(
    core: &crate::app_state::CoreState,
    projects: &Path,
    agent_id: &str,
    sub_id: &str,
) -> Result<PathBuf, String> {
    let tracked = crate::app_state::lock(&core.subagents)
        .get(agent_id)
        .is_some_and(|l| l.all.iter().any(|s| s.id == sub_id));
    if !tracked {
        return Err("not a subagent of this agent".into());
    }
    let session = crate::app_state::lock(&core.store)
        .agent(&hmux_core::ids::AgentId(agent_id.to_string()))
        .and_then(|a| a.claude_session_id.clone())
        .ok_or("the agent has no Claude session yet")?;
    transcript_path(projects, &session, sub_id).ok_or_else(|| "transcript not found".to_string())
}

/// `<projects>/*/<session>/subagents/agent-<id>.jsonl` if it is a real file
/// inside `projects` (names are validated and symlinks that leave it refused).
pub fn transcript_path(projects: &Path, session: &str, sub_id: &str) -> Option<PathBuf> {
    if !safe_name(session) || !safe_name(sub_id) {
        return None;
    }
    let root = projects.canonicalize().ok()?;
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|p| p.path().join(session).join("subagents").join(format!("agent-{sub_id}.jsonl")))
        .filter_map(|p| p.canonicalize().ok())
        .find(|p| p.starts_with(&root) && p.is_file())
}

#[cfg(test)]
mod resolve_tests {
    use super::*;
    use crate::notify::{Banner, Notifier};
    use crate::subagents_runtime::{LeadSubs, Subagent};
    use hmux_core::paths::Paths;
    use hmux_core::store::{AgentKind, Store};

    struct No;
    impl Notifier for No {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    #[test]
    fn resolve_only_accepts_tracked_subagents_of_that_lead() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("W", dir.path()).unwrap().0;
        let id = store.add_agent(&ws, Some("lead"), AgentKind::Claude).unwrap();
        store.agent_mut(&id).unwrap().claude_session_id = Some("sess".into());
        let core = crate::app_state::CoreState::new(store, paths, Box::new(No));
        let projects = dir.path().join("projects");
        let sd = projects.join("p").join("sess").join("subagents");
        std::fs::create_dir_all(&sd).unwrap();
        std::fs::write(sd.join("agent-a1.jsonl"), "{}\n").unwrap();
        std::fs::write(sd.join("agent-a2.jsonl"), "{}\n").unwrap();
        let sa = |id: &str| Subagent {
            id: id.into(), agent_type: "t".into(), label: None, started_ms: 0, running: true, last_tool: None,
            last_message: None, background: true, last_activity_ms: 0, finished_ms: None, transcript: None, stale_done: false,
        };
        core.subagents.lock().unwrap().insert(id.0.clone(), LeadSubs { session: "sess".into(), all: vec![sa("a1")], shown: vec![], ..Default::default() });
        assert!(resolve(&core, &projects, &id.0, "a1").is_ok());
        assert!(resolve(&core, &projects, &id.0, "a2").is_err(), "on disk but not tracked");
        assert!(resolve(&core, &projects, "other", "a1").is_err(), "not this lead's");
        assert!(resolve(&core, &projects, &id.0, "../x").is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write(dir: &std::path::Path, lines: &[String], partial: Option<&str>) -> std::path::PathBuf {
        let p = dir.join("agent-a1.jsonl");
        let mut f = std::fs::File::create(&p).unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
        if let Some(t) = partial {
            write!(f, "{t}").unwrap();
        }
        p
    }

    fn user(text: &str) -> String {
        serde_json::json!({"type":"user","message":{"role":"user","content":text}}).to_string()
    }
    fn assistant(items: serde_json::Value) -> String {
        serde_json::json!({"type":"assistant","message":{"role":"assistant","content":items}}).to_string()
    }

    #[test]
    fn rows_keep_messages_and_tool_calls_and_skip_heavy_record_types() {
        let dir = tempfile::tempdir().unwrap();
        let lines = vec![
            r#"{"type":"api-request-blob","data":"AAAA"}"#.to_string(),
            user("Review the branch"),
            r#"{"type":"data-flow-records","x":1}"#.to_string(),
            r#"{"type":"attachment","attachment":{"x":1}}"#.to_string(),
            assistant(serde_json::json!([
                {"type":"thinking","thinking":"hmm"},
                {"type":"text","text":"Looking now"},
                {"type":"tool_use","name":"Bash","input":{"command":"ls -la"}}
            ])),
            serde_json::json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"file.txt"}]}}).to_string(),
        ];
        let p = write(dir.path(), &lines, None);
        let (rows, off) = read_rows(&p, 0, 100);
        let got: Vec<(&str, &str)> = rows.iter().map(|r| (r.kind.as_str(), r.text.as_str())).collect();
        assert_eq!(
            got,
            [
                ("user", "Review the branch"),
                ("assistant", "Looking now"),
                ("tool_use", "Bash: ls -la"),
                ("tool_result", "file.txt"),
            ]
        );
        assert_eq!(off, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn a_partial_last_line_is_left_for_the_next_read() {
        let dir = tempfile::tempdir().unwrap();
        let full = user("first");
        let second = user("second");
        let (head, tail) = second.split_at(second.len() / 2);
        let p = write(dir.path(), &[full.clone()], Some(head));
        let (rows, off) = read_rows(&p, 0, 100);
        assert_eq!(rows.len(), 1);
        assert_eq!(off, full.len() as u64 + 1, "stops before the unfinished line");
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        writeln!(f, "{tail}").unwrap();
        let (rows2, off2) = read_rows(&p, off, 100);
        assert_eq!(rows2.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["second"]);
        assert_eq!(off2, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn oversized_lines_garbage_and_invalid_utf8_are_skipped_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let huge = user(&"x".repeat(100_000));
        let p = dir.path().join("agent-a1.jsonl");
        let mut f = std::fs::File::create(&p).unwrap();
        writeln!(f, "{huge}").unwrap();
        writeln!(f, "not json at all").unwrap();
        f.write_all(b"{\"type\":\"user\",\"message\":{\"content\":\"bad \xff\xfe byte\"}}\n").unwrap();
        writeln!(f, "{}", user("ok")).unwrap();
        drop(f);
        let (rows, off) = read_rows(&p, 0, 100);
        let texts: Vec<_> = rows.iter().map(|r| r.text.as_str()).collect();
        assert!(texts.contains(&"ok"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.len() > 5000));
        assert_eq!(off, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn max_rows_caps_and_the_offset_resumes_after_the_last_returned_row() {
        let dir = tempfile::tempdir().unwrap();
        let lines: Vec<String> = (0..10).map(|i| user(&format!("m{i}"))).collect();
        let p = write(dir.path(), &lines, None);
        let (rows, off) = read_rows(&p, 0, 4);
        assert_eq!(rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["m0", "m1", "m2", "m3"]);
        let (rest, _) = read_rows(&p, off, 100);
        assert_eq!(rest.first().unwrap().text, "m4");
        assert_eq!(rest.len(), 6);
    }

    #[test]
    fn long_texts_are_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), &[user(&"y".repeat(5_000))], None);
        let (rows, _) = read_rows(&p, 0, 10);
        assert_eq!(rows[0].text.chars().count(), 2000);
    }

    #[test]
    fn transcript_path_only_resolves_real_files_inside_the_projects_dir() {
        let dir = tempfile::tempdir().unwrap();
        let projects = dir.path().join("projects");
        let sd = projects.join("p1").join("sess").join("subagents");
        std::fs::create_dir_all(&sd).unwrap();
        std::fs::write(sd.join("agent-a1.jsonl"), "{}\n").unwrap();
        std::fs::write(dir.path().join("secret.jsonl"), "{}\n").unwrap();
        assert!(transcript_path(&projects, "sess", "a1").is_some());
        assert!(transcript_path(&projects, "sess", "nope").is_none());
        assert!(transcript_path(&projects, "sess", "../../../secret").is_none(), "traversal");
        assert!(transcript_path(&projects, "../sess", "a1").is_none());
        assert!(transcript_path(&projects, "sess", "").is_none());
        // A symlink pointing outside is refused.
        std::os::unix::fs::symlink(dir.path().join("secret.jsonl"), sd.join("agent-evil.jsonl")).unwrap();
        assert!(transcript_path(&projects, "sess", "evil").is_none());
    }
}
