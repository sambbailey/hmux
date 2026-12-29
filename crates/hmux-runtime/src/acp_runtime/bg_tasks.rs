//! Background tasks of a Claude tab: shell commands Claude ran with
//! `run_in_background` that keep going after their tool call (and the turn) end.
//!
//! The adapter reports these only to clients that take its whole AIR protocol,
//! which would change how every tool call reaches hmux. So hmux reads them from
//! what it already gets: the Bash result names the task and the file its output
//! goes to ("Command running in background with ID: X. Output is being written
//! to: P"). The task runs while a process holds that file open (`lsof`), which is
//! also how hmux stops one: it ends the shell's process group. Command text and
//! output are never logged.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

/// How often hmux checks whether running tasks are still running.
pub const POLL_TICK: Duration = Duration::from_secs(2);
/// The most output one read returns.
pub const OUTPUT_CHUNK: u64 = 64 * 1024;
/// At most this many tasks are kept per tab (the oldest ended ones go first).
pub const MAX_TASKS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BgState {
    Running,
    /// Ended by itself (or by Claude), exit code 0 or unknown.
    Done,
    /// Ended with a non-zero exit code.
    Failed,
    /// Ended because the owner stopped it.
    Stopped,
}

/// One background task, as the chat shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BgTask {
    pub id: String,
    /// The Bash tool call that started it.
    pub tool_call_id: String,
    pub command: String,
    pub description: Option<String>,
    pub output_path: String,
    pub state: BgState,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    /// Its exit code, when Claude Code wrote one at the end of its output.
    pub exit_code: Option<i32>,
    /// The transcript length when it ended: its end row goes before that block.
    pub end_at: Option<usize>,
    /// The owner asked hmux to stop it.
    pub stopping: bool,
    /// Seen in a replay: shown only once a process is found holding its output
    /// (a task from an earlier run is dropped without an end row).
    #[serde(skip)]
    pub unconfirmed: bool,
    /// The Claude that ran it was ended, which ends it too.
    #[serde(skip)]
    pub cut: bool,
}

/// A Bash call's input, kept until its result comes.
#[derive(Debug, Clone, Default)]
struct Call {
    command: String,
    description: Option<String>,
}

#[derive(Debug, Default)]
pub struct BgTasks {
    tasks: Vec<BgTask>,
    calls: HashMap<String, Call>,
}

/// The task id and output path in a backgrounded command's result text.
pub fn parse_started(text: &str) -> Option<(String, String)> {
    // A `run_in_background` command, and a foreground one that hit its timeout
    // and was moved to the background: the two results word the id differently.
    const IDS: [&str; 2] = [
        "running in background with ID: ",
        "moved to the background (ID: ",
    ];
    const OUT: &str = "Output is being written to: ";
    let (at, marker) = IDS.iter().find_map(|m| text.find(m).map(|i| (i, m)))?;
    let rest = &text[at + marker.len()..];
    let id: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if id.is_empty() {
        return None;
    }
    let rest = &rest[rest.find(OUT)? + OUT.len()..];
    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    let path = rest[..end].trim_end_matches('.');
    // Only an absolute path ending in the task's own output file counts.
    (path.starts_with('/') && path.ends_with(&format!("{id}.output")))
        .then(|| (id, path.to_string()))
}

fn tool_name(u: &Value) -> Option<&str> {
    u.pointer("/_meta/claudeCode/toolName")
        .and_then(Value::as_str)
}

impl BgTasks {
    pub fn list(&self) -> &[BgTask] {
        &self.tasks
    }

    pub fn shown(&self) -> Vec<BgTask> {
        self.tasks
            .iter()
            .filter(|t| !t.unconfirmed)
            .cloned()
            .collect()
    }

    pub fn running(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| !t.unconfirmed && t.state == BgState::Running)
            .count()
    }

    /// Read one `session/update`. `replay`: it happened before (a reconnect or a
    /// loaded session). True when the shown list changed.
    pub fn observe(&mut self, u: &Value, replay: bool, now: u64) -> bool {
        let kind = u.get("sessionUpdate").and_then(Value::as_str);
        if !matches!(kind, Some("tool_call") | Some("tool_call_update")) {
            return false;
        }
        let Some(id) = u.get("toolCallId").and_then(Value::as_str) else {
            return false;
        };
        if kind == Some("tool_call") && tool_name(u) != Some("Bash") {
            return false;
        }
        if kind == Some("tool_call") || self.calls.contains_key(id) {
            if let Some(input) = u.get("rawInput").filter(|i| i.is_object()) {
                let call = self.calls.entry(id.to_string()).or_default();
                if let Some(c) = input.get("command").and_then(Value::as_str) {
                    call.command = c.to_string();
                }
                if let Some(d) = input.get("description").and_then(Value::as_str) {
                    call.description = Some(d.to_string()).filter(|d| !d.is_empty());
                }
            } else if kind == Some("tool_call") {
                self.calls.entry(id.to_string()).or_default();
            }
        }
        let status = u.get("status").and_then(Value::as_str);
        if !matches!(status, Some("completed") | Some("failed")) {
            return false;
        }
        let Some(call) = self.calls.remove(id) else {
            return false;
        };
        if status == Some("failed") {
            return false;
        }
        let text = [
            u.get("content").map(super::blocks::content_text),
            u.get("rawOutput")
                .and_then(Value::as_str)
                .map(str::to_string),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
        let Some((task_id, path)) = parse_started(&text) else {
            return false;
        };
        // A Bash result that names its task went to the background, whatever the
        // input said (a running command can be sent to the background too).
        if self.tasks.iter().any(|t| t.id == task_id) {
            return false;
        }
        self.tasks.push(BgTask {
            id: task_id,
            tool_call_id: id.to_string(),
            command: call.command,
            description: call.description,
            output_path: path,
            state: BgState::Running,
            started_ms: now,
            ended_ms: None,
            exit_code: None,
            end_at: None,
            stopping: false,
            unconfirmed: replay,
            cut: false,
        });
        self.trim();
        !replay
    }

    fn trim(&mut self) {
        while self.tasks.len() > MAX_TASKS {
            match self.tasks.iter().position(|t| t.state != BgState::Running) {
                Some(i) => {
                    self.tasks.remove(i);
                }
                None => break,
            }
        }
    }

    /// Output files of the tasks still running (or not yet confirmed).
    pub fn watched(&self) -> Vec<(String, PathBuf)> {
        self.tasks
            .iter()
            .filter(|t| t.state == BgState::Running)
            .map(|t| (t.id.clone(), PathBuf::from(&t.output_path)))
            .collect()
    }

    /// Apply a liveness check: `alive` holds the ids whose output is still held
    /// open. `at` is the transcript length now. True when the shown list changed.
    pub fn settle(
        &mut self,
        checked: &HashSet<String>,
        alive: &HashSet<String>,
        exits: &HashMap<String, i32>,
        at: usize,
        now: u64,
    ) -> bool {
        let mut changed = false;
        self.tasks.retain_mut(|t| {
            if t.state != BgState::Running || !checked.contains(&t.id) {
                return true;
            }
            if alive.contains(&t.id) {
                if t.unconfirmed {
                    t.unconfirmed = false;
                    changed = true;
                }
                return true;
            }
            if t.unconfirmed {
                // From an earlier run and over: never shown.
                return false;
            }
            t.exit_code = exits.get(&t.id).copied();
            t.state = match (t.stopping || t.cut, t.exit_code) {
                (true, _) => BgState::Stopped,
                (false, Some(c)) if c != 0 => BgState::Failed,
                _ => BgState::Done,
            };
            t.ended_ms = Some(now);
            t.end_at = Some(at);
            changed = true;
            true
        });
        changed
    }

    /// The Claude running them is being ended: they did not finish by themselves.
    pub fn cut_off(&mut self) {
        for t in self
            .tasks
            .iter_mut()
            .filter(|t| t.state == BgState::Running)
        {
            t.cut = true;
        }
    }

    /// Mark a running task as being stopped; its output path, or None.
    pub fn begin_stop(&mut self, id: &str) -> Option<PathBuf> {
        let t = self
            .tasks
            .iter_mut()
            .find(|t| t.id == id && t.state == BgState::Running && !t.unconfirmed)?;
        t.stopping = true;
        Some(PathBuf::from(&t.output_path))
    }

    /// The output path of a task this tab knows.
    pub fn output_path(&self, id: &str) -> Option<PathBuf> {
        self.tasks
            .iter()
            .find(|t| t.id == id && !t.unconfirmed)
            .map(|t| PathBuf::from(&t.output_path))
    }
}

/// The exit code Claude Code writes as the last line of a finished task's
/// output: `[exited with code N]`.
pub fn exit_code_in(tail: &str) -> Option<i32> {
    let last = tail.trim_end().rsplit('\n').next()?.trim();
    last.strip_prefix("[exited with code ")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// [`exit_code_in`] of the end of the file at `path`.
pub fn exit_code_of(path: &Path) -> Option<i32> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(256))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    exit_code_in(&String::from_utf8_lossy(&buf))
}

/// The pids holding each of `paths` open, by path as given. One `lsof` call.
pub fn holders(paths: &[PathBuf]) -> HashMap<PathBuf, Vec<i32>> {
    let mut out: HashMap<PathBuf, Vec<i32>> = HashMap::new();
    // lsof names a file by its real path (/private/tmp, not /tmp).
    let real: Vec<(PathBuf, PathBuf)> = paths
        .iter()
        .filter_map(|p| std::fs::canonicalize(p).ok().map(|r| (r, p.clone())))
        .collect();
    if real.is_empty() {
        return out;
    }
    let mut cmd = std::process::Command::new("/usr/sbin/lsof");
    cmd.arg("-F").arg("pn").arg("--");
    for (r, _) in &real {
        cmd.arg(r);
    }
    let Ok(o) = cmd.stderr(std::process::Stdio::null()).output() else {
        return out;
    };
    let by_real: HashMap<&Path, &PathBuf> = real.iter().map(|(r, p)| (r.as_path(), p)).collect();
    for (pid, name) in parse_lsof(&String::from_utf8_lossy(&o.stdout)) {
        if let Some(p) = by_real.get(Path::new(&name)) {
            let v = out.entry((*p).clone()).or_default();
            if !v.contains(&pid) {
                v.push(pid);
            }
        }
    }
    out
}

/// `lsof -F pn` output → (pid, file name) pairs.
pub fn parse_lsof(s: &str) -> Vec<(i32, String)> {
    let mut pid = None;
    let mut out = Vec::new();
    for line in s.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.parse().ok();
        } else if let (Some(n), Some(p)) = (line.strip_prefix('n'), pid) {
            out.push((p, n.to_string()));
        }
    }
    out
}

/// The process groups to end for a task: those whose leader itself holds the
/// output (the task's own shell). Never hmux's own group, never group 0 or 1:
/// Claude reading the file must not get its adapter killed.
pub fn groups_to_stop(holders: &[(i32, i32)], own_group: i32) -> Vec<i32> {
    let pids: HashSet<i32> = holders.iter().map(|(p, _)| *p).collect();
    let mut groups: Vec<i32> = holders
        .iter()
        .map(|(_, g)| *g)
        .filter(|g| *g > 1 && *g != own_group && pids.contains(g))
        .collect();
    groups.sort_unstable();
    groups.dedup();
    groups
}

/// End the shell of the task writing `path`. Returns how many groups were signalled.
pub fn stop_writer(path: &Path) -> usize {
    let held = holders(&[path.to_path_buf()]);
    let pids = held.get(path).cloned().unwrap_or_default();
    // SAFETY: plain syscalls on pids lsof just reported.
    let with_groups: Vec<(i32, i32)> = pids
        .into_iter()
        .map(|p| (p, unsafe { libc::getpgid(p) }))
        .filter(|(_, g)| *g > 0)
        .collect();
    let own = unsafe { libc::getpgrp() };
    let groups = groups_to_stop(&with_groups, own);
    for g in &groups {
        // SAFETY: plain syscall; `g` is a group led by the task's own shell.
        unsafe { libc::killpg(*g, libc::SIGTERM) };
    }
    groups.len()
}

/// Output of a task from byte `from`: at most [`OUTPUT_CHUNK`]. From 0, a long
/// file is read from its last chunk (at a line start). Returns the text, the
/// next offset, and whether earlier output was skipped.
pub fn read_output(path: &Path, from: u64) -> std::io::Result<(String, u64, bool)> {
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    let mut start = from.min(len);
    let mut skipped = false;
    if from == 0 && len > OUTPUT_CHUNK {
        start = len - OUTPUT_CHUNK;
        skipped = true;
    }
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.take(OUTPUT_CHUNK).read_to_end(&mut buf)?;
    let mut keep = &buf[..];
    if skipped {
        if let Some(nl) = keep.iter().position(|b| *b == b'\n') {
            keep = &keep[nl + 1..];
        }
    }
    // Stop before a multi-byte character cut at the end; it comes with the next read.
    let end = match std::str::from_utf8(keep) {
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => keep.len(),
    };
    let read_to = start + (buf.len() - keep.len()) as u64 + end as u64;
    Ok((
        String::from_utf8_lossy(&keep[..end]).into_owned(),
        read_to,
        skipped,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const RESULT: &str = "Command running in background with ID: bwgy4jwyb. Output is being written to: /private/tmp/claude-501/x/tasks/bwgy4jwyb.output. You will be notified when it completes.";

    fn start(b: &mut BgTasks, replay: bool) -> bool {
        b.observe(
            &json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "_meta": {"claudeCode": {"toolName": "Bash"}},
                "rawInput": {"command": "npm run dev", "description": "Dev server", "run_in_background": true}}),
            replay,
            1,
        );
        b.observe(
            &json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                "content": [{"type": "content", "content": {"type": "text", "text": format!("```console\n{RESULT}\n```")}}]}),
            replay,
            5,
        )
    }

    #[test]
    fn parses_the_task_id_and_output_path() {
        assert_eq!(
            parse_started(RESULT),
            Some((
                "bwgy4jwyb".into(),
                "/private/tmp/claude-501/x/tasks/bwgy4jwyb.output".into()
            ))
        );
        // A foreground command that hit its timeout and was moved to the background.
        assert_eq!(
            parse_started("out\nCommand did not complete within its 600s timeout and was moved to the background (ID: ba9wmwx1l). Output is being written to: /private/tmp/claude-501/x/tasks/ba9wmwx1l.output"),
            Some((
                "ba9wmwx1l".into(),
                "/private/tmp/claude-501/x/tasks/ba9wmwx1l.output".into()
            ))
        );
        assert_eq!(parse_started("ran fine"), None);
        // The path must be the task's own output file.
        assert_eq!(
            parse_started(
                "running in background with ID: ab. Output is being written to: /etc/passwd"
            ),
            None
        );
    }

    #[test]
    fn a_backgrounded_bash_result_starts_a_task() {
        let mut b = BgTasks::default();
        assert!(start(&mut b, false));
        let t = &b.shown()[0];
        assert_eq!(t.id, "bwgy4jwyb");
        assert_eq!(t.tool_call_id, "t1");
        assert_eq!(t.command, "npm run dev");
        assert_eq!(t.description.as_deref(), Some("Dev server"));
        assert_eq!(t.state, BgState::Running);
        assert_eq!(t.started_ms, 5);
        assert_eq!(b.running(), 1);
        // The same result again (a later update) adds nothing.
        assert!(!start(&mut b, false));
        assert_eq!(b.list().len(), 1);
    }

    #[test]
    fn other_tools_and_plain_results_start_nothing() {
        let mut b = BgTasks::default();
        b.observe(&json!({"sessionUpdate": "tool_call", "toolCallId": "r", "_meta": {"claudeCode": {"toolName": "Read"}}}), false, 1);
        assert!(!b.observe(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "r", "status": "completed", "rawOutput": RESULT}), false, 2));
        b.observe(&json!({"sessionUpdate": "tool_call", "toolCallId": "b", "_meta": {"claudeCode": {"toolName": "Bash"}}, "rawInput": {"command": "ls"}}), false, 1);
        assert!(!b.observe(&json!({"sessionUpdate": "tool_call_update", "toolCallId": "b", "status": "completed", "rawOutput": "a\nb"}), false, 2));
        assert!(b.list().is_empty());
    }

    #[test]
    fn ends_when_nothing_holds_its_output() {
        let mut b = BgTasks::default();
        start(&mut b, false);
        let checked: HashSet<String> = ["bwgy4jwyb".to_string()].into();
        assert!(!b.settle(&checked, &checked, &HashMap::new(), 7, 10));
        assert_eq!(b.running(), 1);
        assert!(b.settle(&checked, &HashSet::new(), &HashMap::new(), 7, 20));
        let t = &b.shown()[0];
        assert_eq!(t.state, BgState::Done);
        assert_eq!(t.ended_ms, Some(20));
        assert_eq!(t.end_at, Some(7));
        assert_eq!(b.running(), 0);
        assert!(b.watched().is_empty());
    }

    #[test]
    fn a_stopped_task_ends_as_stopped() {
        let mut b = BgTasks::default();
        start(&mut b, false);
        assert!(b.begin_stop("bwgy4jwyb").is_some());
        assert!(b.begin_stop("nope").is_none());
        let checked: HashSet<String> = ["bwgy4jwyb".to_string()].into();
        b.settle(
            &checked,
            &HashSet::new(),
            &[("bwgy4jwyb".to_string(), 144)].into(),
            3,
            9,
        );
        assert_eq!(b.shown()[0].state, BgState::Stopped);
        assert!(b.begin_stop("bwgy4jwyb").is_none());
    }

    #[test]
    fn a_replayed_task_shows_only_if_still_running() {
        let checked: HashSet<String> = ["bwgy4jwyb".to_string()].into();
        let mut over = BgTasks::default();
        assert!(!start(&mut over, true));
        assert!(over.shown().is_empty());
        assert!(!over.settle(&checked, &HashSet::new(), &HashMap::new(), 1, 2));
        assert!(over.list().is_empty());

        let mut live = BgTasks::default();
        start(&mut live, true);
        assert!(live.settle(&checked, &checked, &HashMap::new(), 1, 2));
        assert_eq!(live.shown().len(), 1);
        assert_eq!(live.running(), 1);
    }

    #[test]
    fn unchecked_tasks_are_left_alone() {
        let mut b = BgTasks::default();
        start(&mut b, false);
        assert!(!b.settle(&HashSet::new(), &HashSet::new(), &HashMap::new(), 1, 2));
        assert_eq!(b.running(), 1);
    }

    #[test]
    fn a_non_zero_exit_is_a_failure() {
        assert_eq!(exit_code_in("tick 1\n[exited with code 144]\n"), Some(144));
        assert_eq!(exit_code_in("[exited with code 0]"), Some(0));
        assert_eq!(exit_code_in("done\n"), None);
        let checked: HashSet<String> = ["bwgy4jwyb".to_string()].into();
        for (code, state) in [
            (Some(2), BgState::Failed),
            (Some(0), BgState::Done),
            (None, BgState::Done),
        ] {
            let mut b = BgTasks::default();
            start(&mut b, false);
            let exits: HashMap<String, i32> = code
                .map(|c| ("bwgy4jwyb".to_string(), c))
                .into_iter()
                .collect();
            b.settle(&checked, &HashSet::new(), &exits, 1, 2);
            assert_eq!(b.shown()[0].state, state);
            assert_eq!(b.shown()[0].exit_code, code);
        }
    }

    #[test]
    fn parses_lsof_field_output() {
        let s = "p66540\nn/private/tmp/a.output\np66545\nn/private/tmp/a.output\nn/private/tmp/b.output\n";
        assert_eq!(
            parse_lsof(s),
            vec![
                (66540, "/private/tmp/a.output".into()),
                (66545, "/private/tmp/a.output".into()),
                (66545, "/private/tmp/b.output".into())
            ]
        );
    }

    #[test]
    fn stops_only_groups_led_by_a_holder() {
        // The shell (leader) and its child hold the file: their group goes.
        assert_eq!(
            groups_to_stop(&[(66540, 66540), (66545, 66540)], 1000),
            vec![66540]
        );
        // Claude reading the file: its group leader does not hold it.
        assert!(groups_to_stop(&[(500, 400)], 1000).is_empty());
        // Never hmux's own group, never 0/1.
        assert!(groups_to_stop(&[(1000, 1000), (1, 1)], 1000).is_empty());
    }

    // Needs macOS's /usr/sbin/lsof; CI's Linux runner has none there.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_real_background_shell_is_seen_and_stopped() {
        use std::os::unix::process::CommandExt;
        let dir = std::env::temp_dir().join(format!("hmux-bg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t1.output");
        let file = std::fs::File::create(&path).unwrap();
        let mut child = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("echo hi; sleep 30")
            .stdout(file)
            .process_group(0)
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let held = holders(std::slice::from_ref(&path));
        assert!(held
            .get(&path)
            .is_some_and(|p| p.contains(&(child.id() as i32))));
        assert_eq!(stop_writer(&path), 1);
        let _ = child.wait();
        assert!(!holders(std::slice::from_ref(&path)).contains_key(&path));
        let (text, next, skipped) = read_output(&path, 0).unwrap();
        assert_eq!(text, "hi\n");
        assert_eq!(next, 3);
        assert!(!skipped);
        assert_eq!(read_output(&path, next).unwrap().0, "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_long_output_is_read_from_its_tail() {
        let dir = std::env::temp_dir().join(format!("hmux-bg-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.output");
        let line = "0123456789abcdef\n";
        std::fs::write(&path, line.repeat(10_000)).unwrap();
        let (text, next, skipped) = read_output(&path, 0).unwrap();
        assert!(skipped);
        assert!(text.starts_with("0123"));
        assert!(text.len() as u64 <= OUTPUT_CHUNK);
        assert_eq!(next, (line.len() * 10_000) as u64);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
