//! The QA driver: `qa.*` requests that operate the real `hmux QA` window
//! (run JavaScript in the webview, click, read text, send keys) and the app
//! (state, add project, new/restart agent, quit). Compiled only with the
//! `qa` cargo feature; see `docs/superpowers/specs/2026-11-30-hmux-qa-driver-design.md`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::Duration;

use std::path::Path;

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::ipc::{Request, Response};
use hmux_core::store::{validate_agent_name, AgentKind};
use serde_json::{json, Value};

use crate::app_state::AppState;
use crate::commands::{AgentDto, WorkspaceDto};
use crate::hooks_runtime::EventSink;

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
        QaResults {
            next: AtomicU64::new(1),
            waiting: Mutex::new(HashMap::new()),
        }
    }

    /// A fresh request id.
    pub fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Start waiting for a result for `id`.
    pub fn begin(&self, id: u64) -> Pending<'_> {
        let (tx, rx) = channel();
        lock(&self.waiting).insert(id, tx);
        Pending {
            results: self,
            id,
            rx,
        }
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
            Ok((false, v)) => Err(EvalError::Js(
                v.as_str().map_or_else(|| v.to_string(), str::to_string),
            )),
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

/// The window and process the driver operates; faked in tests.
pub trait Ui {
    /// Run `script` in the main webview (no result: it reports via `qa_result`).
    fn eval(&self, script: String) -> Result<(), String>;
    /// Show `agent_id`'s tab.
    fn focus_agent(&self, agent_id: &str);
    /// Exit the app shortly, after the reply went out.
    fn quit_soon(&self);
}

/// The real window and process.
pub struct AppUi(pub tauri::AppHandle);

impl Ui for AppUi {
    fn eval(&self, script: String) -> Result<(), String> {
        use tauri::Manager;
        let w = self
            .0
            .get_webview_window("main")
            .ok_or_else(|| "no main window".to_string())?;
        w.eval(script).map_err(|e| e.to_string())
    }

    fn focus_agent(&self, agent_id: &str) {
        use tauri::Emitter;
        let _ = self.0.emit(
            "focus-agent",
            crate::hooks_runtime::AgentIdEvent {
                agent_id: agent_id.to_string(),
            },
        );
    }

    fn quit_soon(&self) {
        let app = self.0.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            app.exit(0);
        });
    }
}

/// How long a `qa.eval` waits for the page.
pub const EVAL_TIMEOUT: Duration = Duration::from_secs(10);

/// Answer a `qa.*` request; `None` for any other op (the caller falls
/// through to the normal dispatch).
pub fn handle(
    ui: &dyn Ui,
    state: &AppState,
    results: &QaResults,
    req: Request,
    sink: &mut impl EventSink,
) -> Option<Response> {
    handle_with_timeout(ui, state, results, req, sink, EVAL_TIMEOUT)
}

/// [`handle`] with an explicit eval timeout (tests).
pub fn handle_with_timeout(
    ui: &dyn Ui,
    state: &AppState,
    results: &QaResults,
    req: Request,
    sink: &mut impl EventSink,
    timeout: Duration,
) -> Option<Response> {
    if !req.op.starts_with("qa.") {
        return None;
    }
    let args = &req.args;
    let out = match req.op.as_str() {
        "qa.eval" => match str_arg(args, "js") {
            Some(js) => run_js(ui, results, js.to_string(), timeout),
            None => fail("bad_args", "js is required"),
        },
        "qa.click" => click(ui, results, args, timeout),
        "qa.text" => text(ui, results, args, timeout),
        "qa.key" => key(ui, results, args, timeout),
        "qa.state" => serde_json::to_value(crate::commands::state_dto(&lock(&state.store)))
            .map_err(|e| ("error", e.to_string())),
        "qa.add_project" => add_project(state, args, sink),
        "qa.new_agent" => new_agent(state, args, sink),
        "qa.restart_agent" => restart_agent(state, args, sink),
        "qa.select_agent" => select_agent(ui, state, args),
        "qa.quit" => {
            ui.quit_soon();
            Ok(json!({}))
        }
        other => fail("unknown_op", format!("unknown op {other}")),
    };
    Some(match out {
        Ok(data) => Response::ok(req.id, data),
        Err((code, msg)) => Response::err(req.id, code, msg),
    })
}

/// An error reply's `(code, message)`.
type Fail = (&'static str, String);

fn fail<T>(code: &'static str, msg: impl Into<String>) -> Result<T, Fail> {
    Err((code, msg.into()))
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

/// Evaluate `js` in the main webview and wait for its result.
fn run_js(ui: &dyn Ui, results: &QaResults, js: String, timeout: Duration) -> Result<Value, Fail> {
    let id = results.next_id();
    // Registered before the script runs, so a fast answer cannot be missed.
    let pending = results.begin(id);
    ui.eval(eval_script(id, &js))
        .map_err(|e| ("unsupported", e))?;
    pending.wait(timeout).map_err(|e| match e {
        EvalError::Js(m) => ("js_error", m),
        EvalError::Timeout => ("timeout", "no result from the page in time".to_string()),
    })
}

/// A driver-helper call; its `{error}` results become error codes.
fn run_helper(
    ui: &dyn Ui,
    results: &QaResults,
    call: String,
    timeout: Duration,
) -> Result<Value, Fail> {
    let v = run_js(ui, results, call, timeout)?;
    match v.get("error").and_then(Value::as_str) {
        Some("not_found") => fail("not_found", "nothing matched"),
        Some("bad_selector") => fail("bad_args", "invalid CSS selector"),
        _ => Ok(v),
    }
}

fn json_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_default()
}

fn click(ui: &dyn Ui, results: &QaResults, args: &Value, timeout: Duration) -> Result<Value, Fail> {
    let Some(sel) = str_arg(args, "selector") else {
        return fail("bad_args", "selector is required");
    };
    let index = args.get("index").and_then(Value::as_u64).unwrap_or(0);
    run_helper(
        ui,
        results,
        format!("window.__hmuxQa.click({}, {index})", json_str(sel)),
        timeout,
    )
}

fn text(ui: &dyn Ui, results: &QaResults, args: &Value, timeout: Duration) -> Result<Value, Fail> {
    let Some(sel) = str_arg(args, "selector") else {
        return fail("bad_args", "selector is required");
    };
    run_helper(
        ui,
        results,
        format!("window.__hmuxQa.text({})", json_str(sel)),
        timeout,
    )
}

fn key(ui: &dyn Ui, results: &QaResults, args: &Value, timeout: Duration) -> Result<Value, Fail> {
    let Some(k) = str_arg(args, "key") else {
        return fail("bad_args", "key is required");
    };
    let mut opts = serde_json::Map::new();
    opts.insert("key".into(), json!(k));
    for flag in ["ctrl", "alt", "shift", "meta"] {
        if let Some(b) = args.get(flag).and_then(Value::as_bool) {
            opts.insert(flag.into(), json!(b));
        }
    }
    if let Some(sel) = str_arg(args, "selector") {
        opts.insert("selector".into(), json!(sel));
    }
    run_helper(
        ui,
        results,
        format!("window.__hmuxQa.key({})", Value::Object(opts)),
        timeout,
    )
}

fn add_project(state: &AppState, args: &Value, sink: &mut impl EventSink) -> Result<Value, Fail> {
    let Some(path) = str_arg(args, "path") else {
        return fail("bad_args", "path is required");
    };
    if !Path::new(path).is_dir() {
        return fail("bad_args", format!("{path} is not an existing directory"));
    }
    let id = state
        .create_workspace(str_arg(args, "name").unwrap_or(""), Path::new(path), sink)
        .map_err(|e| ("bad_args", format!("{e:#}")))?;
    let store = lock(&state.store);
    let w = store
        .workspace(&id)
        .ok_or(("not_found", "project vanished".to_string()))?;
    serde_json::to_value(WorkspaceDto::of(&store, w)).map_err(|e| ("error", e.to_string()))
}

fn new_agent(state: &AppState, args: &Value, sink: &mut impl EventSink) -> Result<Value, Fail> {
    let Some(ws) = str_arg(args, "workspace_id") else {
        return fail("bad_args", "workspace_id is required");
    };
    let ws = WorkspaceId(ws.to_string());
    if lock(&state.store).workspace(&ws).is_none() {
        return fail("not_found", format!("no project {ws}"));
    }
    let (kind, acp_agent) = match str_arg(args, "kind").unwrap_or("claude") {
        "claude" => (AgentKind::Claude, None),
        "shell" => (AgentKind::Shell, None),
        "acp" => (AgentKind::Acp, Some("claude")),
        "cursor" => (AgentKind::Acp, Some("cursor")),
        "codex" => (AgentKind::Acp, Some("codex")),
        "grok" => (AgentKind::Acp, Some("grok")),
        other => {
            return fail(
                "bad_args",
                format!("kind must be claude, shell, acp, cursor, codex or grok, not {other}"),
            )
        }
    };
    let name = match str_arg(args, "name") {
        Some(n) => Some(validate_agent_name(n).map_err(|e| ("bad_args", format!("{e:#}")))?),
        None => None,
    };
    let id = match acp_agent {
        Some(agent) => state.spawn_acp_agent(&ws, name.as_deref(), agent),
        None => state.spawn_agent_kind(&ws, name.as_deref(), kind, None),
    }
    .map_err(|e| ("tmux", format!("{e:#}")))?;
    sink.workspaces_changed();
    let store = lock(&state.store);
    let a = store
        .agent(&id)
        .ok_or(("not_found", "agent vanished".to_string()))?;
    serde_json::to_value(AgentDto::from(a)).map_err(|e| ("error", e.to_string()))
}

fn existing_agent(state: &AppState, args: &Value) -> Result<AgentId, Fail> {
    let Some(id) = str_arg(args, "agent_id") else {
        return fail("bad_args", "agent_id is required");
    };
    let id = AgentId(id.to_string());
    if lock(&state.store).agent(&id).is_none() {
        return fail("not_found", format!("no agent {id}"));
    }
    Ok(id)
}

fn restart_agent(state: &AppState, args: &Value, sink: &mut impl EventSink) -> Result<Value, Fail> {
    let id = existing_agent(state, args)?;
    crate::commands::restart_agent_for(state, &id.0, sink)
        .map_err(|e| ("tmux", format!("{e:#}")))?;
    Ok(json!({}))
}

fn select_agent(ui: &dyn Ui, state: &AppState, args: &Value) -> Result<Value, Fail> {
    let id = existing_agent(state, args)?;
    ui.focus_agent(&id.0);
    Ok(json!({}))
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
        assert!(
            !r.deliver(1, true, json!(1)),
            "late result after the timeout is dropped"
        );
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
        assert_eq!(
            p.wait(Duration::from_secs(1)),
            Err(EvalError::Js("ReferenceError: x is not defined".into()))
        );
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
        assert!(
            s.contains(&lit),
            "code is embedded only as a JSON string literal"
        );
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
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        assert_eq!(
            run("1 + 1"),
            r#"["qa_result",{"id":4,"ok":true,"value":2}]"#
        );
        assert_eq!(
            run("Promise.resolve({a: [1, 'x']})"),
            r#"["qa_result",{"id":4,"ok":true,"value":{"a":[1,"x"]}}]"#
        );
        assert_eq!(
            run("undefined"),
            r#"["qa_result",{"id":4,"ok":true,"value":null}]"#
        );
        assert_eq!(
            run("(() => {})"),
            r#"["qa_result",{"id":4,"ok":true,"value":null}]"#,
            "functions are not JSON"
        );
        assert_eq!(
            run("const o = {}; o.o = o; o"),
            r#"["qa_result",{"id":4,"ok":true,"value":null}]"#,
            "circular"
        );
        assert_eq!(
            run("throw new Error('boom')"),
            r#"["qa_result",{"id":4,"ok":false,"value":"boom"}]"#
        );
        assert_eq!(
            run("nope_not_defined"),
            r#"["qa_result",{"id":4,"ok":false,"value":"nope_not_defined is not defined"}]"#
        );
        assert_eq!(
            run("Promise.reject(new Error('late'))"),
            r#"["qa_result",{"id":4,"ok":false,"value":"late"}]"#
        );
    }

    // ---- op handlers ----

    use std::sync::atomic::AtomicBool;
    use std::sync::atomic::AtomicUsize;

    use hmux_core::ipc::PROTOCOL_VERSION;
    use hmux_core::paths::Paths;
    use hmux_core::status::Status;
    use hmux_core::store::Store;
    use hmux_core::tmux::Tmux;

    use crate::app_state::{lock, CoreState};
    use crate::notify::{Banner, Notifier};

    struct NoNotify;
    impl Notifier for NoNotify {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    #[derive(Default)]
    struct Sink {
        changed: usize,
    }
    impl EventSink for Sink {
        fn agent_status(&mut self, _: &str, _: Status, _: bool) {}
        fn workspaces_changed(&mut self) {
            self.changed += 1;
        }
    }

    /// Fake window: records scripts, and answers each eval through `results`
    /// with `reply` (none = never answers).
    struct FakeUi {
        results: Arc<QaResults>,
        reply: Mutex<Option<(bool, Value)>>,
        scripts: Mutex<Vec<String>>,
        eval_error: AtomicBool,
        focused: Mutex<Vec<String>>,
        quits: AtomicUsize,
    }
    impl FakeUi {
        fn new(results: Arc<QaResults>, reply: Option<(bool, Value)>) -> FakeUi {
            FakeUi {
                results,
                reply: Mutex::new(reply),
                scripts: Mutex::default(),
                eval_error: AtomicBool::new(false),
                focused: Mutex::default(),
                quits: AtomicUsize::new(0),
            }
        }
        /// The code the last script evaluates: the JSON string literal inside `(0, eval)(…)`.
        fn last_call(&self) -> String {
            let scripts = self.scripts.lock().unwrap();
            let script = scripts.last().cloned().unwrap_or_default();
            let rest = script.split("(0, eval)(").nth(1).expect("an eval call");
            serde_json::Deserializer::from_str(rest)
                .into_iter::<String>()
                .next()
                .expect("a string literal")
                .expect("valid JSON string")
        }
    }
    impl Ui for FakeUi {
        fn eval(&self, script: String) -> Result<(), String> {
            if self.eval_error.load(Ordering::SeqCst) {
                return Err("no main window".into());
            }
            let id: u64 = script
                .split("const id = ")
                .nth(1)
                .and_then(|r| r.split(';').next())
                .and_then(|n| n.trim().parse().ok())
                .expect("script carries its id");
            self.scripts.lock().unwrap().push(script);
            if let Some((ok, v)) = self.reply.lock().unwrap().clone() {
                let results = self.results.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(20));
                    results.deliver(id, ok, v);
                });
            }
            Ok(())
        }
        fn focus_agent(&self, agent_id: &str) {
            self.focused.lock().unwrap().push(agent_id.to_string());
        }
        fn quit_soon(&self) {
            self.quits.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct Fx {
        state: AppState,
        results: Arc<QaResults>,
        ws: hmux_core::ids::WorkspaceId,
        agent: String,
        dir: tempfile::TempDir,
    }
    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = self.state.tmux.kill_server();
        }
    }

    fn fx() -> Fx {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        paths.ensure().unwrap();
        let socket = format!(
            "hmux-test-qa-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        );
        let tmux = Tmux::new(&socket, paths.tmux_conf.clone()).unwrap();
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
        let state = AppState::new(core, tmux);
        let agent = state
            .spawn_agent(&ws, Some("boss"), Some(vec!["sleep".into(), "60".into()]))
            .unwrap()
            .0;
        Fx {
            state,
            results: Arc::new(QaResults::new()),
            ws,
            agent,
            dir,
        }
    }

    fn call(f: &Fx, ui: &FakeUi, op: &str, args: Value) -> (Option<Response>, Sink) {
        call_t(f, ui, op, args, Duration::from_secs(2))
    }

    fn call_t(
        f: &Fx,
        ui: &FakeUi,
        op: &str,
        args: Value,
        timeout: Duration,
    ) -> (Option<Response>, Sink) {
        let mut sink = Sink::default();
        let req = Request {
            v: PROTOCOL_VERSION,
            id: 1,
            agent_id: "qa".into(),
            op: op.into(),
            args,
            pane: None,
            session_id: None,
        };
        (
            handle_with_timeout(ui, &f.state, &f.results, req, &mut sink, timeout),
            sink,
        )
    }

    fn ok(r: Option<Response>) -> Value {
        let r = r.expect("a qa op");
        assert!(r.ok, "{:?}", r.error);
        r.data.unwrap_or(Value::Null)
    }

    fn code(r: Option<Response>) -> String {
        let r = r.expect("a qa op");
        assert!(!r.ok, "unexpected success: {:?}", r.data);
        r.error.unwrap().code
    }

    #[test]
    fn non_qa_op_falls_through_as_none() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        assert!(call(&f, &ui, "term.ls", json!({})).0.is_none());
    }

    #[test]
    fn eval_returns_the_delivered_value() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), Some((true, json!({"n": 2}))));
        assert_eq!(
            ok(call(&f, &ui, "qa.eval", json!({"js": "1+1"})).0),
            json!({"n": 2})
        );
        assert_eq!(ui.last_call(), "1+1");
    }

    #[test]
    fn eval_needs_js() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        assert_eq!(code(call(&f, &ui, "qa.eval", json!({})).0), "bad_args");
        assert_eq!(
            code(call(&f, &ui, "qa.eval", json!({"js": 3})).0),
            "bad_args"
        );
    }

    #[test]
    fn eval_js_error_code() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), Some((false, json!("boom"))));
        let r = call(&f, &ui, "qa.eval", json!({"js": "throw 1"}))
            .0
            .unwrap();
        assert_eq!(r.error.as_ref().unwrap().code, "js_error");
        assert_eq!(r.error.unwrap().message, "boom");
    }

    #[test]
    fn eval_times_out_with_timeout_code() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        let start = Instant::now();
        let (r, _) = call_t(
            &f,
            &ui,
            "qa.eval",
            json!({"js": "new Promise(()=>{})"}),
            Duration::from_millis(150),
        );
        assert_eq!(code(r), "timeout");
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn no_main_window_is_unsupported() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        ui.eval_error.store(true, Ordering::SeqCst);
        assert_eq!(
            code(call(&f, &ui, "qa.eval", json!({"js": "1"})).0),
            "unsupported"
        );
        assert_eq!(
            code(call(&f, &ui, "qa.click", json!({"selector": "a"})).0),
            "unsupported"
        );
    }

    #[test]
    fn click_builds_a_helper_call_with_json_args() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), Some((true, json!({"clicked": true}))));
        let d = ok(call(
            &f,
            &ui,
            "qa.click",
            json!({"selector": "button[title=\"a'b\"]", "index": 2}),
        )
        .0);
        assert_eq!(d, json!({"clicked": true}));
        let s = ui.last_call();
        assert!(s.contains("window.__hmuxQa.click("), "{s}");
        assert!(
            s.contains(&serde_json::to_string("button[title=\"a'b\"]").unwrap()),
            "selector as a JSON string"
        );
        assert!(s.contains(", 2)"), "{s}");
    }

    #[test]
    fn click_helper_not_found_maps_to_not_found() {
        let f = fx();
        let ui = FakeUi::new(
            f.results.clone(),
            Some((true, json!({"error": "not_found"}))),
        );
        assert_eq!(
            code(call(&f, &ui, "qa.click", json!({"selector": ".x"})).0),
            "not_found"
        );
    }

    #[test]
    fn click_bad_selector_maps_to_bad_args() {
        let f = fx();
        let ui = FakeUi::new(
            f.results.clone(),
            Some((true, json!({"error": "bad_selector"}))),
        );
        assert_eq!(
            code(call(&f, &ui, "qa.click", json!({"selector": "##"})).0),
            "bad_args"
        );
        assert_eq!(
            code(call(&f, &ui, "qa.text", json!({"selector": "##"})).0),
            "bad_args"
        );
    }

    #[test]
    fn click_text_key_need_their_args() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        assert_eq!(code(call(&f, &ui, "qa.click", json!({})).0), "bad_args");
        assert_eq!(code(call(&f, &ui, "qa.text", json!({})).0), "bad_args");
        assert_eq!(code(call(&f, &ui, "qa.key", json!({})).0), "bad_args");
        assert!(
            ui.scripts.lock().unwrap().is_empty(),
            "nothing reached the page"
        );
    }

    #[test]
    fn text_returns_rows() {
        let f = fx();
        let rows = json!([{"text": "High", "title": null, "ariaLabel": "Effort: High", "ariaSelected": null,
            "ariaExpanded": "false", "className": "hmx-pill", "disabled": false}]);
        let ui = FakeUi::new(f.results.clone(), Some((true, rows.clone())));
        assert_eq!(
            ok(call(&f, &ui, "qa.text", json!({"selector": ".effort-btn"})).0),
            rows
        );
        assert!(ui.last_call().contains("window.__hmuxQa.text("));
    }

    #[test]
    fn key_passes_modifiers() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), Some((true, json!({"dispatched": true}))));
        let d = ok(call(
            &f,
            &ui,
            "qa.key",
            json!({"key": "t", "meta": true, "shift": true, "selector": "body"}),
        )
        .0);
        assert_eq!(d, json!({"dispatched": true}));
        let s = ui.last_call();
        assert!(s.contains("window.__hmuxQa.key("), "{s}");
        for needle in [
            "\"key\":\"t\"",
            "\"meta\":true",
            "\"shift\":true",
            "\"selector\":\"body\"",
        ] {
            assert!(s.contains(needle), "{needle} in {s}");
        }
    }

    #[test]
    fn state_lists_workspaces() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        let d = ok(call(&f, &ui, "qa.state", json!({})).0);
        assert_eq!(d["workspaces"][0]["name"], "p");
        assert_eq!(d["workspaces"][0]["agents"][0]["id"], f.agent.as_str());
    }

    #[test]
    fn add_project_creates_and_selects() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        let other = tempfile::tempdir().unwrap();
        let (r, sink) = call(
            &f,
            &ui,
            "qa.add_project",
            json!({"path": other.path(), "name": "second"}),
        );
        let d = ok(r);
        assert_eq!(d["name"], "second");
        assert!(sink.changed >= 1, "UI told to refetch");
        let st = ok(call(&f, &ui, "qa.state", json!({})).0);
        assert_eq!(st["workspaces"].as_array().unwrap().len(), 2);
        assert_eq!(
            st["selectedWorkspaceId"], d["id"],
            "the new project is selected"
        );
    }

    #[test]
    fn add_project_missing_dir_is_bad_args() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        let gone = f.dir.path().join("nope");
        assert_eq!(
            code(call(&f, &ui, "qa.add_project", json!({"path": gone})).0),
            "bad_args"
        );
        assert_eq!(
            code(
                call(
                    &f,
                    &ui,
                    "qa.add_project",
                    json!({"path": gone, "name": "x"})
                )
                .0
            ),
            "bad_args"
        );
        assert_eq!(
            code(call(&f, &ui, "qa.add_project", json!({})).0),
            "bad_args"
        );
    }

    #[test]
    fn new_agent_shell_creates_a_tab() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        let d = ok(call(
            &f,
            &ui,
            "qa.new_agent",
            json!({"workspace_id": f.ws.0, "kind": "shell", "name": "qa-tab"}),
        )
        .0);
        assert_eq!(
            (d["name"].as_str(), d["kind"].as_str()),
            (Some("qa-tab"), Some("shell"))
        );
        assert!(lock(&f.state.store)
            .agent(&hmux_core::ids::AgentId(d["id"].as_str().unwrap().into()))
            .is_some());
    }

    #[test]
    fn new_agent_rejects_bad_input() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        assert_eq!(
            code(
                call(
                    &f,
                    &ui,
                    "qa.new_agent",
                    json!({"workspace_id": "nope", "kind": "shell"})
                )
                .0
            ),
            "not_found"
        );
        assert_eq!(
            code(
                call(
                    &f,
                    &ui,
                    "qa.new_agent",
                    json!({"workspace_id": f.ws.0, "kind": "weird"})
                )
                .0
            ),
            "bad_args"
        );
        assert_eq!(
            code(
                call(
                    &f,
                    &ui,
                    "qa.new_agent",
                    json!({"workspace_id": f.ws.0, "kind": "shell", "name": "a\nb"})
                )
                .0
            ),
            "bad_args"
        );
        assert_eq!(
            code(call(&f, &ui, "qa.new_agent", json!({"kind": "shell"})).0),
            "bad_args"
        );
    }

    #[test]
    fn restart_agent_unknown_is_not_found() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        assert_eq!(
            code(call(&f, &ui, "qa.restart_agent", json!({"agent_id": "nope"})).0),
            "not_found"
        );
        assert_eq!(
            code(call(&f, &ui, "qa.restart_agent", json!({})).0),
            "bad_args"
        );
    }

    #[test]
    fn restart_agent_restarts_a_shell_tab() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        let d = ok(call(
            &f,
            &ui,
            "qa.new_agent",
            json!({"workspace_id": f.ws.0, "kind": "shell", "name": "r"}),
        )
        .0);
        let id = d["id"].as_str().unwrap();
        ok(call(&f, &ui, "qa.restart_agent", json!({"agent_id": id})).0);
        let session = lock(&f.state.store)
            .agent(&hmux_core::ids::AgentId(id.into()))
            .unwrap()
            .session
            .clone();
        assert!(
            f.state.tmux.has_session(&session).unwrap(),
            "the tab is running again"
        );
    }

    #[test]
    fn select_agent_calls_focus() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        ok(call(&f, &ui, "qa.select_agent", json!({"agent_id": f.agent})).0);
        assert_eq!(*ui.focused.lock().unwrap(), vec![f.agent.clone()]);
        assert_eq!(
            code(call(&f, &ui, "qa.select_agent", json!({"agent_id": "nope"})).0),
            "not_found"
        );
    }

    #[test]
    fn quit_replies_then_quits_soon() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        ok(call(&f, &ui, "qa.quit", json!({})).0);
        assert_eq!(ui.quits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn unknown_qa_op_is_unknown_op() {
        let f = fx();
        let ui = FakeUi::new(f.results.clone(), None);
        assert_eq!(code(call(&f, &ui, "qa.bogus", json!({})).0), "unknown_op");
    }
}
