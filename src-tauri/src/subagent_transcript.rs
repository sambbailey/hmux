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
/// Longest text kept per block.
const MAX_TEXT: usize = 2000;
/// Record types that carry whole prompts or tool schemas: skipped unparsed.
const HEAVY: [&[u8]; 3] = [b"{\"type\":\"api-request", b"{\"type\":\"data-flow", b"{\"type\":\"attachment"];

/// One piece of a subagent transcript. Tool calls and their results are
/// separate blocks: the window pairs them by `tool_use_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    /// The job the subagent was given (the first user text of the file).
    Prompt { text: String },
    Thinking { text: String },
    Text { text: String },
    ToolUse { id: String, name: String, arg: String, ts_ms: Option<u64> },
    ToolResult { tool_use_id: String, is_error: bool, summary: String, text: String, ts_ms: Option<u64> },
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

/// A user text: the first of the file is the prompt, later ones plain text.
fn user_text(t: &str, first: &mut bool, out: &mut Vec<Block>) {
    if t.is_empty() {
        return;
    }
    let text = clip(t);
    out.push(if std::mem::take(first) { Block::Prompt { text } } else { Block::Text { text } });
}

fn blocks_of(line: &[u8], first: &mut bool) -> Vec<Block> {
    if HEAVY.iter().any(|h| line.starts_with(h)) || line.len() > MAX_LINE {
        return vec![];
    }
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { return vec![] };
    let content = v.get("message").and_then(|m| m.get("content"));
    let mut out = vec![];
    match v.get("type").and_then(|t| t.as_str()) {
        Some("user") => match content {
            Some(serde_json::Value::String(t)) => user_text(t, first, &mut out),
            Some(serde_json::Value::Array(items)) => {
                for it in items {
                    match it.get("type").and_then(|t| t.as_str()) {
                        Some("tool_result") => out.push(Block::ToolResult {
                            tool_use_id: it.get("tool_use_id").and_then(|i| i.as_str()).unwrap_or("").to_string(),
                            is_error: it.get("is_error").and_then(|e| e.as_bool()).unwrap_or(false),
                            summary: String::new(),
                            text: clip(&text_of(it.get("content").unwrap_or(&serde_json::Value::Null))),
                            ts_ms: None,
                        }),
                        Some("text") => {
                            if let Some(t) = it.get("text").and_then(|t| t.as_str()) {
                                user_text(t, first, &mut out);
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
                        if let Some(t) = it.get("text").and_then(|t| t.as_str()).filter(|t| !t.trim().is_empty()) {
                            out.push(Block::Text { text: clip(t) });
                        }
                    }
                    Some("thinking") => {
                        if let Some(t) = it.get("thinking").and_then(|t| t.as_str()).filter(|t| !t.trim().is_empty()) {
                            out.push(Block::Thinking { text: clip(t) });
                        }
                    }
                    Some("tool_use") => out.push(Block::ToolUse {
                        id: it.get("id").and_then(|i| i.as_str()).unwrap_or("").to_string(),
                        name: it.get("name").and_then(|n| n.as_str()).unwrap_or("tool").to_string(),
                        arg: String::new(),
                        ts_ms: None,
                    }),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

/// Blocks of complete lines from byte `from` on, at most `max_blocks` (the
/// offset then stops right after the line that filled them), and the offset
/// to continue from. An unfinished last line is left for the next call. A
/// read from byte 0 makes the first user text the prompt.
pub fn read_blocks(path: &Path, from: u64, max_blocks: usize) -> (Vec<Block>, u64) {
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
    let mut first = from == 0;
    let mut blocks = Vec::new();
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
        let mut was_first = first;
        let new_blocks = blocks_of(line, &mut was_first);
        if !blocks.is_empty() && blocks.len() + new_blocks.len() > max_blocks {
            break;
        }
        first = was_first;
        blocks.extend(new_blocks);
        pos += nl + 1;
        if blocks.len() >= max_blocks {
            break;
        }
    }
    (blocks, from + pos as u64)
}

fn safe_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Debug, Clone, Serialize)]
pub struct Chunk {
    pub blocks: Vec<Block>,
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

    const SHORT: &str = include_str!("../testdata/subagent/short.jsonl");
    const TOOL_ERROR: &str = include_str!("../testdata/subagent/tool_error.jsonl");
    const PARALLEL: &str = include_str!("../testdata/subagent/parallel_tools.jsonl");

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
    fn write_raw(dir: &std::path::Path, content: &str) -> std::path::PathBuf {
        let p = dir.join("agent-a1.jsonl");
        std::fs::write(&p, content).unwrap();
        p
    }
    fn user(text: &str) -> String {
        serde_json::json!({"type":"user","message":{"role":"user","content":text}}).to_string()
    }
    fn assistant(items: serde_json::Value) -> String {
        serde_json::json!({"type":"assistant","message":{"role":"assistant","content":items}}).to_string()
    }
    /// `kind` of each block, to compare whole sequences.
    fn kinds(blocks: &[Block]) -> Vec<&'static str> {
        blocks
            .iter()
            .map(|b| match b {
                Block::Prompt { .. } => "prompt",
                Block::Thinking { .. } => "thinking",
                Block::Text { .. } => "text",
                Block::ToolUse { .. } => "tool_use",
                Block::ToolResult { .. } => "tool_result",
            })
            .collect()
    }

    #[test]
    fn short_fixture_yields_prompt_then_text_and_tools() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), SHORT);
        let (blocks, off) = read_blocks(&p, 0, 100);
        assert_eq!(
            kinds(&blocks),
            [
                "prompt", "text", "text", "thinking", "tool_use", "tool_result", "thinking", "tool_use", "tool_result",
                "thinking", "tool_use", "tool_result"
            ]
        );
        assert!(matches!(&blocks[0], Block::Prompt { text } if text.starts_with("<scrubbed")));
        assert!(matches!(&blocks[4], Block::ToolUse { name, id, .. } if name == "Read" && id.ends_with("uZpZyK")));
        assert!(matches!(&blocks[5], Block::ToolResult { tool_use_id, is_error: false, .. } if tool_use_id.ends_with("uZpZyK")));
        assert_eq!(off, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn a_later_read_does_not_make_a_new_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let first = user("first");
        let p = write(dir.path(), &[first.clone(), user("second")], None);
        let (blocks, _) = read_blocks(&p, first.len() as u64 + 1, 100);
        assert_eq!(kinds(&blocks), ["text"], "a read that starts mid-file never invents a prompt");
    }

    #[test]
    fn tool_error_fixture_marks_the_result_as_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), TOOL_ERROR);
        let (blocks, _) = read_blocks(&p, 0, 100);
        assert_eq!(kinds(&blocks), ["prompt", "text", "tool_use", "tool_result", "tool_use", "tool_result", "text"]);
        assert!(matches!(&blocks[3], Block::ToolResult { is_error: false, text, .. } if text.starts_with("File created")));
        assert!(matches!(&blocks[5], Block::ToolResult { is_error: true, .. }));
        assert!(matches!(&blocks[6], Block::Text { text } if text == "[Request interrupted by user]"));
    }

    #[test]
    fn parallel_tools_fixture_emits_each_tool_use_before_its_result() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), PARALLEL);
        let (blocks, _) = read_blocks(&p, 0, 100);
        assert_eq!(
            kinds(&blocks),
            ["prompt", "tool_use", "tool_result", "tool_use", "tool_use", "tool_result", "tool_result", "thinking", "text"]
        );
        let mut seen = std::collections::HashSet::new();
        for b in &blocks {
            match b {
                Block::ToolUse { id, .. } => {
                    seen.insert(id.clone());
                }
                Block::ToolResult { tool_use_id, .. } => assert!(seen.contains(tool_use_id), "result {tool_use_id} before its call"),
                _ => {}
            }
        }
    }

    #[test]
    fn thinking_with_empty_text_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(
            dir.path(),
            &[
                user("go"),
                assistant(serde_json::json!([{"type":"thinking","thinking":"","signature":"abc"}])),
                assistant(serde_json::json!([{"type":"thinking","thinking":"hmm"}])),
            ],
            None,
        );
        let (blocks, _) = read_blocks(&p, 0, 100);
        assert_eq!(blocks, [Block::Prompt { text: "go".into() }, Block::Thinking { text: "hmm".into() }]);
    }

    #[test]
    fn unknown_record_types_and_shapes_are_skipped_not_fatal() {
        let dir = tempfile::tempdir().unwrap();
        let lines = vec![
            r#"{"type":"api-request-blob","data":"AAAA"}"#.to_string(),
            r#"{"type":"summary","summary":"x"}"#.to_string(),
            r#"{"type":"user","message":{"content":42}}"#.to_string(),
            r#"{"type":"user"}"#.to_string(),
            assistant(serde_json::json!([{"type":"mystery","x":1}, {"type":"text","text":"ok"}])),
        ];
        let p = write(dir.path(), &lines, None);
        let (blocks, off) = read_blocks(&p, 0, 100);
        assert_eq!(blocks, [Block::Text { text: "ok".into() }]);
        assert_eq!(off, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn blocks_serialize_with_a_snake_case_kind_tag() {
        let v = serde_json::to_value(Block::ToolUse { id: "t1".into(), name: "Bash".into(), arg: String::new(), ts_ms: None }).unwrap();
        assert_eq!(v["kind"], "tool_use");
        assert_eq!(v["id"], "t1");
        assert!(v["ts_ms"].is_null());
        let v = serde_json::to_value(Block::ToolResult {
            tool_use_id: "t1".into(),
            is_error: true,
            summary: String::new(),
            text: "x".into(),
            ts_ms: None,
        })
        .unwrap();
        assert_eq!(v["kind"], "tool_result");
        assert_eq!(v["tool_use_id"], "t1");
        assert_eq!(v["is_error"], true);
    }

    #[test]
    fn a_partial_last_line_is_left_for_the_next_read() {
        let dir = tempfile::tempdir().unwrap();
        let full = user("first");
        let second = user("second");
        let (head, tail) = second.split_at(second.len() / 2);
        let p = write(dir.path(), &[full.clone()], Some(head));
        let (blocks, off) = read_blocks(&p, 0, 100);
        assert_eq!(blocks.len(), 1);
        assert_eq!(off, full.len() as u64 + 1, "stops before the unfinished line");
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        writeln!(f, "{tail}").unwrap();
        let (b2, off2) = read_blocks(&p, off, 100);
        assert_eq!(b2, [Block::Text { text: "second".into() }]);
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
        let (blocks, off) = read_blocks(&p, 0, 100);
        let texts: Vec<&str> = blocks
            .iter()
            .filter_map(|b| match b {
                Block::Prompt { text } | Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"ok"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.len() > 5000));
        assert_eq!(off, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn max_blocks_caps_and_the_offset_resumes_after_the_last_returned_block() {
        let dir = tempfile::tempdir().unwrap();
        let lines: Vec<String> = (0..10).map(|i| user(&format!("m{i}"))).collect();
        let p = write(dir.path(), &lines, None);
        let (blocks, off) = read_blocks(&p, 0, 4);
        assert_eq!(blocks.len(), 4);
        let (rest, _) = read_blocks(&p, off, 100);
        assert_eq!(rest.first(), Some(&Block::Text { text: "m4".into() }));
        assert_eq!(rest.len(), 6);
    }

    #[test]
    fn long_texts_are_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), &[user(&"y".repeat(5_000))], None);
        let (blocks, _) = read_blocks(&p, 0, 10);
        let Block::Prompt { text } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(text.chars().count(), 2000);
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
