//! Why the server did not start, as a code the page can show a screen for.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::Command;

use serde::Serialize;

use crate::server_link::{self, Client, Failure, Verdict};
use crate::{server_agent, FLAVOR};

const LOG_LINES: usize = 200;
/// Enough for [`LOG_LINES`]; a log is not read whole.
const LOG_TAIL: u64 = 256 * 1024;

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
    /// Of whoever listens on the port.
    pub lsof: String,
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

pub fn start_error(facts: Facts) -> StartError {
    let owner = port_owner(&facts.lsof);
    let (code, server) = match facts.refused {
        _ if facts.needs_approval => (Code::Off, None),
        Some((Verdict::Newer, version)) => (Code::Newer, Some(version)),
        Some((Verdict::StillOlder, version)) => (Code::Older, Some(version)),
        _ if owner.is_some() => (Code::Port, None),
        _ => (Code::None, None),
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
        program: owner.filter(|_| code == Code::Port),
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

fn listener(port: u16) -> String {
    Command::new("/usr/sbin/lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-F", "pcn"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Look around and say why `failure` happened. Runs lsof: not on the main
/// thread.
pub fn describe(client: &Client, failure: Failure) -> StartError {
    let data_dir = client.log().parent().unwrap_or(Path::new("."));
    // Without knowing the token, no line of the log is safe to show.
    let (token, log) = match std::fs::read_to_string(server_link::token_file_in(data_dir)) {
        Ok(t) => (t.trim().to_string(), tail(client.log())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (String::new(), tail(client.log())),
        Err(e) => (String::new(), Err(e)),
    };
    start_error(Facts {
        message: failure.message,
        port: client.port(),
        refused: failure.refused,
        needs_approval: server_agent::smapp_needs_approval(&FLAVOR.server_label()),
        lsof: listener(client.port()),
        log: log.unwrap_or_default(),
        token,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
            let e = start_error(Facts {
                needs_approval: approval,
                refused: refused.clone(),
                lsof: lsof.into(),
                ..facts()
            });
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
        let e = start_error(Facts {
            log: "one\ntoken s3cret here\ntwo\n".into(),
            token: "s3cret".into(),
            ..facts()
        });
        assert_eq!(e.log, ["one", "two"]);
        let long: String = (0..500).map(|i| format!("line {i}\n")).collect();
        let e = start_error(Facts {
            log: long,
            ..facts()
        });
        assert_eq!(e.log.len(), 200);
        assert_eq!(e.log[0], "line 300");
        assert_eq!(e.log[199], "line 499");
    }
}
