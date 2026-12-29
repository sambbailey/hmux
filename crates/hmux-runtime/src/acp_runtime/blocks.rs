//! ACP `session/update` notifications → the transcript [`Block`]s the
//! subagent view already renders.
//!
//! The adapter's updates are parsed leniently from JSON: unknown kinds and
//! fields are ignored, never an error, so adapter upgrades can't break a tab.

use std::collections::HashMap;

use serde::Serialize;
use serde_json::Value;

use crate::app_state::now_ms;
use crate::subagent_transcript::{arg_summary, result_summary};
pub use crate::subagent_transcript::{Block, MAX_TEXT};

/// Bytes kept of each side of a file diff (the view shows a slice anyway).
pub const MAX_DIFF_TEXT: usize = 64 * 1024;

/// What a Write or Edit did to a file (ACP `diff` content); `old_text` is
/// `None` for a new file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileDiff {
    pub path: String,
    pub old_text: Option<String>,
    pub new_text: String,
}

/// A block plus, for a subagent's work, the tool call that launched it
/// (`_meta.claudeCode.parentToolUseId`), and for a file-changing call, its diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChatBlock {
    #[serde(flatten)]
    pub block: Block,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<FileDiff>,
}

/// The first `diff` item of a tool call's `content`, capped.
fn diff_of(u: &Value) -> Option<FileDiff> {
    let d = u
        .get("content")?
        .as_array()?
        .iter()
        .find(|c| c.get("type").and_then(Value::as_str) == Some("diff"))?;
    let cap = |s: &str| {
        let mut end = s.len().min(MAX_DIFF_TEXT);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s[..end].to_string()
    };
    Some(FileDiff {
        path: d
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        old_text: d.get("oldText").and_then(Value::as_str).map(cap),
        new_text: cap(d.get("newText").and_then(Value::as_str).unwrap_or_default()),
    })
}

#[derive(Debug, Clone)]
struct Call {
    name: String,
    use_at: usize,
    result_at: Option<usize>,
    /// Output streamed so far through `_meta.terminal_output_delta` (Codex).
    output: String,
    /// Its result's notes are blocks of their own already.
    noted: bool,
}

/// One Claude tab's conversation, built from its updates.
#[derive(Debug, Default)]
pub struct Conversation {
    blocks: Vec<ChatBlock>,
    calls: HashMap<String, Call>,
    /// `messageId` of the last text-like chunk; a chunk with a different id
    /// is a new message (e.g. a later turn) and starts its own block.
    last_message_id: Option<String>,
    /// The `remote` server's calls under way in a `run_on` tab, by id.
    pub(super) remote_calls: HashMap<String, super::remote_names::RemoteCall>,
}

fn clip(s: &str) -> String {
    s.chars().take(MAX_TEXT).collect()
}

/// Text of an ACP content block, or of a tool call's `content` list.
pub(super) fn content_text(v: &Value) -> String {
    match v {
        Value::Array(items) => items
            .iter()
            .map(content_text)
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Object(o) => match o.get("type").and_then(Value::as_str) {
            Some("text") => o
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            Some("content") => o.get("content").map(content_text).unwrap_or_default(),
            Some("diff") => o
                .get("path")
                .and_then(Value::as_str)
                .map(|p| format!("Edited {p}"))
                .unwrap_or_default(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// Text inside a ``` fence the adapter wraps tool output in, unwrapped.
fn unfence(s: &str) -> &str {
    let t = s.trim();
    t.strip_prefix("```")
        .and_then(|r| r.strip_suffix("```"))
        .map(|r| {
            r.split_once('\n')
                .map_or(r, |(_, body)| body)
                .trim_end_matches('\n')
        })
        .unwrap_or(s)
}

impl Conversation {
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub fn blocks_from(&self, from: usize) -> &[ChatBlock] {
        &self.blocks[from.min(self.blocks.len())..]
    }

    /// True while a tool call made at or after block `from` has no result yet.
    /// A subagent's call doesn't count, only the tools that subagent runs.
    pub fn tool_running_from(&self, from: usize) -> bool {
        self.calls
            .values()
            .filter(|c| c.use_at >= from && c.result_at.is_none())
            .any(|c| !matches!(c.name.as_str(), "Agent" | "Task"))
    }

    /// The user's own prompt (sent by hmux, so not echoed back live).
    pub fn push_prompt(&mut self, text: &str) {
        self.blocks.push(ChatBlock {
            block: Block::Prompt {
                text: text.to_string(),
            },
            parent: None,
            diff: None,
        });
    }

    /// Apply one `session/update` `update` object; the indices of blocks it
    /// added or changed.
    pub fn apply(&mut self, u: &Value) -> Vec<usize> {
        let parent = u
            .pointer("/_meta/claudeCode/parentToolUseId")
            .and_then(Value::as_str)
            .map(str::to_string);
        match u.get("sessionUpdate").and_then(Value::as_str) {
            Some("agent_message_chunk") => self.chunk(u, parent, |t| Block::Text { text: t }),
            Some("agent_thought_chunk") => self.chunk(u, parent, |t| Block::Thinking { text: t }),
            Some("user_message_chunk") => {
                let mut changed = self.chunk(u, parent, |t| Block::Prompt { text: t });
                if let Some(first) = self.split_notes_in_last_prompt() {
                    changed.push(first);
                }
                changed
            }
            Some("tool_call") | Some("tool_call_update") => self.tool(u, parent),
            _ => Vec::new(),
        }
    }

    /// A replayed user message can start with note markers (see
    /// `acp_runtime::notes`): turn them into [`Block::Note`]s before the
    /// prompt text. Returns the first index it changed, if it split anything.
    pub(super) fn split_notes_in_last_prompt(&mut self) -> Option<usize> {
        let at = self.blocks.len().checked_sub(1)?;
        let Block::Prompt { text } = &self.blocks[at].block else {
            return None;
        };
        let (clean, bodies) = super::notes::split_notes(text);
        if bodies.is_empty() {
            return None;
        }
        let parent = self.blocks[at].parent.clone();
        self.blocks.pop();
        for body in bodies {
            self.blocks.push(ChatBlock {
                block: Block::Note { text: body },
                parent: parent.clone(),
                diff: None,
            });
        }
        if !clean.is_empty() {
            self.blocks.push(ChatBlock {
                block: Block::Prompt { text: clean },
                parent,
                diff: None,
            });
        }
        Some(at)
    }

    /// Append to the last block when it is the same kind for the same
    /// parent, else start a new one.
    fn chunk(
        &mut self,
        u: &Value,
        parent: Option<String>,
        make: fn(String) -> Block,
    ) -> Vec<usize> {
        let text = u.get("content").map(content_text).unwrap_or_default();
        if text.is_empty() {
            return Vec::new();
        }
        let fresh = make(String::new());
        let message_id = u
            .get("messageId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let new_message = message_id.is_some()
            && self.last_message_id.is_some()
            && message_id != self.last_message_id;
        if message_id.is_some() {
            self.last_message_id = message_id;
        }
        if let Some(last) = self.blocks.last_mut().filter(|_| !new_message) {
            if last.parent == parent
                && std::mem::discriminant(&last.block) == std::mem::discriminant(&fresh)
            {
                match &mut last.block {
                    Block::Text { text: t }
                    | Block::Thinking { text: t }
                    | Block::Prompt { text: t } => t.push_str(&text),
                    _ => unreachable!("same discriminant as a text-like block"),
                }
                return vec![self.blocks.len() - 1];
            }
        }
        self.blocks.push(ChatBlock {
            block: make(text),
            parent,
            diff: None,
        });
        vec![self.blocks.len() - 1]
    }

    fn tool(&mut self, u: &Value, parent: Option<String>) -> Vec<usize> {
        let Some(id) = u.get("toolCallId").and_then(Value::as_str) else {
            return Vec::new();
        };
        let named = u
            .pointer("/_meta/claudeCode/toolName")
            .or_else(|| u.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let title = u
            .get("title")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty());
        // Codex's commands: the title is the command as typed, the raw input wraps it in a shell.
        let terminal = u.pointer("/_meta/terminal_info").is_some();
        // Grok's are named by the tool and later by a sentence; its raw input has the command.
        let grok_command = u
            .pointer("/_meta/x.ai~1tool/kind")
            .is_some_and(|k| k == "execute");
        let named = if terminal || grok_command {
            Some("Bash".into())
        } else {
            named
        };
        let arg_of = |name: &str| {
            let from_input = u
                .get("rawInput")
                .filter(|_| !(terminal && title.is_some()))
                .map(|i| arg_summary(name, i))
                .unwrap_or_default();
            if !from_input.is_empty() {
                Some(from_input)
            } else {
                title.filter(|t| *t != name).map(clip)
            }
        };
        let mut changed = Vec::new();
        match self.calls.get(id).cloned() {
            None => {
                if u.get("sessionUpdate").and_then(Value::as_str) != Some("tool_call") {
                    return Vec::new();
                }
                let name = named
                    .or_else(|| title.map(str::to_string))
                    .unwrap_or_else(|| "Tool".into());
                let arg = arg_of(&name).unwrap_or_default();
                self.blocks.push(ChatBlock {
                    block: Block::ToolUse {
                        id: id.to_string(),
                        name: name.clone(),
                        arg,
                        ts_ms: Some(now_ms()),
                    },
                    parent,
                    diff: diff_of(u),
                });
                let at = self.blocks.len() - 1;
                self.calls.insert(
                    id.to_string(),
                    Call {
                        name,
                        use_at: at,
                        result_at: None,
                        output: String::new(),
                        noted: false,
                    },
                );
                changed.push(at);
            }
            Some(call) => {
                if let Some(d) = diff_of(u) {
                    if self.blocks[call.use_at].diff.as_ref() != Some(&d) {
                        self.blocks[call.use_at].diff = Some(d);
                        changed.push(call.use_at);
                    }
                }
                if let Some(arg) = arg_of(&call.name) {
                    if let Block::ToolUse { arg: a, .. } = &mut self.blocks[call.use_at].block {
                        if *a != arg {
                            *a = arg;
                            changed.push(call.use_at);
                        }
                    }
                }
            }
        }
        let mut late = None;
        if let Some(data) = u
            .pointer("/_meta/terminal_output_delta/data")
            .and_then(Value::as_str)
        {
            let call = self.calls.get_mut(id).expect("registered above");
            // Only the first MAX_TEXT characters are ever shown.
            let room = MAX_TEXT.saturating_sub(call.output.chars().count());
            call.output.extend(data.chars().take(room));
            // A replayed command is reported done first; its output follows.
            late = call.result_at.map(|at| match &self.blocks[at].block {
                Block::ToolResult { is_error: true, .. } => "failed",
                _ => "completed",
            });
        }
        let status = u.get("status").and_then(Value::as_str).or(late);
        if matches!(status, Some("completed") | Some("failed")) {
            let call = self.calls.get(id).cloned().expect("registered above");
            let is_error = status == Some("failed");
            let raw = u.get("content").map(content_text).unwrap_or_default();
            let raw = if raw.is_empty() {
                u.get("rawOutput")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            } else {
                raw
            };
            let raw = if raw.is_empty() {
                call.output.clone()
            } else {
                raw
            };
            // What hmux added to one of its own tools' results reads as it does in a
            // prompt: note blocks. Split before clipping, or a late one is lost.
            let (clean, mut notes) = if call.name.starts_with("mcp__hmux__") {
                let (clean, notes) = crate::acp_runtime::notes::split_notes(unfence(&raw));
                ((!notes.is_empty()).then_some(clean), notes)
            } else {
                (None, Vec::new())
            };
            if call.noted {
                notes.clear();
            }
            let text = clip(clean.as_deref().unwrap_or_else(|| unfence(&raw)));
            let summary = result_summary(&call.name, &Value::Null, &text, is_error, None);
            let block = Block::ToolResult {
                tool_use_id: id.to_string(),
                is_error,
                summary,
                text,
                ts_ms: Some(now_ms()),
            };
            let parent = self.blocks[call.use_at].parent.clone();
            let note_parent = parent.clone();
            match call.result_at {
                Some(at) => {
                    self.blocks[at].block = block;
                    changed.push(at);
                }
                None => {
                    self.blocks.push(ChatBlock {
                        block,
                        parent,
                        diff: None,
                    });
                    let at = self.blocks.len() - 1;
                    self.calls.get_mut(id).expect("registered").result_at = Some(at);
                    changed.push(at);
                }
            }
            for text in notes {
                self.calls.get_mut(id).expect("registered").noted = true;
                changed.push(self.blocks.len());
                self.blocks.push(ChatBlock {
                    block: Block::Note { text },
                    parent: note_parent.clone(),
                    diff: None,
                });
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    /// The `update` objects of every `session/update` the agent sent.
    fn updates(fixture: &str) -> Vec<Value> {
        let path = format!(
            "{}/tests/fixtures/acp/{fixture}.jsonl",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter_map(|l| l.strip_prefix("<< "))
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|m| m["method"] == "session/update")
            .map(|m| m["params"]["update"].clone())
            .collect()
    }

    fn run(fixture: &str) -> Conversation {
        let mut c = Conversation::default();
        for u in updates(fixture) {
            c.apply(&u);
        }
        c
    }

    fn kinds(c: &Conversation) -> Vec<&'static str> {
        c.blocks_from(0)
            .iter()
            .map(|b| match b.block {
                Block::Prompt { .. } => "prompt",
                Block::Thinking { .. } => "thinking",
                Block::Text { .. } => "text",
                Block::Note { .. } => "note",
                Block::ToolUse { .. } => "tool_use",
                Block::ToolResult { .. } => "tool_result",
            })
            .collect()
    }

    fn chunk(kind: &str, text: &str) -> Value {
        json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}})
    }

    /// Recorded from OpenCode on a local model (`docs/qa/local-agent-trial.md`).
    #[test]
    fn local_replays_reply_permission_cancel_and_load() {
        let text = |c: &Conversation| {
            c.blocks_from(0)
                .iter()
                .filter_map(|b| match &b.block {
                    Block::Text { text } => Some(text.clone()),
                    _ => None,
                })
                .collect::<String>()
        };
        assert!(text(&run("local_reply")).contains("git worktree"));
        let perm = run("local_permission");
        assert!(kinds(&perm).contains(&"tool_use") && kinds(&perm).contains(&"tool_result"));
        assert!(text(&perm).contains("Could not resolve host"));
        assert!(!text(&run("local_cancel")).is_empty());
        assert!(text(&run("local_load")).contains("git worktree"));
        assert!(text(&run("local_image")).contains("CHANGELOG"));
    }

    #[test]
    fn plain_reply_becomes_one_text_block() {
        let c = run("reply");
        assert_eq!(kinds(&c), ["text"]);
        assert_eq!(
            c.blocks_from(0)[0].block,
            Block::Text {
                text: "Hello".into()
            }
        );
    }

    #[test]
    fn streamed_chunks_merge_into_one_block() {
        let c = run("permission");
        let texts: Vec<_> = c
            .blocks_from(0)
            .iter()
            .filter(|b| matches!(b.block, Block::Text { .. }))
            .collect();
        assert_eq!(
            kinds(&c),
            ["tool_use", "tool_result", "text"],
            "22 streamed chunks after the call are one block"
        );
        assert_eq!(texts.len(), 1);
        let mut c = Conversation::default();
        assert_eq!(c.apply(&chunk("agent_message_chunk", "Hel")), vec![0]);
        assert_eq!(c.apply(&chunk("agent_message_chunk", "lo")), vec![0]);
        assert_eq!(
            c.blocks_from(0)[0].block,
            Block::Text {
                text: "Hello".into()
            }
        );
    }

    #[test]
    fn replies_from_separate_messages_stay_separate_blocks() {
        let with_id = |kind: &str, text: &str, id: &str| json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}, "messageId": id});
        let mut c = Conversation::default();
        c.apply(&with_id("agent_message_chunk", "...resubmit.", "m1"));
        c.apply(&with_id("agent_message_chunk", " more", "m1"));
        c.apply(&with_id(
            "agent_message_chunk",
            "That's a stale monitor",
            "m2",
        ));
        assert_eq!(kinds(&c), ["text", "text"]);
        assert_eq!(
            c.blocks_from(0)[0].block,
            Block::Text {
                text: "...resubmit. more".into()
            }
        );
        assert_eq!(
            c.blocks_from(0)[1].block,
            Block::Text {
                text: "That's a stale monitor".into()
            }
        );
    }

    #[test]
    fn thought_chunks_become_thinking() {
        let mut c = Conversation::default();
        c.apply(&chunk("agent_thought_chunk", "hm"));
        c.apply(&chunk("agent_thought_chunk", "m"));
        c.apply(&chunk("agent_message_chunk", "ok"));
        assert_eq!(kinds(&c), ["thinking", "text"]);
        assert_eq!(
            c.blocks_from(0)[0].block,
            Block::Thinking { text: "hmm".into() }
        );
    }

    #[test]
    fn tool_call_then_completed_update_pairs_use_and_result() {
        let mut c = Conversation::default();
        c.apply(&json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "_meta": {"claudeCode": {"toolName": "Bash"}},
            "title": "Terminal", "rawInput": {}, "status": "pending"}));
        c.apply(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "rawInput": {"command": "ls"}, "title": "ls"}));
        c.apply(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": "a.txt\nb.txt"}}]}),
        );
        assert_eq!(kinds(&c), ["tool_use", "tool_result"]);
        match &c.blocks_from(0)[0].block {
            Block::ToolUse { id, name, arg, .. } => assert_eq!(
                (id.as_str(), name.as_str(), arg.as_str()),
                ("t1", "Bash", "ls")
            ),
            b => panic!("{b:?}"),
        }
        match &c.blocks_from(0)[1].block {
            Block::ToolResult {
                tool_use_id,
                is_error,
                text,
                ..
            } => {
                assert_eq!(
                    (tool_use_id.as_str(), *is_error, text.as_str()),
                    ("t1", false, "a.txt\nb.txt")
                )
            }
            b => panic!("{b:?}"),
        }
    }

    #[test]
    fn failed_tool_update_is_error_result() {
        let c = run("permission");
        let r = c.blocks_from(0).iter().find_map(|b| match &b.block {
            Block::ToolResult { is_error, text, .. } => Some((*is_error, text.clone())),
            _ => None,
        });
        let (is_error, text) = r.expect("a result for the refused Write");
        assert!(is_error);
        assert!(text.contains("User refused permission"), "{text}");
        let uses = c
            .blocks_from(0)
            .iter()
            .filter(|b| matches!(b.block, Block::ToolUse { .. }))
            .count();
        assert_eq!(
            uses, 1,
            "repeated tool_call for one id updates, not duplicates"
        );
    }

    /// As recorded from grok 2.0.25: the title changes to a sentence on the way.
    #[test]
    fn grok_command_shows_as_bash_with_its_output() {
        let mut c = Conversation::default();
        let meta = json!({"x.ai/tool": {"name": "run_terminal_command", "kind": "execute"}});
        c.apply(&json!({"sessionUpdate": "tool_call", "toolCallId": "g1", "title": "run_terminal_command",
            "rawInput": {"command": "echo hi", "description": "Print hi"}, "_meta": meta}));
        c.apply(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "g1", "kind": "execute", "title": "Execute `echo hi`",
            "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "hi\n"}}],
            "rawInput": {"command": "echo hi", "description": "Print hi"}, "_meta": meta}));
        let blocks = c.blocks_from(0);
        assert!(
            blocks.iter().any(|b| matches!(&b.block, Block::ToolUse { name, arg, .. } if name == "Bash" && arg == "echo hi")),
            "{blocks:?}"
        );
        assert!(
            blocks
                .iter()
                .any(|b| matches!(&b.block, Block::ToolResult { text, .. } if text == "hi\n")),
            "{blocks:?}"
        );
    }

    /// As recorded from codex-acp 2.18.0: output comes in `_meta`, not `content`.
    #[test]
    fn codex_command_shows_as_bash_with_its_streamed_output() {
        let mut c = Conversation::default();
        c.apply(
            &json!({"sessionUpdate": "tool_call", "toolCallId": "e1", "name": "exec_command", "kind": "execute",
            "title": "ls -la", "status": "in_progress", "content": [{"type": "terminal", "terminalId": "e1"}],
            "rawInput": {"command": "/bin/zsh -lc 'ls -la'", "cwd": "/p"},
            "_meta": {"terminal_info": {"cwd": "/p", "terminal_id": "e1"}}}),
        );
        c.apply(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": "e1",
            "_meta": {"terminal_output_delta": {"data": "a.txt\n", "terminal_id": "e1"}}}),
        );
        c.apply(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": "e1", "status": "completed",
            "_meta": {"terminal_output_delta": {"data": "b.txt\n", "terminal_id": "e1"},
                      "terminal_exit": {"exit_code": 0, "signal": null, "terminal_id": "e1"}}}),
        );
        let b = c.blocks_from(0);
        assert!(
            matches!(&b[0].block, Block::ToolUse { name, arg, .. } if name == "Bash" && arg == "ls -la"),
            "{:?}",
            b[0].block
        );
        assert!(
            matches!(&b[1].block, Block::ToolResult { text, is_error: false, .. } if text == "a.txt\nb.txt\n"),
            "{:?}",
            b[1].block
        );
    }

    #[test]
    fn codex_replayed_output_arriving_after_completed_fills_the_result() {
        let mut c = Conversation::default();
        c.apply(
            &json!({"sessionUpdate": "tool_call", "toolCallId": "e1", "title": "ls", "status": "completed",
            "_meta": {"terminal_info": {"terminal_id": "e1"}}}),
        );
        let changed = c.apply(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": "e1",
            "_meta": {"terminal_output_delta": {"data": "a.txt", "terminal_id": "e1"}}}),
        );
        assert_eq!(changed, [1]);
        let b = c.blocks_from(0);
        assert_eq!(b.len(), 2, "the same result, filled in");
        assert!(matches!(&b[1].block, Block::ToolResult { text, .. } if text == "a.txt"));
    }

    #[test]
    fn oversized_tool_output_is_capped() {
        let mut c = Conversation::default();
        c.apply(&json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "Read"}));
        let big = "x".repeat(3_000_000);
        c.apply(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": big}}]}),
        );
        match &c.blocks_from(0)[1].block {
            Block::ToolResult { text, .. } => {
                assert!(text.chars().count() <= MAX_TEXT, "{}", text.len())
            }
            b => panic!("{b:?}"),
        }
    }

    /// One `name` call that ends with `result`, the end reported twice.
    fn noted(name: &str, result: &str) -> Conversation {
        let mut c = Conversation::default();
        c.apply(&json!({"sessionUpdate": "tool_call", "toolCallId": "m", "_meta": {"claudeCode": {"toolName": name}}}));
        let done = json!({"sessionUpdate": "tool_call_update", "toolCallId": "m", "status": "completed",
            "content": [{"type": "content", "content": {"type": "text", "text": result}}]});
        c.apply(&done);
        c.apply(&done);
        c
    }

    fn result_text(c: &Conversation) -> String {
        match &c.blocks_from(0)[1].block {
            Block::ToolResult { text, .. } => text.clone(),
            b => panic!("{b:?}"),
        }
    }

    const NOTED: &str = "list\n\n<hmux-note>[Teammate \"a\" says: hi]</hmux-note>";

    #[test]
    fn a_note_in_an_hmux_result_becomes_a_note_block_once() {
        let c = noted("mcp__hmux__team_tasks", NOTED);
        assert_eq!(kinds(&c), ["tool_use", "tool_result", "note"]);
        assert_eq!(result_text(&c), "list");
        match &c.blocks_from(0)[2].block {
            Block::Note { text } => assert_eq!(text, "[Teammate \"a\" says: hi]"),
            b => panic!("{b:?}"),
        }
    }

    #[test]
    fn a_marker_in_any_other_result_is_only_text() {
        let c = noted("Bash", NOTED);
        assert_eq!(kinds(&c), ["tool_use", "tool_result"]);
        assert_eq!(result_text(&c), NOTED);
    }

    #[test]
    fn a_marker_past_the_shown_length_still_becomes_a_note() {
        let long = format!("{}{NOTED}", "x".repeat(MAX_TEXT));
        let c = noted("mcp__hmux__wait_agent", &long);
        assert_eq!(kinds(&c), ["tool_use", "tool_result", "note"]);
    }

    #[test]
    fn unknown_update_kind_is_ignored() {
        let mut c = Conversation::default();
        for u in [
            json!({"sessionUpdate": "usage_update", "used": 5}),
            json!({"sessionUpdate": "brand_new"}),
            json!(null),
            json!({}),
        ] {
            assert!(c.apply(&u).is_empty());
        }
        c.apply(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "never-started", "status": "completed"}));
        assert_eq!(c.len(), 0, "an update for an unknown call adds nothing");
    }

    #[test]
    fn replayed_user_message_is_a_prompt() {
        let c = run("load");
        assert_eq!(kinds(&c)[0], "prompt");
        let mut c = Conversation::default();
        c.push_prompt("hi");
        c.apply(&chunk("agent_message_chunk", "yo"));
        assert_eq!(kinds(&c), ["prompt", "text"]);
    }

    #[test]
    fn replayed_prompt_with_marker_becomes_note_block() {
        let mut c = Conversation::default();
        let note =
            crate::acp_runtime::notes::render_note(&hmux_core::notes_model::NoteKind::OwnerToSub {
                sub: "tests".into(),
                text: "skip it".into(),
            });
        c.apply(&chunk("user_message_chunk", &format!("{note}\n\ngo on")));
        assert_eq!(kinds(&c), ["note", "prompt"]);
        match (&c.blocks_from(0)[0].block, &c.blocks_from(0)[1].block) {
            (Block::Note { text: n }, Block::Prompt { text: p }) => {
                assert!(n.contains("skip it") && !n.contains("hmux-note"));
                assert_eq!(p, "go on");
            }
            b => panic!("{b:?}"),
        }
    }

    #[test]
    fn a_marker_split_across_replayed_chunks_still_becomes_a_note() {
        let mut c = Conversation::default();
        c.apply(&chunk(
            "user_message_chunk",
            "<hmux-note>[The user told sub",
        ));
        c.apply(&chunk(
            "user_message_chunk",
            "agent \"a\": hi]</hmux-note>\n\nnext",
        ));
        assert_eq!(kinds(&c), ["note", "prompt"]);
    }

    #[test]
    fn reply_since_last_prompt_ignores_notes() {
        let blocks = vec![
            ChatBlock {
                block: Block::Prompt { text: "p".into() },
                parent: None,
                diff: None,
            },
            ChatBlock {
                block: Block::Text { text: "r".into() },
                parent: None,
                diff: None,
            },
            ChatBlock {
                block: Block::Note { text: "n".into() },
                parent: None,
                diff: None,
            },
        ];
        assert_eq!(
            crate::acp_runtime::reply_since_last_prompt(&blocks).as_deref(),
            Some("r")
        );
    }

    #[test]
    fn parent_tool_use_id_is_kept() {
        let mut c = Conversation::default();
        c.apply(&json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "sub"},
            "_meta": {"claudeCode": {"parentToolUseId": "toolu_p"}}}));
        assert_eq!(c.blocks_from(0)[0].parent.as_deref(), Some("toolu_p"));
    }

    #[test]
    fn edits_keep_their_diff_on_the_call() {
        let mut c = Conversation::default();
        c.apply(&json!({"sessionUpdate": "tool_call", "toolCallId": "w", "_meta": {"claudeCode": {"toolName": "Write"}},
            "title": "Write a.txt", "content": []}));
        c.apply(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "w",
            "content": [{"type": "diff", "path": "/p/a.txt", "oldText": null, "newText": "one\ntwo"}]}));
        assert_eq!(
            c.blocks_from(0)[0].diff,
            Some(FileDiff {
                path: "/p/a.txt".into(),
                old_text: None,
                new_text: "one\ntwo".into()
            })
        );
        c.apply(&json!({"sessionUpdate": "tool_call", "toolCallId": "e", "_meta": {"claudeCode": {"toolName": "Edit"}},
            "content": [{"type": "diff", "path": "/p/a.txt", "oldText": "one", "newText": "uno"}]}));
        assert_eq!(
            c.blocks_from(0)[1]
                .diff
                .as_ref()
                .unwrap()
                .old_text
                .as_deref(),
            Some("one")
        );
        let fixture = run("permission");
        assert!(
            fixture.blocks_from(0)[0].diff.is_some(),
            "the recorded Write carries its diff"
        );
    }

    #[test]
    fn a_huge_diff_is_capped() {
        let mut c = Conversation::default();
        let big = "x\n".repeat(50_000);
        c.apply(
            &json!({"sessionUpdate": "tool_call", "toolCallId": "w", "title": "Write",
            "content": [{"type": "diff", "path": "/p/big", "oldText": big, "newText": big}]}),
        );
        let d = c.blocks_from(0)[0].diff.clone().unwrap();
        assert!(d.new_text.len() <= MAX_DIFF_TEXT && d.old_text.unwrap().len() <= MAX_DIFF_TEXT);
    }
}
