//! Read-only view of a background subagent's transcript
//! (`~/.claude/projects/<proj>/<session>/subagents/agent-<id>.jsonl`).
//! Transcript text is returned to the window only: never logged.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Serialize;

mod iso;

/// Longest line parsed; bigger ones (whole prompts, blobs) are skipped, except
/// tool results, which are read for their id only (`oversized_result`).
const MAX_LINE: usize = 64 * 1024;
/// Most bytes read per call.
const CHUNK: u64 = 4 * 1024 * 1024;
/// Longest text kept per block.
pub const MAX_TEXT: usize = 2000;
/// Room for a whole `ask_agent` message (4,000 characters at most) and who it is for.
const ASK_MAX: usize = 4_200;
/// Record types that carry whole prompts or tool schemas: skipped unparsed.
const HEAVY: [&[u8]; 3] = [
    b"{\"type\":\"api-request",
    b"{\"type\":\"data-flow",
    b"{\"type\":\"attachment",
];

/// One piece of a subagent transcript. Tool calls and their results are
/// separate blocks: the window pairs them by `tool_use_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    /// The job the subagent was given (the first user text of the file).
    Prompt {
        text: String,
    },
    Thinking {
        text: String,
    },
    Text {
        text: String,
    },
    /// A note the lead of a Claude tab was told about its subagents (see
    /// `acp_runtime::notes`); shown as a muted line, not as the owner's prompt.
    Note {
        text: String,
    },
    ToolUse {
        id: String,
        name: String,
        arg: String,
        ts_ms: Option<u64>,
    },
    ToolResult {
        tool_use_id: String,
        is_error: bool,
        summary: String,
        text: String,
        ts_ms: Option<u64>,
    },
}

/// What one read saw, for the status line: the first and last record
/// timestamps, output tokens (each API message once) and tool calls.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub first_ts_ms: Option<u64>,
    pub last_ts_ms: Option<u64>,
    pub out_tokens: u64,
    pub tool_count: u64,
}

/// What a record adds to `Stats`.
#[derive(Default)]
struct LineInfo {
    ts_ms: Option<u64>,
    /// `(message id, output tokens)`: one API message spans several records.
    usage: Option<(String, u64)>,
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
    out.push(if std::mem::take(first) {
        Block::Prompt { text }
    } else {
        Block::Text { text }
    });
}

/// Longest one-line result summary, in characters.
const SUMMARY_MAX: usize = 80;
/// Longest tool argument shown on a call line, in characters.
const ARG_MAX: usize = 200;
/// Arguments worth showing, most telling first.
const ARG_KEYS: [&str; 8] = [
    "command",
    "file_path",
    "path",
    "pattern",
    "query",
    "url",
    "description",
    "prompt",
];

fn clip_to(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn first_line(s: &str) -> &str {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

fn count(n: u64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The telling argument of a call: the pattern or query in quotes, else the
/// command, path or url as is. Empty when the input has none.
pub fn arg_summary(name: &str, input: &serde_json::Value) -> String {
    if name == "mcp__hmux__ask_agent" {
        // Who, then the whole message: the chat shows it as one (hmux refuses long ones).
        let get = |k: &str| input.get(k).and_then(|v| v.as_str());
        if let (Some(who), Some(text)) = (get("agent"), get("text")) {
            return clip_to(&format!("{who}\n{text}"), ASK_MAX);
        }
    }
    if let Some(arg) = name
        .strip_prefix("mcp__hmux__")
        .and_then(|tool| team_arg(tool, input))
    {
        return clip_to(&arg, ASK_MAX);
    }
    let Some(arg) = ARG_KEYS
        .iter()
        .find_map(|k| input.get(*k).and_then(|v| v.as_str()))
    else {
        return String::new();
    };
    let quoted = matches!(name, "WebSearch" | "Grep");
    clip_to(
        &if quoted {
            format!("\"{arg}\"")
        } else {
            arg.to_string()
        },
        ARG_MAX,
    )
}

/// What the lead's chat needs of its calls about teammates, one part a line
/// (`transcript-view.ts` splits them); `None` for any other call.
fn team_arg(tool: &str, input: &serde_json::Value) -> Option<String> {
    let get = |k: &str| input.get(k).and_then(|v| v.as_str());
    match tool {
        "spawn_agent" if input.get("teammate").and_then(|v| v.as_bool()) == Some(true) => {
            Some(format!(
                "teammate\n{}\n{}\n{}",
                get("name").unwrap_or_default(),
                get("job").unwrap_or_default(),
                get("prompt")?
            ))
        }
        "message_agent" => Some(format!("{}\n{}", get("agent")?, get("text")?)),
        "team_message" => Some(format!("{}\n{}", get("to")?, get("text")?)),
        "stop_agent" => get("agent").map(str::to_string),
        _ => None,
    }
}

/// One line for a result, like `Did 1 search in 5s` or `Read 120 lines`.
/// `tool_use_result` is the record's structured result and can be any shape.
pub fn result_summary(
    name: &str,
    tool_use_result: &serde_json::Value,
    content: &str,
    is_error: bool,
    ms: Option<u64>,
) -> String {
    let line = first_line(content);
    if is_error {
        return if line.is_empty() {
            "Error".into()
        } else {
            format!("Error: {}", clip_to(line, SUMMARY_MAX))
        };
    }
    if line.is_empty() {
        return "No output".into();
    }
    match name {
        "WebSearch" => match ms {
            Some(ms) => format!("Did 1 search in {}s", (ms + 500) / 1000),
            None => "Did 1 search".into(),
        },
        "Read" => {
            let n = tool_use_result
                .get("file")
                .and_then(|f| f.get("numLines"))
                .and_then(|n| n.as_u64())
                .unwrap_or_else(|| content.lines().count() as u64);
            format!("Read {}", count(n, "line"))
        }
        _ => match tool_use_result.get("filenames").and_then(|f| f.as_array()) {
            Some(files) => format!("Found {}", count(files.len() as u64, "file")),
            None => clip_to(line, SUMMARY_MAX),
        },
    }
}

/// Names of the calls seen so far, so a result can say which tool it is for.
/// A result whose call is in an earlier read (a slow tool) is found by
/// scanning the file for it.
struct Names<'a> {
    path: &'a Path,
    map: std::collections::HashMap<String, Call>,
}

#[derive(Clone, Default)]
struct Call {
    name: String,
    ts_ms: Option<u64>,
}

impl Names<'_> {
    fn call_of(&mut self, id: &str) -> Call {
        if id.is_empty() {
            return Call::default();
        }
        if let Some(c) = self.map.get(id) {
            return c.clone();
        }
        let c = find_call(self.path, id).unwrap_or_default();
        self.map.insert(id.to_string(), c.clone());
        c
    }
}

/// The tool call `id` (name and start time), from the first assistant record
/// of the file that holds it.
fn find_call(path: &Path, id: &str) -> Option<Call> {
    use std::io::{BufRead, BufReader};
    if id.is_empty() {
        return None;
    }
    let mut r = BufReader::new(std::fs::File::open(path).ok()?);
    let mut line = Vec::new();
    loop {
        line.clear();
        if r.read_until(b'\n', &mut line).ok()? == 0 {
            return None;
        }
        if line.len() > MAX_LINE
            || HEAVY.iter().any(|h| line.starts_with(h))
            || !line.windows(id.len()).any(|w| w == id.as_bytes())
        {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&line) else {
            continue;
        };
        let items = v
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(|c| c.as_array());
        for it in items.into_iter().flatten() {
            if it.get("type").and_then(|t| t.as_str()) == Some("tool_use")
                && it.get("id").and_then(|i| i.as_str()) == Some(id)
            {
                let name = it.get("name").and_then(|n| n.as_str())?.to_string();
                let ts_ms = v
                    .get("timestamp")
                    .and_then(|t| t.as_str())
                    .and_then(iso::parse_iso_ms);
                return Some(Call { name, ts_ms });
            }
        }
    }
}

/// Text after the last `pattern` up to the next quote.
fn quoted_after<'a>(line: &'a [u8], pattern: &[u8]) -> Option<&'a str> {
    let at = line.windows(pattern.len()).rposition(|w| w == pattern)? + pattern.len();
    let end = line[at..].iter().position(|b| *b == b'"')?;
    std::str::from_utf8(&line[at..at + end]).ok()
}

/// A tool result over `MAX_LINE` (a whole file read, say) is not parsed, but
/// its call must still resolve: pick the id, the error flag and the time out
/// of the bytes and say the output was too large to show.
fn oversized_result(line: &[u8]) -> (Vec<Block>, LineInfo) {
    let has = |pat: &[u8]| line.windows(pat.len()).any(|w| w == pat);
    if !line.starts_with(b"{\"") || !has(b"\"type\":\"tool_result\"") {
        return (vec![], LineInfo::default());
    }
    let id = quoted_after(line, b"\"tool_use_id\":\"").unwrap_or("");
    let is_error = has(b"\"is_error\":true");
    let ts_ms = quoted_after(line, b"\"timestamp\":\"").and_then(iso::parse_iso_ms);
    let summary = if is_error {
        "Error: output too large to show"
    } else {
        "Output too large to show"
    };
    let block = Block::ToolResult {
        tool_use_id: id.to_string(),
        is_error,
        summary: summary.into(),
        text: String::new(),
        ts_ms,
    };
    (vec![block], LineInfo { ts_ms, usage: None })
}

fn blocks_of(line: &[u8], first: &mut bool, names: &mut Names) -> (Vec<Block>, LineInfo) {
    if HEAVY.iter().any(|h| line.starts_with(h)) {
        return (vec![], LineInfo::default());
    }
    if line.len() > MAX_LINE {
        return oversized_result(line);
    }
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else {
        return (vec![], LineInfo::default());
    };
    let ts_ms = v
        .get("timestamp")
        .and_then(|t| t.as_str())
        .and_then(iso::parse_iso_ms);
    let mut info = LineInfo::default();
    let content = v.get("message").and_then(|m| m.get("content"));
    let mut out = vec![];
    match v.get("type").and_then(|t| t.as_str()) {
        Some("user") => match content {
            Some(serde_json::Value::String(t)) => user_text(t, first, &mut out),
            Some(serde_json::Value::Array(items)) => {
                for it in items {
                    match it.get("type").and_then(|t| t.as_str()) {
                        Some("tool_result") => {
                            let id = it.get("tool_use_id").and_then(|i| i.as_str()).unwrap_or("");
                            let is_error = it
                                .get("is_error")
                                .and_then(|e| e.as_bool())
                                .unwrap_or(false);
                            let full =
                                text_of(it.get("content").unwrap_or(&serde_json::Value::Null));
                            let tur = v.get("toolUseResult").unwrap_or(&serde_json::Value::Null);
                            let call = names.call_of(id);
                            let ms = ts_ms
                                .zip(call.ts_ms)
                                .and_then(|(end, start)| end.checked_sub(start));
                            out.push(Block::ToolResult {
                                tool_use_id: id.to_string(),
                                is_error,
                                summary: result_summary(&call.name, tur, &full, is_error, ms),
                                text: clip(&full),
                                ts_ms,
                            });
                        }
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
            let m = v.get("message");
            let tokens = m
                .and_then(|m| m.get("usage"))
                .and_then(|u| u.get("output_tokens"))
                .and_then(|t| t.as_u64());
            if let (Some(id), Some(t)) =
                (m.and_then(|m| m.get("id")).and_then(|i| i.as_str()), tokens)
            {
                info.usage = Some((id.to_string(), t));
            }
            for it in content.and_then(|c| c.as_array()).into_iter().flatten() {
                match it.get("type").and_then(|t| t.as_str()) {
                    Some("text") => {
                        if let Some(t) = it
                            .get("text")
                            .and_then(|t| t.as_str())
                            .filter(|t| !t.trim().is_empty())
                        {
                            out.push(Block::Text { text: clip(t) });
                        }
                    }
                    Some("thinking") => {
                        if let Some(t) = it
                            .get("thinking")
                            .and_then(|t| t.as_str())
                            .filter(|t| !t.trim().is_empty())
                        {
                            out.push(Block::Thinking { text: clip(t) });
                        }
                    }
                    Some("tool_use") => {
                        let id = it
                            .get("id")
                            .and_then(|i| i.as_str())
                            .unwrap_or("")
                            .to_string();
                        let name = it
                            .get("name")
                            .and_then(|n| n.as_str())
                            .unwrap_or("tool")
                            .to_string();
                        let arg =
                            arg_summary(&name, it.get("input").unwrap_or(&serde_json::Value::Null));
                        names.map.insert(
                            id.clone(),
                            Call {
                                name: name.clone(),
                                ts_ms,
                            },
                        );
                        out.push(Block::ToolUse {
                            id,
                            name,
                            arg,
                            ts_ms,
                        });
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    (out, LineInfo { ts_ms, ..info })
}

/// Blocks and `Stats` of complete lines from byte `from` on, at most `max_blocks` (the
/// offset then stops right after the line that filled them), and the offset
/// to continue from. An unfinished last line is left for the next call. A
/// read from byte 0 makes the first user text the prompt.
pub fn read_blocks(path: &Path, from: u64, max_blocks: usize) -> (Vec<Block>, Stats, u64) {
    let Ok(mut f) = std::fs::File::open(path) else {
        return (vec![], Stats::default(), from);
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = from.min(len);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return (vec![], Stats::default(), from);
    }
    let mut buf = Vec::new();
    if f.take(CHUNK).read_to_end(&mut buf).is_err() {
        return (vec![], Stats::default(), from);
    }
    let mut first = from == 0;
    let mut names = Names {
        path,
        map: Default::default(),
    };
    let mut blocks = Vec::new();
    let mut stats = Stats::default();
    let mut tokens: std::collections::HashMap<String, u64> = Default::default();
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
        let (new_blocks, info) = blocks_of(line, &mut was_first, &mut names);
        if !blocks.is_empty() && blocks.len() + new_blocks.len() > max_blocks {
            break;
        }
        // Only a consumed line counts: one cut by `max_blocks` is read again next time.
        first = was_first;
        if let Some(t) = info.ts_ms {
            stats.first_ts_ms = Some(stats.first_ts_ms.map_or(t, |f| f.min(t)));
            stats.last_ts_ms = Some(stats.last_ts_ms.map_or(t, |l| l.max(t)));
        }
        if let Some((id, t)) = info.usage {
            let e = tokens.entry(id).or_insert(0);
            *e = (*e).max(t);
        }
        stats.tool_count += new_blocks
            .iter()
            .filter(|b| matches!(b, Block::ToolUse { .. }))
            .count() as u64;
        blocks.extend(new_blocks);
        pos += nl + 1;
        if blocks.len() >= max_blocks {
            break;
        }
    }
    stats.out_tokens = tokens.values().sum();
    (blocks, stats, from + pos as u64)
}

pub(crate) fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Debug, Clone, Serialize)]
pub struct Chunk {
    pub blocks: Vec<Block>,
    pub stats: Stats,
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
        .map(|p| {
            p.path()
                .join(session)
                .join("subagents")
                .join(format!("agent-{sub_id}.jsonl"))
        })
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
        let id = store
            .add_agent(&ws, Some("lead"), AgentKind::Claude)
            .unwrap();
        store.agent_mut(&id).unwrap().claude_session_id = Some("sess".into());
        let core = crate::app_state::CoreState::new(store, paths, Box::new(No));
        let projects = dir.path().join("projects");
        let sd = projects.join("p").join("sess").join("subagents");
        std::fs::create_dir_all(&sd).unwrap();
        std::fs::write(sd.join("agent-a1.jsonl"), "{}\n").unwrap();
        std::fs::write(sd.join("agent-a2.jsonl"), "{}\n").unwrap();
        let sa = |id: &str| Subagent {
            id: id.into(),
            agent_type: "t".into(),
            label: None,
            started_ms: 0,
            running: true,
            last_tool: None,
            last_message: None,
            background: true,
            last_activity_ms: 0,
            finished_ms: None,
            transcript: None,
            stale_done: false,
            lead_moved_on: false,
            needs_you: false,
            open_tools: 0,
        };
        core.subagents.lock().unwrap().insert(
            id.0.clone(),
            LeadSubs {
                session: "sess".into(),
                all: vec![sa("a1")],
                shown: vec![],
                ..Default::default()
            },
        );
        assert!(resolve(&core, &projects, &id.0, "a1").is_ok());
        assert!(
            resolve(&core, &projects, &id.0, "a2").is_err(),
            "on disk but not tracked"
        );
        assert!(
            resolve(&core, &projects, "other", "a1").is_err(),
            "not this lead's"
        );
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
        serde_json::json!({"type":"assistant","message":{"role":"assistant","content":items}})
            .to_string()
    }
    /// `kind` of each block, to compare whole sequences.
    fn kinds(blocks: &[Block]) -> Vec<&'static str> {
        blocks
            .iter()
            .map(|b| match b {
                Block::Prompt { .. } => "prompt",
                Block::Thinking { .. } => "thinking",
                Block::Text { .. } => "text",
                Block::Note { .. } => "note",
                Block::ToolUse { .. } => "tool_use",
                Block::ToolResult { .. } => "tool_result",
            })
            .collect()
    }

    #[test]
    fn short_fixture_yields_prompt_then_text_and_tools() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), SHORT);
        let (blocks, _, off) = read_blocks(&p, 0, 100);
        assert_eq!(
            kinds(&blocks),
            [
                "prompt",
                "text",
                "text",
                "thinking",
                "tool_use",
                "tool_result",
                "thinking",
                "tool_use",
                "tool_result",
                "thinking",
                "tool_use",
                "tool_result"
            ]
        );
        assert!(matches!(&blocks[0], Block::Prompt { text } if text.starts_with("<scrubbed")));
        assert!(
            matches!(&blocks[4], Block::ToolUse { name, id, .. } if name == "Read" && id.ends_with("uZpZyK"))
        );
        assert!(
            matches!(&blocks[5], Block::ToolResult { tool_use_id, is_error: false, .. } if tool_use_id.ends_with("uZpZyK"))
        );
        assert_eq!(off, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn a_later_read_does_not_make_a_new_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let first = user("first");
        let p = write(dir.path(), &[first.clone(), user("second")], None);
        let (blocks, _, _) = read_blocks(&p, first.len() as u64 + 1, 100);
        assert_eq!(
            kinds(&blocks),
            ["text"],
            "a read that starts mid-file never invents a prompt"
        );
    }

    #[test]
    fn tool_error_fixture_marks_the_result_as_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), TOOL_ERROR);
        let (blocks, _, _) = read_blocks(&p, 0, 100);
        assert_eq!(
            kinds(&blocks),
            [
                "prompt",
                "text",
                "tool_use",
                "tool_result",
                "tool_use",
                "tool_result",
                "text"
            ]
        );
        assert!(
            matches!(&blocks[3], Block::ToolResult { is_error: false, text, .. } if text.starts_with("File created"))
        );
        assert!(matches!(
            &blocks[5],
            Block::ToolResult { is_error: true, .. }
        ));
        assert!(
            matches!(&blocks[6], Block::Text { text } if text == "[Request interrupted by user]")
        );
    }

    #[test]
    fn parallel_tools_fixture_emits_each_tool_use_before_its_result() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), PARALLEL);
        let (blocks, _, _) = read_blocks(&p, 0, 100);
        assert_eq!(
            kinds(&blocks),
            [
                "prompt",
                "tool_use",
                "tool_result",
                "tool_use",
                "tool_use",
                "tool_result",
                "tool_result",
                "thinking",
                "text"
            ]
        );
        let mut seen = std::collections::HashSet::new();
        for b in &blocks {
            match b {
                Block::ToolUse { id, .. } => {
                    seen.insert(id.clone());
                }
                Block::ToolResult { tool_use_id, .. } => assert!(
                    seen.contains(tool_use_id),
                    "result {tool_use_id} before its call"
                ),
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
        let (blocks, _, _) = read_blocks(&p, 0, 100);
        assert_eq!(
            blocks,
            [
                Block::Prompt { text: "go".into() },
                Block::Thinking { text: "hmm".into() }
            ]
        );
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
        let (blocks, _, off) = read_blocks(&p, 0, 100);
        assert_eq!(blocks, [Block::Text { text: "ok".into() }]);
        assert_eq!(off, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn blocks_serialize_with_a_snake_case_kind_tag() {
        let v = serde_json::to_value(Block::ToolUse {
            id: "t1".into(),
            name: "Bash".into(),
            arg: String::new(),
            ts_ms: None,
        })
        .unwrap();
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
    fn arg_summary_picks_the_telling_argument_per_tool() {
        let j = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        assert_eq!(arg_summary("Bash", &j(r#"{"command":"ls -la"}"#)), "ls -la");
        assert_eq!(arg_summary("WebSearch", &j(r#"{"query":"x"}"#)), "\"x\"");
        assert_eq!(
            arg_summary("Read", &j(r#"{"file_path":"/a/b.rs"}"#)),
            "/a/b.rs"
        );
        assert_eq!(arg_summary("Grep", &j(r#"{"pattern":"foo"}"#)), "\"foo\"");
        assert_eq!(
            arg_summary("Mystery", &j(r#"{"path":"/p","prompt":"q"}"#)),
            "/p",
            "first of the known keys"
        );
        assert_eq!(arg_summary("Mystery", &j(r#"{"other":1}"#)), "");
        assert_eq!(arg_summary("Mystery", &serde_json::Value::Null), "");
    }

    /// The chat shows the whole message on a click (`transcript-view.ts` splits it).
    #[test]
    fn arg_summary_of_ask_agent_is_who_and_the_whole_message() {
        let text = format!("first\n{}", "x".repeat(3000));
        let input = serde_json::json!({"agent": "Codex", "text": text});
        assert_eq!(
            arg_summary("mcp__hmux__ask_agent", &input),
            format!("Codex\n{text}")
        );
    }

    #[test]
    fn arg_summary_of_team_calls_is_what_the_chat_needs() {
        let arg = |tool: &str, input: serde_json::Value| {
            arg_summary(&format!("mcp__hmux__{tool}"), &input)
        };
        assert_eq!(
            arg(
                "spawn_agent",
                serde_json::json!({"teammate": true, "name": "api", "job": "backend", "prompt": "go\nnow"})
            ),
            "teammate\napi\nbackend\ngo\nnow"
        );
        assert_eq!(
            arg(
                "spawn_agent",
                serde_json::json!({"teammate": true, "prompt": "go"})
            ),
            "teammate\n\n\ngo"
        );
        assert_eq!(
            arg(
                "spawn_agent",
                serde_json::json!({"name": "api", "prompt": "go"})
            ),
            "go"
        );
        assert_eq!(
            arg(
                "message_agent",
                serde_json::json!({"agent": "api", "text": "hi\nthere"})
            ),
            "api\nhi\nthere"
        );
        assert_eq!(
            arg(
                "team_message",
                serde_json::json!({"to": "lead", "text": "hi"})
            ),
            "lead\nhi"
        );
        assert_eq!(
            arg("stop_agent", serde_json::json!({"agent": "api"})),
            "api"
        );
        let long = "x".repeat(10_000);
        assert_eq!(
            arg(
                "message_agent",
                serde_json::json!({"agent": "a", "text": long})
            )
            .chars()
            .count(),
            ASK_MAX
        );
    }

    #[test]
    fn result_summary_gives_one_line_per_tool() {
        let null = serde_json::Value::Null;
        let j = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        assert_eq!(
            result_summary("WebSearch", &null, "hits", false, Some(5000)),
            "Did 1 search in 5s"
        );
        assert_eq!(
            result_summary("WebSearch", &null, "hits", false, None),
            "Did 1 search"
        );
        assert_eq!(
            result_summary("Read", &j(r#"{"file":{"numLines":120}}"#), "x", false, None),
            "Read 120 lines"
        );
        assert_eq!(
            result_summary("Read", &j(r#"{"file":{"numLines":1}}"#), "x", false, None),
            "Read 1 line"
        );
        assert_eq!(
            result_summary("Read", &null, "a\nb\nc", false, None),
            "Read 3 lines"
        );
        assert_eq!(
            result_summary(
                "Bash",
                &j(r#"{"stdout":"ok"}"#),
                "\n\nfirst line\nsecond",
                false,
                None
            ),
            "first line"
        );
        assert_eq!(
            result_summary("Bash", &null, &"z".repeat(300), false, None)
                .chars()
                .count(),
            80
        );
        assert_eq!(
            result_summary(
                "Grep",
                &j(r#"{"filenames":["a","b","c","d"]}"#),
                "a\nb\nc\nd",
                false,
                None
            ),
            "Found 4 files"
        );
        assert_eq!(
            result_summary("Glob", &j(r#"{"filenames":["a"]}"#), "a", false, None),
            "Found 1 file"
        );
        assert_eq!(
            result_summary("Bash", &null, "boom\ntrace", true, None),
            "Error: boom"
        );
        assert_eq!(result_summary("Bash", &null, "", true, None), "Error");
        assert_eq!(
            result_summary("Bash", &null, "   \n", false, None),
            "No output"
        );
    }

    #[test]
    fn result_summary_never_panics_on_unexpected_shapes() {
        let j = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap();
        for tur in [
            serde_json::Value::Null,
            j(r#""a bare string""#),
            j("[1,2,3]"),
            j(r#"{"file":"nope"}"#),
            j(r#"{"file":{"numLines":"x"}}"#),
            j(r#"{"filenames":"nope"}"#),
        ] {
            for name in ["Read", "Grep", "WebSearch", "Bash", "Mystery"] {
                let s = result_summary(name, &tur, "line one\nline two", false, None);
                assert!(!s.is_empty(), "{name} {tur}");
            }
        }
    }

    #[test]
    fn read_blocks_fills_args_and_summaries_from_the_record() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), SHORT);
        let (blocks, _, _) = read_blocks(&p, 0, 100);
        assert!(
            matches!(&blocks[4], Block::ToolUse { arg, .. } if arg.starts_with("/Users/test/Developer/Remux"))
        );
        assert!(
            matches!(&blocks[5], Block::ToolResult { summary, .. } if summary == "Read 362 lines")
        );
        assert!(
            matches!(&blocks[7], Block::ToolUse { name, arg, .. } if name == "Bash" && arg == "<scrubbed 652 chars>")
        );
        assert!(
            matches!(&blocks[8], Block::ToolResult { summary, text, .. } if summary == "<scrubbed 5691 chars>" && text == "<scrubbed 5691 chars>")
        );
    }

    #[test]
    fn a_result_in_a_later_read_still_finds_its_tool_name() {
        let dir = tempfile::tempdir().unwrap();
        let lines = vec![
            user("go"),
            assistant(serde_json::json!([{"type":"tool_use","id":"r1","name":"Read","input":{"file_path":"/f"}}])),
            serde_json::json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"r1","content":"x"}]},
                "toolUseResult":{"file":{"numLines":120}}})
            .to_string(),
        ];
        let p = write(dir.path(), &lines, None);
        let (first, _, off) = read_blocks(&p, 0, 2);
        assert_eq!(kinds(&first), ["prompt", "tool_use"]);
        let (rest, _, _) = read_blocks(&p, off, 100);
        assert!(
            matches!(&rest[0], Block::ToolResult { summary, .. } if summary == "Read 120 lines"),
            "{rest:?}"
        );
    }

    /// A record with a timestamp, and optionally an API message id and usage.
    fn stamped(
        kind: &str,
        ts: &str,
        msg_id: Option<&str>,
        tokens: u64,
        items: serde_json::Value,
    ) -> String {
        let mut message = serde_json::json!({"role": kind, "content": items});
        if let Some(id) = msg_id {
            message["id"] = id.into();
            message["usage"] = serde_json::json!({"output_tokens": tokens});
        }
        serde_json::json!({"type": kind, "timestamp": ts, "message": message}).to_string()
    }

    #[test]
    fn stats_of_the_short_fixture_count_each_api_message_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), SHORT);
        let (_, stats, _) = read_blocks(&p, 0, 100);
        assert!(stats.first_ts_ms.unwrap() <= stats.last_ts_ms.unwrap());
        assert_eq!(
            stats.out_tokens,
            170 + 11887 + 7414,
            "thinking + tool_use records of one message share usage"
        );
        assert_eq!(stats.tool_count, 3);
    }

    #[test]
    fn stats_of_the_parallel_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), PARALLEL);
        let (_, stats, _) = read_blocks(&p, 0, 100);
        assert_eq!(stats.out_tokens, 913 + 1996);
        assert_eq!(stats.tool_count, 3);
    }

    #[test]
    fn a_file_without_timestamps_has_empty_stats() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(
            dir.path(),
            &[
                user("x"),
                assistant(serde_json::json!([{"type":"text","text":"y"}])),
            ],
            None,
        );
        let (_, stats, _) = read_blocks(&p, 0, 100);
        assert_eq!(stats, Stats::default());
    }

    #[test]
    fn blocks_carry_their_record_timestamps() {
        let dir = tempfile::tempdir().unwrap();
        let p = write_raw(dir.path(), SHORT);
        let (blocks, _, _) = read_blocks(&p, 0, 100);
        assert!(matches!(&blocks[4], Block::ToolUse { ts_ms: Some(_), .. }));
        assert!(matches!(
            &blocks[5],
            Block::ToolResult { ts_ms: Some(_), .. }
        ));
    }

    #[test]
    fn a_search_result_reports_how_long_its_call_took() {
        let dir = tempfile::tempdir().unwrap();
        let call = stamped(
            "assistant",
            "2026-11-30T14:52:08.000Z",
            Some("m1"),
            5,
            serde_json::json!([{"type":"tool_use","id":"w1","name":"WebSearch","input":{"query":"q"}}]),
        );
        let result = stamped(
            "user",
            "2026-11-30T14:52:13.000Z",
            None,
            0,
            serde_json::json!([{"type":"tool_result","tool_use_id":"w1","content":"hits"}]),
        );
        let p = write(dir.path(), &[user("go"), call, result], None);
        let (blocks, _, _) = read_blocks(&p, 0, 100);
        assert!(
            matches!(&blocks[2], Block::ToolResult { summary, .. } if summary == "Did 1 search in 5s"),
            "{blocks:?}"
        );
    }

    #[test]
    fn a_line_cut_by_max_blocks_is_counted_once_across_reads() {
        let dir = tempfile::tempdir().unwrap();
        let lines = vec![
            stamped(
                "user",
                "2026-11-30T14:00:01.000Z",
                None,
                0,
                serde_json::json!([{"type":"text","text":"go"}]),
            ),
            stamped(
                "assistant",
                "2026-11-30T14:00:02.000Z",
                Some("mA"),
                10,
                serde_json::json!([{"type":"text","text":"a"}]),
            ),
            stamped(
                "assistant",
                "2026-11-30T14:00:03.000Z",
                Some("mB"),
                20,
                serde_json::json!([{"type":"text","text":"b"}]),
            ),
        ];
        let p = write(dir.path(), &lines, None);
        let (first, s1, off) = read_blocks(&p, 0, 2);
        assert_eq!(first.len(), 2);
        assert_eq!(s1.out_tokens, 10);
        assert_eq!(s1.last_ts_ms, iso::parse_iso_ms("2026-11-30T14:00:02.000Z"));
        let (rest, s2, _) = read_blocks(&p, off, 100);
        assert_eq!(rest.len(), 1);
        assert_eq!(s2.out_tokens, 20);
        assert_eq!(
            s2.first_ts_ms,
            iso::parse_iso_ms("2026-11-30T14:00:03.000Z")
        );
    }

    #[test]
    fn a_tool_result_without_an_id_does_not_panic() {
        let dir = tempfile::tempdir().unwrap();
        let lines = vec![
            user("go"),
            assistant(serde_json::json!([{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}])),
            serde_json::json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"x"}]}}).to_string(),
        ];
        let p = write(dir.path(), &lines, None);
        let (blocks, _, _) = read_blocks(&p, 0, 100);
        assert_eq!(kinds(&blocks), ["prompt", "tool_use", "tool_result"]);
        assert!(
            matches!(&blocks[2], Block::ToolResult { tool_use_id, .. } if tool_use_id.is_empty())
        );
    }

    fn big_result(id: &str, is_error: bool, ts: &str) -> String {
        let mut item = serde_json::json!({"type":"tool_result","tool_use_id":id,"content":"x".repeat(100_000)});
        if is_error {
            item["is_error"] = true.into();
        }
        serde_json::json!({"type":"user","timestamp":ts,"message":{"role":"user","content":[item]}})
            .to_string()
    }

    #[test]
    fn an_oversized_result_line_still_resolves_its_call() {
        let dir = tempfile::tempdir().unwrap();
        let lines = vec![
            user("go"),
            assistant(
                serde_json::json!([{"type":"tool_use","id":"r1","name":"Read","input":{"file_path":"/f"}}]),
            ),
            big_result("r1", false, "2026-11-30T14:00:05.000Z"),
        ];
        assert!(lines[2].len() > MAX_LINE);
        let p = write(dir.path(), &lines, None);
        let (blocks, stats, off) = read_blocks(&p, 0, 100);
        assert_eq!(kinds(&blocks), ["prompt", "tool_use", "tool_result"]);
        let Block::ToolResult {
            tool_use_id,
            is_error,
            summary,
            text,
            ts_ms,
        } = &blocks[2]
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(tool_use_id, "r1");
        assert!(!is_error);
        assert_eq!(summary, "Output too large to show");
        assert!(text.is_empty());
        assert_eq!(*ts_ms, iso::parse_iso_ms("2026-11-30T14:00:05.000Z"));
        assert_eq!(stats.last_ts_ms, *ts_ms);
        assert_eq!(off, std::fs::metadata(&p).unwrap().len());
    }

    #[test]
    fn an_oversized_error_result_is_marked_as_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(
            dir.path(),
            &[
                user("go"),
                big_result("r2", true, "2026-11-30T14:00:05.000Z"),
            ],
            None,
        );
        let (blocks, _, _) = read_blocks(&p, 0, 100);
        assert!(
            matches!(&blocks[1], Block::ToolResult { tool_use_id, is_error: true, summary, .. } if tool_use_id == "r2" && summary.starts_with("Error")),
            "{blocks:?}"
        );
    }

    #[test]
    fn a_partial_last_line_is_left_for_the_next_read() {
        let dir = tempfile::tempdir().unwrap();
        let full = user("first");
        let second = user("second");
        let (head, tail) = second.split_at(second.len() / 2);
        let p = write(dir.path(), std::slice::from_ref(&full), Some(head));
        let (blocks, _, off) = read_blocks(&p, 0, 100);
        assert_eq!(blocks.len(), 1);
        assert_eq!(
            off,
            full.len() as u64 + 1,
            "stops before the unfinished line"
        );
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        writeln!(f, "{tail}").unwrap();
        let (b2, _, off2) = read_blocks(&p, off, 100);
        assert_eq!(
            b2,
            [Block::Text {
                text: "second".into()
            }]
        );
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
        f.write_all(b"{\"type\":\"user\",\"message\":{\"content\":\"bad \xff\xfe byte\"}}\n")
            .unwrap();
        writeln!(f, "{}", user("ok")).unwrap();
        drop(f);
        let (blocks, _, off) = read_blocks(&p, 0, 100);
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
        let (blocks, _, off) = read_blocks(&p, 0, 4);
        assert_eq!(blocks.len(), 4);
        let (rest, _, _) = read_blocks(&p, off, 100);
        assert_eq!(rest.first(), Some(&Block::Text { text: "m4".into() }));
        assert_eq!(rest.len(), 6);
    }

    #[test]
    fn long_texts_are_truncated() {
        let dir = tempfile::tempdir().unwrap();
        let p = write(dir.path(), &[user(&"y".repeat(5_000))], None);
        let (blocks, _, _) = read_blocks(&p, 0, 10);
        let Block::Prompt { text } = &blocks[0] else {
            panic!("{blocks:?}")
        };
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
        assert!(
            transcript_path(&projects, "sess", "../../../secret").is_none(),
            "traversal"
        );
        assert!(transcript_path(&projects, "../sess", "a1").is_none());
        assert!(transcript_path(&projects, "sess", "").is_none());
        // A symlink pointing outside is refused.
        std::os::unix::fs::symlink(dir.path().join("secret.jsonl"), sd.join("agent-evil.jsonl"))
            .unwrap();
        assert!(transcript_path(&projects, "sess", "evil").is_none());
    }
}
