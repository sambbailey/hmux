//! The `hmux-voice` sidecar as a `VoiceEngine`: JSONL commands on its stdin,
//! events on its stdout. Spawned on first use and kept for the app run; if it
//! exits mid-session the session ends with an `engine` error and the next
//! `start` spawns a fresh one.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::protocol::{command_line, parse_line, VoiceCmd, VoiceEvent};
use super::{Sink, VoiceEngine};

/// `build.rs` drops a tiny shell stub in place of sidecars it hasn't built;
/// anything this small is that stub, not the real binary.
const PLACEHOLDER_MAX: u64 = 1024;

/// The bundled sidecar next to the app binary, if it is the real one.
pub fn sidecar_path() -> Option<PathBuf> {
    sidecar_path_in(std::env::current_exe().ok()?.parent()?)
}

pub fn sidecar_path_in(dir: &Path) -> Option<PathBuf> {
    let p = dir.join("hmux-voice");
    let len = std::fs::metadata(&p).ok()?.len();
    (len > PLACEHOLDER_MAX).then_some(p)
}

type SinkSlot = Arc<Mutex<Option<Arc<Sink>>>>;

struct Running {
    child: Child,
    stdin: ChildStdin,
    alive: Arc<AtomicBool>,
}

pub struct SidecarEngine {
    path: PathBuf,
    run: Option<Running>,
    /// The live session's sink; `None` between sessions.
    sink: SinkSlot,
}

impl SidecarEngine {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            run: None,
            sink: Arc::new(Mutex::new(None)),
        }
    }

    fn ensure_running(&mut self) -> Result<&mut Running, String> {
        let dead = match self.run.as_mut() {
            None => true,
            Some(r) => !r.alive.load(Ordering::SeqCst) || matches!(r.child.try_wait(), Ok(Some(_))),
        };
        if dead {
            if let Some(mut r) = self.run.take() {
                let _ = r.child.kill();
                let _ = r.child.wait();
            }
            self.run = Some(self.spawn()?);
        }
        Ok(self.run.as_mut().expect("just spawned"))
    }

    fn spawn(&self) -> Result<Running, String> {
        let mut child = Command::new(&self.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("start hmux-voice: {e}"))?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let alive = Arc::new(AtomicBool::new(true));
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                eprintln!("hmux-voice: {line}");
            }
        });
        let (sink, a) = (self.sink.clone(), alive.clone());
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Some(ev) = parse_line(&line) else {
                    continue;
                };
                let ended = ev == VoiceEvent::Ended;
                let s = sink.lock().unwrap().clone();
                if let Some(s) = s {
                    s(ev);
                }
                if ended {
                    *sink.lock().unwrap() = None;
                }
            }
            a.store(false, Ordering::SeqCst);
            if let Some(s) = sink.lock().unwrap().take() {
                s(VoiceEvent::Error {
                    code: "engine".into(),
                    msg: "hmux-voice exited".into(),
                });
                s(VoiceEvent::Ended);
            }
        });
        Ok(Running {
            child,
            stdin,
            alive,
        })
    }

    fn send(&mut self, cmd: &VoiceCmd) -> Result<(), String> {
        let Some(r) = self.run.as_mut() else {
            return Ok(());
        };
        r.stdin
            .write_all(command_line(cmd).as_bytes())
            .and_then(|_| r.stdin.flush())
            .map_err(|e| format!("hmux-voice: {e}"))
    }
}

impl VoiceEngine for SidecarEngine {
    fn start(&mut self, lang: &str, sink: Sink) -> Result<(), String> {
        // A session still open here is one the UI gave up on (it never
        // ended): the new one replaces it (the sidecar drops its old session
        // silently on a new start).
        self.ensure_running()?;
        *self.sink.lock().unwrap() = Some(Arc::new(sink));
        let r = self.send(&VoiceCmd::Start {
            lang: lang.to_string(),
        });
        if r.is_err() {
            *self.sink.lock().unwrap() = None;
        }
        r
    }

    fn stop(&mut self) -> Result<(), String> {
        self.send(&VoiceCmd::Stop)
    }

    fn cancel(&mut self) -> Result<(), String> {
        self.send(&VoiceCmd::Cancel)
    }
}

impl Drop for SidecarEngine {
    fn drop(&mut self) {
        if let Some(mut r) = self.run.take() {
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::voice::{VoiceEngine, VoiceEvent};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    fn script(dir: &std::path::Path, body: &str) -> PathBuf {
        let p = dir.join("hmux-voice");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn collect() -> (Arc<Mutex<Vec<VoiceEvent>>>, crate::voice::Sink) {
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        (got, Box::new(move |e| g.lock().unwrap().push(e)))
    }

    fn wait_for(got: &Arc<Mutex<Vec<VoiceEvent>>>, n: usize) -> Vec<VoiceEvent> {
        let t = Instant::now();
        while got.lock().unwrap().len() < n && t.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        got.lock().unwrap().clone()
    }

    const ECHO: &str = r#"while read -r line; do
  case "$line" in *start*) echo '{"t":"text","settled":"hi","volatile":""}'; echo '{"t":"ended"}';; esac
done"#;

    #[test]
    fn echoes_events_from_sidecar() {
        let d = tempfile::tempdir().unwrap();
        let mut e = SidecarEngine::new(script(d.path(), ECHO));
        let (got, sink) = collect();
        e.start("en-US", sink).unwrap();
        assert_eq!(
            wait_for(&got, 2),
            vec![
                VoiceEvent::Text {
                    settled: "hi".into(),
                    volatile: "".into()
                },
                VoiceEvent::Ended
            ]
        );
    }

    #[test]
    fn sidecar_exit_emits_error_then_ended() {
        let d = tempfile::tempdir().unwrap();
        let mut e = SidecarEngine::new(script(d.path(), "read -r line\nexit 3"));
        let (got, sink) = collect();
        e.start("en-US", sink).unwrap();
        let ev = wait_for(&got, 2);
        assert!(
            matches!(&ev[..], [VoiceEvent::Error { code, .. }, VoiceEvent::Ended] if code == "engine"),
            "{ev:?}"
        );
    }

    #[test]
    fn respawns_after_exit() {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join("ran");
        let body = format!(
            "if [ -e {m} ]; then {ECHO}\nelse touch {m}; read -r line; exit 3; fi",
            m = marker.display()
        );
        let mut e = SidecarEngine::new(script(d.path(), &body));
        let (got, sink) = collect();
        e.start("en-US", sink).unwrap();
        assert_eq!(wait_for(&got, 2).len(), 2);
        let (got2, sink2) = collect();
        e.start("en-US", sink2).unwrap();
        assert_eq!(wait_for(&got2, 2).last(), Some(&VoiceEvent::Ended));
        assert!(matches!(
            wait_for(&got2, 2).first(),
            Some(VoiceEvent::Text { .. })
        ));
    }

    #[test]
    fn a_new_start_replaces_a_session_that_never_ended() {
        let d = tempfile::tempdir().unwrap();
        // Ends only the second session.
        let body = r#"n=0
while read -r line; do
  case "$line" in *start*) n=$((n+1)); if [ $n -ge 2 ]; then echo '{"t":"text","settled":"two","volatile":""}'; echo '{"t":"ended"}'; fi;; esac
done"#;
        let mut e = SidecarEngine::new(script(d.path(), body));
        let (got1, sink1) = collect();
        e.start("en-US", sink1).unwrap();
        let (got2, sink2) = collect();
        e.start("en-US", sink2).unwrap();
        assert_eq!(wait_for(&got2, 2).len(), 2);
        assert!(got1.lock().unwrap().is_empty());
    }

    #[test]
    fn placeholder_is_not_a_sidecar() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("hmux-voice"), "#!/bin/sh\nexit 0\n").unwrap();
        assert_eq!(sidecar_path_in(d.path()), None);
        std::fs::write(d.path().join("hmux-voice"), vec![0u8; 4096]).unwrap();
        assert_eq!(sidecar_path_in(d.path()), Some(d.path().join("hmux-voice")));
    }
}
