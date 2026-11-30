//! The QA driver: `qa.*` requests that operate the real `hmux QA` window
//! (run JavaScript in the webview, click, read text, send keys) and the app
//! (state, add project, new/restart agent, quit). Compiled only with the
//! `qa` cargo feature; see `docs/superpowers/specs/2026-11-30-hmux-qa-driver-design.md`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;

/// Why an `eval` produced no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalError {
    /// The page threw; the message.
    Js(String),
    /// No result within the timeout.
    Timeout,
}

/// Results of in-flight evals, by request id.
pub struct QaResults {
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, Sender<(bool, Value)>>>,
}

/// A registered wait for one eval result.
pub struct Pending<'a> {
    results: &'a QaResults,
    id: u64,
    rx: std::sync::mpsc::Receiver<(bool, Value)>,
}

impl Default for QaResults {
    fn default() -> Self {
        QaResults::new()
    }
}

impl QaResults {
    pub fn new() -> QaResults {
        QaResults { next: AtomicU64::new(1), waiting: Mutex::new(HashMap::new()) }
    }

    /// A fresh request id.
    pub fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Start waiting for a result for `id`.
    pub fn begin(&self, id: u64) -> Pending<'_> {
        let (tx, rx) = channel();
        lock(&self.waiting).insert(id, tx);
        Pending { results: self, id, rx }
    }

    /// Hand a result from the page to its waiter; false when nobody waits
    /// (timed out, or unknown id).
    pub fn deliver(&self, id: u64, ok: bool, value: Value) -> bool {
        match lock(&self.waiting).remove(&id) {
            Some(tx) => tx.send((ok, value)).is_ok(),
            None => false,
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Pending<'_> {
    /// The page's value, a [`EvalError::Js`] when it threw, or
    /// [`EvalError::Timeout`]. Either way the id stops being awaited.
    pub fn wait(self, timeout: Duration) -> Result<Value, EvalError> {
        match self.rx.recv_timeout(timeout) {
            Ok((true, v)) => Ok(v),
            Ok((false, v)) => Err(EvalError::Js(v.as_str().map_or_else(|| v.to_string(), str::to_string))),
            Err(_) => Err(EvalError::Timeout),
        }
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        lock(&self.results.waiting).remove(&self.id);
    }
}

/// The helper the scripts rely on (`window.__hmuxQa`).
const HELPER: &str = include_str!("../assets/qa-driver.js");

/// A self-contained script for the webview: the driver helper, then `js`
/// evaluated and awaited, then the outcome sent to the `qa_result` command.
/// `js` travels only as a JSON string literal.
pub fn eval_script(id: u64, js: &str) -> String {
    let code = serde_json::to_string(js).unwrap_or_else(|_| "\"\"".into());
    format!(
        "{HELPER}\n(async () => {{\n  const id = {id};\n  let ok = true, value = null;\n  \
         try {{ value = await (0, eval)({code}); }} catch (e) {{ ok = false; value = String((e && e.message) || e); }}\n  \
         try {{ if (JSON.stringify(value) === undefined) value = null; }} catch (_) {{ value = null; }}\n  \
         window.__TAURI_INTERNALS__.invoke('qa_result', {{ id, ok, value }});\n}})();"
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use serde_json::json;

    use super::*;

    #[test]
    fn deliver_wakes_the_waiter() {
        let r = QaResults::new();
        let p = r.begin(5);
        assert!(r.deliver(5, true, json!({"a": 1})));
        assert_eq!(p.wait(Duration::from_secs(1)).unwrap(), json!({"a": 1}));
    }

    #[test]
    fn deliver_with_nobody_waiting_is_false() {
        let r = QaResults::new();
        assert!(!r.deliver(9, true, json!(null)));
    }

    #[test]
    fn wait_times_out_and_forgets_the_id() {
        let r = QaResults::new();
        let p = r.begin(1);
        let start = Instant::now();
        assert_eq!(p.wait(Duration::from_millis(100)), Err(EvalError::Timeout));
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(!r.deliver(1, true, json!(1)), "late result after the timeout is dropped");
    }

    #[test]
    fn dropping_a_pending_forgets_the_id() {
        let r = QaResults::new();
        drop(r.begin(3));
        assert!(!r.deliver(3, true, json!(1)));
    }

    #[test]
    fn ok_false_becomes_js_error() {
        let r = QaResults::new();
        let p = r.begin(2);
        r.deliver(2, false, json!("ReferenceError: x is not defined"));
        assert_eq!(p.wait(Duration::from_secs(1)), Err(EvalError::Js("ReferenceError: x is not defined".into())));
    }

    #[test]
    fn two_ids_do_not_cross() {
        let r = Arc::new(QaResults::new());
        let (a, b) = (r.next_id(), r.next_id());
        assert_ne!(a, b);
        let spawn = |id: u64| {
            let r = r.clone();
            std::thread::spawn(move || r.begin(id).wait(Duration::from_secs(2)))
        };
        // Both waiters must be registered before delivering.
        let (ta, tb) = (spawn(a), spawn(b));
        std::thread::sleep(Duration::from_millis(150));
        assert!(r.deliver(b, true, json!("B")));
        assert!(r.deliver(a, true, json!("A")));
        assert_eq!(ta.join().unwrap().unwrap(), json!("A"));
        assert_eq!(tb.join().unwrap().unwrap(), json!("B"));
    }

    #[test]
    fn eval_script_names_the_id_and_command_and_carries_the_helper() {
        let s = eval_script(7, "1 + 1");
        assert!(s.contains("qa_result"), "{s}");
        assert!(s.contains("const id = 7"), "{s}");
        assert!(s.contains("__hmuxQa"), "the helper is included");
        assert!(s.contains("\"1 + 1\""), "the code travels as a JSON string");
    }

    #[test]
    fn eval_script_escapes_hostile_code() {
        let js = "'\"\\\n</script>`${x}";
        let s = eval_script(1, js);
        let lit = serde_json::to_string(js).unwrap();
        assert!(s.contains(&lit), "code is embedded only as a JSON string literal");
    }

    #[test]
    fn eval_script_is_valid_javascript_and_reports_through_invoke() {
        // Runs the script under node with a stub window: skipped without node.
        let Ok(node) = std::process::Command::new("node").arg("--version").output() else {
            return;
        };
        if !node.status.success() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let harness = |js: &str| {
            let script = eval_script(4, js);
            format!(
                "global.window = {{ __TAURI_INTERNALS__: {{ invoke: (c, a) => {{ console.log(JSON.stringify([c, a])); }} }} }};\n\
                 global.document = {{ querySelectorAll: () => [], activeElement: null, body: null }};\n\
                 global.KeyboardEvent = class {{}};\n{script}"
            )
        };
        let run = |js: &str| {
            let f = dir.path().join("t.js");
            std::fs::write(&f, harness(js)).unwrap();
            let out = std::process::Command::new("node").arg(&f).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        assert_eq!(run("1 + 1"), r#"["qa_result",{"id":4,"ok":true,"value":2}]"#);
        assert_eq!(run("Promise.resolve({a: [1, 'x']})"), r#"["qa_result",{"id":4,"ok":true,"value":{"a":[1,"x"]}}]"#);
        assert_eq!(run("undefined"), r#"["qa_result",{"id":4,"ok":true,"value":null}]"#);
        assert_eq!(run("(() => {})"), r#"["qa_result",{"id":4,"ok":true,"value":null}]"#, "functions are not JSON");
        assert_eq!(run("const o = {}; o.o = o; o"), r#"["qa_result",{"id":4,"ok":true,"value":null}]"#, "circular");
        assert_eq!(run("throw new Error('boom')"), r#"["qa_result",{"id":4,"ok":false,"value":"boom"}]"#);
        assert_eq!(run("nope_not_defined"), r#"["qa_result",{"id":4,"ok":false,"value":"nope_not_defined is not defined"}]"#);
        assert_eq!(run("Promise.reject(new Error('late'))"), r#"["qa_result",{"id":4,"ok":false,"value":"late"}]"#);
    }
}
