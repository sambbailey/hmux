//! `hmux-hook remote-tools`: a stdio MCP server that runs on a remote machine
//! and gives a Claude running elsewhere file and command tools acting here.
//! Claude's own file and command tools must be off in that session: these
//! replace them.
//!
//! The first line on stdin is a header, `{"root": "/the/project/folder"}`;
//! MCP follows. When stdin ends, every running command is stopped.

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};

use crate::beat::{self, Beating};
use crate::mcp::{serve, Reply};

pub const ARG: &str = "remote-tools";

/// Longest output handed to the model; the middle of a longer one is cut.
const OUTPUT_CAP: usize = 30_000;
/// Most bytes held from a command's output, or read from a file.
const OUTPUT_LIMIT: usize = 8 * 1024 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 120_000;
const MAX_TIMEOUT_MS: u64 = 600_000;
/// How long a finished command's output is waited for, when something it left
/// behind still holds it.
const LINGER: Duration = Duration::from_secs(1);
const SEARCH_TIMEOUT: Duration = Duration::from_secs(60);
const READ_LINES: usize = 2000;
const GLOB_RESULTS: usize = 1000;
/// Most folder entries one Glob looks at.
const GLOB_VISITS: usize = 500_000;
/// Folders the searches leave out.
const SKIPPED: [&str; 3] = [".git", "node_modules", "target"];

pub struct Tools {
    root: PathBuf,
    /// Each file's content as last read or written here. Also held while a
    /// file changes, so one change happens at a time.
    seen: Mutex<HashMap<PathBuf, u64>>,
    running: Mutex<Running>,
}

#[derive(Default)]
struct Running {
    stopped: bool,
    /// Process groups whose leader has not been reaped, so the id is theirs.
    groups: HashSet<i32>,
    /// Commands that exited leaving something behind. Unreaped until stop_all.
    left: Vec<Child>,
}

/// How a command ended.
enum End {
    /// The exit code; 128 plus the signal for one that was killed.
    Exit(i32),
    TimedOut,
    Stopped,
    TooMuch,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn kill_group(pgid: i32) {
    // SAFETY: plain syscall; `pgid` is a group this server started.
    unsafe { libc::killpg(pgid, libc::SIGKILL) };
}

/// The exit code of `pid` if it has exited, without reaping it: its id, and so
/// its group's, stays taken.
fn exit_code(pid: i32) -> std::io::Result<Option<i32>> {
    // SAFETY: an all-zero siginfo_t is valid, and waitid only writes to it.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` lives across the call; `pid` is a child of this process.
    if unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the fields read are those waitid fills in for a child.
    let (found, status) = unsafe { (info.si_pid(), info.si_status()) };
    Ok((found != 0).then(|| {
        if info.si_code == libc::CLD_EXITED {
            status
        } else {
            128 + status
        }
    }))
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn read_text(path: &Path) -> Result<String, String> {
    let at = |e: std::io::Error| format!("{}: {e}", path.display());
    // A pipe or a device could block or never end.
    if !fs::metadata(path).map_err(at)?.is_file() {
        return Err(format!("{}: not a file", path.display()));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(OUTPUT_LIMIT as u64 + 1).read_to_end(&mut bytes))
        .map_err(at)?;
    if bytes.len() > OUTPUT_LIMIT {
        return Err(format!(
            "{}: over 8 MB; use Grep or Bash on it",
            path.display()
        ));
    }
    String::from_utf8(bytes).map_err(|_| format!("{}: not a text file", path.display()))
}

/// A file may change only as it was last seen here.
fn check_seen(seen: Option<&u64>, now: Option<&str>) -> Result<(), String> {
    match seen {
        None => Err("Read it first, then change it".into()),
        Some(h) if now.map(|t| hash(t.as_bytes())) != Some(*h) => {
            Err("the file changed since it was read; Read it again".into())
        }
        Some(_) => Ok(()),
    }
}

/// The file a path leads to through any links, whether or not it exists yet.
fn target(path: &Path) -> PathBuf {
    if let Ok(p) = fs::canonicalize(path) {
        return p;
    }
    let mut p = path.to_path_buf();
    for _ in 0..40 {
        let Ok(to) = fs::read_link(&p) else { break };
        p = p.parent().unwrap_or(Path::new("/")).join(to);
    }
    p
}

/// Replace the file in one step: the new text goes to a temporary file beside
/// it, which then takes its place. An existing file keeps its mode.
fn store(path: &Path, text: &str) -> std::io::Result<()> {
    static N: AtomicU64 = AtomicU64::new(0);
    let old = fs::metadata(path).ok();
    if old.as_ref().is_some_and(|m| !m.is_file()) {
        return Err(std::io::Error::other("not a file"));
    }
    let dir = path.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".hmux-tmp-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let done = (|| {
        // Before the text is in it, so a private file is never readable.
        if let Some(m) = &old {
            file.set_permissions(m.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}

/// `s`, with the middle cut out when it is too long.
fn clip(s: &str) -> String {
    let n = s.chars().count();
    if n <= OUTPUT_CAP {
        return s.to_string();
    }
    let half = OUTPUT_CAP / 2;
    let head: String = s.chars().take(half).collect();
    let tail: String = s.chars().skip(n - half).collect();
    format!("{head}\n… {} characters cut …\n{tail}", n - 2 * half)
}

/// `text` with `old` replaced by `new`; `old` must be there, and only once
/// unless `all`.
fn replace(text: &str, old: &str, new: &str, all: bool) -> Result<String, String> {
    if old.is_empty() {
        return Err("old_string is empty".into());
    }
    if old == new {
        return Err("old_string and new_string are the same".into());
    }
    match text.matches(old).count() {
        0 => Err("old_string was not found in the file".into()),
        1 => Ok(text.replacen(old, new, 1)),
        _ if all => Ok(text.replace(old, new)),
        n => Err(format!(
            "old_string is in the file {n} times; add context to make it unique, or set replace_all"
        )),
    }
}

fn numbered(text: &str, offset: usize, limit: usize) -> String {
    let total = text.lines().count();
    let start = offset.max(1);
    let mut s: String = text
        .lines()
        .enumerate()
        .skip(start - 1)
        .take(limit)
        .map(|(i, l)| format!("{}\t{l}\n", i + 1))
        .collect();
    let end = (start - 1).saturating_add(limit);
    if end < total {
        s.push_str(&format!(
            "… {total} lines in all; read on from offset {}\n",
            end + 1
        ));
    }
    if s.is_empty() {
        s = format!("(nothing to show: the file has {total} lines)");
    }
    s
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args[key]
        .as_str()
        .ok_or_else(|| format!("{key} is missing"))
}

/// `{a,b}` written out as one pattern each.
fn braces(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.into()];
    };
    let (mut depth, mut from, mut parts) = (0, open + 1, Vec::new());
    for (i, c) in pattern.char_indices().skip_while(|(i, _)| *i < open) {
        match c {
            '{' => depth += 1,
            ',' if depth == 1 => {
                parts.push(&pattern[from..i]);
                from = i + 1;
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    parts.push(&pattern[from..i]);
                    let (head, tail) = (&pattern[..open], &pattern[i + 1..]);
                    return parts
                        .iter()
                        .flat_map(|p| braces(&format!("{head}{p}{tail}")))
                        .take(256)
                        .collect();
                }
            }
            _ => {}
        }
    }
    vec![pattern.into()]
}

/// One name against one part of a pattern: `*`, `?` and `[…]`.
fn name_matches(pattern: &str, name: &str) -> bool {
    let (Ok(p), Ok(n)) = (CString::new(pattern), CString::new(name)) else {
        return false;
    };
    // SAFETY: both are NUL-terminated strings that live across the call.
    unsafe { libc::fnmatch(p.as_ptr(), n.as_ptr(), 0) == 0 }
}

/// A path against a pattern, both split at `/`; `**` is any number of folders.
fn path_matches(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|i| path_matches(rest, &path[i..])),
        Some((p, rest)) => path
            .split_first()
            .is_some_and(|(n, more)| name_matches(p, n) && path_matches(rest, more)),
    }
}

impl Tools {
    pub fn new(root: PathBuf) -> Tools {
        Tools {
            root,
            seen: Mutex::default(),
            running: Mutex::default(),
        }
    }

    /// Kill every running command with all it started; none starts after this.
    pub fn stop_all(&self) {
        let mut running = lock(&self.running);
        running.stopped = true;
        running.groups.iter().copied().for_each(kill_group);
        // Reaping frees the id, so it is forgotten with it.
        for mut child in std::mem::take(&mut running.left) {
            running.groups.remove(&(child.id() as i32));
            let _ = child.wait();
        }
    }

    fn path(&self, p: &str) -> PathBuf {
        self.root.join(p)
    }

    /// Run `cmd` in the root, in a process group of its own, with both output
    /// streams together. At the deadline, or too much output, the group is
    /// killed. Once the command itself has exited, what it left holding the
    /// output keeps running until [`Tools::stop_all`].
    fn run_group(&self, mut cmd: Command, timeout: Duration) -> Result<(End, String), String> {
        let failed = |e: std::io::Error| format!("could not run the command: {e}");
        // `None` once it has been answered with; later output is thrown away.
        let output = Arc::new(Mutex::new(Some(Vec::new())));
        let full = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let (mut child, mut from) = {
            // Held while starting, so stop_all cannot miss the command.
            let mut running = lock(&self.running);
            if running.stopped {
                return Err("the session has ended; nothing was run".into());
            }
            let (from, to) = std::io::pipe().map_err(failed)?;
            cmd.current_dir(&self.root)
                .stdin(Stdio::null())
                .stdout(to.try_clone().map_err(failed)?)
                .stderr(to)
                .process_group(0);
            let child = cmd.spawn().map_err(failed)?;
            running.groups.insert(child.id() as i32);
            (child, from)
        };
        // It holds the pipe's write end.
        drop(cmd);
        let pgid = child.id() as i32;
        let (buf, over, done) = (output.clone(), full.clone(), closed.clone());
        std::thread::spawn(move || {
            let mut chunk = [0u8; 64 * 1024];
            while let Ok(n @ 1..) = from.read(&mut chunk) {
                if let Some(buf) = lock(&buf).as_mut() {
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > OUTPUT_LIMIT {
                        over.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
            done.store(true, Ordering::SeqCst);
        });
        let deadline = Instant::now() + timeout;
        let mut exited = None;
        let end = loop {
            {
                let mut running = lock(&self.running);
                if exited.is_none() {
                    exited = exit_code(pgid)
                        .map_err(failed)?
                        .map(|code| (code, Instant::now()));
                }
                let kill = if running.stopped {
                    Some(End::Stopped)
                } else if full.load(Ordering::SeqCst) {
                    Some(End::TooMuch)
                } else if exited.is_none() && Instant::now() >= deadline {
                    Some(End::TimedOut)
                } else {
                    None
                };
                if let Some(end) = kill {
                    kill_group(pgid);
                    running.groups.remove(&pgid);
                    let _ = child.wait();
                    break end;
                }
                if let Some((code, at)) = exited {
                    // Reaped only with the output closed: until then the group
                    // is kept for stop_all, and its id must stay ours.
                    if closed.load(Ordering::SeqCst) {
                        running.groups.remove(&pgid);
                        let _ = child.wait();
                        break End::Exit(code);
                    }
                    if at.elapsed() >= LINGER {
                        running.left.push(child);
                        break End::Exit(code);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        // After a kill the output closes at once, unless something left the
        // group: do not wait for that.
        if !matches!(end, End::Exit(_)) {
            let grace = Instant::now() + Duration::from_millis(500);
            while !closed.load(Ordering::SeqCst) && Instant::now() < grace {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let bytes = lock(&output).take().unwrap_or_default();
        let end = match end {
            End::Exit(_) if full.load(Ordering::SeqCst) => End::TooMuch,
            end => end,
        };
        Ok((end, String::from_utf8_lossy(&bytes).into_owned()))
    }

    fn read(&self, args: &Value) -> Result<String, String> {
        let path = target(&self.path(str_arg(args, "file_path")?));
        let num = |k: &str| args[k].as_u64().map(|n| n as usize);
        let mut seen = lock(&self.seen);
        let text = read_text(&path)?;
        seen.insert(path, hash(text.as_bytes()));
        Ok(clip(&numbered(
            &text,
            num("offset").unwrap_or(1),
            num("limit").unwrap_or(READ_LINES),
        )))
    }

    fn write(&self, args: &Value) -> Result<String, String> {
        let path = self.path(str_arg(args, "file_path")?);
        let content = str_arg(args, "content")?;
        let to = target(&path);
        let mut seen = lock(&self.seen);
        if fs::metadata(&to).is_ok_and(|m| m.is_file()) {
            check_seen(seen.get(&to), read_text(&to).ok().as_deref())?;
        }
        store(&to, content).map_err(|e| format!("{}: {e}", path.display()))?;
        // Now that it exists, a new file resolves as later calls will find it.
        seen.insert(target(&to), hash(content.as_bytes()));
        Ok(format!("wrote {}", path.display()))
    }

    fn edit(&self, args: &Value) -> Result<String, String> {
        let path = self.path(str_arg(args, "file_path")?);
        let (old, new) = (str_arg(args, "old_string")?, str_arg(args, "new_string")?);
        let all = args["replace_all"].as_bool().unwrap_or(false);
        let to = target(&path);
        let mut seen = lock(&self.seen);
        let text = read_text(&to)?;
        check_seen(seen.get(&to), Some(&text))?;
        let text = replace(&text, old, new, all)?;
        store(&to, &text).map_err(|e| format!("{}: {e}", path.display()))?;
        seen.insert(to, hash(text.as_bytes()));
        Ok(format!("edited {}", path.display()))
    }

    fn grep(&self, args: &Value) -> Result<String, String> {
        let mut cmd = Command::new("grep");
        cmd.arg("-rnIE");
        cmd.args(SKIPPED.map(|d| format!("--exclude-dir={d}")));
        cmd.arg("-e").arg(str_arg(args, "pattern")?);
        cmd.arg("--").arg(args["path"].as_str().unwrap_or("."));
        let (end, out) = self.run_group(cmd, SEARCH_TIMEOUT)?;
        let cut = |why: &str| Ok(format!("{}\n({why}; narrow the search)", clip(&out)));
        match end {
            End::Exit(1) if out.is_empty() => Ok("no matches".into()),
            // A file that cannot be read fails grep, but not what it did find.
            End::Exit(code) if code == 0 || out.lines().any(|l| !l.starts_with("grep: ")) => {
                Ok(clip(&out))
            }
            End::Exit(_) => Err(clip(&out)),
            End::TooMuch => cut("over 8 MB of matches"),
            End::TimedOut => cut("stopped after 60 s"),
            End::Stopped => Err("stopped: the session has ended".into()),
        }
    }

    fn glob(&self, args: &Value) -> Result<String, String> {
        let mut pattern = str_arg(args, "pattern")?.to_string();
        let mut base = self.path(args["path"].as_str().unwrap_or("."));
        // As with Claude Code, a bare name pattern matches at any depth.
        let bare = !pattern.contains('/');
        // An absolute pattern is searched from its last plain folder.
        if pattern.starts_with('/') {
            let wild = pattern.find(['*', '?', '[', '{']).unwrap_or(pattern.len());
            let cut = pattern[..wild].rfind('/').unwrap_or(0);
            base = PathBuf::from(&pattern[..=cut]);
            pattern = pattern[cut + 1..].to_string();
        }
        if bare {
            pattern = format!("**/{pattern}");
        }
        let patterns = braces(&pattern);
        let patterns: Vec<Vec<&str>> = patterns
            .iter()
            .map(|p| {
                p.split('/')
                    .filter(|s| !s.is_empty() && *s != ".")
                    .collect()
            })
            .collect();
        let base: PathBuf = base
            .components()
            .filter(|c| *c != Component::CurDir)
            .collect();
        if !base.is_dir() {
            return Err(format!("{}: not a folder", base.display()));
        }
        let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
        let (mut folders, mut visits) = (vec![base.clone()], 0);
        while let Some(dir) = folders.pop() {
            if lock(&self.running).stopped || visits > GLOB_VISITS {
                break;
            }
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                visits += 1;
                let path = entry.path();
                // Links are not followed into folders, so there are no loops.
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    if !SKIPPED.iter().any(|s| entry.file_name() == *s) {
                        folders.push(path);
                    }
                    continue;
                }
                let Some(rel) = path.strip_prefix(&base).ok().and_then(Path::to_str) else {
                    continue;
                };
                let parts: Vec<&str> = rel.split('/').collect();
                if patterns.iter().any(|p| path_matches(p, &parts)) {
                    let changed = entry.metadata().and_then(|m| m.modified());
                    found.push((changed.unwrap_or(SystemTime::UNIX_EPOCH), path));
                }
            }
        }
        if found.is_empty() {
            return Ok("no files match".into());
        }
        // Newest first.
        found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let more = found.len() > GLOB_RESULTS || visits > GLOB_VISITS;
        let mut list: Vec<String> = found
            .iter()
            .take(GLOB_RESULTS)
            .map(|(_, p)| p.display().to_string())
            .collect();
        if more {
            list.push("(more not shown; narrow the pattern)".into());
        }
        Ok(clip(&list.join("\n")))
    }

    fn bash(&self, args: &Value) -> Result<String, String> {
        let command = str_arg(args, "command")?;
        let ms = args["timeout"]
            .as_u64()
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .clamp(1, MAX_TIMEOUT_MS);
        let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty());
        let shell = shell.unwrap_or_else(|| "/bin/sh".into());
        let mut cmd = Command::new(&shell);
        // zsh would lower a background job's priority, and at the lowest one
        // already it prints that it cannot, into the command's output.
        if Path::new(&shell).file_name() == Some("zsh".as_ref()) {
            cmd.args(["-o", "nobgnice"]);
        }
        cmd.arg("-lc").arg(command);
        let (end, out) = self.run_group(cmd, Duration::from_millis(ms))?;
        let text = clip(&out);
        let why = match end {
            End::Exit(0) if text.trim().is_empty() => return Ok("(no output)".into()),
            End::Exit(0) => return Ok(text),
            End::Exit(code) => format!("exit code {code}"),
            End::TimedOut => format!("stopped: it ran for more than {ms} ms"),
            End::TooMuch => "stopped: it printed more than 8 MB".into(),
            End::Stopped => "stopped: the session has ended".into(),
        };
        Err(format!("{text}\n{why}"))
    }

    pub fn call(&self, name: &str, args: &Value) -> Result<Reply, String> {
        match name {
            "Read" => self.read(args),
            "Write" => self.write(args),
            "Edit" => self.edit(args),
            "Grep" => self.grep(args),
            "Glob" => self.glob(args),
            "Bash" => self.bash(args),
            _ => Err(format!("no such tool: {name}")),
        }
        .map(Reply::text)
    }
}

pub fn tools() -> Value {
    let path = |d: &str| json!({"type": "string", "description": d});
    let file = path("Path on the remote machine: absolute, or relative to the project folder.");
    let folder = path("Where to search on the remote machine (default: the project folder).");
    json!([
        {
            "name": "Read",
            "description": "Read a text file on the remote machine, with line numbers.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "properties": {
                "file_path": file,
                "offset": {"type": "integer", "minimum": 1, "description": "First line (default 1)."},
                "limit": {"type": "integer", "minimum": 1, "description": "How many lines (default 2000)."}
            }, "required": ["file_path"]}
        },
        {
            "name": "Write",
            "description": "Create or replace a whole file on the remote machine. To replace an existing file, Read it first.",
            "inputSchema": {"type": "object", "properties": {
                "file_path": file,
                "content": {"type": "string"}
            }, "required": ["file_path", "content"]}
        },
        {
            "name": "Edit",
            "description": "Replace exact text in a file on the remote machine. Read the file first; leave out the line numbers.",
            "inputSchema": {"type": "object", "properties": {
                "file_path": file,
                "old_string": {"type": "string", "description": "The exact text to replace; must be unique unless replace_all."},
                "new_string": {"type": "string"},
                "replace_all": {"type": "boolean"}
            }, "required": ["file_path", "old_string", "new_string"]}
        },
        {
            "name": "Grep",
            "description": "Search file contents on the remote machine with an extended regular expression. Skips .git, node_modules and target.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "properties": {
                "pattern": {"type": "string"},
                "path": folder
            }, "required": ["pattern"]}
        },
        {
            "name": "Glob",
            "description": "Find files on the remote machine by name pattern, such as **/*.rs, newest first. Skips .git, node_modules and target.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "properties": {
                "pattern": {"type": "string"},
                "path": folder
            }, "required": ["pattern"]}
        },
        {
            "name": "Bash",
            "description": "Run a shell command on the remote machine, in the project folder: builds, tests, git. Each call is a new shell. It is stopped, with all it started, at the time limit.",
            "inputSchema": {"type": "object", "properties": {
                "command": {"type": "string"},
                "timeout": {"type": "integer", "minimum": 1, "maximum": MAX_TIMEOUT_MS, "description": "In milliseconds (default 120000)."},
                "description": {"type": "string", "description": "What the command does, in a few words."}
            }, "required": ["command"]}
        }
    ])
}

/// The project folder the header line names; it must be an absolute path.
fn root_of(header: &str) -> Option<PathBuf> {
    let header: Value = serde_json::from_str(header).ok()?;
    let root = PathBuf::from(header["root"].as_str()?);
    root.is_absolute().then_some(root)
}

/// Serve the MCP input, stopping every command when it is over: a call still
/// running would otherwise hold [`serve`] open.
fn serve_tools(tools: &Tools, input: impl BufRead, out: &mut (impl Write + Send)) {
    let input = Ending { input, tools };
    serve(input, out, &self::tools(), false, &|name, args| {
        tools.call(name, args)
    });
}

/// Input that calls [`Tools::stop_all`] at its end, on a read error, and when
/// [`serve`] gives up on it.
struct Ending<'a, R> {
    input: R,
    tools: &'a Tools,
}

impl<R: BufRead> Read for Ending<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.fill_buf()?.read(buf)?;
        self.consume(n);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for Ending<'_, R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        let got = self.input.fill_buf();
        match &got {
            Ok([]) => self.tools.stop_all(),
            Err(e) if e.kind() != std::io::ErrorKind::Interrupted => self.tools.stop_all(),
            _ => {}
        }
        got
    }

    fn consume(&mut self, n: usize) {
        self.input.consume(n)
    }
}

impl<R> Drop for Ending<'_, R> {
    fn drop(&mut self) {
        self.tools.stop_all();
    }
}

/// The exit code: non-zero without a usable header.
pub fn run() -> i32 {
    // A Mac gone silent is the end of the input: running commands end with it.
    let mut input = std::io::BufReader::new(Beating::new(std::io::stdin(), beat::silence()));
    let mut header = String::new();
    let root = input
        .read_line(&mut header)
        .ok()
        .and_then(|_| root_of(&header));
    let Some(root) = root else {
        eprintln!(
            "hmux-hook remote-tools: the first line must be a header with an absolute \"root\""
        );
        return 1;
    };
    serve_tools(&Tools::new(root), input, &mut std::io::stdout());
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::BufReader;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::Path;
    use std::time::Instant;

    fn tools_in() -> (tempfile::TempDir, Tools) {
        let dir = tempfile::tempdir().unwrap();
        let tools = Tools::new(dir.path().to_path_buf());
        (dir, tools)
    }

    fn ok(t: &Tools, name: &str, args: Value) -> String {
        t.call(name, &args).unwrap().text
    }

    fn err(t: &Tools, name: &str, args: Value) -> String {
        t.call(name, &args).unwrap_err()
    }

    fn entries(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    fn pids(file: &Path, n: usize) -> Vec<i32> {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let s = fs::read_to_string(file).unwrap_or_default();
            if s.ends_with('\n') && s.lines().count() == n {
                return s.lines().map(|l| l.trim().parse().unwrap()).collect();
            }
            assert!(Instant::now() < end, "no pids");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn gone(pids: &[i32]) {
        let end = Instant::now() + Duration::from_secs(3);
        // SAFETY: signal 0 only asks whether the process is there.
        while pids.iter().any(|p| unsafe { libc::kill(*p, 0) } == 0) {
            assert!(Instant::now() < end, "still running: {pids:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    const TWO_SLEEPS: &str = "sleep 60 & echo $! >> pids; sh -c 'echo $$ >> pids; exec sleep 60'";

    #[test]
    fn replace_needs_one_match_unless_all() {
        assert_eq!(replace("a b", "b", "c", false).unwrap(), "a c");
        assert!(replace("a a", "a", "c", false).is_err());
        assert_eq!(replace("a a", "a", "c", true).unwrap(), "c c");
        assert!(replace("a", "z", "c", false).is_err());
        assert!(replace("a", "", "c", true).is_err());
    }

    #[test]
    fn reading_says_when_there_is_more() {
        let t = numbered("a\nb\nc\n", 2, 1);
        assert!(t.starts_with("2\tb\n") && t.contains("offset 3"), "{t}");
        assert_eq!(numbered("a\nb\n", 1, 9), "1\ta\n2\tb\n");
    }

    #[test]
    fn write_then_edit_keeps_mode_and_symlink() {
        let (dir, t) = tools_in();
        let real = dir.path().join("run.sh");
        let link = dir.path().join("link.sh");
        fs::write(&real, "old\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).unwrap();
        symlink("run.sh", &link).unwrap();
        ok(&t, "Read", json!({"file_path": "link.sh"}));
        ok(
            &t,
            "Write",
            json!({"file_path": "link.sh", "content": "one\n"}),
        );
        ok(
            &t,
            "Edit",
            json!({"file_path": "link.sh", "old_string": "one", "new_string": "two"}),
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), "two\n");
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(entries(dir.path()), 2);
    }

    #[test]
    fn write_makes_folders_and_follows_a_dangling_link() {
        let (dir, t) = tools_in();
        symlink("deep/new.txt", dir.path().join("link")).unwrap();
        ok(&t, "Write", json!({"file_path": "link", "content": "x"}));
        assert_eq!(
            fs::read_to_string(dir.path().join("deep/new.txt")).unwrap(),
            "x"
        );
        assert!(fs::symlink_metadata(dir.path().join("link"))
            .unwrap()
            .is_symlink());
    }

    #[test]
    fn a_failed_change_leaves_the_file_and_no_temporary_one() {
        let (dir, t) = tools_in();
        fs::write(dir.path().join("f"), "a a").unwrap();
        fs::create_dir(dir.path().join("d")).unwrap();
        ok(&t, "Read", json!({"file_path": "f"}));
        err(
            &t,
            "Edit",
            json!({"file_path": "f", "old_string": "a", "new_string": "b"}),
        );
        err(&t, "Write", json!({"file_path": "d", "content": "x"}));
        fs::set_permissions(dir.path().join("d"), fs::Permissions::from_mode(0o555)).unwrap();
        err(&t, "Write", json!({"file_path": "d/g", "content": "x"}));
        assert_eq!(fs::read_to_string(dir.path().join("f")).unwrap(), "a a");
        assert_eq!(
            (entries(dir.path()), entries(&dir.path().join("d"))),
            (2, 0)
        );
    }

    #[test]
    fn edit_refuses_when_the_file_changed_since_it_was_read() {
        let (dir, t) = tools_in();
        let f = dir.path().join("f");
        fs::write(&f, "one\n").unwrap();
        ok(&t, "Read", json!({"file_path": "f"}));
        fs::write(&f, "one more\n").unwrap();
        let e = err(
            &t,
            "Edit",
            json!({"file_path": "f", "old_string": "one", "new_string": "two"}),
        );
        assert!(e.contains("changed"), "{e}");
        assert_eq!(fs::read_to_string(&f).unwrap(), "one more\n");
    }

    #[test]
    fn edit_needs_a_read_first() {
        let (dir, t) = tools_in();
        fs::write(dir.path().join("f"), "one\n").unwrap();
        let e = err(
            &t,
            "Edit",
            json!({"file_path": "f", "old_string": "one", "new_string": "two"}),
        );
        assert!(e.contains("Read it first"), "{e}");
        assert_eq!(fs::read_to_string(dir.path().join("f")).unwrap(), "one\n");
    }

    #[test]
    fn write_over_an_existing_file_needs_a_read_first() {
        let (dir, t) = tools_in();
        let f = dir.path().join("f");
        fs::write(&f, "one\n").unwrap();
        let e = err(&t, "Write", json!({"file_path": "f", "content": "two"}));
        assert!(e.contains("Read it first"), "{e}");
        assert_eq!(fs::read_to_string(&f).unwrap(), "one\n");
        assert_eq!(entries(dir.path()), 1);
        ok(&t, "Read", json!({"file_path": "f"}));
        ok(&t, "Write", json!({"file_path": "f", "content": "two"}));
        // What it wrote counts as seen.
        ok(&t, "Write", json!({"file_path": "f", "content": "three"}));
        assert_eq!(fs::read_to_string(&f).unwrap(), "three");
    }

    #[test]
    fn write_refuses_when_the_file_changed_since_it_was_read() {
        let (dir, t) = tools_in();
        let f = dir.path().join("f");
        fs::write(&f, "one\n").unwrap();
        ok(&t, "Read", json!({"file_path": "f"}));
        for other in [b"one more\n".as_slice(), &[0xff, 0xfe]] {
            fs::write(&f, other).unwrap();
            let e = err(&t, "Write", json!({"file_path": "f", "content": "two"}));
            assert!(e.contains("changed"), "{e}");
            assert_eq!(fs::read(&f).unwrap(), other);
        }
    }

    #[test]
    fn a_new_file_counts_as_seen_through_a_linked_folder() {
        let (dir, t) = tools_in();
        fs::create_dir(dir.path().join("real")).unwrap();
        symlink("real", dir.path().join("via")).unwrap();
        for p in ["via/a", "via/new/../b"] {
            ok(&t, "Write", json!({"file_path": p, "content": "one"}));
            ok(
                &t,
                "Edit",
                json!({"file_path": p, "old_string": "one", "new_string": "two"}),
            );
            ok(&t, "Write", json!({"file_path": p, "content": "three"}));
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("real/a")).unwrap(),
            "three"
        );
    }

    #[test]
    fn a_background_command_does_not_hold_the_call_and_ends_with_the_input() {
        let (dir, t) = tools_in();
        let start = Instant::now();
        let out = ok(
            &t,
            "Bash",
            json!({"command": "sleep 60 & echo $! >> pids; echo up"}),
        );
        assert!(start.elapsed() < Duration::from_secs(3));
        assert_eq!(out, "up\n");
        let e = err(
            &t,
            "Bash",
            json!({"command": "sleep 60 & echo $! >> pids; exit 3"}),
        );
        assert!(e.contains("exit code 3"), "{e}");
        let e = err(
            &t,
            "Bash",
            json!({"command": "sleep 60 & echo $! >> pids; kill -9 $$"}),
        );
        assert!(e.contains("exit code 137"), "{e}");
        let left = pids(&dir.path().join("pids"), 3);
        // SAFETY: signal 0 only asks whether the process is there.
        assert!(left.iter().all(|p| unsafe { libc::kill(*p, 0) } == 0));
        serve_tools(&t, &b""[..], &mut Vec::new());
        gone(&left);
    }

    /// zsh would lower a background job's priority, and at the lowest one it
    /// says it cannot: in the output of a command that did nothing wrong.
    #[test]
    fn zsh_leaves_a_background_jobs_priority_alone() {
        let (_dir, t) = tools_in();
        let command = r#"[ -z "$ZSH_VERSION" ] || echo $options[bgnice]"#;
        let out = ok(&t, "Bash", json!({"command": command}));
        assert!(out == "off\n" || out == "(no output)", "{out}");
    }

    #[test]
    fn a_background_command_may_go_on_printing() {
        let (dir, t) = tools_in();
        let command = "(sleep 2; head -c 9000000 /dev/zero; touch survived) & echo up";
        assert_eq!(ok(&t, "Bash", json!({"command": command})), "up\n");
        let end = Instant::now() + Duration::from_secs(10);
        while !dir.path().join("survived").exists() {
            assert!(Instant::now() < end, "it was cut off");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn grep_keeps_its_matches_when_a_file_cannot_be_read() {
        let (dir, t) = tools_in();
        fs::write(dir.path().join("open"), "needle\n").unwrap();
        let shut = dir.path().join("shut");
        fs::write(&shut, "needle\n").unwrap();
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
        let out = ok(&t, "Grep", json!({"pattern": "needle"}));
        assert!(out.contains("open:1:needle"), "{out}");
        err(&t, "Grep", json!({"pattern": "needle", "path": "shut"}));
        err(&t, "Grep", json!({"pattern": "("}));
    }

    #[test]
    fn read_refuses_what_is_not_a_small_text_file() {
        let (dir, t) = tools_in();
        fs::write(dir.path().join("bin"), [0xff, 0xfe]).unwrap();
        fs::write(dir.path().join("big"), vec![b'a'; OUTPUT_LIMIT + 1]).unwrap();
        for p in ["bin", "big", "/dev/zero", "missing"] {
            err(&t, "Read", json!({"file_path": p}));
        }
    }

    #[test]
    fn bash_returns_output_and_exit_code() {
        let (dir, t) = tools_in();
        let e = err(&t, "Bash", json!({"command": "echo hi; exit 3"}));
        assert!(e.contains("hi") && e.contains("exit code 3"), "{e}");
        // Both streams, run in the root.
        let out = ok(&t, "Bash", json!({"command": "pwd -P; echo oops >&2"}));
        let root = dir.path().canonicalize().unwrap();
        assert!(
            out.contains(root.to_str().unwrap()) && out.contains("oops"),
            "{out}"
        );
    }

    #[test]
    fn bash_stops_its_whole_group_at_the_timeout() {
        let (dir, t) = tools_in();
        let start = Instant::now();
        let e = err(&t, "Bash", json!({"command": TWO_SLEEPS, "timeout": 5_000}));
        assert!(start.elapsed() < Duration::from_secs(20), "{e}");
        assert!(e.contains("5000 ms"), "{e}");
        gone(&pids(&dir.path().join("pids"), 2));
    }

    #[test]
    fn bash_stops_endless_output() {
        let (_dir, t) = tools_in();
        let start = Instant::now();
        let e = err(&t, "Bash", json!({"command": "yes"}));
        assert!(start.elapsed() < Duration::from_secs(30));
        assert!(
            e.contains("8 MB") && e.chars().count() < 40_000,
            "{}",
            e.len()
        );
    }

    #[test]
    fn closing_stdin_ends_running_commands() {
        let (dir, t) = tools_in();
        let t = std::sync::Arc::new(t);
        let (from, mut to) = std::io::pipe().unwrap();
        let server = {
            let t = t.clone();
            std::thread::spawn(move || {
                serve_tools(&t, BufReader::new(from), &mut Vec::new());
            })
        };
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "Bash", "arguments": {"command": TWO_SLEEPS}}});
        writeln!(to, "{call}").unwrap();
        let running = pids(&dir.path().join("pids"), 2);
        drop(to);
        gone(&running);
        server.join().unwrap();
        err(&t, "Bash", json!({"command": "touch late"}));
        assert!(!dir.path().join("late").exists());
    }

    #[test]
    fn grep_and_glob_skip_git_and_node_modules() {
        let (dir, t) = tools_in();
        for p in [
            "src/deep/a.rs",
            "b.rs",
            ".git/c.rs",
            "node_modules/d.rs",
            "src/e.ts",
        ] {
            let p = dir.path().join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "needle\n").unwrap();
        }
        let found = |name: &str, args: Value| {
            let out = ok(&t, name, args);
            ["a.rs", "b.rs", "c.rs", "d.rs", "e.ts"].map(|f| out.contains(f))
        };
        assert_eq!(
            found("Grep", json!({"pattern": "need"})),
            [true, true, false, false, true]
        );
        assert_eq!(
            found("Glob", json!({"pattern": "**/*.rs"})),
            [true, true, false, false, false]
        );
        assert_eq!(
            found("Glob", json!({"pattern": "*.{rs,ts}"})),
            [true, true, false, false, true]
        );
        assert_eq!(
            found("Glob", json!({"pattern": "src/*.ts"})),
            [false, false, false, false, true]
        );
        assert_eq!(
            found("Glob", json!({"pattern": "**/*.rs", "path": "src"})),
            [true, false, false, false, false]
        );
        let abs = format!("{}/src/**/*.rs", dir.path().display());
        assert_eq!(
            found("Glob", json!({"pattern": abs})),
            [true, false, false, false, false]
        );
        // A whole path names that file only.
        let one = format!("{}/b.rs", dir.path().display());
        fs::write(dir.path().join("src/b.rs"), "").unwrap();
        assert_eq!(ok(&t, "Glob", json!({"pattern": one.clone()})), one);
        assert_eq!(ok(&t, "Grep", json!({"pattern": "absent"})), "no matches");
    }

    #[test]
    fn reading_tools_say_so_and_names_match_claude_code() {
        let list = tools();
        let got: Vec<_> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                assert!(t["description"]
                    .as_str()
                    .unwrap()
                    .contains("remote machine"));
                (
                    t["name"].as_str().unwrap(),
                    t["annotations"]["readOnlyHint"] == true,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("Read", true),
                ("Write", false),
                ("Edit", false),
                ("Grep", true),
                ("Glob", true),
                ("Bash", false)
            ]
        );
    }

    #[test]
    fn the_header_must_name_an_absolute_root() {
        assert_eq!(
            root_of(r#"{"root": "/p", "env": {"A": "b"}, "x": 1}"#),
            Some("/p".into())
        );
        for bad in ["", "{}", r#"{"root": "p"}"#, r#"{"root": 1}"#, "nonsense"] {
            assert_eq!(root_of(bad), None, "{bad}");
        }
    }
}
