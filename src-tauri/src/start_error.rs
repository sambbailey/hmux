//! Why the server did not start, as a code the page can show a screen for.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::Duration;

use serde::Serialize;

use crate::server_agent::{self, Method};
use crate::server_link::{self, Client, Failure, Installed, Verdict};

const LOG_LINES: usize = 200;
/// Enough for [`LOG_LINES`]; a log is not read whole.
const LOG_TAIL: u64 = 256 * 1024;
const LSOF_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Code {
    None,
    Off,
    Port,
    Newer,
    Older,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartError {
    pub code: Code,
    pub message: String,
    /// The app's version.
    pub app: String,
    /// The running server's, when it is why.
    pub server: Option<String>,
    pub port: u16,
    /// Who has the port.
    pub program: Option<String>,
    pub log: Vec<String>,
}

/// What is known about a failed start.
#[derive(Default)]
pub struct Facts {
    pub message: String,
    pub port: u16,
    /// The server's verdict and version, if it was asked.
    pub refused: Option<(Verdict, String)>,
    /// Waiting to be allowed in Login Items.
    pub needs_approval: bool,
    pub log: String,
    /// The log's lines that hold it are left out.
    pub token: String,
}

/// The program on the port, unless it is our server, in `lsof -F pcn` output.
pub fn port_owner(lsof: &str) -> Option<String> {
    let mut names = lsof.lines().filter_map(|l| l.strip_prefix('c'));
    if names.clone().any(|n| n == "hmux-daemon") {
        return None;
    }
    names.next().map(str::to_string)
}

/// `listener` gives lsof's output for a port. It is asked only when nothing
/// else says why.
pub fn start_error(facts: Facts, listener: impl FnOnce(u16) -> String) -> StartError {
    let (mut server, mut program) = (None, None);
    let code = match facts.refused {
        _ if facts.needs_approval => Code::Off,
        Some((Verdict::Newer, version)) => {
            server = Some(version);
            Code::Newer
        }
        Some((Verdict::StillOlder, version)) => {
            server = Some(version);
            Code::Older
        }
        _ => {
            program = port_owner(&listener(facts.port));
            match program {
                Some(_) => Code::Port,
                None => Code::None,
            }
        }
    };
    let lines: Vec<&str> = facts
        .log
        .lines()
        .filter(|l| facts.token.is_empty() || !l.contains(&facts.token))
        .collect();
    let log = lines[lines.len().saturating_sub(LOG_LINES)..]
        .iter()
        .map(|l| l.to_string())
        .collect();
    StartError {
        code,
        message: facts.message,
        app: env!("CARGO_PKG_VERSION").into(),
        server,
        port: facts.port,
        program,
        log,
    }
}

fn tail(file: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(file)?;
    let skip = f.metadata()?.len().saturating_sub(LOG_TAIL);
    f.seek(SeekFrom::Start(skip))?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes)?;
    // The first line may have been cut, through the token too.
    let start = match skip {
        0 => 0,
        _ => bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |i| i + 1),
    };
    Ok(String::from_utf8_lossy(&bytes[start..]).into_owned())
}

fn piped(command: &mut Command) -> std::io::Result<Child> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
}

/// What `child` prints, or nothing if that takes longer than `limit`.
fn output_within(child: std::io::Result<Child>, limit: Duration) -> String {
    let Ok(mut child) = child else {
        return String::new();
    };
    let (tx, rx) = channel();
    let out = child.stdout.take();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut out) = out {
            let _ = out.read_to_end(&mut bytes);
        }
        let _ = tx.send(bytes);
    });
    let bytes = rx.recv_timeout(limit);
    // Nothing more is wanted of it. Not waited for here: it may be stuck.
    let _ = child.kill();
    std::thread::spawn(move || child.wait());
    String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned()
}

/// Whether another program has the port.
pub fn port_is_taken(port: u16) -> bool {
    port_owner(&listener(port)).is_some()
}

fn listener(port: u16) -> String {
    let mut lsof = Command::new("/usr/sbin/lsof");
    lsof.args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-F", "pcn"]);
    output_within(piped(&mut lsof), LSOF_WAIT)
}

/// Only SMAppService asks the owner; a test run's plist does not.
fn waits_for_approval(method: Method, smapp: impl FnOnce() -> bool) -> bool {
    method == Method::SmApp && smapp()
}

/// Look around and say why `failure` happened. Can run lsof: not on the main
/// thread.
pub fn describe(client: &Client, installed: &Installed, failure: Failure) -> StartError {
    let data_dir = client.log().parent().unwrap_or(Path::new("."));
    // Without knowing the token, no line of the log is safe to show.
    let (token, log) = match std::fs::read_to_string(server_link::token_file_in(data_dir)) {
        Ok(t) => (t.trim().to_string(), tail(client.log())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), tail(client.log())),
        Err(e) => (String::new(), Err(e)),
    };
    let needs_approval = waits_for_approval(installed.method, || {
        server_agent::smapp_needs_approval(&installed.spec.label)
    });
    let facts = Facts {
        message: failure.message,
        port: client.port(),
        refused: failure.refused,
        needs_approval,
        log: log.unwrap_or_default(),
        token,
    };
    start_error(facts, listener)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Instant;

    fn facts() -> Facts {
        Facts {
            message: "no answer".into(),
            port: 47602,
            ..Facts::default()
        }
    }

    const NODE: &str = "p812\ncnode\nf23\nn127.0.0.1:47602\n";
    const DAEMON: &str = "p99\nchmux-daemon\nf7\nn127.0.0.1:47602\n";

    #[test]
    fn each_cause_has_its_code() {
        let refused = |verdict| Some((verdict, "9.9.9".to_string()));
        for (approval, refused, lsof, code) in [
            (false, None, "", "none"),
            (true, None, "", "off"),
            // Switched off says more than whoever else has the port.
            (true, None, NODE, "off"),
            (false, None, NODE, "port"),
            (false, None, DAEMON, "none"),
            (false, refused(Verdict::Newer), DAEMON, "newer"),
            (false, refused(Verdict::StillOlder), DAEMON, "older"),
        ] {
            let asked = std::cell::Cell::new(false);
            let listener = |port| {
                assert_eq!(port, 47602);
                asked.set(true);
                lsof.to_string()
            };
            let known = Facts {
                needs_approval: approval,
                refused: refused.clone(),
                ..facts()
            };
            let e = start_error(known, listener);
            // lsof is only run for the codes it decides.
            assert_eq!(asked.get(), matches!(code, "port" | "none"), "{code}");
            let version = matches!(code, "newer" | "older").then_some("9.9.9");
            assert_eq!(
                serde_json::to_value(&e).unwrap(),
                json!({
                    "code": code,
                    "message": "no answer",
                    "app": env!("CARGO_PKG_VERSION"),
                    "server": version,
                    "port": 47602,
                    "program": (code == "port").then_some("node"),
                    "log": [],
                })
            );
        }
    }

    #[test]
    fn the_port_owner_is_read_from_lsof() {
        assert_eq!(port_owner(NODE).as_deref(), Some("node"));
        assert_eq!(port_owner(DAEMON), None);
        assert_eq!(port_owner(""), None);
    }

    #[test]
    fn the_log_never_holds_the_token() {
        let nobody = |_| String::new();
        let short = Facts {
            log: "one\ntoken s3cret here\ntwo\n".into(),
            token: "s3cret".into(),
            ..facts()
        };
        let e = start_error(short, nobody);
        assert_eq!(e.log, ["one", "two"]);
        let long: String = (0..500).map(|i| format!("line {i}\n")).collect();
        let long = Facts {
            log: long,
            ..facts()
        };
        let e = start_error(long, nobody);
        assert_eq!(e.log.len(), 200);
        assert_eq!(e.log[0], "line 300");
        assert_eq!(e.log[199], "line 499");
    }

    #[test]
    fn a_command_that_hangs_is_given_up() {
        let limit = Duration::from_millis(200);
        let echo = piped(Command::new("/bin/echo").arg("hi"));
        assert_eq!(output_within(echo, Duration::from_secs(5)), "hi\n");
        let start = Instant::now();
        let sleep = piped(Command::new("/bin/sleep").arg("20"));
        assert_eq!(output_within(sleep, limit), "");
        assert!(start.elapsed() < Duration::from_secs(5));
        let missing = piped(&mut Command::new("/no/such/program"));
        assert_eq!(output_within(missing, limit), "");
    }

    /// The real hmux QA may wait for approval beside a test run.
    #[test]
    fn only_an_smappservice_server_can_wait_for_approval() {
        assert!(waits_for_approval(Method::SmApp, || true));
        assert!(!waits_for_approval(Method::SmApp, || false));
        assert!(!waits_for_approval(Method::Plist, || panic!("asked")));
    }
}
