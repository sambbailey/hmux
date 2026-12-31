//! `term.*` requests from `hmux term …`: open and list terminal tabs in the
//! caller's own project, and read, type into and close those linked to it
//! ([`crate::term_control`]).

use std::path::{Path, PathBuf};

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::ipc::{Request, Response};
use hmux_core::store::{validate_agent_name, Agent, AgentKind, TermLink};
use serde_json::{json, Value};

use crate::app_state::{default_shell, lock, status_name, AppState};
use crate::eventlog;
use crate::hooks_runtime::EventSink;
use crate::host::Host;
use crate::term_control::{self, Denied, Input, Via};

/// Lines returned by `term.read` when `tail` is not given.
const DEFAULT_TAIL: usize = 200;
/// Most lines one `term.read` may ask for.
const MAX_TAIL: usize = 10_000;

/// An error reply's `(code, message)`.
type Fail = (&'static str, String);

fn fail<T>(code: &'static str, msg: impl Into<String>) -> Result<T, Fail> {
    Err((code, msg.into()))
}

fn denied(d: Denied) -> Fail {
    ("forbidden", d.text().into())
}

/// Who is asking: their id, workspace and display name.
struct Caller {
    id: AgentId,
    ws: WorkspaceId,
    name: String,
}

pub fn handle<H: Host>(host: &H, req: Request, sink: &mut impl EventSink) -> Response {
    let state = host.state();
    // `qa.*` belongs to the QA build's driver (answered before this point
    // there); anywhere else it is a plain unknown op for every caller.
    if req.op.starts_with("qa.") {
        return Response::err(
            req.id,
            "unknown_op",
            "qa.* is only available in a hmux QA build",
        );
    }
    let caller = {
        let store = lock(&state.store);
        store.agent(&AgentId(req.agent_id.clone())).map(|a| Caller {
            id: a.id.clone(),
            ws: a.workspace_id.clone(),
            name: a.name.clone(),
        })
    };
    let Some(caller) = caller else {
        return Response::err(
            req.id,
            "unknown_agent",
            format!("no agent {}", req.agent_id),
        );
    };
    let out = match req.op.as_str() {
        "term.new" => new(state, &caller, &req.args, sink),
        "term.ls" => ls(state, &caller),
        "term.read" => read(host, &caller, &req.args),
        "term.send" => send(host, &caller, &req.args),
        "term.close" => close(state, &caller, &req.args, sink),
        other => fail("unknown_op", format!("unknown op {other}")),
    };
    match out {
        Ok(data) => Response::ok(req.id, data),
        Err((code, msg)) => Response::err(req.id, code, msg),
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

/// `/bin/sh` runs `cmd` as an argument vector (no quoting, whatever `$SHELL`
/// is), then replaces itself with a login shell so the tab stays open.
/// `trap : INT` lets Ctrl-C stop the command (which keeps the default
/// handler) without ending the wrapper that shares its process group.
fn shell_command_for(cmd: &[String]) -> Vec<String> {
    let mut v: Vec<String> = vec![
        "/bin/sh".into(),
        "-c".into(),
        r#"trap : INT; shell=$1; shift; "$@"; exec "$shell" -l"#.into(),
        "sh".into(),
        default_shell(),
    ];
    v.extend(cmd.iter().cloned());
    v
}

/// Argv that runs a saved project command's shell `line` with the user's
/// login shell, and nothing after it: the process ends with the command, and
/// tmux keeps its output on screen (`remain-on-exit`).
pub(crate) fn run_argv(line: &str) -> Vec<String> {
    vec![default_shell(), "-lc".into(), line.into()]
}

/// `cwd` (relative to the project folder, or absolute) when it is an existing
/// directory inside the project.
pub(crate) fn project_cwd(root: &Path, cwd: &str) -> Result<PathBuf, Fail> {
    let root = root
        .canonicalize()
        .map_err(|e| ("tmux", format!("workspace folder: {e}")))?;
    let want = if Path::new(cwd).is_absolute() {
        PathBuf::from(cwd)
    } else {
        root.join(cwd)
    };
    match want.canonicalize() {
        Ok(p) if p.is_dir() && p.starts_with(&root) => Ok(p),
        _ => fail(
            "bad_args",
            format!("cwd {cwd} is not a directory inside the workspace"),
        ),
    }
}

fn new(
    state: &AppState,
    caller: &Caller,
    args: &Value,
    sink: &mut impl EventSink,
) -> Result<Value, Fail> {
    let name = validate_agent_name(str_arg(args, "name").unwrap_or(""))
        .map_err(|e| ("bad_args", format!("{e:#}")))?;
    let cmd: Vec<String> = match args.get("cmd") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| v.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or(("bad_args", "cmd must be a list of strings".to_string()))?,
        Some(_) => return fail("bad_args", "cmd must be a list of strings"),
    };
    let cwd = match str_arg(args, "cwd") {
        None => None,
        Some(c) => {
            let root = lock(&state.store)
                .workspace(&caller.ws)
                .map(|w| w.path.clone())
                .ok_or(("not_found", "workspace is gone".to_string()))?;
            Some(project_cwd(&root, c)?)
        }
    };
    let command = (!cmd.is_empty()).then(|| shell_command_for(&cmd));
    let id = state
        .spawn_agent_full(
            &caller.ws,
            Some(&name),
            AgentKind::Shell,
            command,
            cwd,
            Some((caller.id.clone(), caller.name.clone())),
            vec![],
        )
        .map_err(|e| ("tmux", format!("{e:#}")))?;
    eventlog::log(format!("term.new {id} '{name}' by {}", caller.name));
    sink.workspaces_changed();
    Ok(json!({"id": id.0, "name": name}))
}

fn ls(state: &AppState, caller: &Caller) -> Result<Value, Fail> {
    let store = lock(&state.store);
    let Some(w) = store.workspace(&caller.ws) else {
        return fail("not_found", "workspace is gone");
    };
    let rows: Vec<Value> = w
        .agents
        .iter()
        .map(|a| {
            json!({
                "id": a.id.0,
                "name": a.name,
                "kind": serde_json::to_value(a.kind).unwrap_or(Value::Null),
                "status": status_name(a.status),
            })
        })
        .collect();
    Ok(Value::Array(rows))
}

/// The one tab of the caller's project that `target` (id or name) names.
fn resolve(state: &AppState, caller: &Caller, args: &Value) -> Result<Agent, Fail> {
    let Some(target) = str_arg(args, "target").filter(|t| !t.is_empty()) else {
        return fail("bad_args", "target is required");
    };
    let store = lock(&state.store);
    let found = store.find_in_workspace(&caller.ws, target);
    match found.as_slice() {
        [] => fail(
            "not_found",
            format!("no terminal named or numbered {target}"),
        ),
        [a] => Ok((*a).clone()),
        many => {
            let ids: Vec<&str> = many.iter().map(|a| a.id.0.as_str()).collect();
            fail(
                "ambiguous",
                format!("{target} matches several tabs: {}", ids.join(", ")),
            )
        }
    }
}

/// [`resolve`] for ops that need a tmux session: a Claude (ACP) tab has none.
fn resolve_terminal(state: &AppState, caller: &Caller, args: &Value) -> Result<Agent, Fail> {
    let tab = resolve(state, caller, args)?;
    if tab.kind == AgentKind::Acp {
        return fail("not_terminal", format!("{} is not a terminal tab", tab.id));
    }
    Ok(tab)
}

fn read<H: Host>(host: &H, caller: &Caller, args: &Value) -> Result<Value, Fail> {
    let tab = resolve_terminal(host.state(), caller, args)?;
    term_control::may_see(host, &caller.id.0, &tab.id).map_err(denied)?;
    let tail = args
        .get("tail")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_TAIL, |n| n as usize)
        .min(MAX_TAIL);
    let text = host
        .state()
        .tmux
        .capture_pane(&tab.session, tail)
        .map_err(|e| ("tmux", format!("{e:#}")))?;
    Ok(json!({"text": text}))
}

fn send<H: Host>(host: &H, caller: &Caller, args: &Value) -> Result<Value, Fail> {
    let tab = resolve_terminal(host.state(), caller, args)?;
    let input = Input::Text {
        text: str_arg(args, "text").unwrap_or(""),
        enter: args.get("enter").and_then(Value::as_bool).unwrap_or(false),
    };
    term_control::act(host, &caller.id.0, &tab.id, Via::Cli, input)
        .map_err(denied)?
        .map_err(|e| ("tmux", format!("{e:#}")))?;
    Ok(json!({}))
}

fn close(
    state: &AppState,
    caller: &Caller,
    args: &Value,
    sink: &mut impl EventSink,
) -> Result<Value, Fail> {
    let tab = resolve(state, caller, args)?;
    let opened = |l: &TermLink| l.opened && l.agent_id == caller.id;
    if tab.kind != AgentKind::Shell || !tab.link.as_ref().is_some_and(opened) {
        return fail(
            "forbidden",
            "only terminals you opened with `hmux term new` can be closed",
        );
    }
    state
        .remove_agent(&tab.id.0, sink)
        .map_err(|e| ("tmux", format!("{e:#}")))?;
    Ok(json!({}))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use hmux_core::ipc::{Request, Response, PROTOCOL_VERSION};
    use hmux_core::paths::Paths;
    use hmux_core::status::Status;
    use hmux_core::store::{AgentKind, Store};
    use hmux_core::tmux::Tmux;
    use serde_json::json;

    use super::*;
    use crate::app_state::{lock, CoreState};
    use crate::notify::{Banner, Notifier};
    use hmux_core::ids::{AgentId, WorkspaceId};

    struct NoNotify;
    impl Notifier for NoNotify {
        fn request_permission(&self) {}
        fn notify(&self, _b: Banner) {}
    }

    #[derive(Clone)]
    struct TestHost {
        state: Arc<AppState>,
        poller: Arc<crate::usage_poller::Poller>,
    }
    impl Host for TestHost {
        fn emit(&self, _: &str, _: serde_json::Value) {}
        fn state(&self) -> &AppState {
            &self.state
        }
        fn ticket_engine(&self) -> Option<&crate::tickets::engine::TicketEngine> {
            None
        }
        fn poller(&self) -> &Arc<crate::usage_poller::Poller> {
            &self.poller
        }
        fn window_active(&self) -> Option<bool> {
            None
        }
    }

    #[derive(Default)]
    struct Sink {
        changed: usize,
        removed: Vec<String>,
    }
    impl EventSink for Sink {
        fn agent_status(&mut self, _: &str, _: Status, _: bool) {}
        fn agent_removed(&mut self, id: &str) {
            self.removed.push(id.to_string());
        }
        fn workspaces_changed(&mut self) {
            self.changed += 1;
        }
    }

    struct Fx {
        socket: String,
        state: Arc<AppState>,
        host: TestHost,
        ws: WorkspaceId,
        caller: AgentId,
        dir: tempfile::TempDir,
    }
    impl Drop for Fx {
        fn drop(&mut self) {
            let _ = self.state.tmux.kill_server();
        }
    }

    fn sleep_cmd() -> Option<Vec<String>> {
        Some(vec!["sleep".into(), "60".into()])
    }

    fn fx() -> Fx {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        paths.ensure().unwrap();
        hmux_core::tmux::sweep_dead_test_servers();
        let socket = format!(
            "hmux-test-term-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        );
        let tmux = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
        let socket_name = socket.clone();
        let mut store = Store::load(&paths.store).unwrap();
        let ws = store.add_workspace("p", dir.path()).unwrap().0;
        let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
        let state = Arc::new(AppState::new(core.clone(), tmux));
        let host = TestHost {
            state: state.clone(),
            poller: Arc::new(crate::usage_poller::Poller::new(core)),
        };
        let caller = state.spawn_agent(&ws, Some("boss"), sleep_cmd()).unwrap();
        Fx {
            socket: socket_name,
            state,
            host,
            ws,
            caller,
            dir,
        }
    }

    fn call(f: &Fx, who: &str, op: &str, args: serde_json::Value) -> (Response, Sink) {
        let mut sink = Sink::default();
        let req = Request {
            v: PROTOCOL_VERSION,
            id: 1,
            agent_id: who.into(),
            op: op.into(),
            args,
            pane: None,
            session_id: None,
        };
        (handle(&f.host, req, &mut sink), sink)
    }

    fn ok(r: Response) -> serde_json::Value {
        assert!(r.ok, "{:?}", r.error);
        r.data.unwrap_or(json!(null))
    }

    fn code(r: Response) -> String {
        assert!(!r.ok);
        r.error.unwrap().code
    }

    fn read_until(f: &Fx, target: &str, needle: &str) -> String {
        let start = Instant::now();
        loop {
            let (r, _) = call(f, &f.caller.0, "term.read", json!({"target": target}));
            let text = r
                .data
                .as_ref()
                .and_then(|d| d["text"].as_str())
                .unwrap_or("")
                .to_string();
            if text.contains(needle) {
                return text;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "{needle:?} not in {text:?}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn unknown_agent_rejected() {
        let f = fx();
        assert_eq!(
            code(call(&f, "nobody", "term.ls", json!({})).0),
            "unknown_agent"
        );
    }

    #[test]
    fn unknown_op_rejected() {
        let f = fx();
        assert_eq!(
            code(call(&f, &f.caller.0, "term.bogus", json!({})).0),
            "unknown_op"
        );
    }

    #[test]
    fn new_creates_shell_tab_with_created_by_and_runs_cmd() {
        let f = fx();
        let (r, sink) = call(
            &f,
            &f.caller.0,
            "term.new",
            json!({"name": "dev", "cmd": ["sh", "-c", "echo hi"]}),
        );
        let d = ok(r);
        assert_eq!(d["name"], "dev");
        assert_eq!(sink.changed, 1);
        let id = d["id"].as_str().unwrap().to_string();
        {
            let store = lock(&f.state.store);
            let a = store.agent(&AgentId(id.clone())).unwrap();
            assert_eq!(a.kind, AgentKind::Shell);
            assert_eq!(a.created_by.as_deref(), Some("boss"));
        }
        read_until(&f, &id, "hi");
    }

    #[test]
    fn new_cmd_with_quotes_and_semicolon_runs_verbatim() {
        let f = fx();
        let d = ok(call(
            &f,
            &f.caller.0,
            "term.new",
            json!({"name": "q", "cmd": ["echo", "a;b 'c'"]}),
        )
        .0);
        read_until(&f, d["id"].as_str().unwrap(), "a;b 'c'");
    }

    #[test]
    fn new_without_cmd_is_a_shell() {
        let f = fx();
        let d = ok(call(&f, &f.caller.0, "term.new", json!({"name": "sh"})).0);
        let id = d["id"].as_str().unwrap();
        let (r, _) = call(
            &f,
            &f.caller.0,
            "term.send",
            json!({"target": id, "text": "echo marker$((40+2))", "enter": true}),
        );
        ok(r);
        read_until(&f, id, "marker42");
    }

    #[test]
    fn new_cwd_outside_project_rejected() {
        let f = fx();
        let other = tempfile::tempdir().unwrap();
        let (r, _) = call(
            &f,
            &f.caller.0,
            "term.new",
            json!({"name": "x", "cwd": other.path()}),
        );
        assert_eq!(code(r), "bad_args");
        let sub = f.dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let (r, _) = call(
            &f,
            &f.caller.0,
            "term.new",
            json!({"name": "y", "cwd": "sub", "cmd": ["pwd"]}),
        );
        let d = ok(r);
        read_until(&f, d["id"].as_str().unwrap(), "sub");
        let (r, _) = call(
            &f,
            &f.caller.0,
            "term.new",
            json!({"name": "z", "cwd": "../.."}),
        );
        assert_eq!(code(r), "bad_args", "dot-dot escape");
    }

    #[test]
    fn new_requires_a_name() {
        let f = fx();
        assert_eq!(
            code(call(&f, &f.caller.0, "term.new", json!({"name": "  "})).0),
            "bad_args"
        );
        assert_eq!(
            code(call(&f, &f.caller.0, "term.new", json!({})).0),
            "bad_args"
        );
    }

    #[test]
    fn new_does_not_change_selection() {
        let f = fx();
        let before = lock(&f.state.store).selected_workspace_id.clone();
        let last = lock(&f.state.store)
            .workspace(&f.ws)
            .unwrap()
            .last_agent_id
            .clone();
        ok(call(&f, &f.caller.0, "term.new", json!({"name": "t"})).0);
        let store = lock(&f.state.store);
        assert_eq!(store.selected_workspace_id, before);
        assert_eq!(store.workspace(&f.ws).unwrap().last_agent_id, last);
    }

    #[test]
    fn ls_only_lists_callers_workspace() {
        let f = fx();
        let other = tempfile::tempdir().unwrap();
        let w2 = lock(&f.state.store)
            .add_workspace("p2", other.path())
            .unwrap()
            .0;
        f.state
            .spawn_agent(&w2, Some("elsewhere"), sleep_cmd())
            .unwrap();
        ok(call(&f, &f.caller.0, "term.new", json!({"name": "dev"})).0);
        let d = ok(call(&f, &f.caller.0, "term.ls", json!({})).0);
        let names: Vec<&str> = d
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["boss", "dev"]);
        assert_eq!(d[0]["kind"], "claude");
        assert_eq!(d[1]["kind"], "shell");
        assert!(d[0]["status"].is_string());
    }

    #[test]
    fn read_ambiguous_name_lists_ids() {
        let f = fx();
        let a = ok(call(&f, &f.caller.0, "term.new", json!({"name": "dup"})).0)["id"]
            .as_str()
            .unwrap()
            .to_string();
        let b = ok(call(&f, &f.caller.0, "term.new", json!({"name": "dup"})).0)["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (r, _) = call(&f, &f.caller.0, "term.read", json!({"target": "dup"}));
        assert!(!r.ok);
        let e = r.error.unwrap();
        assert_eq!(e.code, "ambiguous");
        assert!(
            e.message.contains(&a) && e.message.contains(&b),
            "{}",
            e.message
        );
    }

    #[test]
    fn read_and_send_refuse_a_claude_acp_tab() {
        let f = fx();
        f.state
            .spawn_agent_kind(&f.ws, Some("chat"), AgentKind::Acp, None)
            .unwrap();
        for op in ["term.read", "term.send"] {
            let (r, _) = call(&f, &f.caller.0, op, json!({"target": "chat", "text": "x"}));
            assert!(!r.ok, "{op}");
            let e = r.error.unwrap();
            assert_eq!(e.code, "not_terminal", "{op}");
            assert!(e.message.contains("not a terminal tab"), "{}", e.message);
        }
        let (r, _) = call(&f, &f.caller.0, "term.ls", json!({}));
        let rows = ok(r);
        assert!(rows
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "chat" && t["kind"] == "acp"));
    }

    #[test]
    fn read_other_workspace_is_not_found() {
        let f = fx();
        let other = tempfile::tempdir().unwrap();
        let w2 = lock(&f.state.store)
            .add_workspace("p2", other.path())
            .unwrap()
            .0;
        let a2 = f
            .state
            .spawn_agent(&w2, Some("elsewhere"), sleep_cmd())
            .unwrap();
        assert_eq!(
            code(call(&f, &f.caller.0, "term.read", json!({"target": "elsewhere"})).0),
            "not_found"
        );
        assert_eq!(
            code(call(&f, &f.caller.0, "term.read", json!({"target": a2.0})).0),
            "not_found"
        );
        assert_eq!(
            code(
                call(
                    &f,
                    &f.caller.0,
                    "term.send",
                    json!({"target": "elsewhere", "text": "x"})
                )
                .0
            ),
            "not_found"
        );
    }

    #[test]
    fn send_enter_flag() {
        let f = fx();
        let id = ok(call(
            &f,
            &f.caller.0,
            "term.new",
            json!({"name": "c", "cmd": ["cat"]}),
        )
        .0)["id"]
            .as_str()
            .unwrap()
            .to_string();
        ok(call(
            &f,
            &f.caller.0,
            "term.send",
            json!({"target": id, "text": "Enter C-c -n"}),
        )
        .0);
        ok(call(
            &f,
            &f.caller.0,
            "term.send",
            json!({"target": "c", "text": "", "enter": true}),
        )
        .0);
        // Typed once (tty echo), then once more when `cat` echoes the line.
        let start = Instant::now();
        loop {
            let t = read_until(&f, &id, "Enter C-c -n");
            if t.matches("Enter C-c -n").count() == 2 {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "never echoed by cat: {t:?}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The error's code and message.
    fn refused(f: &Fx, who: &AgentId, op: &str, target: &AgentId) -> (String, String) {
        let args = json!({"target": target.0, "text": "x"});
        let e = call(f, &who.0, op, args).0.error.expect(op);
        (e.code, e.message)
    }

    fn denied(d: Denied) -> (String, String) {
        ("forbidden".into(), d.text().into())
    }

    fn open(f: &Fx, name: &str) -> AgentId {
        let d = ok(call(f, &f.caller.0, "term.new", json!({"name": name})).0);
        AgentId(d["id"].as_str().unwrap().into())
    }

    #[test]
    fn an_agent_keeps_using_what_it_opened() {
        let f = fx();
        let id = open(&f, "sh");
        let link = lock(&f.state.store).agent(&id).unwrap().link.clone();
        assert_eq!(link, Some(TermLink::new(f.caller.clone(), true)));
        // Several lines at once, and an end tmux would take for its own.
        let text = "echo m$((40+2))\necho n$((40+2)) \\;";
        let args = json!({"target": id.0, "text": text, "enter": true});
        ok(call(&f, &f.caller.0, "term.send", args).0);
        read_until(&f, &id.0, "m42");
        read_until(&f, &id.0, "n42 ;");
        ok(call(&f, &f.caller.0, "term.close", json!({"target": id.0})).0);
    }

    #[test]
    fn the_owners_terminal_needs_a_link() {
        let f = fx();
        let kind = AgentKind::Shell;
        let id = f
            .state
            .spawn_agent_kind(&f.ws, Some("usertab"), kind, sleep_cmd())
            .unwrap();
        for op in ["term.read", "term.send"] {
            assert_eq!(refused(&f, &f.caller, op, &id), denied(Denied::NotLinked));
        }
        term_control::link(&f.host, &id, &f.caller).unwrap();
        for op in ["term.read", "term.send"] {
            ok(call(&f, &f.caller.0, op, json!({"target": id.0, "text": "x"})).0);
        }
        // Only what it opened itself may it close.
        assert_eq!(refused(&f, &f.caller, "term.close", &id).0, "forbidden");
    }

    #[test]
    fn another_agents_terminal_is_closed() {
        let f = fx();
        let id = open(&f, "dev");
        let other = f
            .state
            .spawn_agent(&f.ws, Some("other"), sleep_cmd())
            .unwrap();
        for op in ["term.read", "term.send"] {
            assert_eq!(refused(&f, &other, op, &id), denied(Denied::NotLinked));
        }
        assert_eq!(refused(&f, &other, "term.close", &id).0, "forbidden");
    }

    #[test]
    fn unlinked_from_its_opener() {
        let f = fx();
        let id = open(&f, "dev");
        assert!(term_control::unlink(&f.host, &id).unwrap());
        for op in ["term.read", "term.send", "term.close"] {
            assert_eq!(refused(&f, &f.caller, op, &id).0, "forbidden", "{op}");
        }
    }

    #[test]
    fn agent_tabs_are_not_typed_into() {
        let f = fx();
        let other = f
            .state
            .spawn_agent(&f.ws, Some("other"), sleep_cmd())
            .unwrap();
        let got = refused(&f, &f.caller, "term.send", &other);
        assert_eq!(got, denied(Denied::AgentTab));
    }

    #[test]
    fn close_refuses_claude_agent_and_uncreated_shell() {
        let f = fx();
        assert_eq!(
            code(call(&f, &f.caller.0, "term.close", json!({"target": "boss"})).0),
            "forbidden"
        );
        let mine = f
            .state
            .spawn_agent_kind(&f.ws, Some("usertab"), AgentKind::Shell, sleep_cmd())
            .unwrap();
        assert_eq!(
            code(call(&f, &f.caller.0, "term.close", json!({"target": mine.0})).0),
            "forbidden"
        );
    }

    #[test]
    fn close_removes_session_and_agent() {
        let f = fx();
        let id = ok(call(&f, &f.caller.0, "term.new", json!({"name": "gone"})).0)["id"]
            .as_str()
            .unwrap()
            .to_string();
        let session = lock(&f.state.store)
            .agent(&AgentId(id.clone()))
            .unwrap()
            .session
            .clone();
        let (r, sink) = call(&f, &f.caller.0, "term.close", json!({"target": "gone"}));
        ok(r);
        assert_eq!(sink.removed, vec![id.clone()]);
        assert!(lock(&f.state.store).agent(&AgentId(id)).is_none());
        assert!(!f.state.tmux.has_session(&session).unwrap());
    }

    #[test]
    fn read_after_tab_gone_is_not_found() {
        let f = fx();
        let id = ok(call(&f, &f.caller.0, "term.new", json!({"name": "tmp"})).0)["id"]
            .as_str()
            .unwrap()
            .to_string();
        // Tab disappears from tmux behind the store's back.
        let session = lock(&f.state.store)
            .agent(&AgentId(id.clone()))
            .unwrap()
            .session
            .clone();
        f.state.tmux.kill_session(&session).unwrap();
        let (r, _) = call(&f, &f.caller.0, "term.read", json!({"target": id}));
        assert!(matches!(code(r).as_str(), "not_found" | "tmux"));
        let (r, _) = call(&f, &f.caller.0, "term.read", json!({"target": "zzz"}));
        assert_eq!(code(r), "not_found");
    }

    #[test]
    fn request_over_socket_lists_callers_tabs() {
        use hmux_core::ipc::{request, HookServer};
        let f = fx();
        let state = Arc::new(f);
        let st = state.clone();
        let _h = HookServer::bind(&state.state.paths.socket)
            .unwrap()
            .spawn_full(
                |_| {},
                |_| {},
                move |req| handle(&st.host, req, &mut Sink::default()),
            );
        let req = Request {
            v: PROTOCOL_VERSION,
            id: 9,
            agent_id: state.caller.0.clone(),
            op: "term.ls".into(),
            args: json!({}),
            pane: Some("%3".into()),
            session_id: None,
        };
        let r = request(&state.state.paths.socket, &req, Duration::from_secs(3)).unwrap();
        assert_eq!(r.id, 9);
        assert_eq!(ok(r)[0]["name"], "boss");
        // The server thread keeps its Arc clone for the life of the process,
        // so `Fx::drop` never runs: stop tmux (and remember the data dir
        // is a TempDir that would be dropped with it) explicitly.
        state.state.tmux.kill_server().unwrap();
    }

    #[test]
    fn ctrl_c_stops_the_command_but_leaves_a_shell() {
        let f = fx();
        let id = ok(call(
            &f,
            &f.caller.0,
            "term.new",
            json!({"name": "srv", "cmd": ["sleep", "60"]}),
        )
        .0)["id"]
            .as_str()
            .unwrap()
            .to_string();
        let session = lock(&f.state.store)
            .agent(&AgentId(id.clone()))
            .unwrap()
            .session
            .clone();
        std::thread::sleep(Duration::from_millis(800));
        let st = std::process::Command::new(f.state.tmux.bin())
            .args([
                "-L",
                &f.socket,
                "send-keys",
                "-t",
                &format!("={session}:"),
                "C-c",
            ])
            .status()
            .unwrap();
        assert!(st.success());
        std::thread::sleep(Duration::from_millis(1200));
        assert!(
            f.state.tmux.live_sessions().unwrap().contains(&session),
            "the tab must stay open as a shell after Ctrl-C"
        );
        ok(call(
            &f,
            &f.caller.0,
            "term.send",
            json!({"target": id, "text": "echo alive$((1+1))", "enter": true}),
        )
        .0);
        read_until(&f, &id, "alive2");
    }

    #[test]
    fn new_rejects_control_characters_in_the_name() {
        let f = fx();
        for bad in [
            "r3\nFAKE\tshell\tidle",
            "esc\u{1b}[31mRED",
            "tab\there",
            "bell\u{7}",
        ] {
            let (r, sink) = call(&f, &f.caller.0, "term.new", json!({"name": bad}));
            assert_eq!(code(r), "bad_args", "{bad:?}");
            assert_eq!(sink.changed, 0);
        }
        let d = ok(call(&f, &f.caller.0, "term.ls", json!({})).0);
        assert_eq!(d.as_array().unwrap().len(), 1, "no tab was created");
    }

    #[test]
    fn read_tail_is_exact_including_zero() {
        let f = fx();
        let id = ok(call(
            &f,
            &f.caller.0,
            "term.new",
            json!({"name": "seq", "cmd": ["seq", "1", "120"]}),
        )
        .0)["id"]
            .as_str()
            .unwrap()
            .to_string();
        read_until(&f, &id, "120");
        let text = |tail: u64| {
            ok(call(
                &f,
                &f.caller.0,
                "term.read",
                json!({"target": id, "tail": tail}),
            )
            .0)["text"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(text(3).lines().count(), 3, "exactly 3 lines: {:?}", text(3));
        assert_eq!(text(0), "");
        assert_eq!(text(1).lines().count(), 1);
    }

    /// Prod and dev builds have no QA driver: `qa.*` is just an unknown
    /// caller there, and nothing is evaluated anywhere.
    #[cfg(not(feature = "qa"))]
    #[test]
    fn qa_ops_are_refused_without_the_qa_feature() {
        let f = fx();
        // The same plain answer for any caller, checked before who is asking.
        let (r, _) = call(&f, "qa", "qa.eval", json!({"js": "1"}));
        assert_eq!(code(r), "unknown_op");
        let (r, _) = call(&f, &f.caller.0, "qa.eval", json!({"js": "1"}));
        assert_eq!(code(r), "unknown_op", "even a real agent cannot reach it");
        let (r, _) = call(&f, "nobody", "qa.state", json!({}));
        let e = r.error.unwrap();
        assert_eq!(e.code, "unknown_op");
        assert!(e.message.contains("QA"), "{}", e.message);
    }
}
