//! `hmux-hook remote-tools`: a stdio MCP server that gives a Claude running on
//! this machine file and command tools acting on another one, over ssh. Claude's
//! own file and command tools must be off in that session: these replace them.
//!
//! `HMUX_REMOTE_HOST` is the ssh destination, `HMUX_REMOTE_ROOT` the absolute
//! project folder there, `HMUX_REMOTE_SSH_CONFIG` an optional ssh config file.
//! Nothing here falls back to this machine: with no connection a tool fails.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::mcp::{serve, Reply};

pub const ARG: &str = "remote-tools";

/// Longest output handed to the model; the middle of a longer one is cut.
const OUTPUT_CAP: usize = 30_000;
/// Most bytes read back from one call.
const READ_CAP: u64 = 8 * 1024 * 1024;
const FILE_TIMEOUT: u64 = 30;
const DEFAULT_TIMEOUT: u64 = 120;
const MAX_TIMEOUT: u64 = 600;
const READ_LINES: usize = 2000;

/// Runs a command in a process group of its own and kills the whole group at
/// the deadline, so nothing outlives it on the remote when ssh is gone.
const DEADLINE_PL: &str = r#"my $t = shift; my $p = fork; if (!$p) { setpgrp(0, 0); exec @ARGV; exit 127 } $SIG{ALRM} = sub { kill "KILL", -$p; exit 124 }; alarm $t; waitpid $p, 0; exit($? & 127 ? 128 + ($? & 127) : $? >> 8)"#;

pub struct Remote {
    host: String,
    root: String,
    ssh_config: Option<String>,
    /// One change at a time: an edit reads, then writes.
    change: Mutex<()>,
}

struct Output {
    code: i32,
    stdout: Vec<u8>,
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn host_ok(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@'))
}

/// Split the end marker (`\n<marker>:<code>\n`) off a finished script's output.
/// Without it the script did not finish: the connection was lost.
fn split_marker(mut out: Vec<u8>, marker: &str) -> Option<Output> {
    let needle = format!("\n{marker}:");
    let at = out
        .windows(needle.len())
        .rposition(|w| w == needle.as_bytes())?;
    let code = std::str::from_utf8(&out[at + needle.len()..])
        .ok()?
        .trim()
        .parse()
        .ok()?;
    out.truncate(at);
    Some(Output { code, stdout: out })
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

impl Remote {
    pub fn new(host: String, root: String, ssh_config: Option<String>) -> Result<Remote, String> {
        if !host_ok(&host) {
            return Err(format!("not a valid ssh host: {host:?}"));
        }
        if !root.starts_with('/') {
            return Err("the remote folder must be an absolute path".into());
        }
        Ok(Remote {
            host,
            root,
            ssh_config,
            change: Mutex::new(()),
        })
    }

    fn path(&self, p: &str) -> String {
        if p.starts_with('/') {
            p.to_string()
        } else {
            format!("{}/{p}", self.root.trim_end_matches('/'))
        }
    }

    fn ssh_args(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(c) = &self.ssh_config {
            v.extend(["-F".to_string(), c.clone()]);
        }
        for o in [
            "BatchMode=yes",
            "ConnectTimeout=10",
            "ServerAliveInterval=5",
            "ServerAliveCountMax=3",
            // One connection shared by the calls, closed a minute after the last.
            "ControlMaster=auto",
            "ControlPath=~/.ssh/hmux-%C",
            "ControlPersist=60",
        ] {
            v.extend(["-o".to_string(), o.to_string()]);
        }
        v.extend(["-T".into(), "--".into(), self.host.clone()]);
        v
    }

    /// Run a POSIX sh `script` on the remote with `stdin`, for at most `secs`.
    fn sh(&self, script: &str, stdin: Vec<u8>, secs: u64) -> Result<Output, String> {
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let marker = format!("__hmux_{nanos:x}_{}", N.fetch_add(1, Ordering::Relaxed));
        let wrapped = format!("(\n{script}\n) 2>&1\nprintf '\\n{marker}:%d\\n' \"$?\"");
        let mut child = Command::new("ssh")
            .args(self.ssh_args())
            .arg(format!("exec /bin/sh -c {}", sh_quote(&wrapped)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Not piped: the shared connection keeps it open after the call.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not start ssh: {e}"))?;
        let (mut to, from) = (child.stdin.take(), child.stdout.take());
        std::thread::spawn(move || {
            if let Some(w) = to.as_mut() {
                let _ = w.write_all(&stdin);
            }
        });
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = from {
                let _ = r.take(READ_CAP + 1).read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        let got = rx.recv_timeout(Duration::from_secs(secs + 20));
        let _ = child.kill();
        let _ = child.wait();
        let out = got.map_err(|_| {
            format!(
                "no answer from {} in time; the command may have run",
                self.host
            )
        })?;
        if out.len() as u64 > READ_CAP {
            return Err("too much output (over 8 MB); narrow it down".into());
        }
        split_marker(out, &marker).ok_or_else(|| {
            format!(
                "lost or could not make the connection to {}. Nothing ran on this machine instead. The command may have run in part: check before you repeat it.",
                self.host
            )
        })
    }

    fn file_sh(&self, script: &str, stdin: Vec<u8>) -> Result<Vec<u8>, String> {
        let out = self.sh(script, stdin, FILE_TIMEOUT)?;
        if out.code == 0 {
            Ok(out.stdout)
        } else {
            Err(clip(String::from_utf8_lossy(&out.stdout).trim()))
        }
    }

    /// The file's `cksum` line and its text.
    fn fetch(&self, path: &str) -> Result<(String, String), String> {
        let p = sh_quote(path);
        let raw = self.file_sh(&format!("cksum < {p} && cat < {p}"), vec![])?;
        let nl = raw.iter().position(|b| *b == b'\n').ok_or("bad answer")?;
        let sum = String::from_utf8_lossy(&raw[..nl]).into_owned();
        let text =
            String::from_utf8(raw[nl + 1..].to_vec()).map_err(|_| "not a text file".to_string())?;
        Ok((sum, text))
    }

    /// Replace the file in one step: the new text goes to a temporary file
    /// beside it, which takes its place only once every byte has arrived and,
    /// with `was`, the file is still the one that was read.
    fn store(&self, path: &str, text: &str, was: Option<&str>) -> Result<(), String> {
        let check = was.map_or(String::new(), |sum| {
            format!(
                "[ \"$(cksum < \"$f\")\" = {} ] || {{ echo 'the file changed meanwhile; read it again'; exit 1; }}\n",
                sh_quote(sum)
            )
        });
        let script = format!(
            "f={}\n[ -d \"$f\" ] && {{ echo 'that is a folder'; exit 1; }}\n\
             if [ -L \"$f\" ]; then f=$(perl -MCwd=realpath -e 'print realpath(shift)' \"$f\"); fi\n\
             mkdir -p \"$(dirname \"$f\")\" || exit 1\n\
             t=$(mktemp \"$f.hmux.XXXXXX\") || exit 1\ntrap 'rm -f \"$t\"' EXIT\n\
             if [ -e \"$f\" ]; then cp -p \"$f\" \"$t\" || exit 1; else chmod \"$(printf '%o' $((0666 & ~$(umask))))\" \"$t\"; fi\n\
             cat > \"$t\" || exit 1\n\
             [ \"$(($(wc -c < \"$t\")))\" = {} ] || {{ echo 'the file did not arrive whole; nothing was changed'; exit 1; }}\n\
             {check}mv -f \"$t\" \"$f\"",
            sh_quote(path),
            text.len()
        );
        self.file_sh(&script, text.as_bytes().to_vec()).map(|_| ())
    }

    fn bash(&self, command: &str, secs: u64) -> Result<String, String> {
        let script = format!(
            "cd {} || exit 1\nexec perl -e {} {secs} \"${{SHELL:-/bin/sh}}\" -lc {} < /dev/null",
            sh_quote(&self.root),
            sh_quote(DEADLINE_PL),
            sh_quote(command)
        );
        let out = self.sh(&script, vec![], secs)?;
        let text = clip(&String::from_utf8_lossy(&out.stdout));
        match out.code {
            0 if text.trim().is_empty() => Ok("(no output)".into()),
            0 => Ok(text),
            124 => Err(format!(
                "{text}\nexit code 124 (stopped if it ran for {secs} s)"
            )),
            c => Err(format!("{text}\nexit code {c}")),
        }
    }

    pub fn call(&self, name: &str, args: &Value) -> Result<Reply, String> {
        let num = |k: &str| args[k].as_u64();
        let text = match name {
            "read" => {
                let (_, t) = self.fetch(&self.path(str_arg(args, "path")?))?;
                clip(&numbered(
                    &t,
                    num("offset").unwrap_or(1) as usize,
                    num("limit").map_or(READ_LINES, |n| n as usize),
                ))
            }
            "write" => {
                let p = self.path(str_arg(args, "path")?);
                let _one = self.change.lock().unwrap_or_else(|e| e.into_inner());
                self.store(&p, str_arg(args, "content")?, None)?;
                format!("wrote {p}")
            }
            "edit" => {
                let p = self.path(str_arg(args, "path")?);
                let _one = self.change.lock().unwrap_or_else(|e| e.into_inner());
                let (sum, t) = self.fetch(&p)?;
                let new = replace(
                    &t,
                    str_arg(args, "old_string")?,
                    str_arg(args, "new_string")?,
                    args["replace_all"].as_bool().unwrap_or(false),
                )?;
                self.store(&p, &new, Some(&sum))?;
                format!("edited {p}")
            }
            "search" => {
                let p = self.path(args["path"].as_str().unwrap_or("."));
                let out = self.sh(
                    &format!(
                        "grep -rnIE --exclude-dir=.git --exclude-dir=node_modules --exclude-dir=target -e {} -- {} | head -n 500",
                        sh_quote(str_arg(args, "pattern")?),
                        sh_quote(&p)
                    ),
                    vec![],
                    FILE_TIMEOUT,
                )?;
                let t = String::from_utf8_lossy(&out.stdout).into_owned();
                if t.trim().is_empty() {
                    "no matches".into()
                } else {
                    clip(&t)
                }
            }
            "bash" => self.bash(
                str_arg(args, "command")?,
                num("timeout_seconds")
                    .unwrap_or(DEFAULT_TIMEOUT)
                    .clamp(1, MAX_TIMEOUT),
            )?,
            _ => return Err(format!("no such tool: {name}")),
        };
        Ok(Reply::text(text))
    }
}

pub fn tools() -> Value {
    let path = json!({"type": "string", "description": "Path on the remote machine: absolute, or relative to the project folder."});
    json!([
        {
            "name": "read",
            "description": "Read a text file on the remote machine, with line numbers.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "properties": {
                "path": path,
                "offset": {"type": "integer", "minimum": 1, "description": "First line (default 1)."},
                "limit": {"type": "integer", "minimum": 1, "description": "How many lines (default 2000)."}
            }, "required": ["path"]}
        },
        {
            "name": "write",
            "description": "Create or replace a whole file on the remote machine.",
            "inputSchema": {"type": "object", "properties": {
                "path": path,
                "content": {"type": "string"}
            }, "required": ["path", "content"]}
        },
        {
            "name": "edit",
            "description": "Replace exact text in a file on the remote machine. Read the file first; leave out the line numbers.",
            "inputSchema": {"type": "object", "properties": {
                "path": path,
                "old_string": {"type": "string", "description": "The exact text to replace; must be unique unless replace_all."},
                "new_string": {"type": "string"},
                "replace_all": {"type": "boolean"}
            }, "required": ["path", "old_string", "new_string"]}
        },
        {
            "name": "search",
            "description": "Search file contents on the remote machine with an extended regular expression. Skips .git, node_modules and target.",
            "annotations": {"readOnlyHint": true},
            "inputSchema": {"type": "object", "properties": {
                "pattern": {"type": "string"},
                "path": path
            }, "required": ["pattern"]}
        },
        {
            "name": "bash",
            "description": "Run a shell command on the remote machine, in the project folder: builds, tests, git. Each call is a new shell. It is stopped at the time limit.",
            "inputSchema": {"type": "object", "properties": {
                "command": {"type": "string"},
                "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": MAX_TIMEOUT, "description": "Default 120."}
            }, "required": ["command"]}
        }
    ])
}

pub fn run() {
    let var = |k| hmux_core::env::var(k);
    let remote = Remote::new(
        var("REMOTE_HOST").unwrap_or_default(),
        var("REMOTE_ROOT").unwrap_or_default(),
        var("REMOTE_SSH_CONFIG"),
    );
    serve(
        std::io::stdin().lock(),
        &mut std::io::stdout(),
        &tools(),
        &|name, args| match &remote {
            Ok(r) => r.call(name, args),
            Err(e) => Err(e.clone()),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_without_the_end_marker_is_a_lost_connection() {
        assert!(split_marker(b"half an ans".to_vec(), "M").is_none());
        assert!(split_marker(b"x\nM:".to_vec(), "M").is_none());
        let o = split_marker(b"hi\n\nM:3\n".to_vec(), "M").unwrap();
        assert_eq!((o.code, o.stdout.as_slice()), (3, b"hi\n".as_slice()));
    }

    #[test]
    fn replace_needs_one_match_unless_all() {
        assert_eq!(replace("a b", "b", "c", false).unwrap(), "a c");
        assert!(replace("a a", "a", "c", false).is_err());
        assert_eq!(replace("a a", "a", "c", true).unwrap(), "c c");
        assert!(replace("a", "z", "c", false).is_err());
        assert!(replace("a", "", "c", true).is_err());
    }

    #[test]
    fn hosts_cannot_be_ssh_options() {
        for bad in ["", "-oProxyCommand=x", "a b", "a;b", "$(x)"] {
            assert!(Remote::new(bad.into(), "/p".into(), None).is_err(), "{bad}");
        }
        assert!(Remote::new("me@mac.local".into(), "/p".into(), None).is_ok());
        assert!(Remote::new("mac".into(), "p".into(), None).is_err());
    }

    #[test]
    fn quoting_survives_a_shell() {
        let s = "it's $HOME `x` \"q\"\nnew";
        let out = Command::new("sh")
            .args(["-c", &format!("printf %s {}", sh_quote(s))])
            .output()
            .unwrap();
        assert_eq!(out.stdout, s.as_bytes());
    }

    #[test]
    fn reading_says_when_there_is_more() {
        let t = numbered("a\nb\nc\n", 2, 1);
        assert!(t.starts_with("2\tb\n") && t.contains("offset 3"), "{t}");
        assert_eq!(numbered("a\nb\n", 1, 9), "1\ta\n2\tb\n");
    }
}
