//! The Ollama server on this Mac: which local models it has, what they can
//! do, and whether it answers. Only ever asked at [`BASE`].

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};

pub const BASE: &str = "http://127.0.0.1:11434";

const TIMEOUT: Duration = Duration::from_secs(3);

/// A model Ollama can chat with and use tools on this Mac.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModel {
    pub id: String,
    pub name: String,
    /// Bytes on disk.
    pub size: u64,
    pub vision: bool,
    pub thinking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OllamaError {
    NotInstalled,
    NotRunning,
    Failed(String),
}

impl std::fmt::Display for OllamaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OllamaError::NotInstalled => write!(f, "Ollama isn't installed"),
            OllamaError::NotRunning => write!(f, "Ollama isn't running"),
            OllamaError::Failed(e) => write!(f, "Ollama didn't answer: {e}"),
        }
    }
}

impl std::error::Error for OllamaError {}

/// Whether Ollama is on this Mac: its app, or an `ollama` command.
pub fn installed() -> bool {
    let path = hmux_core::paths::login_path();
    let apps = [
        Some(Path::new("/Applications").to_path_buf()),
        dirs::home_dir().map(|h| h.join("Applications")),
    ];
    apps.into_iter()
        .flatten()
        .any(|d| d.join("Ollama.app").is_dir())
        || std::env::split_paths(&path).any(|d| d.join("ollama").is_file())
}

/// One request. HTTP/1.0, so the answer ends with the connection.
fn ask(base: &str, path: &str, body: Option<Value>) -> Result<Value, std::io::Error> {
    let host = base.trim_start_matches("http://");
    let addr: SocketAddr = host.parse().map_err(std::io::Error::other)?;
    let mut s = TcpStream::connect_timeout(&addr, TIMEOUT)?;
    s.set_read_timeout(Some(TIMEOUT))?;
    s.set_write_timeout(Some(TIMEOUT))?;
    let (method, body) = match body {
        Some(b) => ("POST", b.to_string()),
        None => ("GET", String::new()),
    };
    write!(
        s,
        "{method} {path} HTTP/1.0\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    let (head, body) = out
        .split_once("\r\n\r\n")
        .ok_or_else(|| std::io::Error::other("no reply"))?;
    if head.split(' ').nth(1) != Some("200") {
        let status = head.lines().next().unwrap_or_default();
        return Err(std::io::Error::other(status.to_string()));
    }
    serde_json::from_str(body).map_err(std::io::Error::other)
}

fn error(e: std::io::Error, installed: bool) -> OllamaError {
    match e.kind() {
        ErrorKind::ConnectionRefused if installed => OllamaError::NotRunning,
        ErrorKind::ConnectionRefused => OllamaError::NotInstalled,
        _ => OllamaError::Failed(e.to_string()),
    }
}

/// Whether a model in `/api/tags` runs on Ollama's servers, not here.
fn is_cloud(m: &Value) -> bool {
    let name = m["name"].as_str().unwrap_or_default();
    name.ends_with("-cloud")
        || name.ends_with(":cloud")
        || m.get("remote_host").is_some()
        || m.get("remote_model").is_some()
}

fn tags(base: &str) -> Result<Vec<Value>, std::io::Error> {
    Ok(ask(base, "/api/tags", None)?["models"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

/// The names of the cloud models Ollama lists.
pub fn cloud_models(base: &str) -> Vec<String> {
    let all = tags(base).unwrap_or_default();
    all.iter()
        .filter(|m| is_cloud(m))
        .filter_map(|m| m["name"].as_str().map(String::from))
        .collect()
}

/// The models that run here, chat and use tools.
pub fn models(base: &str) -> Result<Vec<LocalModel>, OllamaError> {
    models_with(base, installed())
}

pub(crate) fn models_with(base: &str, installed: bool) -> Result<Vec<LocalModel>, OllamaError> {
    let fail = |e| error(e, installed);
    let mut out = Vec::new();
    for m in tags(base).map_err(fail)? {
        let Some(name) = m["name"].as_str() else {
            continue;
        };
        if is_cloud(&m) {
            continue;
        }
        // One that can't be shown (deleted just now) is left out.
        let Ok(show) = ask(base, "/api/show", Some(json!({ "model": name }))) else {
            continue;
        };
        let can = |c: &str| {
            show["capabilities"]
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v == c))
        };
        if !can("completion") || !can("tools") || can("embedding") || is_cloud(&show) {
            continue;
        }
        out.push(LocalModel {
            id: name.to_string(),
            name: name.to_string(),
            size: m["size"].as_u64().unwrap_or(0),
            vision: can("vision"),
            thinking: can("thinking"),
        });
    }
    Ok(out)
}

/// The context Ollama gave `model` when it loaded it; `None` while not loaded.
pub fn loaded_context(base: &str, model: &str) -> Option<u64> {
    ask(base, "/api/ps", None).ok()?["models"]
        .as_array()?
        .iter()
        .find(|m| m["name"] == model)?["context_length"]
        .as_u64()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// A fake Ollama answering each path with its JSON, on a port of its own.
    pub(crate) fn fake(answer: impl Fn(&str, &str) -> String + Send + 'static) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut r = BufReader::new(c.unwrap());
                let mut first = String::new();
                r.read_line(&mut first).unwrap();
                let mut len = 0;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let path = first.split(' ').nth(1).unwrap_or("").to_string();
                let out = answer(&path, &String::from_utf8_lossy(&body));
                write!(
                    r.get_mut(),
                    "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{out}",
                    out.len()
                )
                .unwrap();
            }
        });
        base
    }

    #[test]
    fn models_leave_out_cloud_embedding_and_toolless_ones() {
        let base = fake(|path, body| match path {
            "/api/tags" => json!({"models": [
                {"name": "gpt-oss:120b-cloud", "remote_host": "https://ollama.com", "size": 1},
                {"name": "hidden:latest", "remote_model": "x", "size": 1},
                {"name": "nomic:latest", "size": 2},
                {"name": "old:7b", "size": 3},
                {"name": "gemma4:26b", "size": 4},
            ]})
            .to_string(),
            _ => {
                let caps = if body.contains("nomic") {
                    json!(["embedding"])
                } else if body.contains("old:7b") {
                    json!(["completion"])
                } else {
                    json!(["completion", "tools", "vision"])
                };
                json!({ "capabilities": caps }).to_string()
            }
        });
        let got = models(&base).unwrap();
        assert_eq!(
            got,
            [LocalModel {
                id: "gemma4:26b".into(),
                name: "gemma4:26b".into(),
                size: 4,
                vision: true,
                thinking: false,
            }]
        );
    }

    #[test]
    fn a_closed_port_is_not_running() {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let base = format!("http://127.0.0.1:{port}");
        assert_eq!(
            models_with(&base, true).unwrap_err(),
            OllamaError::NotRunning
        );
        assert_eq!(
            models_with(&base, false).unwrap_err(),
            OllamaError::NotInstalled
        );
    }

    #[test]
    fn the_loaded_context_is_the_running_models() {
        let base = fake(|_, _| {
            json!({"models": [{"name": "gemma4:26b", "context_length": 32768}]}).to_string()
        });
        assert_eq!(loaded_context(&base, "gemma4:26b"), Some(32768));
        assert_eq!(loaded_context(&base, "other:1b"), None);
    }
}
