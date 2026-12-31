//! AcpRuntime against a scripted fake adapter over in-process pipes.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hmux_core::ids::{AgentId, WorkspaceId};
use hmux_core::paths::Paths;
use hmux_core::store::{Status, Store};
use serde_json::{json, Value};

use super::*;
use crate::app_state::{lock, CoreState};
use crate::notify::{Banner, Notifier};

mod remote_names;
mod run_on;

/// How the fake adapter behaves.
#[derive(Clone, Default)]
pub(crate) struct Script {
    /// The stored login the agent asks to be named in `authenticate` (Grok).
    auth_method: Option<&'static str>,
    /// `authenticate` fails.
    auth_error: bool,
    /// `models` in the session result, and the tokens sent beside an update.
    models: Value,
    tokens: Option<u64>,
    /// Every session call fails with ACP's auth-required error.
    logged_out: bool,
    /// Advertise `loadSession`.
    load: bool,
    /// The prompt asks for permission before replying.
    permission: bool,
    /// The prompt never ends on its own (only a cancel ends it).
    hang: bool,
    /// The adapter exits mid-prompt after writing this to stderr.
    crash_with: Option<String>,
    /// The prompt asks for two permissions at once (parallel tool calls).
    two_permissions: bool,
    /// `availableCommands` the adapter advertises after the session is set up.
    commands: Vec<Value>,
    /// `usage_update` payloads (`used`/`size`) sent after the session is set up.
    usage: Vec<Value>,
    /// `session_info_update` payloads sent after the session is set up.
    session_info: Vec<Value>,
    /// `configOptions` the adapter reports from `session/new` / `session/load`.
    config: Vec<Value>,
    /// `session/set_config_option` fails with this message.
    config_error: Option<String>,
    /// `session/set_config_option` is accepted but changes nothing.
    config_noop: bool,
    /// `session/set_mode` fails (e.g. a mode this install doesn't allow).
    mode_error: bool,
    /// Answering a `session/set_config_option` takes this long.
    config_delay_ms: u64,
    /// After the `model` option is set the adapter reports these options instead
    /// (a model with a different effort list).
    after_model: Vec<Value>,
    /// What the adapter answers a prompt with (default "hello").
    reply: Option<String>,
    /// Every agent but the lead (`lead_id`) hangs on its prompts.
    sub_hang: bool,
    /// The lead hangs on its prompts (subagents answer normally).
    lead_hang: bool,
    /// Every agent but the lead waits this long before answering.
    sub_delay_ms: u64,
    /// The adapter waits this long before answering a prompt.
    reply_delay_ms: u64,
    /// The adapter waits this long before answering `session/new` / `session/load`.
    init_delay_ms: u64,
    /// Every agent but the lead asks for a permission on its prompts.
    sub_permission: bool,
    /// The lead's agent id (set by `fx`).
    lead_id: String,
    /// The launcher reports the adapter as outliving hmux (a tmux host).
    persistent: bool,
    /// Launching takes this long (a tmux host waits on tmux and its socket).
    launch_delay_ms: u64,
    /// The connection starts with a host's `{"live":true}` (a fresh host's empty log).
    live_marker: bool,
    /// Advertise `_session/steering` (`_meta.steering.supported` on `initialize`).
    steering: bool,
    /// Answer every steer with this outcome instead of `injected` / `promptRequired`.
    steer_outcome: Option<String>,
    /// Every steer fails with this message.
    steer_error: Option<String>,
    /// Advertise `claudeCode.promptQueueing`: a prompt sent mid-turn waits in
    /// Claude Code's queue.
    queueing: bool,
    /// Claude takes a waiting prompt in this long after it arrives: the running
    /// turn ends (`end_turn`) and the prompt's turn goes on. `None`: never.
    fold_after_ms: Option<u64>,
    /// The prompt asks this question (`elicitation/create` params, sent with id 950).
    question: Option<Value>,
    /// The adapter's output ends right after it asks for permission.
    lose_after_permission: bool,
    /// The prompt fails as OpenCode does when it loses Ollama.
    transport_error: bool,
}

#[derive(Default)]
pub(crate) struct Seen {
    auth: Option<Value>,
    /// Every request/notification method the client sent, in order.
    methods: Vec<String>,
    /// Params of the last `session/new` / `session/load`.
    session_params: Option<Value>,
    /// The client's answers to permission requests.
    permission_answers: Vec<Value>,
    /// Params of the client's `initialize`.
    initialize: Option<Value>,
    /// The client's answers to `elicitation/create` (the `result`s).
    question_answers: Vec<Value>,
    /// The `prompt` content of the last `session/prompt`.
    last_prompt: Option<Value>,
    /// Params of the last `session/set_config_option`.
    set_config: Option<Value>,
    /// Params of every `session/set_config_option`, in order.
    set_configs: Vec<Value>,
    /// Params of the last `session/set_mode`.
    set_mode: Option<Value>,
    /// Params of every `session/new` / `session/load`, in order.
    all_session_params: Vec<Value>,
    /// The text of every `session/prompt`, in order (all adapters share this).
    pub(crate) prompt_texts: Vec<String>,
    /// Every adapter launch as (agent id, cwd), in order.
    cwds: Vec<(String, std::path::PathBuf)>,
    /// Params of every `_session/steering`, in order.
    steers: Vec<Value>,
    /// The ACP agent each launch asked for, in order.
    launch_agents: Vec<String>,
}

pub(crate) struct Fake {
    pub(crate) seen: Arc<Mutex<Seen>>,
    launches: Arc<AtomicUsize>,
    killed: Arc<AtomicBool>,
}

fn send(w: &mut impl Write, v: Value) {
    writeln!(w, "{v}").unwrap();
    w.flush().unwrap();
}

fn update(sid: &str, u: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": sid, "update": u}})
}

/// Runs one scripted adapter on the given pipe ends until its stdin closes.
fn fake_adapter(
    script: Script,
    seen: Arc<Mutex<Seen>>,
    input: std::io::PipeReader,
    mut out: std::io::PipeWriter,
    mut err: std::io::PipeWriter,
) {
    std::thread::spawn(move || {
        let sid = "sess-1";
        let mut prompt_id: Option<Value> = None;
        let mut queued_ids: Vec<Value> = Vec::new();
        let mut perm_sent = false;
        let mut cfg = script.config.clone();
        if script.live_marker {
            writeln!(out, r#"{{"live":true}}"#).unwrap();
        }
        for line in BufReader::new(input).lines() {
            let Ok(line) = line else { break };
            let m: Value = serde_json::from_str(&line).unwrap();
            let method = m["method"].as_str().map(str::to_string);
            if let Some(meth) = &method {
                // Under one lock with the method: a test that sees the prompt counted also
                // sees its text.
                let mut s = lock(&seen);
                s.methods.push(meth.clone());
                if meth == "session/prompt" {
                    s.last_prompt = Some(m["params"]["prompt"].clone());
                    s.prompt_texts.push(
                        m["params"]["prompt"][0]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    );
                }
            }
            let id = m.get("id").cloned();
            match (method.as_deref(), id) {
                (Some("initialize"), Some(id)) => send(&mut out, {
                    lock(&seen).initialize = Some(m["params"].clone());
                    json!({"jsonrpc": "2.0", "id": id, "result": {
                    "protocolVersion": 1, "agentCapabilities": {"loadSession": script.load, "_meta": {"claudeCode": {"promptQueueing": script.queueing}}}, "authMethods": [],
                    "_meta": {"steering": {"supported": script.steering}, "defaultAuthMethodId": script.auth_method}}})
                }),
                (Some("authenticate"), Some(id)) => {
                    lock(&seen).auth = Some(m["params"].clone());
                    let answer = if script.auth_error {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": "token expired"}})
                    } else {
                        json!({"jsonrpc": "2.0", "id": id, "result": {}})
                    };
                    send(&mut out, answer);
                }
                (Some("_session/steering"), Some(id)) => {
                    lock(&seen).steers.push(m["params"].clone());
                    if let Some(msg) = &script.steer_error {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": msg}}),
                        );
                        continue;
                    }
                    let outcome = match &script.steer_outcome {
                        Some(o) => o.clone(),
                        None if prompt_id.is_some() => "injected".into(),
                        None => "promptRequired".into(),
                    };
                    let mut result = json!({"outcome": outcome});
                    if outcome == "promptRequired" {
                        result["reason"] = json!("noRunningTurn");
                    }
                    send(
                        &mut out,
                        json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    );
                }
                (Some("session/new"), Some(id)) | (Some("session/load"), Some(id)) => {
                    if script.init_delay_ms > 0 {
                        std::thread::sleep(Duration::from_millis(script.init_delay_ms));
                    }
                    lock(&seen).session_params = Some(m["params"].clone());
                    lock(&seen).all_session_params.push(m["params"].clone());
                    if script.logged_out {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "Authentication required"}}),
                        );
                    } else if method.as_deref() == Some("session/load") {
                        send(
                            &mut out,
                            update(
                                sid,
                                json!({"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "old question"}}),
                            ),
                        );
                        send(
                            &mut out,
                            update(
                                sid,
                                json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "old answer"}}),
                            ),
                        );
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "result": {"configOptions": cfg}}),
                        );
                    } else {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": sid, "configOptions": cfg, "models": script.models}}),
                        );
                    }
                    if !script.commands.is_empty() {
                        send(
                            &mut out,
                            update(
                                sid,
                                json!({"sessionUpdate": "available_commands_update", "availableCommands": script.commands}),
                            ),
                        );
                    }
                    if let Some(n) = script.tokens {
                        let mut u = update(
                            sid,
                            json!({"sessionUpdate": "current_mode_update", "currentModeId": "default"}),
                        );
                        u["params"]["_meta"] = json!({"totalTokens": n});
                        send(&mut out, u);
                    }
                    for u in &script.usage {
                        let mut u = u.clone();
                        u["sessionUpdate"] = json!("usage_update");
                        send(&mut out, update(sid, u));
                    }
                    for u in &script.session_info {
                        let mut u = u.clone();
                        u["sessionUpdate"] = json!("session_info_update");
                        send(&mut out, update(sid, u));
                    }
                }
                (Some("session/set_config_option"), Some(id)) => {
                    lock(&seen).set_config = Some(m["params"].clone());
                    lock(&seen).set_configs.push(m["params"].clone());
                    if let Some(msg) = &script.config_error {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": msg}}),
                        );
                        continue;
                    }
                    if script.config_noop {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "result": {"configOptions": cfg}}),
                        );
                        continue;
                    }
                    if script.config_delay_ms > 0 {
                        std::thread::sleep(Duration::from_millis(script.config_delay_ms));
                    }
                    if m["params"]["configId"] == "model" && !script.after_model.is_empty() {
                        cfg = script.after_model.clone();
                    }
                    for o in cfg.iter_mut() {
                        if o["id"] == m["params"]["configId"] {
                            o["currentValue"] = m["params"]["value"].clone();
                        }
                    }
                    send(
                        &mut out,
                        json!({"jsonrpc": "2.0", "id": id, "result": {"configOptions": cfg}}),
                    );
                    send(
                        &mut out,
                        update(
                            sid,
                            json!({"sessionUpdate": "config_option_update", "configOptions": cfg}),
                        ),
                    );
                }
                (Some("session/set_mode"), Some(id)) => {
                    lock(&seen).set_mode = Some(m["params"].clone());
                    if script.mode_error {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "mode not allowed"}}),
                        );
                    } else {
                        send(&mut out, json!({"jsonrpc": "2.0", "id": id, "result": {}}));
                    }
                }
                (Some("session/prompt"), Some(id)) if script.queueing && prompt_id.is_some() => {
                    // Mid-turn: into Claude Code's queue.
                    match script.fold_after_ms {
                        Some(ms) => {
                            let first = prompt_id.replace(id).unwrap();
                            let mut w = out.try_clone().unwrap();
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(ms));
                                send(
                                    &mut w,
                                    json!({"jsonrpc": "2.0", "id": first, "result": {"stopReason": "end_turn"}}),
                                );
                            });
                        }
                        None => queued_ids.push(id),
                    }
                }
                (Some("session/prompt"), Some(id)) => {
                    if script.transport_error {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": "Internal error: ECONNREFUSED", "data": {"errorName": "provider.transport"}}}),
                        );
                        continue;
                    }
                    if let Some(msg) = &script.crash_with {
                        writeln!(err, "{msg}").unwrap();
                        err.flush().unwrap();
                        break;
                    }
                    prompt_id = Some(id.clone());
                    if m["params"]["prompt"][0]["text"] == "/clear" {
                        // As the real adapter: it reads the old session's title again.
                        for u in &script.session_info {
                            let mut u = u.clone();
                            u["sessionUpdate"] = json!("session_info_update");
                            send(&mut out, update(sid, u));
                        }
                    }
                    if script.two_permissions {
                        perm_sent = true;
                        for (rid, tool) in [(900, "Bash"), (901, "Write")] {
                            send(
                                &mut out,
                                json!({"jsonrpc": "2.0", "id": rid, "method": "session/request_permission", "params": {
                                "sessionId": sid, "toolCall": {"toolCallId": format!("t{rid}"), "title": format!("{tool} secret-command --token abc")},
                                "options": [{"optionId": "allow-once", "name": "Yes", "kind": "allow_once"}]}}),
                            );
                        }
                    } else if let Some(q) = &script.question {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": 950, "method": "elicitation/create", "params": q}),
                        );
                    } else if script.permission {
                        perm_sent = true;
                        send(
                            &mut out,
                            update(
                                sid,
                                json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Write a.txt",
                            "_meta": {"claudeCode": {"toolName": "Write"}}, "status": "pending"}),
                            ),
                        );
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": 900, "method": "session/request_permission", "params": {
                            "sessionId": sid, "toolCall": {"toolCallId": "t1", "title": "Write a.txt"},
                            "options": [{"optionId": "allow-once", "name": "Yes", "kind": "allow_once"},
                                        {"optionId": "reject", "name": "No", "kind": "reject_once"}]}}),
                        );
                        if script.lose_after_permission {
                            break;
                        }
                    } else if !script.hang {
                        if script.reply_delay_ms > 0 {
                            std::thread::sleep(Duration::from_millis(script.reply_delay_ms));
                        }
                        send(
                            &mut out,
                            update(
                                sid,
                                json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": script.reply.clone().unwrap_or_else(|| "hello".into())}}),
                            ),
                        );
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}}),
                        );
                        prompt_id = None;
                    }
                }
                (Some("session/cancel"), None) => {
                    if let Some(pid) = prompt_id.take() {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": pid, "result": {"stopReason": "cancelled"}}),
                        );
                    }
                    for q in queued_ids.drain(..) {
                        send(
                            &mut out,
                            json!({"jsonrpc": "2.0", "id": q, "result": {"stopReason": "cancelled"}}),
                        );
                    }
                }
                (None, Some(id))
                    if script.two_permissions && (id == json!(900) || id == json!(901)) =>
                {
                    let mut seen = lock(&seen);
                    seen.permission_answers
                        .push(json!({"id": id, "result": m["result"].clone()}));
                    if seen.permission_answers.len() == 2 {
                        if let Some(pid) = prompt_id.take() {
                            send(
                                &mut out,
                                json!({"jsonrpc": "2.0", "id": pid, "result": {"stopReason": "end_turn"}}),
                            );
                        }
                    }
                }
                (None, Some(id)) if script.question.is_some() && id == json!(950) => {
                    lock(&seen).question_answers.push(m["result"].clone());
                    if m["result"]["action"] != "cancel" {
                        if let Some(pid) = prompt_id.take() {
                            send(
                                &mut out,
                                update(
                                    sid,
                                    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "answered"}}),
                                ),
                            );
                            send(
                                &mut out,
                                json!({"jsonrpc": "2.0", "id": pid, "result": {"stopReason": "end_turn"}}),
                            );
                        }
                    }
                }
                (None, Some(id)) if perm_sent && id == json!(900) => {
                    lock(&seen).permission_answers.push(m["result"].clone());
                    perm_sent = false;
                    if let Some(pid) = prompt_id.take() {
                        if m["result"]["outcome"]["outcome"] == "selected" {
                            send(
                                &mut out,
                                update(
                                    sid,
                                    json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
                                "content": [{"type": "content", "content": {"type": "text", "text": "ok"}}]}),
                                ),
                            );
                            send(
                                &mut out,
                                update(
                                    sid,
                                    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "written"}}),
                                ),
                            );
                            send(
                                &mut out,
                                json!({"jsonrpc": "2.0", "id": pid, "result": {"stopReason": "end_turn"}}),
                            );
                        } else {
                            send(
                                &mut out,
                                json!({"jsonrpc": "2.0", "id": pid, "result": {"stopReason": "cancelled"}}),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    });
}

pub(crate) fn launcher(script: Script) -> (Launcher, Fake) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let launches = Arc::new(AtomicUsize::new(0));
    let killed = Arc::new(AtomicBool::new(false));
    let fake = Fake {
        seen: seen.clone(),
        launches: launches.clone(),
        killed: killed.clone(),
    };
    let l: Launcher = Arc::new(move |agent: &str, cwd: &Path, acp: &str| {
        launches.fetch_add(1, Ordering::SeqCst);
        lock(&seen).launch_agents.push(acp.to_string());
        lock(&seen)
            .cwds
            .push((agent.to_string(), cwd.to_path_buf()));
        let mut script = script.clone();
        if script.sub_hang && agent != script.lead_id {
            script.hang = true;
        }
        if script.sub_permission && agent != script.lead_id {
            script.permission = true;
        }
        if script.lead_hang && agent == script.lead_id {
            script.hang = true;
        }
        if script.sub_delay_ms > 0 && agent != script.lead_id {
            script.reply_delay_ms = script.sub_delay_ms;
        }
        std::thread::sleep(Duration::from_millis(script.launch_delay_ms));
        let (c_in, a_out) = std::io::pipe().unwrap();
        let (a_in, c_out) = std::io::pipe().unwrap();
        let (c_err, a_err) = std::io::pipe().unwrap();
        fake_adapter(script.clone(), seen.clone(), a_in, a_out, a_err);
        let killed = killed.clone();
        Ok(Spawned {
            stdin: Box::new(c_out),
            stdout: Box::new(c_in),
            stderr: Box::new(c_err),
            kill: Box::new(move || killed.store(true, Ordering::SeqCst)),
            persistent: script.persistent,
            host_pid: 0,
        })
    });
    (l, fake)
}

#[derive(Default)]
struct RecSink {
    statuses: Mutex<Vec<(String, Status)>>,
    states: Mutex<Vec<(String, AcpTabState)>>,
    blocks: AtomicUsize,
    commands: Mutex<Vec<(String, Vec<AcpCommand>)>>,
    contexts: Mutex<Vec<(String, Option<u8>)>>,
    renames: Mutex<Vec<(String, String)>>,
    configs: Mutex<Vec<(String, Vec<AcpConfigOption>)>>,
    config_errors: Mutex<Vec<(String, String)>>,
    notices: Mutex<Vec<(String, String)>>,
    settings: Mutex<Vec<hmux_core::settings::Settings>>,
    queues: Mutex<Vec<(String, Vec<AcpQueued>)>>,
    sub_events: Mutex<Vec<String>>,
    bg_events: Mutex<Vec<String>>,
    restart_events: Mutex<Vec<String>>,
    /// `turn_ended` / `permission_*` / `tab_exited` calls, as short strings.
    ticket_events: Mutex<Vec<String>>,
    /// Runs on every `turn_ended` (as the board's nudge does).
    turn_probe: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    toasts: Mutex<Vec<crate::hooks_runtime::AgentToastEvent>>,
    /// App and agent of every `claude_wanted`.
    wanted: Mutex<Vec<(String, String)>>,
    /// Runs on every `claude_wanted` (as the app's own request does).
    wanted_probe: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    plan_usage: Mutex<Vec<hmux_core::usage::Usage>>,
    /// What the real window would report on a refresh; `None` leaves the view alone.
    window_active: Mutex<Option<bool>>,
    /// Runs on every view refresh (as the app's hop to the main thread does).
    refresh_probe: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl AcpSink for RecSink {
    fn claude_wanted(&self, app_id: &str, agent_id: &str) {
        lock(&self.wanted).push((app_id.into(), agent_id.into()));
        let probe = lock(&self.wanted_probe).clone();
        if let Some(p) = probe {
            p();
        }
    }
    fn plan_usage(&self, usage: hmux_core::usage::Usage) {
        lock(&self.plan_usage).push(usage);
    }
    fn refresh_view(&self, core: &CoreState) {
        let probe = lock(&self.refresh_probe).clone();
        if let Some(p) = probe {
            p();
        }
        if let Some(a) = *lock(&self.window_active) {
            lock(&core.view).app_active = a;
        }
    }
    fn agent_toast(&self, event: crate::hooks_runtime::AgentToastEvent) {
        lock(&self.toasts).push(event);
    }
    fn blocks_changed(&self, _agent_id: &str, _from: usize) {
        self.blocks.fetch_add(1, Ordering::SeqCst);
    }
    fn state_changed(&self, agent_id: &str, state: &AcpTabState) {
        lock(&self.states).push((agent_id.into(), state.clone()));
    }
    fn commands_changed(&self, agent_id: &str, commands: &[AcpCommand]) {
        lock(&self.commands).push((agent_id.into(), commands.to_vec()));
    }
    fn config_changed(&self, agent_id: &str, options: &[AcpConfigOption]) {
        lock(&self.configs).push((agent_id.into(), options.to_vec()));
    }
    fn config_error(&self, agent_id: &str, message: &str) {
        lock(&self.config_errors).push((agent_id.into(), message.into()));
    }
    fn notice(&self, agent_id: &str, message: &str) {
        lock(&self.notices).push((agent_id.into(), message.into()));
    }
    fn agent_renamed(&self, agent_id: &str, name: &str) {
        lock(&self.renames).push((agent_id.into(), name.into()));
    }
    fn context_changed(&self, ev: crate::agent_model::AgentModelEvent) {
        lock(&self.contexts).push((ev.agent_id, ev.context_pct));
    }
    fn agent_status(&self, agent_id: &str, status: Status) {
        lock(&self.statuses).push((agent_id.into(), status));
    }
    fn settings_changed(&self, s: &hmux_core::settings::Settings) {
        lock(&self.settings).push(s.clone());
    }
    fn queue_changed(&self, agent_id: &str, queue: &[AcpQueued]) {
        lock(&self.queues).push((agent_id.into(), queue.to_vec()));
    }
    fn subagents_changed(&self, lead_id: &str) {
        lock(&self.sub_events).push(lead_id.into());
    }
    fn bg_tasks_changed(&self, agent_id: &str) {
        lock(&self.bg_events).push(agent_id.into());
    }
    fn restart_wait_changed(&self, agent_id: &str) {
        lock(&self.restart_events).push(agent_id.into());
    }
    fn turn_ended(&self, agent_id: &str, cancelled: bool) {
        lock(&self.ticket_events).push(format!("turn_ended {agent_id} {cancelled}"));
        let probe = lock(&self.turn_probe).clone();
        if let Some(p) = probe {
            p();
        }
    }
    fn permission_opened(&self, agent_id: &str) {
        lock(&self.ticket_events).push(format!("permission_opened {agent_id}"));
    }
    fn permission_closed(&self, agent_id: &str) {
        lock(&self.ticket_events).push(format!("permission_closed {agent_id}"));
    }
    fn work_lost(&self, agent_id: &str) {
        lock(&self.ticket_events).push(format!("work_lost {agent_id}"));
    }
    fn tab_exited(&self, agent_id: &str, error: Option<&str>) {
        lock(&self.ticket_events).push(format!("tab_exited {agent_id} {}", error.unwrap_or("")));
    }
}

#[derive(Default)]
struct Banners(Mutex<Vec<String>>);
struct RecNotify(Arc<Banners>);
impl Notifier for RecNotify {
    fn request_permission(&self) {}
    fn notify(&self, b: Banner) {
        lock(&self.0 .0).push(format!("{b:?}"));
    }
}

struct Fx {
    rt: AcpRuntime,
    core: Arc<CoreState>,
    sink: Arc<RecSink>,
    banners: Arc<Banners>,
    fake: Fake,
    id: String,
    /// Last: removed once the runtime above has gone.
    _dir: hmux_test_util::GoneDir,
}

fn fx(script: Script) -> Fx {
    fx_on(script, false)
}

/// [`fx`], on this Mac's own server when `local`.
fn fx_on(script: Script, local: bool) -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws: WorkspaceId = store.add_workspace("p", dir.path()).unwrap().0;
    let id = store.add_acp_agent(&ws, None, "claude").unwrap();
    let banners = Arc::new(Banners::default());
    let core = Arc::new(
        CoreState::new(store, paths, Box::new(RecNotify(banners.clone()))).with_local_server(local),
    );
    // Most tests cover hmux's own isolation and remembered picks; the setup-on tests switch it back on.
    core.update_settings(hmux_core::settings::Settings {
        use_default_settings: false,
        ..core.settings()
    })
    .unwrap();
    let sink = Arc::new(RecSink::default());
    let (l, fake) = launcher(Script {
        lead_id: id.0.clone(),
        ..script
    });
    // A home of its own: no test reads the developer's Claude files.
    let home = dir.path().join("home");
    let rt = AcpRuntime::with_home(core.clone(), sink.clone(), l, Some(home));
    // The older tests keep their subagents up after they finish; the tidy tests switch it back on.
    rt.set_auto_tidy(false);
    // The tidy tests stop a subagent as soon as it is idle unless they say otherwise.
    rt.set_tidy_delays(0, 0);
    rt.set_keep_chips(true);
    Fx {
        rt,
        core,
        sink,
        banners,
        fake,
        id: id.0,
        _dir: hmux_test_util::GoneDir(dir),
    }
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn status(f: &Fx) -> Status {
    lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .status
}

fn texts(f: &Fx) -> Vec<String> {
    f.rt.blocks(&f.id, 0)
        .into_iter()
        .filter_map(|b| match b.block {
            Block::Text { text } | Block::Prompt { text } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn prompt_streams_reply_and_ends_done() {
    let f = fx(Script::default());
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("reply", || texts(&f) == ["hi", "hello"]);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    wait_for("done", || status(&f) == Status::Done);
    assert!(lock(&f.sink.statuses)
        .iter()
        .any(|(_, s)| *s == Status::Running));
    // The status turns Done just before the Finished banner is posted: wait for it.
    // (One lock per assertion: re-locking for the message deadlocks on failure.)
    wait_for("Finished banner", || !lock(&f.banners.0).is_empty());
    let banners = lock(&f.banners.0).clone();
    assert_eq!(banners.len(), 1, "one Finished banner: {banners:?}");
    assert!(banners[0].contains("needs_owner: None"), "{banners:?}");
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.methods,
        [
            "initialize",
            "session/new",
            "session/set_mode",
            "session/prompt"
        ]
    );
    let p = seen.session_params.as_ref().unwrap();
    assert_eq!(
        p["_meta"]["claudeCode"]["options"]["settingSources"],
        json!([])
    );
    let stored = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .clone()
        .unwrap();
    assert_eq!(stored.session_id.as_deref(), Some("sess-1"));
    assert!(f.sink.blocks.load(Ordering::SeqCst) >= 2);
}

#[test]
fn permission_request_sets_needs_you_and_answer_resumes() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "write it").unwrap();
    wait_for("permission card", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    let AcpTabState::Permission {
        request_id,
        title,
        options,
    } = f.rt.state(&f.id)
    else {
        unreachable!()
    };
    assert_eq!(title, "Write a.txt");
    assert_eq!(
        options.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(),
        ["allow-once", "reject"]
    );
    wait_for("needs you", || status(&f) == Status::NeedsYou);
    assert!(matches!(
        f.rt.answer_permission(&f.id, "nope", "allow-once"),
        Err(AcpError::NoSuchPermission)
    ));
    f.rt.answer_permission(&f.id, &request_id, "allow-once")
        .unwrap();
    wait_for("written", || {
        texts(&f).last().map(String::as_str) == Some("written")
    });
    wait_for("done", || status(&f) == Status::Done);
    assert_eq!(
        lock(&f.fake.seen).permission_answers,
        [json!({"outcome": {"outcome": "selected", "optionId": "allow-once"}})]
    );
}

fn ticket_events(f: &Fx) -> Vec<String> {
    lock(&f.sink.ticket_events).clone()
}

#[test]
fn sink_sees_turn_end_and_permission() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "write it").unwrap();
    wait_for("permission card", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    wait_for("opened", || {
        ticket_events(&f) == [format!("permission_opened {}", f.id)]
    });
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    f.rt.answer_permission(&f.id, &request_id, "allow-once")
        .unwrap();
    wait_for("turn end", || ticket_events(&f).len() == 3);
    let id = &f.id;
    assert_eq!(
        ticket_events(&f),
        [
            format!("permission_opened {id}"),
            format!("permission_closed {id}"),
            format!("turn_ended {id} false")
        ]
    );
    // Settled: nothing more arrives for that one turn.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(ticket_events(&f).len(), 3);
}

#[test]
fn nudge_at_turn_end_leaves_the_tab_running() {
    let f = fx(Script {
        reply_delay_ms: 500,
        ..Script::default()
    });
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let sent = Arc::new(AtomicUsize::new(0));
    let count = sent.clone();
    *lock(&f.sink.turn_probe) = Some(Arc::new(move || {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            rt.prompt(&id, "nudge").unwrap();
        }
    }));
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("nudge", || texts(&f).iter().any(|t| t == "nudge"));
    // Well inside the nudged turn: the first turn's `Stopped` has landed by now.
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    assert_eq!(status(&f), Status::Running);
    wait_for("nudged turn done", || {
        sent.load(Ordering::SeqCst) == 2 && status(&f) == Status::Done
    });
}

#[test]
fn turn_ended_not_fired_when_queue_continues() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("permission", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    f.rt.prompt(&f.id, "second").unwrap();
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    f.rt.answer_permission(&f.id, &request_id, "allow-once")
        .unwrap();
    // The queued message goes out and asks for its own permission.
    wait_for("second sent", || prompt_texts(&f) == ["first", "second"]);
    wait_for("second card", || {
        ticket_events(&f)
            .iter()
            .filter(|e| e.starts_with("permission_opened"))
            .count()
            == 2
    });
    assert!(
        !ticket_events(&f)
            .iter()
            .any(|e| e.starts_with("turn_ended")),
        "first turn handed straight on: {:?}",
        ticket_events(&f)
    );
    if let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) {
        f.rt.answer_permission(&f.id, &request_id, "allow-once")
            .unwrap();
    }
    wait_for("turn end", || {
        ticket_events(&f)
            .iter()
            .any(|e| e.starts_with("turn_ended"))
    });
    std::thread::sleep(Duration::from_millis(100));
    let n = ticket_events(&f)
        .iter()
        .filter(|e| e.starts_with("turn_ended"))
        .count();
    assert_eq!(n, 1, "{:?}", ticket_events(&f));
}

// A turn that ends while the agent's own background command (a test run) is
// still going is the agent waiting, not stopping: the board must not hear it,
// or it nudges and then blocks the ticket "stopped without finishing" (T-75).
// Needs macOS's /usr/sbin/lsof; CI's Linux runner has none there.
#[cfg(target_os = "macos")]
#[test]
fn turn_end_with_a_background_task_running_is_not_sent_to_the_board() {
    use std::os::unix::process::CommandExt;
    let f = fx(cfg_script());
    ready(&f);
    let dir = std::env::temp_dir().join(format!("hmux-bgturn-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tk1.output");
    let mut child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("echo up; sleep 30")
        .stdout(std::fs::File::create(&path).unwrap())
        .process_group(0)
        .spawn()
        .unwrap();
    let gen = lock(&f.rt.0.tabs)[&f.id].conn.as_ref().unwrap().gen;
    f.rt.on_message(&f.id, gen, &update("sess-1", json!({"sessionUpdate": "tool_call", "toolCallId": "b1",
        "_meta": {"claudeCode": {"toolName": "Bash"}}, "rawInput": {"command": "npm test", "run_in_background": true}})));
    f.rt.on_message(&f.id, gen, &update("sess-1", json!({"sessionUpdate": "tool_call_update", "toolCallId": "b1", "status": "completed",
        "rawOutput": format!("Command running in background with ID: tk1. Output is being written to: {}", path.display())})));
    assert_eq!(f.rt.bg_running(&f.id), 1);

    let ended = |f: &Fx| {
        ticket_events(f)
            .iter()
            .filter(|e| e.starts_with("turn_ended"))
            .count()
    };
    let before = ended(&f); // `ready` ran one turn already
    f.rt.prompt(&f.id, "wait for the tests").unwrap();
    wait_for("turn sent", || {
        prompt_texts(&f) == ["hi", "wait for the tests"]
    });
    wait_for("turn settled", || f.rt.state(&f.id) == AcpTabState::Ready);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        ended(&f),
        before,
        "waiting on a running background task is not a stop: {:?}",
        ticket_events(&f)
    );

    // Once nothing runs any more, a finished turn is told to the board as before.
    f.rt.stop_bg_task(&f.id, "tk1").unwrap();
    let _ = child.wait();
    f.rt.bg_poll();
    assert_eq!(f.rt.bg_running(&f.id), 0);
    f.rt.prompt(&f.id, "and now?").unwrap();
    wait_for("turn end", || ended(&f) == before + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sink_sees_cancelled_permission_close_once() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "write it").unwrap();
    wait_for("permission card", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    f.rt.cancel(&f.id);
    wait_for("turn end", || {
        ticket_events(&f)
            .iter()
            .any(|e| e.starts_with("turn_ended"))
    });
    std::thread::sleep(Duration::from_millis(100));
    let ev = ticket_events(&f);
    assert_eq!(
        ev.iter()
            .filter(|e| e.starts_with("permission_closed"))
            .count(),
        1,
        "{ev:?}"
    );
    assert_eq!(
        ev.iter().filter(|e| e.starts_with("turn_ended")).count(),
        1,
        "{ev:?}"
    );
}

#[test]
fn sink_sees_adapter_exit_but_not_a_requested_stop() {
    let f = fx(Script {
        crash_with: Some("boom: adapter died".into()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("exit event", || {
        ticket_events(&f)
            .iter()
            .any(|e| e.starts_with("tab_exited"))
    });
    let ev = ticket_events(&f);
    assert!(
        ev.iter()
            .any(|e| e.starts_with(&format!("tab_exited {} ", f.id))
                && e.contains("boom: adapter died")),
        "{ev:?}"
    );
    let g = fx(Script::default());
    g.rt.prompt(&g.id, "hi").unwrap();
    wait_for("ready", || g.rt.state(&g.id) == AcpTabState::Ready);
    g.rt.stop(&g.id);
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        !ticket_events(&g)
            .iter()
            .any(|e| e.starts_with("tab_exited")),
        "{:?}",
        ticket_events(&g)
    );
}

#[test]
fn cancel_answers_open_permission_as_cancelled() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "write it").unwrap();
    wait_for("permission card", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    f.rt.cancel(&f.id);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert_eq!(
        lock(&f.fake.seen).permission_answers,
        [json!({"outcome": {"outcome": "cancelled"}})]
    );
    assert_ne!(status(&f), Status::NeedsYou);
}

#[test]
fn stop_keeps_queued_prompts_waiting_instead_of_sending_them() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "one").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "two").unwrap();
    f.rt.cancel(&f.id);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        lock(&f.fake.seen)
            .methods
            .iter()
            .filter(|m| *m == "session/prompt")
            .count(),
        1
    );
    assert_eq!(queued_texts(&f), ["two"]);
}

#[test]
fn a_full_disk_crash_says_so() {
    let f = fx(Script {
        // As Node words it (`util.getSystemErrorMap()`), lower case.
        crash_with: Some("Error: ENOSPC: no space left on device, write".into()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
    let AcpTabState::Crashed { stderr_tail } = f.rt.state(&f.id) else {
        unreachable!()
    };
    assert!(
        stderr_tail.starts_with(super::DISK_FULL_LINE),
        "{stderr_tail}"
    );
    assert!(
        stderr_tail.contains("no space left on device"),
        "{stderr_tail}"
    );
    assert_eq!(stderr_tail.matches(super::DISK_FULL_LINE).count(), 1);
}

#[test]
fn adapter_exit_mid_turn_stops_with_stderr_tail() {
    let f = fx(Script {
        crash_with: Some("boom: adapter died".into()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
    let AcpTabState::Crashed { stderr_tail } = f.rt.state(&f.id) else {
        unreachable!()
    };
    assert!(stderr_tail.contains("boom: adapter died"), "{stderr_tail}");
    wait_for("stopped", || status(&f) == Status::Stopped);
    f.rt.prompt(&f.id, "again").unwrap();
    assert_eq!(
        f.fake.launches.load(Ordering::SeqCst),
        2,
        "a prompt after a crash starts a new adapter"
    );
}

#[test]
fn opening_a_stopped_tab_restarts_it_and_it_is_no_longer_stopped() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("reply", || {
        f.rt.state(&f.id) == AcpTabState::Ready && texts(&f).len() == 2
    });
    // The Stop button: the adapter ends and the tab is marked Stopped (by the app layer).
    f.rt.stop(&f.id);
    lock(&f.core.store)
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .status = Status::Stopped;
    wait_for("adapter ended", || {
        f.rt.state(&f.id) == AcpTabState::NotStarted
    });
    assert!(
        f.rt.resume(&f.id),
        "opening it loads its conversation with a fresh adapter"
    );
    wait_for("running again", || f.rt.state(&f.id) == AcpTabState::Ready);
    wait_for("not stopped", || status(&f) == Status::Idle);
}

#[test]
fn auth_required_sets_not_logged_in_without_alert() {
    let f = fx(Script {
        logged_out: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("not logged in", || {
        f.rt.state(&f.id) == AcpTabState::NotLoggedIn
    });
    wait_for("idle", || status(&f) == Status::Idle);
    let banners = lock(&f.banners.0).clone();
    assert!(banners.is_empty(), "{banners:?}");
}

#[test]
fn codex_tab_launches_codex_spec_not_claude_adapter() {
    let f = fx_codex(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    let seen = lock(&f.fake.seen);
    assert_eq!(seen.launch_agents, ["codex"]);
    // No Claude `_meta`, no hmux MCP server, no Claude mode id.
    let p = seen.session_params.as_ref().unwrap();
    assert_eq!(p["_meta"], json!({}));
    assert_eq!(p["mcpServers"], json!([]));
    assert!(!seen.methods.iter().any(|m| m == "session/set_mode"));
}

fn fx_agent(agent: &str, script: Script) -> Fx {
    let f = fx(script);
    {
        let mut store = lock(&f.core.store);
        let a = store.agent_mut(&AgentId(f.id.clone())).unwrap();
        a.acp.as_mut().unwrap().agent = agent.into();
    }
    f
}

#[test]
fn grok_names_its_stored_login_before_the_session_and_sends_its_mode() {
    let f = fx_agent(
        "grok",
        Script {
            auth_method: Some("cached_token"),
            ..Script::default()
        },
    );
    f.core
        .update_settings(hmux_core::settings::Settings {
            grok_mode: "auto".into(),
            ..f.core.settings()
        })
        .unwrap();
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    let seen = lock(&f.fake.seen);
    assert_eq!(seen.launch_agents, ["grok"]);
    assert_eq!(
        seen.methods[..3],
        ["initialize", "authenticate", "session/new"]
    );
    assert_eq!(seen.auth, Some(json!({"methodId": "cached_token"})));
    let meta = &seen.session_params.as_ref().unwrap()["_meta"];
    assert_eq!(meta["autoMode"], true);
    assert_eq!(meta["yoloMode"], false);
}

/// The `session/new` and then `session/load` params of a tab of `agent`,
/// with the queue setting `queue`.
fn session_params_of(agent: &str, queue: bool) -> (Value, Value) {
    let script = || Script {
        load: true,
        auth_method: (agent == "grok").then_some("cached_token"),
        ..Script::default()
    };
    let f = fx_agent(agent, script());
    let mut s = f.core.settings();
    s.queue_full_runs = queue;
    f.core.update_settings(s).unwrap();
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    let new = lock(&f.fake.seen).session_params.clone().unwrap();
    let (l, fake) = launcher(script());
    let rt = AcpRuntime::new(f.core.clone(), f.sink.clone(), l);
    assert!(rt.resume(&f.id));
    wait_for("loaded", || rt.state(&f.id) == AcpTabState::Ready);
    let seen = lock(&fake.seen);
    assert!(seen.methods.iter().any(|m| m == "session/load"), "{agent}");
    let loaded = seen.session_params.clone().unwrap();
    (new, loaded)
}

#[test]
fn codex_and_grok_are_told_to_queue() {
    let rule = hmux_core::full_run::chat_rule();
    let prompt = json!({"mode": "append", "content": [{"type": "text", "text": rule}]});
    let (new, loaded) = session_params_of("codex", true);
    assert_eq!(new["systemPrompt"], prompt);
    assert_eq!(loaded["systemPrompt"], prompt);
    assert!(loaded["sessionId"].is_string());
    assert!(new["_meta"].get("rules").is_none());

    let (new, loaded) = session_params_of("grok", true);
    assert_eq!(new["_meta"]["rules"], json!(rule));
    assert_eq!(new["_meta"]["autoMode"], false);
    assert!(new.get("systemPrompt").is_none());
    assert!(loaded["_meta"].get("rules").is_none(), "{loaded}");

    for (agent, queue) in [
        ("codex", false),
        ("grok", false),
        ("claude", true),
        ("local", true),
    ] {
        let (new, loaded) = session_params_of(agent, queue);
        for p in [&new, &loaded] {
            assert!(p.get("systemPrompt").is_none(), "{agent}: {p}");
            assert!(p["_meta"].get("rules").is_none(), "{agent}: {p}");
        }
    }
}

#[test]
fn a_grok_login_that_no_longer_works_is_not_logged_in() {
    let f = fx_agent(
        "grok",
        Script {
            auth_method: Some("cached_token"),
            auth_error: true,
            ..Script::default()
        },
    );
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("not logged in", || {
        f.rt.state(&f.id) == AcpTabState::NotLoggedIn
    });
}

#[test]
fn grok_context_is_its_tokens_over_the_current_models_window() {
    let f = fx_agent(
        "grok",
        Script {
            tokens: Some(64_000),
            models: json!({"availableModels": [
                {"modelId": "default", "_meta": {"totalContextTokens": 256_000}},
                {"modelId": "opus", "_meta": {"totalContextTokens": 64_000}}]}),
            ..cfg_script()
        },
    );
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("context", || !lock(&f.sink.contexts).is_empty());
    assert_eq!(
        lock(&f.sink.contexts).last().unwrap(),
        &(f.id.clone(), Some(25))
    );
}

#[test]
fn codex_context_uses_its_own_window_not_the_one_picked_for_claude() {
    let f = fx_agent(
        "codex",
        Script {
            usage: vec![json!({"used": 129_200, "size": 258_400})],
            ..Script::default()
        },
    );
    f.core
        .update_settings(hmux_core::settings::Settings {
            context_window: Some(1_000_000),
            ..f.core.settings()
        })
        .unwrap();
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("context", || !lock(&f.sink.contexts).is_empty());
    assert_eq!(*lock(&f.sink.contexts), vec![(f.id.clone(), Some(50))]);
}

#[test]
fn claude_tab_dispatch_unchanged() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    let seen = lock(&f.fake.seen);
    assert_eq!(seen.launch_agents, ["claude"]);
    assert!(seen.methods.iter().any(|m| m == "session/set_mode"));
    assert_eq!(
        seen.session_params.as_ref().unwrap()["_meta"]["claudeCode"]["options"]["settingSources"],
        json!([])
    );
}

#[test]
fn missing_codex_sets_codex_not_installed_state() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws = store.add_workspace("p", dir.path()).unwrap().0;
    let id = store.add_acp_agent(&ws, None, "codex").unwrap().0;
    let core = Arc::new(CoreState::new(
        store,
        paths,
        Box::new(RecNotify(Arc::new(Banners::default()))),
    ));
    // Not installed at first; installed before the second message.
    let (fake_l, fake) = launcher(Script {
        lead_id: id.clone(),
        ..Script::default()
    });
    let installed = Arc::new(AtomicBool::new(false));
    let inst = installed.clone();
    let l: Launcher = Arc::new(move |agent: &str, cwd: &Path, a: &str| {
        assert_eq!(a, "codex");
        if !inst.load(Ordering::SeqCst) {
            return Err(LaunchError::CodexNotInstalled);
        }
        fake_l(agent, cwd, a)
    });
    let rt = AcpRuntime::new(core, Arc::new(RecSink::default()), l);
    rt.prompt(&id, "hi").unwrap();
    assert_eq!(rt.state(&id), AcpTabState::CodexNotInstalled);
    // Installing it later recovers on the next message, no restart of hmux.
    installed.store(true, Ordering::SeqCst);
    rt.prompt(&id, "again").unwrap();
    wait_for("recovered", || rt.state(&id) == AcpTabState::Ready);
    assert_eq!(lock(&fake.seen).prompt_texts, ["again"]);
}

#[test]
fn codex_logged_out_is_not_logged_in_state() {
    let f = fx_codex(Script {
        logged_out: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("not logged in", || {
        f.rt.state(&f.id) == AcpTabState::NotLoggedIn
    });
}

#[test]
fn codex_lead_rejects_subagent_spawn() {
    let f = fx_codex(Script::default());
    assert_eq!(
        f.rt.spawn_subagent(&f.id, Some("x"), "go", None)
            .unwrap_err(),
        AcpError::NotSupported
    );
    assert_eq!(
        f.rt.spawn_member(&f.id, "go", tm_opts("alpha"))
            .unwrap_err(),
        AcpError::NotSupported
    );
    assert!(f.rt.subagents(&f.id).is_empty());
}

#[test]
fn codex_tab_without_steering_capability_queues_midturn_message() {
    let f = fx_codex(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "second").unwrap();
    assert_eq!(queued_texts(&f), ["second"]);
    assert!(lock(&f.fake.seen).steers.is_empty());
}

#[test]
fn claude_account_change_leaves_codex_tabs_alone() {
    let f = fx_codex(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    let n = lock(&f.fake.seen).launch_agents.len();
    f.rt.reload_all();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(lock(&f.fake.seen).launch_agents.len(), n, "not reloaded");
}

#[test]
fn claude_not_installed_is_its_own_state() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws = store.add_workspace("p", dir.path()).unwrap().0;
    let id = store.add_acp_agent(&ws, None, "claude").unwrap().0;
    let core = Arc::new(CoreState::new(
        store,
        paths,
        Box::new(RecNotify(Arc::new(Banners::default()))),
    ));
    let l: Launcher = Arc::new(|_: &str, _: &Path, _: &str| Err(LaunchError::ClaudeNotInstalled));
    let rt = AcpRuntime::new(core, Arc::new(RecSink::default()), l);
    rt.prompt(&id, "hi").unwrap();
    assert_eq!(rt.state(&id), AcpTabState::ClaudeNotInstalled);
}

#[test]
fn remove_kills_adapter_and_drops_events() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.forget(&f.id);
    assert!(f.fake.killed.load(Ordering::SeqCst));
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
    assert!(f.rt.blocks(&f.id, 0).is_empty());
}

#[test]
fn restart_loads_stored_session_when_supported() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.stop(&f.id);
    f.rt.prompt(&f.id, "second").unwrap();
    wait_for("second reply", || {
        texts(&f).last().map(String::as_str) == Some("hello")
            && texts(&f).contains(&"second".to_string())
    });
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.methods.iter().filter(|m| *m == "session/load").count(),
        1,
        "{:?}",
        seen.methods
    );
    assert_eq!(seen.session_params.as_ref().unwrap()["sessionId"], "sess-1");
    drop(seen);
    assert_eq!(
        texts(&f),
        ["old question", "old answer", "second", "hello"],
        "history replaced by the replay, then the new turn"
    );
}

#[test]
fn restart_starts_new_session_when_load_unsupported() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.stop(&f.id);
    f.rt.prompt(&f.id, "second").unwrap();
    wait_for("ready again", || {
        f.rt.state(&f.id) == AcpTabState::Ready && texts(&f).contains(&"second".to_string())
    });
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.methods.iter().filter(|m| *m == "session/new").count(),
        2
    );
    assert!(!seen.methods.contains(&"session/load".to_string()));
}

#[test]
fn unknown_agent_is_an_error() {
    let f = fx(Script::default());
    assert!(matches!(
        f.rt.prompt("nope", "hi"),
        Err(AcpError::UnknownAgent)
    ));
}

#[test]
fn blocks_page_returns_from_offset_and_next() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("reply", || texts(&f) == ["hi", "hello"]);
    let (all, next) = f.rt.blocks_page(&f.id, 0);
    assert_eq!((all.len(), next), (2, 2));
    let (tail, next) = f.rt.blocks_page(&f.id, 1);
    assert_eq!((tail.len(), next), (1, 2));
    assert_eq!(f.rt.blocks_page(&f.id, 9), (vec![], 2));
    assert_eq!(f.rt.blocks_page("nope", 0), (vec![], 0));
}

#[test]
fn resume_loads_history_without_a_prompt() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    // A relaunch: a fresh runtime over the same store.
    let (l, fake) = launcher(Script {
        load: true,
        ..Script::default()
    });
    let rt = AcpRuntime::new(f.core.clone(), f.sink.clone(), l);
    assert!(rt.resume(&f.id));
    wait_for("history", || {
        rt.state(&f.id) == AcpTabState::Ready && rt.blocks(&f.id, 0).len() == 2
    });
    let seen = lock(&fake.seen);
    assert_eq!(
        seen.methods,
        ["initialize", "session/load", "session/set_mode"],
        "no prompt sent"
    );
    drop(seen);
    assert!(!rt.resume(&f.id), "already running: nothing to do");
}

#[test]
fn resume_without_a_stored_session_does_nothing() {
    let f = fx(Script::default());
    assert!(!f.rt.resume(&f.id));
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 0);
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
}

// Like Zed, which lists models the moment a thread opens: a fresh Codex tab starts its
// adapter on open (no prompt sent), so its model picker has options before a message.
#[test]
fn fresh_codex_tab_starts_on_open_and_reports_its_models_without_a_prompt() {
    let f = fx_codex(Script {
        config: vec![
            json!({"id": "model", "name": "Model", "category": "model", "type": "select",
            "currentValue": "composer-2.5", "options": [{"value": "composer-2.5", "name": "Composer 2.5"}]}),
        ],
        ..Script::default()
    });
    assert!(f.rt.resume(&f.id), "a new Codex tab warms up on open");
    wait_for("models", || !f.rt.config(&f.id).is_empty());
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
    let seen = lock(&f.fake.seen);
    assert_eq!(seen.launch_agents, ["codex"]);
    assert!(
        !seen.methods.iter().any(|m| m == "session/prompt"),
        "nothing sent to the model: {:?}",
        seen.methods
    );
    drop(seen);
    assert!(!f.rt.resume(&f.id), "already running: nothing to do");
}

#[test]
fn fresh_claude_tab_stays_lazy_on_open() {
    let f = fx(Script::default());
    assert!(!f.rt.resume(&f.id));
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 0);
}

/// The real adapter and the user's real Claude Code: one trivial prompt.
/// Spends a little quota, so it only runs on request:
/// `HMUX_ACP_ADAPTER=<path to hmux-acp> cargo test -p hmux-runtime --lib real_adapter -- --ignored`
#[test]
#[ignore]
fn real_adapter_answers_a_prompt() {
    let adapter = std::env::var_os("HMUX_ACP_ADAPTER").expect("set HMUX_ACP_ADAPTER");
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws = store.add_workspace("p", dir.path()).unwrap().0;
    let id = store.add_acp_agent(&ws, None, "claude").unwrap().0;
    let core = Arc::new(CoreState::new(
        store,
        paths,
        Box::new(RecNotify(Arc::new(Banners::default()))),
    ));
    let sink = Arc::new(RecSink::default());
    let adapter = std::path::PathBuf::from(adapter);
    let launcher: Launcher = Arc::new(move |_: &str, cwd: &Path, _: &str| {
        let spec = launch::adapter_spec(&launch::LaunchInputs {
            exe_dir: Path::new("/nonexistent"),
            dev_override: Some(&adapter),
            cwd,
            base_env: std::env::vars_os().collect(),
            path_env: Some(std::ffi::OsStr::new(&hmux_core::paths::login_path())),
            home: dirs::home_dir().as_deref(),
            compact_env: vec![],
        })?;
        Ok(app::spawn_adapter(spec.command()).unwrap())
    });
    let rt = AcpRuntime::new(core.clone(), sink, launcher);
    rt.prompt(&id, "Reply with exactly the word: pong").unwrap();
    let start = Instant::now();
    while !(rt.state(&id) == AcpTabState::Ready && rt.blocks(&id, 0).len() >= 2) {
        assert!(
            start.elapsed() < Duration::from_secs(90),
            "state {:?}",
            rt.state(&id)
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let reply: String = rt
        .blocks(&id, 0)
        .iter()
        .filter_map(|b| match &b.block {
            Block::Text { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(reply.to_lowercase().contains("pong"), "{reply}");
    let st = lock(&core.store)
        .agent(&AgentId(id.clone()))
        .unwrap()
        .status;
    assert!(matches!(st, Status::Done | Status::Idle), "{st:?}");
    println!("REAL OK: reply={reply:?} status={st:?}");
    rt.forget(&id);
}

/// The real adapter and the user's real Codex: runs one command, then a second
/// runtime loads the stored session. Spends a little quota, so only on request:
/// `HMUX_ACP_DIR=<folder with hmux-acp> cargo test -p hmux-runtime --lib real_codex -- --ignored`
#[test]
#[ignore]
fn real_codex_runs_a_command_and_resumes() {
    real_agent_runs_a_command_and_resumes("codex");
}

/// The same with the user's real Claude Code:
/// `HMUX_ACP_DIR=<folder with hmux-acp> cargo test -p hmux-runtime --lib real_claude -- --ignored`
#[test]
#[ignore]
fn real_claude_runs_a_command_and_resumes() {
    real_agent_runs_a_command_and_resumes("claude");
}

/// The same with the user's real Grok Build:
/// `cargo test -p hmux-runtime --lib real_grok -- --ignored`
#[test]
#[ignore]
fn real_grok_runs_a_command_and_resumes() {
    real_agent_runs_a_command_and_resumes("grok");
}

fn real_agent_runs_a_command_and_resumes(agent: &'static str) {
    let exe_dir = std::path::PathBuf::from(std::env::var_os("HMUX_ACP_DIR").unwrap_or_default());
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws = store.add_workspace("p", dir.path()).unwrap().0;
    let id = store.add_acp_agent(&ws, None, agent).unwrap().0;
    let core = Arc::new(CoreState::new(
        store,
        paths,
        Box::new(RecNotify(Arc::new(Banners::default()))),
    ));
    let launcher: Launcher = Arc::new(move |_: &str, cwd: &Path, name: &str| {
        assert_eq!(name, agent);
        let env = std::env::vars_os().collect();
        let path = hmux_core::paths::login_path();
        let (path, home) = (Some(std::ffi::OsStr::new(&path)), dirs::home_dir());
        let spec = match agent {
            "grok" => grok::spec(cwd, env, path, home.as_deref())?,
            "claude" => launch::adapter_spec(&launch::LaunchInputs {
                exe_dir: &exe_dir,
                dev_override: None,
                cwd,
                base_env: env,
                path_env: path,
                home: home.as_deref(),
                compact_env: vec![],
            })?,
            _ => codex::spec(&exe_dir, cwd, env, path, home.as_deref())?,
        };
        Ok(app::spawn_adapter(spec.command()).unwrap())
    });
    let wait = |rt: &AcpRuntime, what: &str, min: usize| {
        let start = Instant::now();
        while !(rt.state(&id) == AcpTabState::Ready && rt.blocks(&id, 0).len() >= min) {
            assert!(
                start.elapsed() < Duration::from_secs(90),
                "{what}: {:?} {:?}",
                rt.state(&id),
                rt.blocks(&id, 0)
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        rt.blocks(&id, 0)
    };
    let ran = |blocks: &[ChatBlock]| {
        blocks
            .iter()
            .any(|b| matches!(&b.block, Block::ToolResult { text, .. } if text.contains("hmux-ok")))
    };
    let rt = AcpRuntime::new(core.clone(), Arc::new(RecSink::default()), launcher.clone());
    // A fresh Claude tab starts with its first prompt instead.
    if agent != "claude" {
        assert!(rt.resume(&id), "starts on open");
        wait(&rt, "start", 0);
    }
    // Whatever model Codex's own config names, the tab must be able to answer.
    println!("MODEL {:?}", rt.config(&id).first());
    rt.prompt(&id, "Run exactly this command, then stop: echo hmux-ok")
        .unwrap();
    let blocks = wait(&rt, "turn", 3);
    assert!(ran(&blocks), "{blocks:?}");
    let context = lock(&core.store)
        .agent(&AgentId(id.clone()))
        .and_then(|a| a.context_pct);
    println!("CONTEXT {context:?}");
    assert!(context.is_some(), "context use reported");
    rt.stop(&id);
    let again = AcpRuntime::new(core, Arc::new(RecSink::default()), launcher);
    assert!(again.resume(&id));
    let blocks = wait(&again, "resume", 3);
    println!("RESUMED {blocks:#?}");
    assert!(ran(&blocks), "replayed output: {blocks:?}");
    again.forget(&id);
}

#[test]
fn starting_again_kills_a_still_open_connection() {
    let f = fx(Script {
        logged_out: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("not logged in", || {
        f.rt.state(&f.id) == AcpTabState::NotLoggedIn
    });
    assert!(!f.fake.killed.load(Ordering::SeqCst));
    f.rt.prompt(&f.id, "again").unwrap();
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 2);
    assert!(
        f.fake.killed.load(Ordering::SeqCst),
        "the old adapter is ended, not orphaned"
    );
}

#[test]
fn an_adapter_that_exits_by_itself_is_reaped() {
    let f = fx(Script {
        crash_with: Some("bye".into()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
    assert!(
        f.fake.killed.load(Ordering::SeqCst),
        "kill (which waits) runs so the child is reaped"
    );
}

#[test]
fn concurrent_permission_requests_queue_and_cancel_answers_all() {
    let f = fx(Script {
        two_permissions: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("first card", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    assert_eq!(request_id, "900");
    f.rt.answer_permission(&f.id, "900", "allow-once").unwrap();
    wait_for(
        "second card",
        || matches!(&f.rt.state(&f.id), AcpTabState::Permission { request_id, .. } if request_id == "901"),
    );
    f.rt.cancel(&f.id);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    let answers = lock(&f.fake.seen).permission_answers.clone();
    assert_eq!(answers.len(), 2);
    assert_eq!(answers[1]["result"]["outcome"]["outcome"], "cancelled");
}

#[test]
fn active_unfocused_sdk_alert_toasts_instead_of_banner() {
    let f = fx(Script {
        two_permissions: true,
        ..Script::default()
    });
    {
        let mut v = lock(&f.core.view);
        v.app_active = true;
        v.focused_agent = None;
    }
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("toast", || !lock(&f.sink.toasts).is_empty());
    let toasts = lock(&f.sink.toasts).clone();
    assert_eq!(toasts[0].agent_id.as_deref(), Some(f.id.as_str()));
    assert_eq!(toasts[0].kind, "needs-you");
    assert!(toasts[0].toast);
    assert!(lock(&f.banners.0).is_empty(), "{:?}", lock(&f.banners.0));
    f.rt.cancel(&f.id);
}

#[test]
fn stale_inactive_view_is_refreshed_so_sdk_alert_toasts() {
    let f = fx(Script {
        two_permissions: true,
        ..Script::default()
    });
    {
        let mut v = lock(&f.core.view);
        v.app_active = false; // stale: the window really is active
        v.focused_agent = None;
    }
    *lock(&f.sink.window_active) = Some(true);
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("toast", || !lock(&f.sink.toasts).is_empty());
    assert!(lock(&f.banners.0).is_empty(), "{:?}", lock(&f.banners.0));
    f.rt.cancel(&f.id);
}

#[test]
fn stale_active_view_is_refreshed_so_sdk_alert_banners() {
    let f = fx(Script {
        two_permissions: true,
        ..Script::default()
    });
    {
        let mut v = lock(&f.core.view);
        v.app_active = true; // stale: the window really is in the background
        v.focused_agent = None;
    }
    *lock(&f.sink.window_active) = Some(false);
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("banner", || !lock(&f.banners.0).is_empty());
    let banner = lock(&f.banners.0)[0].clone();
    let asks = format!("needs_owner: Some(Agent({:?}))", f.id);
    assert!(banner.contains(&asks), "{banner}");
    // Recorded for the notification center, but no in-app toast.
    let toasts = lock(&f.sink.toasts).clone();
    assert!(toasts.iter().all(|t| !t.toast && !t.sound), "{toasts:?}");
    f.rt.cancel(&f.id);
}

/// The app's view refresh waits for the main thread, and the main thread may itself be
/// waiting for the tabs lock (startup's reconnect sweep): a refresh made with the tabs (or
/// roll-up) lock held would never return. The probe plays the main thread with a bound.
fn main_thread_probe(f: &Fx) -> (Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let weak = Arc::downgrade(&f.rt.0);
    let refreshes = Arc::new(AtomicUsize::new(0));
    let stuck = Arc::new(AtomicUsize::new(0));
    let (r, s) = (refreshes.clone(), stuck.clone());
    *lock(&f.sink.refresh_probe) = Some(Arc::new(move || {
        r.fetch_add(1, Ordering::SeqCst);
        let Some(inner) = weak.upgrade() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(lock(&inner.tabs));
            drop(lock(&inner.subs.roll));
            let _ = tx.send(());
        });
        if rx.recv_timeout(Duration::from_secs(2)).is_err() {
            s.fetch_add(1, Ordering::SeqCst);
        }
    }));
    (refreshes, stuck)
}

#[test]
fn the_view_is_never_refreshed_with_the_tabs_lock_held() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    let (refreshes, stuck) = main_thread_probe(&f);
    f.rt.prompt(&f.id, "write").unwrap();
    wait_for("card", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    f.rt.answer_permission(&f.id, &request_id, "allow-once")
        .unwrap();
    wait_for("done", || status(&f) == Status::Done);
    assert!(
        refreshes.load(Ordering::SeqCst) >= 3,
        "every hook refreshes the view"
    );
    assert_eq!(
        stuck.load(Ordering::SeqCst),
        0,
        "a refresh waited on a lock the main thread needs (deadlock)"
    );
}

#[test]
fn a_wake_sent_while_the_main_thread_waits_for_the_tabs_lock_does_not_deadlock() {
    let f = fx(Script::default());
    let (refreshes, stuck) = main_thread_probe(&f);
    // The B-8 path: a subagent's report wakes its idle lead (deliver_due -> send_prompt -> hook).
    let _s = spawn(&f, "helper", "go");
    wait_for("lead woken", || {
        prompt_count(&f) == 2
            && f.rt.state(&f.id) == AcpTabState::Ready
            && status(&f) == Status::Done
    });
    assert!(refreshes.load(Ordering::SeqCst) > 0);
    assert_eq!(
        stuck.load(Ordering::SeqCst),
        0,
        "a refresh waited on a lock the main thread needs (deadlock)"
    );
}

#[test]
fn permission_banner_names_the_tool_never_its_command_text() {
    let f = fx(Script {
        two_permissions: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("needs you", || status(&f) == Status::NeedsYou);
    let banners = lock(&f.banners.0).join("\n");
    assert!(!banners.contains("secret-command"), "{banners}");
    let log = std::fs::read_to_string(f.core.paths.data_dir.join("events.log")).unwrap_or_default();
    assert!(!log.contains("secret-command"), "event log leaks: {log}");
    f.rt.cancel(&f.id);
}

#[test]
fn stop_all_ends_every_adapter() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.stop_all();
    assert!(f.fake.killed.load(Ordering::SeqCst));
}

#[test]
fn attached_images_go_inline_so_claude_sees_them() {
    let f = fx(Script::default());
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("shot one.png");
    std::fs::write(&png, [137, 80, 78, 71]).unwrap();
    let big = dir.path().join("big.jpg");
    std::fs::write(&big, vec![0u8; 4_000_000]).unwrap();
    let (png, big) = (
        png.to_string_lossy().into_owned(),
        big.to_string_lossy().into_owned(),
    );
    f.rt.prompt_with_files(&f.id, "what is this", &[png.clone(), big.clone()])
        .unwrap();
    wait_for("reply", || texts(&f).len() == 2);
    let sent = lock(&f.fake.seen).last_prompt.clone().unwrap();
    assert_eq!(
        sent[1],
        json!({"type": "image", "data": "iVBORw==", "mimeType": "image/png", "uri": file_uri(&png)})
    );
    assert_eq!(
        sent[2]["type"],
        json!("resource_link"),
        "too big to send inline: a link Claude can read"
    );
    assert_eq!(texts(&f)[0], "what is this\n\n@shot one.png @big.jpg");
}

#[test]
fn a_replayed_inline_image_shows_by_its_file_name() {
    let content = json!([{"type": "text", "text": "hi"}, {"type": "image", "data": "x", "mimeType": "image/png", "uri": "file:///p/shot%20one.png"}]);
    assert_eq!(shown_content(&content), "hi\n\n@shot one.png");
}

#[test]
fn a_picked_folder_goes_as_a_link_and_keeps_its_slash() {
    let files = ["/p/board/".to_string()];
    let content = json!(prompt_content("tidy", &files));
    assert_eq!(
        content[1],
        json!({"type": "resource_link", "uri": "file:///p/board/", "name": "board/"})
    );
    assert_eq!(shown_prompt("tidy", &files), "tidy\n\n@board/");
    assert_eq!(shown_content(&content), "tidy\n\n@board/");
}

#[test]
fn a_file_linked_in_the_text_is_not_named_again() {
    let text = "see [@a.png](file:///p/a.png) now";
    let files = ["/p/a.png".to_string(), "/p/b.txt".to_string()];
    let sent = prompt_content(text, &files);
    assert_eq!(
        sent,
        vec![
            json!({"type": "text", "text": text}),
            json!({"type": "resource_link", "uri": "file:///p/b.txt", "name": "b.txt"}),
        ]
    );
    let shown = format!("{text}\n\n@b.txt");
    assert_eq!(shown_prompt(text, &files), shown);
    assert_eq!(shown_content(&json!(sent)), shown);

    // A linked image that can be read still goes in as a picture.
    let dir = tempfile::tempdir().unwrap();
    let png = dir.path().join("c.png");
    std::fs::write(&png, [0x89, b'P', b'N', b'G']).unwrap();
    let png = png.to_string_lossy().into_owned();
    let text = format!("see [@c.png]({}) now", file_uri(&png));
    let sent = prompt_content(&text, std::slice::from_ref(&png));
    assert_eq!(sent[1]["type"], json!("image"));
    assert_eq!(shown_prompt(&text, std::slice::from_ref(&png)), text);
    assert_eq!(shown_content(&json!(sent)), text);
}

#[test]
fn attached_files_go_as_resource_links_and_show_in_the_prompt() {
    let f = fx(Script::default());
    f.rt.prompt_with_files(
        &f.id,
        "look at these",
        &["/p/My File.txt".into(), "/p/a.png".into()],
    )
    .unwrap();
    wait_for("reply", || texts(&f).len() == 2);
    let sent = lock(&f.fake.seen).last_prompt.clone().unwrap();
    assert_eq!(
        sent,
        json!([
            {"type": "text", "text": "look at these"},
            {"type": "resource_link", "uri": "file:///p/My%20File.txt", "name": "My File.txt"},
            {"type": "resource_link", "uri": "file:///p/a.png", "name": "a.png"},
        ])
    );
    assert_eq!(texts(&f)[0], "look at these\n\n@My File.txt @a.png");
}

#[test]
fn available_commands_are_stored_and_announced() {
    let f = fx(Script {
        commands: vec![
            json!({"name": "review", "description": "Review the diff", "input": {"hint": "target"}}),
            json!({"name": "compact", "description": "Compact the conversation", "input": null}),
        ],
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("commands", || f.rt.commands(&f.id).len() == 2);
    assert_eq!(
        f.rt.commands(&f.id)[0],
        AcpCommand {
            name: "review".into(),
            description: "Review the diff".into(),
            hint: Some("target".into())
        }
    );
    assert_eq!(f.rt.commands(&f.id)[1].hint, None);
    assert_eq!(lock(&f.sink.commands).last().unwrap().1.len(), 2);
    assert!(
        f.rt.blocks(&f.id, 0)
            .iter()
            .all(|b| !format!("{b:?}").contains("review")),
        "not a chat block"
    );
}

fn titled(info: Value) -> Fx {
    fx(Script {
        session_info: vec![info],
        ..Script::default()
    })
}

fn tab_name(f: &Fx) -> String {
    let store = lock(&f.core.store);
    store.agent(&AgentId(f.id.clone())).unwrap().name.clone()
}

/// Prompt and wait for the turn's end: the title came before the reply.
fn turn(f: &Fx, text: &str) {
    let before = texts(f).len();
    f.rt.prompt(&f.id, text).unwrap();
    wait_for("reply", || {
        texts(f).len() > before && f.rt.state(&f.id) == AcpTabState::Ready
    });
}

#[test]
fn adapter_title_names_the_tab() {
    let f = titled(json!({"title": "Fix login"}));
    turn(&f, "hi");
    assert_eq!(
        *lock(&f.sink.renames),
        [(f.id.clone(), "Fix login".to_string())]
    );
    assert_eq!(tab_name(&f), "Fix login");
    assert!(!texts(&f).iter().any(|t| t.contains("Fix login")));
}

#[test]
fn adapter_title_leaves_a_renamed_tab_alone() {
    let f = titled(json!({"title": "Fix login"}));
    lock(&f.core.store)
        .rename_agent(&AgentId(f.id.clone()), "mine")
        .unwrap();
    turn(&f, "hi");
    assert!(lock(&f.sink.renames).is_empty());
    assert_eq!(tab_name(&f), "mine");
}

#[test]
fn clear_puts_the_default_name_back() {
    let f = titled(json!({"title": "Fix login"}));
    turn(&f, "hi");
    assert_eq!(tab_name(&f), "Fix login");
    turn(&f, " /clear ");
    assert_eq!(
        lock(&f.sink.renames).last().unwrap(),
        &(f.id.clone(), "Claude".to_string())
    );
    assert_eq!(tab_name(&f), "Claude");
}

#[test]
fn clear_sent_mid_turn_puts_the_default_name_back() {
    let f = fx(Script {
        session_info: vec![json!({"title": "Fix login"})],
        queueing: true,
        hang: true,
        fold_after_ms: Some(400),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("title", || tab_name(&f) == "Fix login");
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "/clear").unwrap();
    wait_for("sent", || queue_sent(&f) == [("/clear".to_string(), true)]);
    assert_eq!(tab_name(&f), "Fix login", "Claude has not taken it in yet");
    wait_for("default name", || tab_name(&f) == "Claude");
}

/// After `/clear` the adapter only knows the old session's title; the new
/// conversation's is in the session file Claude Code started.
#[test]
fn a_conversation_after_clear_gets_its_own_title() {
    let f = titled(json!({"title": "Fix login"}));
    turn(&f, "hi");
    let dir = f._dir.path().join("home/.claude/projects/-p");
    std::fs::create_dir_all(&dir).unwrap();
    let old = f.rt.session_id(&f.id).unwrap();
    std::fs::write(dir.join(format!("{old}.jsonl")), "{}\n").unwrap();
    turn(&f, "/clear");
    std::fs::write(
        dir.join("new.jsonl"),
        concat!(
            r#"{"type":"user","message":{"content":"<command-name>/clear</command-name>"}}"#,
            "\n",
            r#"{"type":"ai-title","aiTitle":"Billing export","sessionId":"new"}"#,
            "\n"
        ),
    )
    .unwrap();
    turn(&f, "now billing");
    wait_for("the new title", || tab_name(&f) == "Billing export");
    let names: Vec<String> = lock(&f.sink.renames).iter().map(|r| r.1.clone()).collect();
    assert_eq!(names, ["Fix login", "Claude", "Billing export"]);
}

#[test]
fn a_teammate_reaches_its_lead_by_the_name_it_started_with() {
    let f = fx(Script::default());
    teams_on(&f);
    let a = spawn_tm(&f, "alpha");
    f.core.auto_name_agent(&f.id, "Fix login").unwrap();
    f.rt.team_message(&a.id, "Claude", "status?").unwrap();
    f.rt.team_message(&a.id, "Fix login", "status?").unwrap();
}

#[test]
fn an_update_without_a_title_changes_nothing() {
    let f = titled(json!({"_meta": {"x": 1}}));
    turn(&f, "hi");
    assert!(lock(&f.sink.renames).is_empty());
    assert_eq!(tab_name(&f), "Claude");
}

#[test]
fn usage_update_sets_context_pct_and_announces_it() {
    let f = fx(Script {
        usage: vec![json!({"used": 56000, "size": 200000})],
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("context", || !lock(&f.sink.contexts).is_empty());
    assert_eq!(
        lock(&f.sink.contexts).last().unwrap(),
        &(f.id.clone(), Some(28))
    );
    assert_eq!(
        lock(&f.core.store)
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .context_pct,
        Some(28)
    );
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert!(
        f.rt.blocks(&f.id, 0)
            .iter()
            .all(|b| !format!("{b:?}").contains("56000")),
        "not a chat block"
    );
}

/// The session window is full; returns its reset (Unix seconds).
fn hit_limit(f: &Fx) -> u64 {
    let now = now_ms();
    let reset = now / 1000 + 600;
    f.core.apply_usage(hmux_core::usage::Usage {
        five_hour: Some(hmux_core::usage::UsageWindow {
            poll_only: false,
            pct: 100.0,
            resets_at: Some(reset),
        }),
        seven_day: None,
        observed_ms: now,
        source: Default::default(),
        no_session: false,
    });
    reset
}

/// When the limit the tab waits for lifts, as the UI gets it.
fn waits_until(f: &Fx) -> Option<u64> {
    let mut dto = crate::dto::state_dto(&lock(&f.core.store));
    crate::dto::fill_limit_waits(&mut dto, &lock(&f.core.limit_waits));
    dto.workspaces
        .iter()
        .flat_map(|w| &w.agents)
        .find(|a| a.id == f.id)
        .unwrap()
        .limited_until
}

/// A tab mid-turn that has heard nothing from Claude yet.
fn silent_turn() -> Fx {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f
}

fn tool(f: &Fx, u: Value) {
    f.rt.on_message(&f.id, live_gen(f), &update("sess-1", u));
}

#[test]
fn waiting_tab_reports_reset() {
    let f = silent_turn();
    f.rt.limit_poll(Duration::ZERO);
    assert_eq!(waits_until(&f), None, "a quiet turn alone is no wait");
    let reset = hit_limit(&f);
    f.rt.limit_poll(Duration::from_secs(60));
    assert_eq!(waits_until(&f), None, "not quiet for long enough");
    f.rt.limit_poll(Duration::ZERO);
    assert_eq!(waits_until(&f), Some(reset));
    assert_eq!(status(&f), Status::Running);
    assert_eq!(finished_count(&f), 0);
}

/// The ticket engine nudges on a turn's end: a wait must not look like one.
#[test]
fn waiting_ticket_is_not_nudged() {
    let f = silent_turn();
    hit_limit(&f);
    f.rt.limit_poll(Duration::ZERO);
    assert!(waits_until(&f).is_some());
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    let events = lock(&f.sink.ticket_events);
    assert!(!events.iter().any(|e| e.starts_with("turn_ended")));
}

#[test]
fn output_clears_waiting() {
    let f = silent_turn();
    hit_limit(&f);
    f.rt.limit_poll(Duration::ZERO);
    assert!(waits_until(&f).is_some());
    says(&f, "back at it");
    f.rt.limit_poll(Duration::from_secs(60));
    assert_eq!(waits_until(&f), None);
}

#[test]
fn stop_and_turn_end_clear_waiting() {
    let f = silent_turn();
    hit_limit(&f);
    f.rt.limit_poll(Duration::ZERO);
    assert!(waits_until(&f).is_some());
    f.rt.cancel(&f.id);
    wait_for("stopped", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.limit_poll(Duration::ZERO);
    assert_eq!(waits_until(&f), None);
}

/// A reading goes stale during a long wait: the tab still waits.
#[test]
fn a_long_wait_outlives_its_usage_reading() {
    let f = silent_turn();
    let reset = hit_limit(&f);
    f.rt.limit_poll(Duration::ZERO);
    *lock(&f.core.usage) = None;
    f.rt.limit_poll(Duration::ZERO);
    assert_eq!(waits_until(&f), Some(reset));
}

#[test]
fn running_tool_is_not_waiting() {
    let f = silent_turn();
    hit_limit(&f);
    tool(
        &f,
        json!({"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Bash", "status": "pending", "rawInput": {}}),
    );
    f.rt.limit_poll(Duration::ZERO);
    assert_eq!(waits_until(&f), None);
    tool(
        &f,
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed"}),
    );
    f.rt.limit_poll(Duration::ZERO);
    assert!(waits_until(&f).is_some());
}

/// What Claude last said about the plan's limit, as the adapter passes it on.
fn rate_limit(f: &Fx, info: Value) {
    tool(
        f,
        json!({"sessionUpdate": "usage_update", "used": 1, "size": 100,
            "_meta": {"_claude/rateLimit": info}}),
    );
}

/// Claude's request was refused until `at` by the limit `kind`.
fn refused(f: &Fx, kind: &str, at: u64) {
    rate_limit(
        f,
        json!({"status": "rejected", "resetsAt": at, "rateLimitType": kind, "isUsingOverage": false}),
    );
}

fn starts_agent_call(f: &Fx) {
    tool(
        f,
        json!({"sessionUpdate": "tool_call", "toolCallId": "a1", "name": "Agent", "title": "Task",
            "status": "pending", "rawInput": {}, "_meta": {"claudeCode": {"toolName": "Agent"}}}),
    );
}

/// The per-model weekly limits are in no usage window hmux reads.
#[test]
fn refused_request_shows_the_wait_at_once() {
    let f = silent_turn();
    let reset = now_ms() / 1000 + 90_000;
    refused(&f, "seven_day_opus", reset);
    f.rt.limit_poll(Duration::from_secs(60));
    assert_eq!(waits_until(&f), Some(reset));
    assert_eq!(
        f.core.limited_until(now_ms()),
        None,
        "other models still run"
    );
    says(&f, "back at it");
    f.rt.limit_poll(Duration::from_secs(60));
    assert_eq!(waits_until(&f), None);
}

#[test]
fn refused_plan_limit_holds_tickets_until_allowed() {
    let f = silent_turn();
    let reset = now_ms() / 1000 + 600;
    refused(&f, "five_hour", reset);
    assert_eq!(f.core.limited_until(now_ms()), Some(reset));
    assert_eq!(f.core.limited_until(reset * 1000), None);
    rate_limit(&f, json!({"status": "allowed", "isUsingOverage": false}));
    assert_eq!(f.core.limited_until(now_ms()), None);
}

/// `get_usage` can lag by many minutes: the meter takes the numbers of Claude's
/// own replies, and only a refusal makes a window full.
#[test]
fn claudes_replies_feed_the_usage_meter() {
    let f = silent_turn();
    let reset = now_ms() / 1000 + 600;
    let windows = |status: &str, used: f64| {
        json!({"status": status, "resetsAt": reset, "rateLimitType": "five_hour",
            "isUsingOverage": false, "unifiedWindows": {
                "five_hour": {"utilization": used, "resetsAt": reset, "status": status},
                "seven_day": {"utilization": 0.47, "resetsAt": reset + 9_000, "status": "allowed"}}})
    };
    rate_limit(&f, windows("allowed_warning", 0.97));
    // Rounded up, but not refused.
    rate_limit(&f, windows("allowed_warning", 1.0));
    rate_limit(&f, windows("rejected", 1.0));
    // No windows named: nothing to show.
    refused(&f, "five_hour", reset);
    let seen = lock(&f.sink.plan_usage);
    let five: Vec<_> = seen
        .iter()
        .map(|u| u.five_hour.as_ref().unwrap().pct)
        .collect();
    assert_eq!(five, [97.0, 99.0, 100.0]);
    let week = seen[2].seven_day.as_ref().unwrap();
    assert_eq!((week.pct, week.resets_at), (47.0, Some(reset + 9_000)));
    assert_eq!(seen[2].limited_until(now_ms()), Some(reset));
}

/// A lead whose subagent waits: its Agent call stays open and reports progress.
#[test]
fn waiting_subagent_shows_the_wait_on_its_lead() {
    let f = silent_turn();
    let reset = now_ms() / 1000 + 600;
    starts_agent_call(&f);
    refused(&f, "five_hour", reset);
    tool(
        &f,
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "a1",
            "_meta": {"claudeCode": {"toolName": "Agent", "toolResponse": {"elapsedTimeSeconds": 30}}}}),
    );
    f.rt.limit_poll(Duration::from_secs(60));
    assert_eq!(waits_until(&f), Some(reset));
}

#[test]
fn a_subagents_own_running_tool_is_not_waiting() {
    let f = silent_turn();
    hit_limit(&f);
    starts_agent_call(&f);
    tool(
        &f,
        json!({"sessionUpdate": "tool_call", "toolCallId": "b1", "name": "Bash", "title": "Terminal",
            "status": "pending", "rawInput": {},
            "_meta": {"claudeCode": {"toolName": "Bash", "parentToolUseId": "a1"}}}),
    );
    f.rt.limit_poll(Duration::ZERO);
    assert_eq!(waits_until(&f), None);
    tool(
        &f,
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "b1", "status": "completed"}),
    );
    f.rt.limit_poll(Duration::ZERO);
    assert!(waits_until(&f).is_some());
}

/// Credits can run out while every agent is silent: nobody says so.
#[test]
fn credits_not_seen_lately_no_longer_count() {
    let f = silent_turn();
    let now = now_ms();
    let reset = now / 1000 + 3_600;
    f.core.apply_usage(hmux_core::usage::Usage {
        five_hour: Some(hmux_core::usage::UsageWindow {
            poll_only: false,
            pct: 100.0,
            resets_at: Some(reset),
        }),
        seven_day: None,
        observed_ms: now,
        source: Default::default(),
        no_session: false,
    });
    rate_limit(&f, json!({"status": "allowed", "isUsingOverage": true}));
    assert_eq!(f.core.limited_until(now), None);
    assert_eq!(f.core.limited_until(now + 11 * 60_000), Some(reset));
    // A reply on credits proves them again.
    f.core
        .credits_ms
        .store(1, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(f.core.limited_until(now), Some(reset));
    says(&f, "still paid for");
    assert_eq!(f.core.limited_until(now), None);
}

/// Agents run on usage credits past a full window: the limit stops nothing then.
#[test]
fn credits_in_use_do_not_hold() {
    let f = fx(cfg_script());
    ready(&f);
    let now = now_ms();
    let reset = now / 1000 + 600;
    f.core.apply_usage(hmux_core::usage::Usage {
        five_hour: Some(hmux_core::usage::UsageWindow {
            poll_only: false,
            pct: 100.0,
            resets_at: Some(reset),
        }),
        seven_day: None,
        observed_ms: now,
        source: Default::default(),
        no_session: false,
    });
    let on_credits = |yes: bool| {
        f.rt.on_message(
            &f.id,
            live_gen(&f),
            &update(
                "sess-1",
                json!({"sessionUpdate": "usage_update", "used": 1, "size": 100,
                    "_meta": {"_claude/rateLimit": {"status": "allowed", "isUsingOverage": yes}}}),
            ),
        );
    };
    assert_eq!(f.core.limited_until(now), Some(reset));
    on_credits(true);
    assert_eq!(f.core.limited_until(now), None);
    on_credits(false);
    assert_eq!(f.core.limited_until(now), Some(reset));
}

/// Make the tab's Claude another Mac's, which signs in with its own account.
fn on_another_mac(f: &Fx) {
    run_on::set_run_on(
        f,
        &f.id,
        hmux_core::store::RunOn {
            app_id: "mac-2".into(),
            name: "Other".into(),
        },
    );
}

/// Another account's limit and credits say nothing of this machine's.
#[test]
fn a_run_on_tab_keeps_its_limit_to_itself() {
    use std::sync::atomic::Ordering::Relaxed;
    let f = silent_turn();
    on_another_mac(&f);
    let mine = now_ms() / 1000 + 300;
    f.core.refused_until.store(mine, Relaxed);
    let theirs = now_ms() / 1000 + 600;
    rate_limit(
        &f,
        json!({"status": "rejected", "resetsAt": theirs, "rateLimitType": "five_hour",
            "isUsingOverage": false, "unifiedWindows": {
                "five_hour": {"utilization": 1.0, "resetsAt": theirs, "status": "rejected"}}}),
    );
    assert_eq!(f.core.refused_until.load(Relaxed), mine);
    assert!(lock(&f.sink.plan_usage).is_empty());
    f.rt.limit_poll(Duration::from_secs(60));
    assert_eq!(waits_until(&f), Some(theirs), "its own refusal shows");
    rate_limit(&f, json!({"status": "allowed", "isUsingOverage": true}));
    says(&f, "paid for");
    assert_eq!(f.core.credits_ms.load(Relaxed), 0);
    assert_eq!(f.core.refused_until.load(Relaxed), mine);
}

#[test]
fn a_silent_run_on_tab_does_not_wait_for_this_machines_limit() {
    let f = silent_turn();
    on_another_mac(&f);
    hit_limit(&f);
    f.rt.limit_poll(Duration::ZERO);
    assert_eq!(waits_until(&f), None);
}

#[test]
fn usage_update_uses_the_window_a_terminal_tab_reported_for_its_model() {
    let f = fx(Script {
        usage: vec![
            json!({"used": 100000, "size": 1000000, "_meta": {"_claude/model": "claude-opus-5-5"}}),
            json!({"used": 200000, "size": 1000000, "_meta": {"_claude/model": "claude-sonnet-5-5"}}),
        ],
        ..Script::default()
    });
    f.core.learn_context_window("claude-opus-5-5", 400_000);
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("both updates", || lock(&f.sink.contexts).len() == 2);
    assert_eq!(
        *lock(&f.sink.contexts),
        vec![(f.id.clone(), Some(25)), (f.id.clone(), Some(50))],
        "learned 400k for opus; on Auto Claude compacts a 1M model in 400k too"
    );
}

#[test]
fn usage_update_uses_the_window_picked_in_settings_first() {
    let f = fx(Script {
        usage: vec![
            json!({"used": 100000, "size": 1000000, "_meta": {"_claude/model": "claude-opus-5-5"}}),
        ],
        ..Script::default()
    });
    f.core.learn_context_window("claude-opus-5-5", 400_000);
    f.core
        .update_settings(hmux_core::settings::Settings {
            context_window: Some(200_000),
            ..f.core.settings()
        })
        .unwrap();
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("update", || !lock(&f.sink.contexts).is_empty());
    assert_eq!(*lock(&f.sink.contexts), vec![(f.id.clone(), Some(50))]);
}

#[test]
fn on_auto_the_percentage_is_of_the_window_the_user_saved() {
    let f = fx(Script {
        usage: vec![
            json!({"used": 100000, "size": 1000000, "_meta": {"_claude/model": "claude-opus-5-5"}}),
        ],
        ..Script::default()
    });
    let claude = tempfile::tempdir().unwrap();
    std::fs::write(
        claude.path().join("settings.json"),
        r#"{"modelSettings":{"claude-opus-5-5":{"autoCompactWindow":1000000}}}"#,
    )
    .unwrap();
    *lock(&f.core.claude_dir) = Some(claude.path().to_path_buf());
    f.core
        .update_settings(hmux_core::settings::Settings {
            use_default_settings: true,
            ..f.core.settings()
        })
        .unwrap();
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("update", || !lock(&f.sink.contexts).is_empty());
    assert_eq!(*lock(&f.sink.contexts), vec![(f.id.clone(), Some(10))]);
}

#[test]
fn no_auto_compact_after_claude_compacted_during_the_turn() {
    // The adapter reports the retained tokens at Claude's compaction.
    let f = fx(Script {
        usage: vec![
            json!({"used": 380000, "size": 400000}),
            json!({"used": 30000, "size": 400000}),
        ],
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("both", || lock(&f.sink.contexts).len() == 2);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(prompt_texts(&f), ["hi"]);
}

#[test]
fn usage_update_without_a_window_size_is_ignored() {
    let f = fx(Script {
        usage: vec![
            json!({"used": 5, "size": 0}),
            json!({"used": 5}),
            json!({"size": 100}),
            json!({"used": 500, "size": 100}),
        ],
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("last update", || !lock(&f.sink.contexts).is_empty());
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert_eq!(
        *lock(&f.sink.contexts),
        vec![(f.id.clone(), Some(100))],
        "only the valid one, clamped"
    );
}

#[test]
fn reload_replays_history_once() {
    let f = fx(Script {
        load: true,
        commands: vec![json!({"name": "compact", "description": "Compact"})],
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("ready", || {
        f.rt.state(&f.id) == AcpTabState::Ready && f.rt.blocks(&f.id, 0).len() == 2
    });
    wait_for("commands", || !f.rt.commands(&f.id).is_empty());
    f.rt.reload(&f.id);
    assert!(
        !f.rt.commands(&f.id).is_empty(),
        "commands survive the reload"
    );
    wait_for("reloaded", || {
        f.rt.state(&f.id) == AcpTabState::Ready && f.fake.launches.load(Ordering::SeqCst) == 2
    });
    assert_eq!(f.rt.blocks(&f.id, 0).len(), 2, "history once, not twice");
    assert_eq!(
        lock(&f.fake.seen)
            .methods
            .iter()
            .filter(|m| *m == "session/prompt")
            .count(),
        1,
        "no prompt resent"
    );
    assert!(!f.rt.commands(&f.id).is_empty());
}

#[test]
fn reload_all_defers_busy_tab_until_turn_ends() {
    let f = fx(Script {
        load: true,
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("permission", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    f.rt.reload_all();
    assert_eq!(
        f.fake.launches.load(Ordering::SeqCst),
        1,
        "busy tab not killed"
    );
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    f.rt.answer_permission(&f.id, &request_id, "allow-once")
        .unwrap();
    wait_for("reloaded after turn", || {
        f.fake.launches.load(Ordering::SeqCst) == 2 && f.rt.state(&f.id) == AcpTabState::Ready
    });
    assert!(
        lock(&f.sink.statuses)
            .iter()
            .any(|(_, s)| *s == Status::Done),
        "turn end emitted before the reload"
    );
}

#[test]
fn reload_all_clears_not_logged_in() {
    let f = fx(Script {
        logged_out: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("not logged in", || {
        f.rt.state(&f.id) == AcpTabState::NotLoggedIn
    });
    f.rt.reload_all();
    wait_for("cleared", || f.rt.state(&f.id) != AcpTabState::NotLoggedIn);
}

#[test]
fn reload_flag_does_not_survive_a_crash() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.reload_all();
    let gen = lock(&f.rt.0.tabs)
        .get(&f.id)
        .unwrap()
        .conn
        .as_ref()
        .unwrap()
        .gen;
    assert!(lock(&f.rt.0.tabs).get(&f.id).unwrap().reload_after_turn);
    f.rt.on_exit(&f.id, gen, None, super::Seen::default());
    assert!(matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. }));
    assert!(
        !lock(&f.rt.0.tabs).get(&f.id).unwrap().reload_after_turn,
        "stale flag would reload a later turn"
    );
}

#[test]
fn reload_if_idle_leaves_a_busy_tab_alone() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.reload_if_idle(&f.id);
    assert_eq!(
        f.fake.launches.load(Ordering::SeqCst),
        1,
        "busy tab not killed"
    );
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
}

#[test]
fn reload_all_during_start_reloads_once_ready() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    f.rt.reload_all();
    wait_for("reloaded", || {
        f.fake.launches.load(Ordering::SeqCst) == 2 && f.rt.state(&f.id) == AcpTabState::Ready
    });
}

fn cfg_script() -> Script {
    Script {
        config: vec![
            json!({"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "default",
                   "options": [{"value": "default", "name": "Default"}, {"value": "opus", "name": "Opus"}]}),
            json!({"id": "effort", "name": "Effort", "category": "thought_level", "type": "select", "currentValue": "medium",
                   "options": [{"value": "low", "name": "Low"}, {"value": "medium", "name": "Medium"}]}),
        ],
        ..Script::default()
    }
}

fn ready(f: &Fx) {
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || {
        f.rt.state(&f.id) == AcpTabState::Ready
            && !f.rt.blocks(&f.id, 0).is_empty()
            && status(f) == Status::Done
    });
}

#[test]
fn config_options_are_stored_and_announced_from_session_new() {
    let f = fx(cfg_script());
    ready(&f);
    let c = f.rt.config(&f.id);
    assert_eq!(c.len(), 2);
    assert_eq!(
        c[0],
        AcpConfigOption {
            id: "model".into(),
            name: "Model".into(),
            category: Some("model".into()),
            current: "default".into(),
            options: vec![
                AcpConfigChoice {
                    value: "default".into(),
                    name: "Default".into()
                },
                AcpConfigChoice {
                    value: "opus".into(),
                    name: "Opus".into()
                }
            ],
        }
    );
    assert_eq!(c[1].category.as_deref(), Some("thought_level"));
    assert_eq!(lock(&f.sink.configs).last().unwrap().1.len(), 2);
}

#[test]
fn set_config_sends_the_request_and_updates_current() {
    let f = fx(cfg_script());
    ready(&f);
    f.rt.set_config(&f.id, "model", "opus", true).unwrap();
    wait_for("model opus", || f.rt.config(&f.id)[0].current == "opus");
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.set_config,
        Some(json!({"sessionId": "sess-1", "configId": "model", "value": "opus"}))
    );
    drop(seen);
    assert_eq!(lock(&f.sink.configs).last().unwrap().1[0].current, "opus");
}

#[test]
fn set_model_resolves_an_alias_and_remembers_the_start_pick() {
    let f = fx(cfg_script());
    ready(&f);
    f.rt.set_model(&f.id, "claude-opus-5-5").unwrap();
    wait_for("model opus", || f.rt.config(&f.id)[0].current == "opus");
    let tabs = lock(&f.rt.0.tabs);
    assert_eq!(
        tabs[&f.id].start_picks.as_ref().unwrap().model.as_deref(),
        Some("claude-opus-5-5")
    );
}

/// A second runtime over `f`'s state, as after a restart that lost the adapter.
fn second_runtime(f: &Fx) -> (AcpRuntime, Fake) {
    let (l, fake) = launcher(Script {
        load: true,
        lead_id: f.id.clone(),
        ..cfg_script()
    });
    let rt = AcpRuntime::with_home(f.core.clone(), f.sink.clone(), l, None);
    (rt, fake)
}

fn picks(mode: &str, model: &str, effort: &str) -> subagents::StartPicks {
    subagents::StartPicks {
        mode: Some(mode.into()),
        model: Some(model.into()),
        effort: Some(effort.into()),
    }
}

#[test]
fn set_model_without_an_adapter_is_used_by_the_next_session() {
    let f = fx(Script {
        load: true,
        ..cfg_script()
    });
    ready(&f);
    let (again, fake) = second_runtime(&f);
    again.set_model(&f.id, "claude-opus-5-5").unwrap();
    assert_eq!(fake.launches.load(Ordering::SeqCst), 0);
    again.prompt(&f.id, "go on").unwrap();
    wait_for("model opus", || {
        again
            .config(&f.id)
            .first()
            .is_some_and(|o| o.current == "opus")
    });
}

#[test]
fn set_model_without_an_adapter_still_refuses_a_model_known_not_to_be_offered() {
    let f = fx(cfg_script());
    ready(&f);
    f.rt.stop(&f.id);
    let before = lock(&f.rt.0.tabs)[&f.id].start_picks.clone();
    let err = f.rt.set_model(&f.id, "claude-fable-9").unwrap_err();
    assert!(matches!(err, AcpError::ModelUnavailable(_)), "{err}");
    assert_eq!(lock(&f.rt.0.tabs)[&f.id].start_picks, before);
}

#[test]
fn set_model_for_an_agent_that_is_gone_is_unknown() {
    let f = fx(cfg_script());
    let err = f.rt.set_model("gone", "opus").unwrap_err();
    assert!(matches!(err, AcpError::UnknownAgent), "{err}");
    assert!(!lock(&f.rt.0.tabs).contains_key("gone"));
}

#[test]
fn restored_start_picks_are_used_when_the_session_is_loaded_again() {
    let f = fx(Script {
        load: true,
        ..cfg_script()
    });
    f.core
        .update_settings(hmux_core::settings::Settings {
            claude_mode: "default".into(),
            claude_effort: Some("medium".into()),
            ..f.core.settings()
        })
        .unwrap();
    ready(&f);
    let (again, fake) = second_runtime(&f);
    again.restore_start_picks(&f.id, picks("acceptEdits", "claude-opus-5-5", "low"));
    assert_eq!(fake.launches.load(Ordering::SeqCst), 0);
    assert!(again.resume(&f.id));
    wait_for("picks applied", || {
        let c = again.config(&f.id);
        c.len() == 2 && c[0].current == "opus" && c[1].current == "low"
    });
    let seen = lock(&fake.seen);
    assert_eq!(
        seen.set_mode.as_ref().unwrap()["modeId"],
        json!("acceptEdits")
    );
    assert!(seen.methods.iter().any(|m| m == "session/load"));
    assert!(!seen.methods.iter().any(|m| m == "session/new"));
}

#[test]
fn restoring_start_picks_keeps_the_ones_already_made() {
    let f = fx(cfg_script());
    f.rt.set_start_pick(&f.id, "mode", "plan").unwrap();
    f.rt.restore_start_picks(&f.id, picks("acceptEdits", "opus", "low"));
    assert_eq!(
        lock(&f.rt.0.tabs)[&f.id].start_picks,
        Some(picks("plan", "opus", "low"))
    );
    f.rt.restore_start_picks("gone", picks("plan", "opus", "low"));
    assert!(!lock(&f.rt.0.tabs).contains_key("gone"));
}

#[test]
fn restoring_start_picks_sends_nothing_to_a_live_adapter() {
    let f = fx(Script::default());
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![sent(prompt_req(7, "hello")), out(end_turn(7)), LIVE.into()],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    f.rt.restore_start_picks(&f.id, picks("acceptEdits", "opus", "low"));
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(h[&f.id].written(), "");
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 0);
}

#[test]
fn start_picks_made_before_the_first_message_are_applied_at_start() {
    let f = fx(cfg_script());
    f.rt.set_start_pick(&f.id, "model", "claude-opus-5-5")
        .unwrap();
    f.rt.set_start_pick(&f.id, "thought_level", "low").unwrap();
    f.rt.set_start_pick(&f.id, "mode", "plan").unwrap();
    ready(&f);
    wait_for("picks applied", || {
        let c = f.rt.config(&f.id);
        c[0].current == "opus" && c[1].current == "low"
    });
    assert_eq!(
        lock(&f.fake.seen).set_mode.as_ref().unwrap()["modeId"],
        json!("plan")
    );
    assert!(matches!(
        f.rt.set_start_pick(&f.id, "model", "opus"),
        Err(AcpError::Busy)
    ));
}

#[test]
fn set_model_the_adapter_does_not_offer_is_refused_and_not_remembered() {
    let f = fx(cfg_script());
    ready(&f);
    let before = lock(&f.rt.0.tabs)[&f.id].start_picks.clone();
    let err = f.rt.set_model(&f.id, "claude-fable-9").unwrap_err();
    assert!(
        matches!(err, AcpError::ModelUnavailable(ref m) if m == "claude-fable-9"),
        "{err}"
    );
    assert_eq!(
        lock(&f.rt.0.tabs)[&f.id].start_picks,
        before,
        "a refused model must not become the restart pick"
    );
    assert!(lock(&f.fake.seen).set_config.is_none(), "nothing was sent");
}

#[test]
fn set_config_while_running_is_held_until_the_turn_ends() {
    let f = fx(Script {
        hang: true,
        ..cfg_script()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.set_config(&f.id, "model", "opus", true).unwrap();
    f.rt.set_config(&f.id, "model", "sonnet", true).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        lock(&f.fake.seen).set_configs.is_empty(),
        "nothing goes out mid-turn"
    );
    f.rt.cancel(&f.id);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    wait_for("the latest pick sent", || {
        lock(&f.fake.seen).set_configs.len() == 1
    });
    assert_eq!(
        lock(&f.fake.seen).set_configs[0],
        json!({"sessionId": "sess-1", "configId": "model", "value": "sonnet"})
    );
}

#[test]
fn stop_drops_held_picks() {
    let f = fx(Script {
        hang: true,
        ..cfg_script()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.set_config(&f.id, "model", "opus", true).unwrap();
    f.rt.stop(&f.id);
    std::thread::sleep(Duration::from_millis(100));
    assert!(lock(&f.fake.seen).set_configs.is_empty());
}

#[test]
fn set_config_without_a_session_is_unknown_agent() {
    let f = fx(cfg_script());
    assert!(matches!(
        f.rt.set_config(&f.id, "model", "opus", true),
        Err(AcpError::UnknownAgent)
    ));
}

#[test]
fn config_option_update_replaces_the_list_and_survives_a_reload() {
    let f = fx(Script {
        load: true,
        ..cfg_script()
    });
    ready(&f);
    // The adapter pushes a new effort ladder (e.g. after a model switch).
    let gen = lock(&f.rt.0.tabs)[&f.id].conn.as_ref().unwrap().gen;
    f.rt.on_message(&f.id, gen, &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "sess-1", "update": {
        "sessionUpdate": "config_option_update", "configOptions": [
            {"id": "effort", "name": "Effort", "category": "thought_level", "type": "select", "currentValue": "high",
             "options": [{"value": "high", "name": "High"}]}]}}}));
    assert_eq!(f.rt.config(&f.id).len(), 1);
    assert_eq!(f.rt.config(&f.id)[0].current, "high");
    f.rt.reload(&f.id);
    assert_eq!(f.rt.config(&f.id).len(), 1, "kept across stop");
}

#[test]
fn set_config_adapter_error_is_not_fatal_and_is_announced() {
    let f = fx(Script {
        config_error: Some("Invalid value for config option model".into()),
        ..cfg_script()
    });
    ready(&f);
    let launches = f.fake.launches.load(Ordering::SeqCst);
    f.rt.set_config(&f.id, "model", "nope", true).unwrap();
    wait_for("config error", || !lock(&f.sink.config_errors).is_empty());
    assert_eq!(
        lock(&f.sink.config_errors)[0],
        (
            f.id.clone(),
            "Invalid value for config option model".to_string()
        )
    );
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), launches);
    assert_eq!(f.rt.config(&f.id)[0].current, "default");
    // Still usable.
    f.rt.set_config(&f.id, "model", "opus", true).unwrap();
}

#[test]
fn set_config_accepted_with_an_unchanged_list_still_announces() {
    let f = fx(Script {
        config_noop: true,
        ..cfg_script()
    });
    ready(&f);
    let before = lock(&f.sink.configs).len();
    f.rt.set_config(&f.id, "model", "opus", true).unwrap();
    wait_for("announce", || lock(&f.sink.configs).len() > before);
}

fn mode_script() -> Script {
    Script {
        config: vec![
            json!({"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "default",
            "options": [{"value": "default", "name": "Manual"}, {"value": "bypassPermissions", "name": "Bypass permissions"}]}),
        ],
        ..Script::default()
    }
}

#[test]
fn session_starts_in_manual_mode_by_default() {
    let f = fx(Script::default());
    ready(&f);
    assert_eq!(
        lock(&f.fake.seen).set_mode,
        Some(json!({"sessionId": "sess-1", "modeId": "default"}))
    );
}

#[test]
fn session_starts_in_the_saved_claude_mode() {
    let f = fx(Script::default());
    f.core
        .update_settings(hmux_core::settings::Settings {
            claude_mode: "bypassPermissions".into(),
            ..f.core.settings()
        })
        .unwrap();
    ready(&f);
    assert_eq!(
        lock(&f.fake.seen).set_mode,
        Some(json!({"sessionId": "sess-1", "modeId": "bypassPermissions"}))
    );
}

#[test]
fn picking_a_mode_saves_it_for_the_next_session_and_announces_settings() {
    let f = fx(mode_script());
    ready(&f);
    f.rt.set_config(&f.id, "mode", "bypassPermissions", true)
        .unwrap();
    wait_for("saved", || {
        f.core.settings().claude_mode == "bypassPermissions"
    });
    assert_eq!(
        lock(&f.sink.settings).last().unwrap().claude_mode,
        "bypassPermissions"
    );
    assert_eq!(
        hmux_core::settings::Settings::load(&f.core.paths.settings).claude_mode,
        "bypassPermissions"
    );
}

#[test]
fn a_cycled_mode_is_not_saved_as_the_default() {
    let f = fx(mode_script());
    ready(&f);
    f.rt.set_config(&f.id, "mode", "bypassPermissions", false)
        .unwrap();
    wait_for("mode set", || {
        f.rt.config(&f.id)
            .iter()
            .any(|o| o.id == "mode" && o.current == "bypassPermissions")
    });
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(f.core.settings().claude_mode, "default");
}

#[test]
fn a_cycled_mode_is_kept_as_the_tabs_start_pick_so_a_reload_keeps_it() {
    let f = fx(mode_script());
    ready(&f);
    f.rt.set_config(&f.id, "mode", "bypassPermissions", false)
        .unwrap();
    wait_for("start pick recorded", || {
        lock(&f.rt.0.tabs)[&f.id]
            .start_picks
            .as_ref()
            .and_then(|p| p.mode.clone())
            .as_deref()
            == Some("bypassPermissions")
    });
}

#[test]
fn a_cycled_mode_held_mid_turn_is_not_saved_either() {
    let f = fx(Script {
        hang: true,
        ..mode_script()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.set_config(&f.id, "mode", "bypassPermissions", false)
        .unwrap();
    f.rt.cancel(&f.id);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    wait_for("mode set", || {
        f.rt.config(&f.id)
            .iter()
            .any(|o| o.id == "mode" && o.current == "bypassPermissions")
    });
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(f.core.settings().claude_mode, "default");
}

#[test]
fn picking_a_model_does_not_touch_the_saved_mode() {
    let f = fx(cfg_script());
    ready(&f);
    f.rt.set_config(&f.id, "model", "opus", true).unwrap();
    wait_for("model opus", || f.rt.config(&f.id)[0].current == "opus");
    assert_eq!(f.core.settings().claude_mode, "default");
}

#[test]
fn a_refused_mode_is_not_fatal_and_the_prompt_still_goes() {
    let f = fx(Script {
        mode_error: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("reply", || texts(&f) == ["hi", "hello"]);
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 1);
}

fn prompt_texts(f: &Fx) -> Vec<String> {
    f.rt.blocks(&f.id, 0)
        .into_iter()
        .filter_map(|b| match b.block {
            Block::Prompt { text } => Some(text),
            _ => None,
        })
        .collect()
}
fn queued_texts(f: &Fx) -> Vec<String> {
    f.rt.queue(&f.id).into_iter().map(|q| q.text).collect()
}

#[test]
fn a_prompt_sent_mid_turn_is_queued_and_goes_out_when_the_turn_ends() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("permission", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    f.rt.prompt_with_files(&f.id, "second", &["/a/b.txt".to_string()])
        .unwrap();
    assert_eq!(queued_texts(&f), ["second"]);
    assert_eq!(f.rt.queue(&f.id)[0].files, ["/a/b.txt"]);
    assert_eq!(lock(&f.sink.queues).last().unwrap().1.len(), 1, "announced");
    assert_eq!(prompt_texts(&f), ["first"], "not sent yet");
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    f.rt.answer_permission(&f.id, &request_id, "allow-once")
        .unwrap();
    wait_for("second sent", || {
        prompt_texts(&f) == ["first", "second\n\n@b.txt"]
    });
    assert!(f.rt.queue(&f.id).is_empty());
    assert!(
        lock(&f.sink.queues).last().unwrap().1.is_empty(),
        "announced empty"
    );
}

/// What the adapter got as `session/prompt`, in order.
fn sent_prompts(f: &Fx) -> Vec<String> {
    lock(&f.fake.seen).prompt_texts.clone()
}

fn steer_texts(f: &Fx) -> Vec<String> {
    lock(&f.fake.seen)
        .steers
        .iter()
        .map(|p| {
            p["prompt"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

fn queue_sent(f: &Fx) -> Vec<(String, bool)> {
    f.rt.queue(&f.id)
        .into_iter()
        .map(|q| (q.text, q.sent))
        .collect()
}

#[test]
fn a_prompt_sent_mid_turn_waits_in_claude_codes_queue_until_claude_takes_it_in() {
    let f = fx(Script {
        hang: true,
        queueing: true,
        fold_after_ms: Some(400),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt_with_files(&f.id, "second", &["/a/b.txt".to_string()])
        .unwrap();
    wait_for("sent at once", || sent_prompts(&f) == ["first", "second"]);
    assert_eq!(
        queue_sent(&f),
        [("second".to_string(), true)],
        "shown as waiting for Claude"
    );
    assert_eq!(prompt_texts(&f), ["first"], "not in the transcript yet");
    assert!(
        f.rt.unqueue(&f.id, f.rt.queue(&f.id)[0].id).is_none(),
        "can't be taken back"
    );
    wait_for("taken in", || {
        prompt_texts(&f) == ["first", "second\n\n@b.txt"]
    });
    assert!(f.rt.queue(&f.id).is_empty());
    settle();
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running, "the turn goes on");
    assert_eq!(status(&f), Status::Running);
    assert!(steer_texts(&f).is_empty(), "nothing interrupted");
}

#[test]
fn stopping_returns_messages_claude_had_not_taken_in_to_the_queue() {
    let f = fx(Script {
        hang: true,
        queueing: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "second").unwrap();
    wait_for("sent", || sent_prompts(&f) == ["first", "second"]);
    f.rt.cancel(&f.id);
    wait_for("back in the queue", || {
        queue_sent(&f) == [("second".to_string(), false)]
    });
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(
        sent_prompts(&f),
        ["first", "second"],
        "not sent again by itself"
    );
    assert_eq!(prompt_texts(&f), ["first"]);
}

#[test]
fn send_now_steers_a_queued_message_into_the_turn() {
    let f = fx(Script {
        hang: true,
        steering: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "second").unwrap();
    assert_eq!(
        queued_texts(&f),
        ["second"],
        "no promptQueueing: hmux's queue"
    );
    f.rt.send_now(&f.id, f.rt.queue(&f.id)[0].id).unwrap();
    wait_for("steered", || steer_texts(&f) == ["second"]);
    let p = lock(&f.fake.seen).steers[0].clone();
    assert_eq!(
        p["_meta"]["steering"]["idleBehavior"],
        json!("promptRequired")
    );
    assert!(
        !lock(&f.fake.seen)
            .methods
            .iter()
            .any(|m| m == "session/cancel"),
        "not stopped"
    );
    wait_for("shown", || prompt_texts(&f) == ["first", "second"]);
    assert!(f.rt.queue(&f.id).is_empty());
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
}

#[test]
fn a_steer_the_adapter_says_came_too_late_is_sent_as_a_prompt() {
    let f = fx(Script {
        steering: true,
        steer_outcome: Some("promptRequired".into()),
        ..Script::default()
    });
    ready(&f);
    // Sent while the turn ran; the turn ended before the adapter answered it.
    {
        let mut tabs = lock(&f.rt.0.tabs);
        let tab = tabs.get_mut(&f.id).unwrap();
        f.rt.steer(
            &f.id,
            tab,
            AcpQueued {
                id: 9,
                text: "late".into(),
                files: vec![],
                origin: Origin::Owner,
                sent: false,
                request: None,
                why: None,
            },
        );
    }
    wait_for("sent", || sent_prompts(&f) == ["hi", "late"]);
    assert_eq!(prompt_texts(&f), ["hi", "late"]);
}

#[test]
fn a_failed_steer_falls_back_to_the_queue() {
    let f = fx(Script {
        hang: true,
        steering: true,
        steer_error: Some("nope".into()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "second").unwrap();
    f.rt.send_now(&f.id, f.rt.queue(&f.id)[0].id).unwrap();
    wait_for("steer tried", || steer_texts(&f) == ["second"]);
    wait_for("queued again", || queued_texts(&f) == ["second"]);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running, "not a crash");
    assert_eq!(prompt_texts(&f), ["first"], "not shown as sent");
}

#[test]
fn without_prompt_queueing_a_mid_turn_prompt_waits_in_hmuxs_queue() {
    let f = fx(Script {
        hang: true,
        steering: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "second").unwrap();
    assert_eq!(queue_sent(&f), [("second".to_string(), false)]);
    settle();
    assert_eq!(sent_prompts(&f), ["first"]);
    assert!(steer_texts(&f).is_empty(), "typing never interrupts");
}

#[test]
fn a_prompt_while_loading_a_session_waits_for_it() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    // Starting with a prompt already waiting: the next one queues behind it.
    f.rt.prompt(&f.id, "second").unwrap();
    wait_for("first sent", || prompt_texts(&f) == ["first"]);
    assert_eq!(queued_texts(&f), ["second"]);
}

#[test]
fn send_now_stops_the_turn_and_sends_that_message_next() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "a").unwrap();
    f.rt.prompt(&f.id, "b").unwrap();
    let b = f.rt.queue(&f.id)[1].id;
    f.rt.send_now(&f.id, b).unwrap();
    wait_for("b sent", || prompt_texts(&f) == ["first", "b"]);
    assert_eq!(queued_texts(&f), ["a"]);
    assert!(lock(&f.fake.seen)
        .methods
        .iter()
        .any(|m| m == "session/cancel"));
}

#[test]
fn send_now_while_idle_sends_at_once() {
    let f = fx(Script::default());
    ready(&f);
    // Queued while busy, then the tab went idle with it still waiting (e.g. after a crash and restart).
    lock(&f.rt.0.tabs)
        .get_mut(&f.id)
        .unwrap()
        .queue
        .push_back(AcpQueued {
            id: 7,
            text: "later".into(),
            files: vec![],
            origin: Origin::Owner,
            sent: false,
            request: None,
            why: None,
        });
    f.rt.send_now(&f.id, 7).unwrap();
    wait_for("sent", || prompt_texts(&f) == ["hi", "later"]);
    assert!(f.rt.queue(&f.id).is_empty());
}

#[test]
fn editing_a_queued_message_changes_it_in_place_and_holds_it_until_the_edit_ends() {
    let f = fx(Script {
        reply_delay_ms: 300,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    for t in ["one", "two", "three"] {
        f.rt.prompt(&f.id, t).unwrap();
    }
    let id = f.rt.queue(&f.id)[0].id;
    assert!(f.rt.begin_edit(&f.id, id));
    // The turn ends mid-edit: the edited message is first in line, so nothing goes.
    wait_for("turn ended", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(sent_prompts(&f), ["go"], "held while being edited");
    assert!(f.rt.end_edit(&f.id, id, Some("one, edited".to_string())));
    wait_for("edited one went first", || {
        sent_prompts(&f).get(1).map(String::as_str) == Some("one, edited")
    });
    let rest: Vec<String> = f.rt.queue(&f.id).into_iter().map(|q| q.text).collect();
    assert_eq!(rest, ["two", "three"], "the rest keep their order");
}

#[test]
fn an_edit_keeps_the_order_and_empty_text_removes_the_message() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    for t in ["one", "two", "three"] {
        f.rt.prompt(&f.id, t).unwrap();
    }
    let ids: Vec<u64> = f.rt.queue(&f.id).iter().map(|q| q.id).collect();
    assert!(f.rt.begin_edit(&f.id, ids[1]));
    assert!(f.rt.end_edit(&f.id, ids[1], Some("TWO".to_string())));
    let now: Vec<String> = f.rt.queue(&f.id).into_iter().map(|q| q.text).collect();
    assert_eq!(now, ["one", "TWO", "three"]);
    assert!(f.rt.begin_edit(&f.id, ids[0]));
    assert!(
        f.rt.end_edit(&f.id, ids[0], None),
        "cancel leaves it as it was"
    );
    assert!(f.rt.end_edit(&f.id, ids[2], Some("  ".to_string())));
    let now: Vec<String> = f.rt.queue(&f.id).into_iter().map(|q| q.text).collect();
    assert_eq!(now, ["one", "TWO"]);
    assert!(!f.rt.begin_edit(&f.id, ids[2]), "gone");
}

#[test]
fn unqueue_removes_and_returns_the_message() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "oops").unwrap();
    let id = f.rt.queue(&f.id)[0].id;
    assert_eq!(f.rt.unqueue(&f.id, id).unwrap().text, "oops");
    assert!(f.rt.queue(&f.id).is_empty());
    assert!(f.rt.unqueue(&f.id, id).is_none());
    assert!(matches!(f.rt.send_now(&f.id, id), Err(AcpError::NotQueued)));
}

#[test]
fn last_reply_is_newest_text_block() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("reply", || texts(&f) == ["hi", "hello"]);
    assert_eq!(f.rt.last_reply(&f.id).as_deref(), Some("hello"));
}

#[test]
fn last_reply_none_for_unknown_tab_and_before_any_reply() {
    let f = fx(Script::default());
    assert_eq!(f.rt.last_reply(&f.id), None);
    assert_eq!(f.rt.last_reply("nope"), None);
}

#[test]
fn rollover_starts_a_fresh_session_seeded_with_the_brief() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("ready", || {
        f.rt.state(&f.id) == AcpTabState::Ready && f.rt.blocks(&f.id, 0).len() == 2
    });
    f.rt.rollover(&f.id, "B").unwrap();
    wait_for("seed sent", || prompt_texts(&f) == [seed_prompt("B")]);
    wait_for("ready again", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert!(
        !texts(&f).contains(&"first".to_string()),
        "old conversation gone: {:?}",
        texts(&f)
    );
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.methods.iter().filter(|m| *m == "session/new").count(),
        2
    );
    assert!(
        !seen.methods.contains(&"session/load".to_string()),
        "a new session, not the stored one"
    );
}

#[test]
fn rollover_refused_while_running() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    assert_eq!(f.rt.rollover(&f.id, "B"), Err(AcpError::Busy));
    let stored = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .clone()
        .unwrap();
    assert_eq!(
        stored.session_id.as_deref(),
        Some("sess-1"),
        "session untouched"
    );
}

#[test]
fn rollover_refused_with_a_queued_message() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "second").unwrap();
    f.rt.stop(&f.id);
    assert_eq!(queued_texts(&f), ["second"]);
    assert_eq!(f.rt.rollover(&f.id, "B"), Err(AcpError::Busy));
}

#[test]
fn rollover_rejects_a_blank_brief() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert_eq!(f.rt.rollover(&f.id, "  \n "), Err(AcpError::Empty));
    assert_eq!(f.rt.blocks(&f.id, 0).len(), 2, "conversation kept");
}

#[test]
fn rollover_of_a_non_claude_agent_is_unknown() {
    let f = fx(Script::default());
    assert_eq!(f.rt.rollover("nope", "B"), Err(AcpError::UnknownAgent));
}

#[test]
fn rollover_keeps_the_stored_session_until_a_new_one_replaces_it() {
    let f = fx(Script {
        logged_out: true,
        ..Script::default()
    });
    lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), Some("old"));
    f.rt.rollover(&f.id, "B").unwrap();
    wait_for("not logged in", || {
        f.rt.state(&f.id) == AcpTabState::NotLoggedIn
    });
    let stored = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .clone()
        .unwrap();
    assert_eq!(
        stored.session_id.as_deref(),
        Some("old"),
        "a failed start must not lose the link to the old session"
    );
}

fn saved(f: &Fx, model: Option<&str>, effort: Option<&str>) {
    f.core
        .update_settings(hmux_core::settings::Settings {
            default_model: model.map(String::from),
            claude_effort: effort.map(String::from),
            ..f.core.settings()
        })
        .unwrap();
}

#[test]
fn picking_a_model_does_not_change_the_default_model() {
    let f = fx(cfg_script());
    ready(&f);
    f.rt.set_config(&f.id, "model", "opus", true).unwrap();
    wait_for("model opus", || f.rt.config(&f.id)[0].current == "opus");
    assert_eq!(f.core.settings().default_model, None);
    assert!(lock(&f.sink.settings).is_empty());
}

#[test]
fn a_full_default_model_id_maps_to_the_adapters_family_alias() {
    let model = json!({"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "default",
                       "options": [{"value": "default", "name": "Default"}, {"value": "opus", "name": "Opus"}, {"value": "sonnet", "name": "Sonnet"}]});
    let f = fx(Script {
        config: vec![model],
        ..Script::default()
    });
    saved(&f, Some("claude-sonnet-5-5"), None);
    ready(&f);
    assert_eq!(
        lock(&f.fake.seen).set_configs,
        [json!({"sessionId": "sess-1", "configId": "model", "value": "sonnet"})]
    );
}

#[test]
fn an_exact_adapter_value_wins_over_the_alias() {
    let model = json!({"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "default",
                       "options": [{"value": "default", "name": "Default"}, {"value": "sonnet", "name": "Sonnet"}, {"value": "claude-sonnet-5", "name": "Sonnet 5"}]});
    let f = fx(Script {
        config: vec![model],
        ..Script::default()
    });
    saved(&f, Some("claude-sonnet-5"), None);
    ready(&f);
    assert_eq!(
        lock(&f.fake.seen).set_configs,
        [json!({"sessionId": "sess-1", "configId": "model", "value": "claude-sonnet-5"})]
    );
}

#[test]
fn picking_effort_saves_claude_effort_and_leaves_the_default_model() {
    let f = fx(cfg_script());
    ready(&f);
    f.rt.set_config(&f.id, "effort", "low", true).unwrap();
    wait_for("saved", || {
        f.core.settings().claude_effort.as_deref() == Some("low")
    });
    assert_eq!(f.core.settings().default_model, None);
}

#[test]
fn a_new_session_applies_the_saved_model_and_effort_before_the_prompt() {
    let f = fx(cfg_script());
    saved(&f, Some("opus"), Some("low"));
    ready(&f);
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.set_configs,
        [
            json!({"sessionId": "sess-1", "configId": "model", "value": "opus"}),
            json!({"sessionId": "sess-1", "configId": "effort", "value": "low"})
        ]
    );
    let at = |m: &str| seen.methods.iter().position(|x| x == m).unwrap();
    assert!(
        at("session/set_config_option") < at("session/prompt"),
        "{:?}",
        seen.methods
    );
}

#[test]
fn a_saved_value_the_adapter_does_not_offer_is_skipped() {
    let f = fx(cfg_script());
    saved(&f, Some("claude-gone-9"), Some("medium"));
    ready(&f);
    assert!(
        lock(&f.fake.seen).set_configs.is_empty(),
        "unknown model skipped, effort already current"
    );
}

#[test]
fn applying_saved_values_does_not_save_again() {
    let f = fx(cfg_script());
    saved(&f, Some("opus"), None);
    ready(&f);
    assert!(lock(&f.sink.settings).is_empty());
}

fn settle() {
    std::thread::sleep(Duration::from_millis(300));
}
fn high(pct: u64) -> Script {
    Script {
        usage: vec![json!({"used": pct * 2000, "size": 200000})],
        ..Script::default()
    }
}
fn prompts_sent(f: &Fx) -> usize {
    lock(&f.fake.seen)
        .methods
        .iter()
        .filter(|m| *m == "session/prompt")
        .count()
}

#[test]
fn auto_compact_sends_compact_when_context_reaches_the_threshold() {
    let f = fx(high(90));
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("compact sent", || prompt_texts(&f) == ["hi", "/compact"]);
}

#[test]
fn codex_tab_is_never_auto_compacted() {
    let f = fx_codex(high(95));
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    wait_for("context seen", || {
        lock(&f.core.store)
            .agent(&AgentId(f.id.clone()))
            .and_then(|a| a.context_pct)
            .is_some_and(|p| p >= 90)
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(prompt_texts(&f), ["hi"]);
}

#[test]
fn no_auto_compact_one_below_threshold() {
    let f = fx(high(89));
    ready(&f);
    settle();
    assert_eq!(prompt_texts(&f), ["hi"]);
}

#[test]
fn no_auto_compact_when_disabled() {
    let f = fx(high(95));
    f.core
        .update_settings(hmux_core::settings::Settings {
            auto_compact: false,
            ..f.core.settings()
        })
        .unwrap();
    ready(&f);
    settle();
    assert_eq!(prompts_sent(&f), 1);
}

#[test]
fn no_auto_compact_with_unknown_context() {
    let f = fx(Script::default());
    ready(&f);
    settle();
    assert_eq!(prompts_sent(&f), 1);
}

#[test]
fn auto_compact_never_runs_twice_in_a_row() {
    let f = fx(high(95));
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("compact sent", || prompt_texts(&f) == ["hi", "/compact"]);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(
        prompts_sent(&f),
        2,
        "context still high after the compact: no third turn"
    );
}

#[test]
fn a_held_turn_is_not_auto_compacted() {
    let f = fx(high(95));
    f.rt.hold_auto_compact(&f.id);
    ready(&f);
    settle();
    assert_eq!(prompts_sent(&f), 1);
}

#[test]
fn a_queued_message_goes_before_auto_compact() {
    let f = fx(Script {
        permission: true,
        usage: vec![json!({"used": 190000, "size": 200000})],
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("permission", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    f.rt.prompt(&f.id, "second").unwrap();
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    f.rt.answer_permission(&f.id, &request_id, "allow-once")
        .unwrap();
    wait_for("second sent", || {
        prompt_texts(&f).starts_with(&["first".to_string(), "second".to_string()])
    });
}

#[test]
fn saved_effort_is_checked_against_the_options_after_the_model_switch() {
    let effort = |levels: &[&str]| {
        json!({"id": "effort", "name": "Effort", "category": "thought_level", "type": "select", "currentValue": "medium",
               "options": levels.iter().map(|l| json!({"value": l, "name": l})).collect::<Vec<_>>()})
    };
    let model = json!({"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "default",
                       "options": [{"value": "default", "name": "Default"}, {"value": "opus", "name": "Opus"}]});
    let f = fx(Script {
        config: vec![model.clone(), effort(&["low", "medium"])],
        after_model: vec![model, effort(&["low", "medium", "xhigh"])],
        ..Script::default()
    });
    saved(&f, Some("opus"), Some("xhigh"));
    ready(&f);
    let values: Vec<_> = lock(&f.fake.seen)
        .set_configs
        .iter()
        .map(|c| c["value"].clone())
        .collect();
    assert_eq!(
        values,
        [json!("opus"), json!("xhigh")],
        "effort offered only by the new model is still applied"
    );
}

#[test]
fn the_first_prompt_waits_for_the_saved_config_to_be_applied() {
    let f = fx(Script {
        config_delay_ms: 400,
        ..cfg_script()
    });
    saved(&f, Some("opus"), None);
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("model request sent", || {
        !lock(&f.fake.seen).set_configs.is_empty()
    });
    assert_eq!(
        f.rt.state(&f.id),
        AcpTabState::Starting,
        "not ready while the model is being set"
    );
    assert!(
        prompt_texts(&f).is_empty(),
        "prompt held back: {:?}",
        prompt_texts(&f)
    );
    wait_for("prompt sent after", || prompt_texts(&f) == ["hi"]);
}

#[test]
fn a_refused_saved_value_does_not_stop_the_tab_or_show_a_picker_error() {
    let f = fx(Script {
        config_error: Some("nope".into()),
        ..cfg_script()
    });
    saved(&f, Some("opus"), None);
    ready(&f);
    assert!(lock(&f.sink.config_errors).is_empty());
    assert_eq!(
        f.core.settings().default_model.as_deref(),
        Some("opus"),
        "left as saved"
    );
}

#[test]
fn auto_compact_does_not_repeat_every_other_turn_while_context_stays_high() {
    let f = fx(high(95));
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("compact sent", || prompt_texts(&f) == ["hi", "/compact"]);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.prompt(&f.id, "again").unwrap();
    wait_for("again sent", || {
        prompt_texts(&f).contains(&"again".to_string())
    });
    wait_for("ready 2", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(
        prompts_sent(&f),
        3,
        "still above the threshold, but it already tried: {:?}",
        prompt_texts(&f)
    );
}

// ---- subagents ----

use super::notes::{Origin, CLIP};
use super::subagents::SpawnedSub;

fn sub_script() -> Script {
    Script {
        config: vec![
            json!({"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "default",
                   "options": [{"value": "default", "name": "Manual"}, {"value": "bypassPermissions", "name": "Bypass"}]}),
            json!({"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "default",
                   "options": [{"value": "default", "name": "Default"}, {"value": "opus", "name": "Opus"}]}),
            json!({"id": "effort", "name": "Effort", "category": "thought_level", "type": "select", "currentValue": "medium",
                   "options": [{"value": "low", "name": "Low"}, {"value": "medium", "name": "Medium"}]}),
        ],
        ..Script::default()
    }
}

fn spawn(f: &Fx, name: &str, prompt: &str) -> SpawnedSub {
    f.rt.spawn_subagent(&f.id, Some(name), prompt, None)
        .unwrap()
}

fn sub_ready(f: &Fx, s: &SpawnedSub) {
    wait_for("subagent ready", || {
        f.rt.state(&s.id) == AcpTabState::Ready && !f.rt.blocks(&s.id, 0).is_empty()
    });
}

#[test]
fn spawn_subagent_starts_a_session_and_runs_the_prompt_as_lead_origin() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    assert_eq!(s.name, "tests");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    assert_eq!(f.rt.subagents(&f.id)[0].origin_running, Some(Origin::Lead));
    {
        let store = lock(&f.core.store);
        let parent = store
            .agent(&AgentId(s.id.clone()))
            .unwrap()
            .acp
            .as_ref()
            .unwrap()
            .parent_id
            .clone();
        assert_eq!(parent.as_deref(), Some(f.id.as_str()));
    }
    let seen = lock(&f.fake.seen);
    let p = seen.session_params.as_ref().unwrap();
    assert_eq!(p["mcpServers"], json!([]));
    let opts = &p["_meta"]["claudeCode"]["options"];
    assert_eq!(opts["settingSources"], json!([]));
    for t in [
        "Agent",
        "Task",
        "Workflow",
        "SendMessage",
        "TeamCreate",
        "TeamDelete",
    ] {
        assert!(
            opts["disallowedTools"]
                .as_array()
                .unwrap()
                .contains(&json!(t)),
            "{t} not disabled: {opts}"
        );
    }
}

#[test]
fn subagent_copies_leads_current_mode_model_and_effort() {
    let f = fx(sub_script());
    ready(&f);
    f.rt.set_config(&f.id, "model", "opus", true).unwrap();
    f.rt.set_config(&f.id, "mode", "bypassPermissions", true)
        .unwrap();
    wait_for("lead picks", || {
        let c = f.rt.config(&f.id);
        c.iter().any(|o| o.id == "model" && o.current == "opus")
            && c.iter()
                .any(|o| o.id == "mode" && o.current == "bypassPermissions")
    });
    // The saved defaults say otherwise: the copy comes from the lead tab.
    f.core
        .update_settings(hmux_core::settings::Settings {
            claude_mode: "default".into(),
            default_model: None,
            ..f.core.settings()
        })
        .unwrap();
    let s = spawn(&f, "tests", "go");
    sub_ready(&f, &s);
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.set_mode,
        Some(json!({"sessionId": "sess-1", "modeId": "bypassPermissions"}))
    );
    let model_sets = seen
        .set_configs
        .iter()
        .filter(|c| c["configId"] == "model" && c["value"] == "opus")
        .count();
    assert_eq!(
        model_sets, 2,
        "once for the lead's own pick, once for the subagent: {:?}",
        seen.set_configs
    );
}

#[test]
fn a_pick_in_a_subagent_tab_does_not_change_the_saved_defaults() {
    let f = fx(sub_script());
    let s = spawn(&f, "tests", "go");
    sub_ready(&f, &s);
    let before = f.core.settings();
    f.rt.set_config(&s.id, "effort", "low", true).unwrap();
    wait_for("effort low", || {
        f.rt.config(&s.id)
            .iter()
            .any(|o| o.id == "effort" && o.current == "low")
    });
    f.rt.set_config(&s.id, "mode", "bypassPermissions", true)
        .unwrap();
    wait_for("mode bypass", || {
        f.rt.config(&s.id)
            .iter()
            .any(|o| o.id == "mode" && o.current == "bypassPermissions")
    });
    assert_eq!(f.core.settings(), before);
    assert!(lock(&f.sink.settings).is_empty());
}

#[test]
fn wait_subagent_returns_final_message_clipped() {
    let f = fx(Script {
        reply: Some("x".repeat(6000)),
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    let r = f.rt.wait_subagent(&f.id, "tests").unwrap();
    assert!(r.chars().count() <= CLIP + 16, "{}", r.chars().count());
    assert!(r.ends_with("…clipped"));
    sub_ready(&f, &s);
    // Idle now: a later wait returns the last reply at once.
    assert_eq!(f.rt.wait_subagent(&f.id, &s.id).unwrap(), r);
}

#[test]
fn wait_subagent_errors_when_adapter_crashes() {
    let f = fx(Script {
        crash_with: Some("boom".into()),
        ..Script::default()
    });
    spawn(&f, "tests", "go");
    assert_eq!(
        f.rt.wait_subagent(&f.id, "tests"),
        Err(AcpError::SubagentCrashed)
    );
}

#[test]
fn message_subagent_unknown_removed_and_ambiguous_errors() {
    let f = fx(Script::default());
    assert_eq!(
        f.rt.message_subagent(&f.id, "nope", "x"),
        Err(AcpError::UnknownAgent)
    );
    assert_eq!(
        f.rt.wait_subagent(&f.id, "nope"),
        Err(AcpError::UnknownAgent)
    );
    let a = spawn(&f, "tests", "go");
    spawn(&f, "Tests", "go");
    assert_eq!(
        f.rt.message_subagent(&f.id, "TESTS", "x"),
        Err(AcpError::AmbiguousSubagent)
    );
    assert!(
        f.rt.message_subagent(&f.id, "tests", "x").is_ok(),
        "an exact name wins"
    );
    f.rt.remove_subagent(&f.id, &a.id).unwrap();
    assert_eq!(
        f.rt.message_subagent(&f.id, &a.id, "x"),
        Err(AcpError::UnknownAgent)
    );
}

#[test]
fn owner_prompt_in_subagent_tab_sets_owner_origin() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    f.rt.cancel(&s.id);
    wait_for("ready", || f.rt.state(&s.id) == AcpTabState::Ready);
    f.rt.prompt(&s.id, "hey").unwrap();
    wait_for("running again", || {
        f.rt.state(&s.id) == AcpTabState::Running
    });
    assert_eq!(f.rt.subagents(&f.id)[0].origin_running, Some(Origin::Owner));
}

#[test]
fn cancel_lead_cancels_foreground_wait_but_not_background_subagent() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let a = spawn(&f, "fg", "go");
    let b = spawn(&f, "bg", "go");
    wait_for("both running", || {
        f.rt.state(&a.id) == AcpTabState::Running && f.rt.state(&b.id) == AcpTabState::Running
    });
    let rt = f.rt.clone();
    let lead = f.id.clone();
    let waiter = std::thread::spawn(move || rt.wait_subagent(&lead, "fg"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    f.rt.cancel(&f.id);
    assert_eq!(waiter.join().unwrap(), Err(AcpError::Cancelled));
    wait_for("fg cancelled", || f.rt.state(&a.id) == AcpTabState::Ready);
    assert_eq!(
        f.rt.state(&b.id),
        AcpTabState::Running,
        "background subagent keeps running"
    );
    let cancels = lock(&f.fake.seen)
        .methods
        .iter()
        .filter(|m| *m == "session/cancel")
        .count();
    assert_eq!(cancels, 1);
}

#[test]
fn stop_keeps_session_remove_deletes_agent() {
    let f = fx(Script::default());
    let s = spawn(&f, "tests", "go");
    sub_ready(&f, &s);
    f.rt.stop(&s.id);
    assert_eq!(f.rt.state(&s.id), AcpTabState::NotStarted);
    {
        let store = lock(&f.core.store);
        let a = store.agent(&AgentId(s.id.clone())).expect("kept");
        assert_eq!(
            a.acp.as_ref().unwrap().session_id.as_deref(),
            Some("sess-1")
        );
    }
    f.rt.remove_subagent(&f.id, "tests").unwrap();
    assert!(lock(&f.core.store).agent(&AgentId(s.id.clone())).is_none());
    assert!(lock(&f.rt.0.tabs).get(&s.id).is_none());
}

#[test]
fn removing_the_lead_tab_ends_its_subagents() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    f.rt.forget(&f.id);
    assert!(lock(&f.rt.0.tabs).get(&s.id).is_none());
    assert!(f.fake.killed.load(Ordering::SeqCst));
}

// ---- status roll-up ----

use super::subagents::{rollup, Phase};

#[test]
fn rollup_table() {
    assert_eq!(rollup(false, false, &[]), None);
    assert_eq!(rollup(false, false, &[Phase::Busy]), Some(Status::Running));
    assert_eq!(
        rollup(false, false, &[Phase::Busy, Phase::Permission]),
        Some(Status::NeedsYou)
    );
    assert_eq!(rollup(true, false, &[Phase::Busy]), Some(Status::Running));
    assert_eq!(
        rollup(true, true, &[Phase::Permission]),
        None,
        "the lead's own card wins"
    );
}

#[test]
fn lead_status_is_running_while_a_sub_runs() {
    let f = fx(Script {
        sub_hang: true,
        ..Script::default()
    });
    assert_eq!(status(&f), Status::Idle);
    let s = spawn(&f, "tests", "go");
    wait_for("lead running", || status(&f) == Status::Running);
    wait_for("sub running", || f.rt.state(&s.id) == AcpTabState::Running);
    f.rt.cancel(&s.id);
    // The stopped subagent owes the lead a report, so the lead takes a turn and then settles.
    wait_for("lead settled", || status(&f) != Status::Running);
}

#[test]
fn sub_permission_shows_needs_you_on_lead_and_names_the_sub() {
    let f = fx(Script {
        sub_permission: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("sub card", || {
        matches!(f.rt.state(&s.id), AcpTabState::Permission { .. })
    });
    wait_for("lead needs you", || status(&f) == Status::NeedsYou);
    wait_for("sub banner", || {
        lock(&f.banners.0).iter().any(|b| b.contains("tests"))
    });
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&s.id) else {
        panic!()
    };
    f.rt.answer_permission(&s.id, &request_id, "allow-once")
        .unwrap();
    wait_for("sub done", || f.rt.state(&s.id) == AcpTabState::Ready);
    // The subagent's finished turn wakes the lead; once that turn ends it is done.
    wait_for("lead settled", || status(&f) == Status::Done);
}

#[test]
fn finished_banner_waits_for_last_subagent() {
    let f = fx(Script {
        sub_hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("sub running", || f.rt.state(&s.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("lead replied", || {
        f.rt.last_reply(&f.id).as_deref() == Some("hello")
            && f.rt.state(&f.id) == AcpTabState::Ready
    });
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(
        status(&f),
        Status::Running,
        "the lead is not done while its subagent runs"
    );
    assert!(
        lock(&f.banners.0).iter().all(|b| !b.contains("Claude")),
        "no Finished banner for the lead yet: {:?}",
        lock(&f.banners.0)
    );
    f.rt.cancel(&s.id);
    wait_for("lead done", || status(&f) == Status::Done);
    wait_for("lead banner", || {
        lock(&f.banners.0).iter().any(|b| b.contains("Claude"))
    });
}

#[test]
fn plain_claude_tab_status_unchanged() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("done", || status(&f) == Status::Done);
    wait_for("banner", || lock(&f.banners.0).len() == 1);
    assert!(lock(&f.sink.sub_events).is_empty());
}

// ---- lead awareness ----

use hmux_core::notes_model::NoteKind;

fn last_prompt_text(f: &Fx) -> String {
    lock(&f.fake.seen)
        .last_prompt
        .as_ref()
        .and_then(|p| p[0]["text"].as_str().map(str::to_string))
        .unwrap_or_default()
}

fn prompt_count(f: &Fx) -> usize {
    lock(&f.fake.seen)
        .methods
        .iter()
        .filter(|m| *m == "session/prompt")
        .count()
}

fn pending_notes(f: &Fx) -> Vec<NoteKind> {
    lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .pending_notes
        .clone()
}

fn set_pending(f: &Fx, notes: Vec<NoteKind>, wakes: Vec<String>) {
    let mut store = lock(&f.core.store);
    let info = store
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap();
    info.pending_notes = notes;
    info.pending_wakes = wakes;
    store.save().unwrap();
}

#[test]
fn owner_message_to_sub_reaches_leads_next_ordinary_prompt() {
    let f = fx(Script::default());
    let s = spawn(&f, "tests", "go");
    sub_ready(&f, &s);
    wait_for("lead woken by the lead-origin finish", || {
        prompt_count(&f) >= 2
    });
    wait_for("lead idle", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.prompt(&s.id, "skip the integration suite").unwrap();
    wait_for("owner turn done", || {
        f.rt.subagents(&f.id)[0].origin_running.is_none() && f.rt.blocks(&s.id, 0).len() >= 4
    });
    assert_eq!(
        pending_notes(&f).len(),
        2,
        "the owner's message and the subagent's reply"
    );
    f.rt.prompt(&f.id, "continue").unwrap();
    wait_for("note delivered", || {
        last_prompt_text(&f).contains("continue")
    });
    let sent = last_prompt_text(&f);
    assert!(
        sent.contains(r#"[The user told subagent "tests": skip the integration suite]"#),
        "{sent}"
    );
    assert!(
        sent.contains(r#"[Subagent "tests" replied: hello]"#),
        "{sent}"
    );
    assert!(pending_notes(&f).is_empty());
    // The lead's own chat shows the notes as note blocks, not as the owner's words.
    let kinds: Vec<_> =
        f.rt.blocks(&f.id, 0)
            .iter()
            .map(|b| matches!(b.block, Block::Note { .. }))
            .collect();
    assert!(kinds.iter().filter(|n| **n).count() >= 2, "{kinds:?}");
}

#[test]
fn note_is_not_prepended_to_compact_or_handoff_turns() {
    let f = fx(Script::default());
    ready(&f);
    set_pending(
        &f,
        vec![NoteKind::OwnerToSub {
            sub: "a".into(),
            text: "b".into(),
        }],
        vec![],
    );
    f.rt.prompt(&f.id, "/compact").unwrap();
    wait_for("compact sent", || {
        prompt_count(&f) == 2 && f.rt.state(&f.id) == AcpTabState::Ready
    });
    assert_eq!(last_prompt_text(&f), "/compact");
    f.rt.hold_auto_compact(&f.id);
    f.rt.prompt(&f.id, "write the handoff brief").unwrap();
    wait_for("brief sent", || {
        prompt_count(&f) == 3 && f.rt.state(&f.id) == AcpTabState::Ready
    });
    assert_eq!(last_prompt_text(&f), "write the handoff brief");
    assert_eq!(
        pending_notes(&f).len(),
        1,
        "still waiting for an ordinary turn"
    );
}

#[test]
fn tool_result_carries_pending_notes_for_a_busy_lead() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "work").unwrap();
    wait_for("lead busy", || f.rt.state(&f.id) == AcpTabState::Running);
    set_pending(
        &f,
        vec![NoteKind::OwnerToSub {
            sub: "tests".into(),
            text: "skip it".into(),
        }],
        vec![],
    );
    let out = f.rt.take_pending_notes(&f.id);
    assert!(
        out.contains(r#"[The user told subagent "tests": skip it]"#),
        "{out}"
    );
    assert_eq!(f.rt.take_pending_notes(&f.id), "");
    assert!(pending_notes(&f).is_empty());
}

#[test]
fn notes_and_wakes_survive_a_restart_and_deliver_once() {
    let f = fx(Script::default());
    set_pending(
        &f,
        vec![NoteKind::OwnerToSub {
            sub: "tests".into(),
            text: "skip it".into(),
        }],
        vec![r#"<hmux-note>[Subagent "tests" replied: all green]</hmux-note>"#.into()],
    );
    let disk = Store::load(&f.core.paths.store).unwrap();
    let info = disk
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .clone()
        .unwrap();
    assert_eq!(
        (info.pending_notes.len(), info.pending_wakes.len()),
        (1, 1),
        "persisted"
    );
    f.rt.deliver_pending_all();
    wait_for("wake prompt sent", || {
        prompt_count(&f) == 1 && f.rt.state(&f.id) == AcpTabState::Ready
    });
    let sent = last_prompt_text(&f);
    assert!(
        sent.contains("all green") && sent.contains("skip it"),
        "{sent}"
    );
    f.rt.deliver_pending_all();
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(prompt_count(&f), 1, "delivered once");
    let info = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .clone()
        .unwrap();
    assert!(info.pending_wakes.is_empty() && info.pending_notes.is_empty());
}

#[test]
fn lead_origin_finish_wakes_idle_lead_owner_origin_does_not() {
    let f = fx(Script::default());
    let s = spawn(&f, "tests", "go");
    wait_for("lead woken", || {
        prompt_count(&f) == 2 && f.rt.state(&f.id) == AcpTabState::Ready
    });
    assert!(
        last_prompt_text(&f).contains(r#"[Subagent "tests" replied: hello]"#),
        "{}",
        last_prompt_text(&f)
    );
    f.rt.prompt(&s.id, "more").unwrap();
    wait_for("owner turn done", || {
        prompt_count(&f) == 3 && f.rt.state(&s.id) == AcpTabState::Ready
    });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        prompt_count(&f),
        3,
        "an owner-started turn does not wake the lead"
    );
    assert_eq!(pending_notes(&f).len(), 2);
}

#[test]
fn wake_with_starts_one_turn_when_idle_and_after_a_running_one() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("idle", || {
        prompt_count(&f) == 1 && f.rt.state(&f.id) == AcpTabState::Ready
    });
    f.rt.wake_with(&f.id, "Your wait is over.");
    wait_for("woken", || {
        prompt_count(&f) == 2 && f.rt.state(&f.id) == AcpTabState::Ready
    });
    let note = "<hmux-note>[hmux, not the user: Your wait is over.]</hmux-note>";
    assert_eq!(last_prompt_text(&f), note);

    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("running", || prompt_count(&f) == 1);
    f.rt.wake_with(&f.id, "Your wait is over.");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(prompt_count(&f), 1, "not into a running turn");
    f.rt.cancel(&f.id);
    wait_for("woken", || prompt_count(&f) == 2);
    assert_eq!(last_prompt_text(&f), note);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(prompt_count(&f), 2, "once");
}

#[test]
fn a_lead_blocked_in_wait_is_not_woken() {
    let f = fx(Script::default());
    let s = spawn(&f, "tests", "go");
    assert_eq!(f.rt.wait_subagent(&f.id, "tests").unwrap(), "hello");
    sub_ready(&f, &s);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        prompt_count(&f),
        1,
        "only the subagent's own prompt: the result came back through the tool"
    );
}

#[test]
fn rollover_carries_pending_notes_into_the_seed_brief() {
    let f = fx(Script::default());
    ready(&f);
    set_pending(
        &f,
        vec![NoteKind::OwnerToSub {
            sub: "tests".into(),
            text: "skip it".into(),
        }],
        vec![],
    );
    f.rt.rollover(&f.id, "the brief").unwrap();
    wait_for("seed sent", || prompt_count(&f) == 2);
    let sent = last_prompt_text(&f);
    assert!(
        sent.contains("the brief") && sent.contains("skip it") && !sent.contains("<hmux-note>"),
        "{sent}"
    );
    assert!(pending_notes(&f).is_empty());
}

// ---- hmux MCP server (requests from `hmux-hook mcp`) ----

use hmux_core::ipc::{Request, Response, PROTOCOL_VERSION};

fn mcp_req(lead: &str, op: &str, token: &str, args: Value) -> Request {
    let mut args = args;
    args["token"] = json!(token);
    Request {
        v: PROTOCOL_VERSION,
        id: 1,
        agent_id: lead.into(),
        op: format!("acp.{op}"),
        args,
        pane: None,
        session_id: None,
    }
}

fn mcp_text(r: &Response) -> String {
    assert!(r.ok, "{:?}", r.error);
    r.data.as_ref().unwrap()["text"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn wrong_token_is_rejected() {
    let f = fx(Script::default());
    let tok = f.rt.issue_token(&f.id);
    let bad = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "spawn_agent", "nope", json!({"prompt": "go"})),
    )
    .unwrap();
    assert!(!bad.ok);
    assert_eq!(bad.error.unwrap().code, "unauthorized");
    assert!(f.rt.subagents(&f.id).is_empty(), "nothing was spawned");
    let none = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "spawn_agent", "", json!({"prompt": "go"})),
    )
    .unwrap();
    assert_eq!(none.error.unwrap().code, "unauthorized");
    assert!(
        super::mcp::handle(
            &f.rt,
            &mcp_req(
                &f.id,
                "spawn_agent",
                &tok,
                json!({"prompt": "go", "background": true})
            )
        )
        .unwrap()
        .ok
    );
}

#[test]
fn reconnected_lead_without_a_recoverable_token_gets_the_restart_message() {
    let f = fx(Script::default());
    let _h = attach(&f, vec![(f.id.clone(), vec![LIVE.into()])]);
    assert_eq!(f.rt.reconnect_all(), 1);
    let bad = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "spawn_agent", "stale-token", json!({"prompt": "go"})),
    )
    .unwrap();
    let e = bad.error.unwrap();
    assert_eq!(e.code, "unauthorized");
    assert_eq!(
        e.message,
        "hmux restarted; restart this tab to use subagents again"
    );
}

#[test]
fn restart_clears_it() {
    let f = fx(Script::default());
    let _h = attach(&f, vec![(f.id.clone(), vec![LIVE.into()])]);
    assert_eq!(f.rt.reconnect_all(), 1);
    f.rt.reload(&f.id);
    let bad = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "spawn_agent", "stale-token", json!({"prompt": "go"})),
    )
    .unwrap();
    assert_eq!(
        bad.error.unwrap().message,
        "not this Claude tab's subagent tools"
    );
    let tok = f.rt.issue_token(&f.id);
    assert!(
        super::mcp::handle(
            &f.rt,
            &mcp_req(
                &f.id,
                "spawn_agent",
                &tok,
                json!({"prompt": "go", "background": true})
            )
        )
        .unwrap()
        .ok
    );
}

#[test]
fn unreconnected_busy_tabs_are_idled_after_reconnect() {
    let f = fx(Script::default());
    {
        let mut st = lock(&f.core.store);
        st.agent_mut(&AgentId(f.id.clone())).unwrap().status = Status::Running;
    }
    let _h = attach(&f, vec![]);
    assert_eq!(f.rt.reconnect_all(), 0);
    f.rt.idle_unreconnected();
    assert_eq!(status(&f), Status::Idle);
}

#[test]
fn reconnected_tab_keeps_its_status_when_idling_the_rest() {
    let f = fx(Script::default());
    let _h = attach(
        &f,
        vec![(f.id.clone(), vec![sent(prompt_req(3, "work")), LIVE.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    f.rt.idle_unreconnected();
    assert_eq!(status(&f), Status::Running);
}

#[test]
fn other_ops_are_not_ours() {
    let f = fx(Script::default());
    let r = Request {
        v: PROTOCOL_VERSION,
        id: 1,
        agent_id: f.id.clone(),
        op: "term.ls".into(),
        args: json!({}),
        pane: None,
        session_id: None,
    };
    assert!(super::mcp::handle(&f.rt, &r).is_none());
}

#[test]
fn token_only_reaches_its_own_leads_subagents() {
    let f = fx(Script::default());
    let lead2 = {
        let mut store = lock(&f.core.store);
        let ws = store
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .workspace_id
            .clone();
        store.add_acp_agent(&ws, Some("Other"), "claude").unwrap().0
    };
    let tok1 = f.rt.issue_token(&f.id);
    let _tok2 = f.rt.issue_token(&lead2);
    f.rt.spawn_subagent(&lead2, Some("theirs"), "go", None)
        .unwrap();
    // Lead 1's token cannot speak as lead 2, nor name lead 2's subagent.
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&lead2, "wait_agent", &tok1, json!({"agent": "theirs"})),
    )
    .unwrap();
    assert_eq!(r.error.unwrap().code, "unauthorized");
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "wait_agent", &tok1, json!({"agent": "theirs"})),
    )
    .unwrap();
    assert_eq!(r.error.unwrap().code, "unknown_agent");
}

#[test]
fn foreground_spawn_returns_final_message() {
    let f = fx(Script::default());
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "spawn_agent",
            &tok,
            json!({"prompt": "go", "name": "tests", "background": false}),
        ),
    )
    .unwrap();
    assert_eq!(mcp_text(&r), "hello");
    assert_eq!(f.rt.subagents(&f.id)[0].name, "tests");
}

#[test]
fn spawn_defaults_to_background_so_the_lead_stays_free() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let tok = f.rt.issue_token(&f.id);
    let t = Instant::now();
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "spawn_agent",
            &tok,
            json!({"prompt": "go", "name": "tests"}),
        ),
    )
    .unwrap();
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "it must not wait for the subagent"
    );
    assert!(
        mcp_text(&r).starts_with("Started subagent"),
        "{}",
        mcp_text(&r)
    );
}

#[test]
fn background_spawn_returns_immediately() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let tok = f.rt.issue_token(&f.id);
    let t = Instant::now();
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "spawn_agent",
            &tok,
            json!({"prompt": "go", "name": "tests", "background": true}),
        ),
    )
    .unwrap();
    assert!(t.elapsed() < Duration::from_secs(2));
    assert!(mcp_text(&r).contains("tests"), "{}", mcp_text(&r));
    wait_for("running", || {
        f.rt.subagents(&f.id)[0].state == AcpTabState::Running
    });
}

#[test]
fn message_and_wait_round_trip() {
    let f = fx(Script::default());
    let tok = f.rt.issue_token(&f.id);
    super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "spawn_agent",
            &tok,
            json!({"prompt": "go", "name": "tests"}),
        ),
    )
    .unwrap();
    let m = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "message_agent",
            &tok,
            json!({"agent": "tests", "text": "again"}),
        ),
    )
    .unwrap();
    assert!(m.ok);
    let w = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "wait_agent", &tok, json!({"agent": "tests"})),
    )
    .unwrap();
    assert_eq!(mcp_text(&w), "hello");
    let missing = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "wait_agent", &tok, json!({"agent": "nobody"})),
    )
    .unwrap();
    assert_eq!(missing.error.unwrap().code, "unknown_agent");
}

#[test]
fn tool_result_includes_pending_notes() {
    let f = fx(Script::default());
    let tok = f.rt.issue_token(&f.id);
    super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "spawn_agent",
            &tok,
            json!({"prompt": "go", "name": "tests"}),
        ),
    )
    .unwrap();
    set_pending(
        &f,
        vec![NoteKind::OwnerToSub {
            sub: "tests".into(),
            text: "skip it".into(),
        }],
        vec![],
    );
    let w = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "wait_agent", &tok, json!({"agent": "tests"})),
    )
    .unwrap();
    let text = mcp_text(&w);
    assert!(
        text.starts_with("hello") && text.contains(r#"[The user told subagent "tests": skip it]"#),
        "{text}"
    );
    assert!(pending_notes(&f).is_empty());
}

#[test]
fn lead_session_new_and_load_pass_the_hmux_mcp_server() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.enable_mcp("/tmp/h.sock".into(), "/opt/hmux-hook".into());
    ready(&f);
    let first = lock(&f.fake.seen).session_params.clone().unwrap();
    let srv = &first["mcpServers"][0];
    assert_eq!(srv["name"], "hmux");
    assert_eq!(srv["command"], "/opt/hmux-hook");
    assert_eq!(srv["args"], json!(["mcp"]));
    let env: std::collections::HashMap<String, String> = srv["env"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["name"].as_str().unwrap().into(),
                e["value"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(env["HMUX_SOCKET"], "/tmp/h.sock");
    assert_eq!(env["HMUX_AGENT_ID"], f.id);
    assert!(!env["HMUX_MCP_TOKEN"].is_empty());
    let opts = &first["_meta"]["claudeCode"]["options"];
    assert_eq!(opts["allowedTools"], json!(["mcp__hmux__*"]));
    // A lead uses hmux's subagent tabs: Claude's own agent and workflow tools are off.
    for t in ["Agent", "Workflow"] {
        assert!(
            opts["disallowedTools"]
                .as_array()
                .unwrap()
                .contains(&json!(t)),
            "{t} not disabled: {opts}"
        );
    }
    // After a restart the stored session is loaded with a fresh server entry.
    f.rt.reload(&f.id);
    wait_for("reloaded", || {
        lock(&f.fake.seen).all_session_params.len() == 2 && f.rt.state(&f.id) == AcpTabState::Ready
    });
    let second = lock(&f.fake.seen).all_session_params[1].clone();
    assert_eq!(second["mcpServers"][0]["name"], "hmux");
    let tok2: String = second["mcpServers"][0]["env"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "HMUX_MCP_TOKEN")
        .unwrap()["value"]
        .as_str()
        .unwrap()
        .into();
    assert_ne!(
        tok2, env["HMUX_MCP_TOKEN"],
        "a new session gets a new token"
    );
    assert_eq!(
        second["_meta"]["claudeCode"]["options"]["allowedTools"],
        json!(["mcp__hmux__*"])
    );
}

#[test]
fn without_mcp_a_lead_session_is_what_it_was() {
    let f = fx(Script::default());
    ready(&f);
    let p = lock(&f.fake.seen).session_params.clone().unwrap();
    assert_eq!(p["mcpServers"], json!([]));
    assert!(p["_meta"]["claudeCode"]["options"]
        .get("disallowedTools")
        .is_none());
}

#[test]
fn forgetting_a_busy_subagent_lets_the_lead_settle() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("lead running", || status(&f) == Status::Running);
    wait_for("sub running", || f.rt.state(&s.id) == AcpTabState::Running);
    f.rt.forget(&s.id);
    wait_for("lead idle again", || status(&f) == Status::Idle);
}

// ---- review fixes ----

fn in_thread<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> std::sync::mpsc::Receiver<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx
}

#[test]
fn lead_stays_running_when_its_subagent_finishes_mid_turn() {
    let f = fx(Script {
        lead_hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "work").unwrap();
    wait_for("lead running", || f.rt.state(&f.id) == AcpTabState::Running);
    let s = spawn(&f, "tests", "go");
    sub_ready(&f, &s);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        status(&f),
        Status::Running,
        "the lead's own turn is still going"
    );
}

#[test]
fn one_finished_banner_when_a_background_subagent_ends_after_the_leads_turn() {
    let f = fx(Script {
        sub_delay_ms: 300,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("lead turn done", || {
        f.rt.last_reply(&f.id).as_deref() == Some("hello")
            && f.rt.state(&f.id) == AcpTabState::Ready
    });
    sub_ready(&f, &s);
    wait_for("wake turn", || {
        prompt_count(&f) == 3
            && f.rt.state(&f.id) == AcpTabState::Ready
            && status(&f) == Status::Done
    });
    std::thread::sleep(Duration::from_millis(250));
    let lead_banners = lock(&f.banners.0)
        .iter()
        .filter(|b| b.contains("Claude"))
        .count();
    assert_eq!(lead_banners, 1, "{:?}", lock(&f.banners.0));
}

#[test]
fn no_finished_for_the_lead_while_a_wake_is_still_owed() {
    // The lead's turns take a while; its subagents answer at once.
    let f = fx(Script {
        reply_delay_ms: 600,
        sub_delay_ms: 10,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "plan").unwrap();
    wait_for("lead running", || f.rt.state(&f.id) == AcpTabState::Running);
    let a = spawn(&f, "one", "go");
    let b = spawn(&f, "two", "go");
    sub_ready(&f, &a);
    sub_ready(&f, &b);
    // Both reported while the lead was busy: the reports wait for its turn to end.
    assert_eq!(lead_info(&f).pending_wakes.len(), 2);
    wait_for("wake turn done", || {
        prompt_count(&f) == 4
            && f.rt.state(&f.id) == AcpTabState::Ready
            && status(&f) == Status::Done
    });
    settle();
    let lead_banners = lock(&f.banners.0)
        .iter()
        .filter(|b| b.contains("Claude"))
        .count();
    assert_eq!(
        lead_banners,
        1,
        "one Finished, after the wake turn: {:?}",
        lock(&f.banners.0)
    );
    let dones = lock(&f.sink.statuses)
        .iter()
        .filter(|(a, s)| *a == f.id && *s == Status::Done)
        .count();
    assert_eq!(dones, 1, "the lead was not Done while a wake was owed");
}

fn awake(f: &Fx, now: u64) -> bool {
    crate::keep_awake::any_working_in(&f.core, Some(&f.rt), now)
}

#[cfg(target_os = "macos")]
const TWO_HOURS_MS: u64 = 2 * 60 * 60 * 1000;

#[cfg(target_os = "macos")]
#[test]
fn a_forgotten_dev_server_keeps_the_mac_awake_two_hours_only() {
    let f = fx(cfg_script());
    ready(&f);
    let (_file, dir) = bg_task(&f, "ka1");
    own_turn_ends(&f);
    assert_eq!(status(&f), Status::Running, "held for the command");
    let now = crate::app_state::now_ms();
    assert!(awake(&f, now));
    assert!(!awake(&f, now + TWO_HOURS_MS));
    // A turn Claude starts by itself is work, whatever the command's age.
    says(&f, "looking at the log");
    assert!(awake(&f, now + TWO_HOURS_MS));
    own_turn_ends(&f);
    assert!(!awake(&f, now + TWO_HOURS_MS));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_subagents_long_limit_wait_is_not_hidden_by_its_lead() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    wait_for("rolled up", || status(&f) == Status::Running);
    let now = crate::app_state::now_ms();
    assert!(awake(&f, now), "the subagent works");
    let reset = now / 1000 + 3 * 24 * 3600;
    lock(&f.core.limit_waits).insert(s.id.clone(), reset);
    assert!(!awake(&f, now), "the lead is at rest");
    // The lead's own turn only waits for that subagent.
    f.rt.prompt(&f.id, "wait for it").unwrap();
    wait_for("lead running", || f.rt.state(&f.id) == AcpTabState::Running);
    assert!(awake(&f, now), "the lead works");
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "tests"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    assert!(!awake(&f, now), "the lead only waits");
    f.rt.stop(&s.id);
    let _ = rx.recv_timeout(Duration::from_secs(3));
}

#[test]
fn stopping_a_subagent_the_lead_waits_on_errors_the_wait() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "tests"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    f.rt.stop(&s.id);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Err(AcpError::SubagentStopped)
    );
}

#[test]
fn a_stopped_subagent_is_idle_for_a_later_wait() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    f.rt.stop(&s.id);
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "tests"));
    assert!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap().is_ok(),
        "a stopped subagent is idle, not mid-turn"
    );
}

#[test]
fn stopping_the_lead_cancels_its_foreground_subagent_only() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let a = spawn(&f, "fg", "go");
    let b = spawn(&f, "bg", "go");
    wait_for("both running", || {
        f.rt.state(&a.id) == AcpTabState::Running && f.rt.state(&b.id) == AcpTabState::Running
    });
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "fg"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    f.rt.stop(&f.id);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Err(AcpError::Cancelled)
    );
    wait_for("fg cancelled", || f.rt.state(&a.id) == AcpTabState::Ready);
    assert_eq!(f.rt.state(&b.id), AcpTabState::Running);
}

#[test]
fn restarting_the_lead_does_not_swallow_a_foreground_result() {
    let f = fx(Script {
        sub_delay_ms: 300,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "tests"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    f.rt.reload(&f.id);
    sub_ready(&f, &s);
    assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok());
    wait_for("lead told", || prompt_count(&f) == 2);
    assert!(
        last_prompt_text(&f).contains(r#"[Subagent "tests" replied: hello]"#),
        "{}",
        last_prompt_text(&f)
    );
}

#[test]
fn a_wake_survives_a_failed_login() {
    let f = fx(Script {
        logged_out: true,
        ..Script::default()
    });
    set_pending(
        &f,
        vec![],
        vec![r#"<hmux-note>[Subagent "tests" replied: ok]</hmux-note>"#.into()],
    );
    f.rt.deliver_pending_all();
    wait_for("not logged in", || {
        f.rt.state(&f.id) == AcpTabState::NotLoggedIn
    });
    let wakes = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .pending_wakes
        .clone();
    assert_eq!(wakes.len(), 1, "still owed to the lead");
}

#[test]
fn a_background_subagent_that_crashes_is_reported_to_the_lead() {
    let f = fx(Script {
        crash_with: Some("boom".into()),
        ..Script::default()
    });
    spawn(&f, "tests", "go");
    wait_for("lead told", || prompt_count(&f) == 2);
    let sent = last_prompt_text(&f);
    assert!(sent.contains(r#"[Subagent "tests" failed:"#), "{sent}");
}

#[test]
fn removing_a_subagent_errors_a_wait_on_it() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "tests"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    f.rt.remove_subagent(&f.id, &s.id).unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Err(AcpError::UnknownAgent)
    );
}

#[test]
fn list_agents_shows_each_subagent_with_its_state() {
    let f = fx(Script {
        sub_hang: true,
        ..Script::default()
    });
    let tok = f.rt.issue_token(&f.id);
    let none = super::mcp::handle(&f.rt, &mcp_req(&f.id, "list_agents", &tok, json!({}))).unwrap();
    assert!(
        mcp_text(&none).contains("no subagents"),
        "{}",
        mcp_text(&none)
    );
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "list_agents", &tok, json!({}))).unwrap();
    let text = mcp_text(&r);
    assert!(
        text.contains("tests") && text.contains(&s.id) && text.contains("working"),
        "{text}"
    );
    f.rt.cancel(&s.id);
    wait_for("ready", || f.rt.state(&s.id) == AcpTabState::Ready);
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "list_agents", &tok, json!({}))).unwrap();
    assert!(mcp_text(&r).contains("idle"), "{}", mcp_text(&r));
}

#[test]
fn close_agent_removes_the_subagent_and_its_tab() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let tok = f.rt.issue_token(&f.id);
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "close_agent", &tok, json!({"agent": "tests"})),
    )
    .unwrap();
    assert!(mcp_text(&r).contains("Closed"), "{}", mcp_text(&r));
    assert!(f.rt.subagents(&f.id).is_empty());
    assert!(lock(&f.core.store).agent(&AgentId(s.id.clone())).is_none());
    assert!(f.fake.killed.load(Ordering::SeqCst), "its adapter is ended");
    let again = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "close_agent", &tok, json!({"agent": "tests"})),
    )
    .unwrap();
    assert_eq!(again.error.unwrap().code, "unknown_agent");
}

#[test]
fn a_spawned_subagent_is_told_its_lead_can_see_its_chat() {
    let f = fx(Script::default());
    let s = spawn(&f, "tests", "run the suite");
    sub_ready(&f, &s);
    let sent = lock(&f.fake.seen).prompt_texts[0].clone();
    assert!(sent.contains("run the suite"), "{sent}");
    assert!(sent.contains("started by another Claude session"), "{sent}");
    assert!(sent.contains("can see this conversation"), "{sent}");
    // Only the first turn carries it.
    f.rt.message_subagent(&f.id, "tests", "again").unwrap();
    wait_for("second prompt", || {
        lock(&f.fake.seen).prompt_texts.iter().any(|t| t == "again")
    });
}

#[test]
fn wait_agent_gives_up_after_its_timeout_so_the_lead_is_not_stuck() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let tok = f.rt.issue_token(&f.id);
    spawn(&f, "tests", "go");
    let t = Instant::now();
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "wait_agent",
            &tok,
            json!({"agent": "tests", "timeout_seconds": 0.3}),
        ),
    )
    .unwrap();
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    let text = mcp_text(&r);
    assert!(
        text.contains("still working") && text.contains("told when"),
        "{text}"
    );
    assert_eq!(
        f.rt.foreground_waits(&f.id),
        0,
        "no longer counted as waited on"
    );
}

#[test]
fn wait_agent_without_a_timeout_uses_a_bounded_default() {
    // Not waiting 30 s here: the default is read from the same constant the handler uses.
    const { assert!(super::mcp::DEFAULT_WAIT_SECS > 0 && super::mcp::DEFAULT_WAIT_SECS <= 120) };
}

#[test]
fn a_result_arriving_after_a_wait_timed_out_still_reaches_the_lead() {
    let f = fx(Script {
        sub_delay_ms: 600,
        ..Script::default()
    });
    let tok = f.rt.issue_token(&f.id);
    let s = spawn(&f, "tests", "go");
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "wait_agent",
            &tok,
            json!({"agent": "tests", "timeout_seconds": 0.2}),
        ),
    )
    .unwrap();
    assert!(mcp_text(&r).contains("still working"));
    sub_ready(&f, &s);
    // The fake records the method before the prompt's text: wait for the text itself.
    wait_for("lead told by a wake", || {
        prompt_count(&f) == 2
            && last_prompt_text(&f).contains(r#"[Subagent "tests" replied: hello]"#)
    });
}

fn blocked_lead() -> (
    Fx,
    SpawnedSub,
    std::sync::mpsc::Receiver<Result<String, AcpError>>,
) {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "work").unwrap();
    wait_for("lead running", || f.rt.state(&f.id) == AcpTabState::Running);
    let s = spawn(&f, "tests", "go");
    wait_for("sub running", || f.rt.state(&s.id) == AcpTabState::Running);
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "tests"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    (f, s, rx)
}

#[test]
fn typing_to_a_blocked_lead_releases_the_wait_without_cancelling_the_subagent() {
    let (f, s, rx) = blocked_lead();
    f.rt.prompt(&f.id, "how is it going").unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Err(AcpError::Released)
    );
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::Running,
        "the subagent keeps working"
    );
    assert_eq!(
        lock(&f.fake.seen)
            .methods
            .iter()
            .filter(|m| *m == "session/cancel")
            .count(),
        0
    );
    assert_eq!(
        f.rt.queue(&f.id).len(),
        1,
        "the owner's message waits for the lead's now-short turn"
    );
    assert_eq!(f.rt.foreground_waits(&f.id), 0);
}

#[test]
fn a_subagent_tab_message_does_not_release_the_lead() {
    let (f, s, _rx) = blocked_lead();
    f.rt.prompt(&s.id, "hey you").unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(f.rt.foreground_waits(&f.id), 1);
}

#[test]
fn send_now_on_a_blocked_lead_releases_instead_of_cancelling_the_subagent() {
    let (f, s, rx) = blocked_lead();
    f.rt.prompt(&f.id, "now please").unwrap();
    let id = f.rt.queue(&f.id)[0].id;
    f.rt.send_now(&f.id, id).unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Err(AcpError::Released)
    );
    assert_eq!(f.rt.state(&s.id), AcpTabState::Running, "not cancelled");
}

/// The wait's result goes down with the turn "send now" stops.
#[test]
fn send_now_on_a_blocked_lead_keeps_the_notes_it_was_owed() {
    let f = fx(Script {
        lead_hang: true,
        sub_hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "work").unwrap();
    wait_for("lead running", || f.rt.state(&f.id) == AcpTabState::Running);
    spawn(&f, "tests", "go");
    // Its own prompt must not come after the one looked at below.
    wait_for("the subagent's prompt", || prompt_count(&f) == 2);
    let tok = f.rt.current_token(&f.id);
    let req = mcp_req(&f.id, "wait_agent", &tok, json!({"agent": "tests"}));
    // Typed first, so that it is "send now" that ends the wait.
    f.rt.prompt(&f.id, "now please").unwrap();
    let rt = f.rt.clone();
    let rx = in_thread(move || super::mcp::handle(&rt, &req).unwrap());
    wait_for("foreground", || f.rt.foreground_waits(&f.id) == 1);
    let owed = NoteKind::OwnerRemoved { sub: "old".into() };
    set_pending(&f, vec![owed], vec![]);
    f.rt.send_now(&f.id, f.rt.queue(&f.id)[0].id).unwrap();
    let answer = rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(!mcp_text(&answer).contains("removed subagent"));
    wait_for("the message carries the note", || {
        let sent = last_prompt_text(&f);
        sent.contains("now please") && sent.contains(r#"[The user removed subagent "old".]"#)
    });
}

#[test]
fn a_subagent_finishing_after_a_release_wakes_the_lead_once() {
    let f = fx(Script {
        lead_hang: true,
        sub_delay_ms: 500,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "work").unwrap();
    wait_for("lead running", || f.rt.state(&f.id) == AcpTabState::Running);
    let s = spawn(&f, "tests", "go");
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "tests"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    f.rt.prompt(&f.id, "hello?").unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Err(AcpError::Released)
    );
    sub_ready(&f, &s);
    let wakes = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .pending_wakes
        .clone();
    assert_eq!(
        wakes.len(),
        1,
        "owed to the lead (it is busy), not lost to the dead tool call: {wakes:?}"
    );
}

#[test]
fn the_release_and_timeout_texts_tell_the_lead_to_stop_waiting() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let tok = f.rt.issue_token(&f.id);
    spawn(&f, "tests", "go");
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "wait_agent",
            &tok,
            json!({"agent": "tests", "timeout_seconds": 0.1}),
        ),
    )
    .unwrap();
    let t = mcp_text(&r);
    assert!(
        t.contains("tests") && t.contains("told when") && t.contains("don't wait"),
        "{t}"
    );
}

// ---- hmux tidies finished subagents by itself ----

#[test]
fn a_finished_subagent_nobody_touched_is_stopped_by_hmux() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    let s = spawn(&f, "tests", "go");
    wait_for("finished and tidied", || {
        f.rt.state(&s.id) == AcpTabState::NotStarted && !f.rt.blocks(&s.id, 0).is_empty()
    });
    assert!(f.fake.killed.load(Ordering::SeqCst), "its process is gone");
    assert!(!f.rt.subagents(&f.id)[0].owner_touched);
    let store = lock(&f.core.store);
    let a = store
        .agent(&AgentId(s.id.clone()))
        .expect("the agent and its session are kept");
    assert_eq!(
        a.acp.as_ref().unwrap().session_id.as_deref(),
        Some("sess-1")
    );
}

#[test]
fn a_subagent_the_owner_typed_to_stays_open() {
    let f = fx(Script {
        sub_delay_ms: 300,
        ..Script::default()
    });
    f.rt.set_auto_tidy(true);
    let control = spawn(&f, "control", "go");
    wait_for("tidy is active: the untouched one is stopped", || {
        f.rt.state(&control.id) == AcpTabState::NotStarted
            && !f.rt.blocks(&control.id, 0).is_empty()
    });
    let s = spawn(&f, "tests", "go");
    f.rt.prompt(&s.id, "hey").unwrap();
    wait_for("both turns done", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .filter(|t| *t == "hey")
            .count()
            == 1
            && f.rt.state(&s.id) == AcpTabState::Ready
            && f.rt.blocks(&s.id, 0).len() >= 4
    });
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::Ready,
        "you talked to it: it stays"
    );
    assert!(
        f.rt.subagents(&f.id)
            .iter()
            .find(|x| x.id == s.id)
            .unwrap()
            .owner_touched
    );
}

#[test]
fn a_subagent_you_are_looking_at_is_not_stopped() {
    let f = fx(Script {
        sub_delay_ms: 300,
        ..Script::default()
    });
    f.rt.set_auto_tidy(true);
    let control = spawn(&f, "control", "go");
    wait_for("tidy is active: the other one is stopped", || {
        f.rt.state(&control.id) == AcpTabState::NotStarted
            && !f.rt.blocks(&control.id, 0).is_empty()
    });
    let s = spawn(&f, "tests", "go");
    lock(&f.core.view).focused_agent = Some(s.id.clone());
    sub_ready(&f, &s);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(f.rt.state(&s.id), AcpTabState::Ready);
}

// ---- second review ----

fn quiet_prompts(f: &Fx) -> usize {
    lock(&f.fake.seen)
        .methods
        .iter()
        .filter(|m| *m == "session/prompt")
        .count()
}

#[test]
fn a_stopped_background_subagent_is_reported_to_the_lead() {
    let f = fx(Script {
        sub_hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    f.rt.stop(&s.id);
    wait_for("lead told", || quiet_prompts(&f) == 2);
    assert!(
        last_prompt_text(&f).contains(r#"[Subagent "tests" failed: "#),
        "{}",
        last_prompt_text(&f)
    );
}

#[test]
fn esc_in_a_background_subagents_tab_is_reported_to_the_lead() {
    let f = fx(Script {
        sub_hang: true,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    f.rt.cancel(&s.id);
    wait_for("lead told", || quiet_prompts(&f) == 2);
    assert!(
        last_prompt_text(&f).contains("stopped"),
        "{}",
        last_prompt_text(&f)
    );
}

#[test]
fn the_lead_cancelling_its_own_wait_does_not_wake_the_lead() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    let a = spawn(&f, "fg", "go");
    wait_for("running", || f.rt.state(&a.id) == AcpTabState::Running);
    let (rt, lead) = (f.rt.clone(), f.id.clone());
    let rx = in_thread(move || rt.wait_subagent(&lead, "fg"));
    wait_for("foreground registered", || {
        f.rt.foreground_waits(&f.id) == 1
    });
    f.rt.cancel(&f.id);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap(),
        Err(AcpError::Cancelled)
    );
    wait_for("fg cancelled", || f.rt.state(&a.id) == AcpTabState::Ready);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        quiet_prompts(&f),
        1,
        "only the subagent's own prompt: the owner stopped the lead, nothing restarts it"
    );
}

#[test]
fn cancelling_a_subagent_that_is_still_starting_does_not_send_its_task() {
    let f = fx(Script {
        init_delay_ms: 400,
        ..Script::default()
    });
    let s = spawn(&f, "tests", "do the thing");
    f.rt.cancel(&s.id);
    wait_for("settled", || f.rt.state(&s.id) == AcpTabState::Ready);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(quiet_prompts(&f), 0, "the cancelled task was not sent");
}

#[test]
fn stopping_a_lead_keeps_it_stopped_when_a_subagent_finishes() {
    let f = fx(Script {
        sub_delay_ms: 500,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("lead ready", || {
        f.rt.state(&f.id) == AcpTabState::Ready && !f.rt.blocks(&f.id, 0).is_empty()
    });
    let s = spawn(&f, "tests", "go");
    f.rt.stop(&f.id);
    sub_ready(&f, &s);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        f.rt.state(&f.id),
        AcpTabState::NotStarted,
        "the owner stopped it: a wake must not restart it"
    );
    let wakes = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .pending_wakes
        .clone();
    assert_eq!(wakes.len(), 1, "still owed");
    // The next time the owner starts it, the wake arrives after its turn.
    f.rt.prompt(&f.id, "back").unwrap();
    wait_for("wake delivered", || {
        lock(&f.core.store)
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .acp
            .as_ref()
            .unwrap()
            .pending_wakes
            .is_empty()
    });
}

#[test]
fn tidy_leaves_a_subagent_that_is_working_again() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.set_auto_tidy(true);
    let s = spawn(&f, "tests", "go");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    lock(&f.rt.0.subs.tidy).insert(s.id.clone(), 0);
    f.rt.tidy_due();
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::Running,
        "checked and stopped under one lock"
    );
}

#[test]
fn a_finished_subagent_stays_up_for_the_finish_grace_then_stops() {
    let f = fx(Script::default());
    f.rt.set_tidy_delays(600, 0);
    f.rt.set_auto_tidy(true);
    let s = spawn(&f, "tests", "go");
    wait_for("finished", || {
        f.rt.state(&s.id) == AcpTabState::Ready && !f.rt.blocks(&s.id, 0).is_empty()
    });
    std::thread::sleep(Duration::from_millis(200));
    f.rt.tidy_due();
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::Ready,
        "time to click in and read it"
    );
    std::thread::sleep(Duration::from_millis(500));
    f.rt.tidy_due();
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::NotStarted,
        "grace over, nobody looked: stopped"
    );
}

#[test]
fn a_subagent_you_looked_at_stops_after_the_leave_grace_once_you_look_away() {
    let f = fx(Script::default());
    f.rt.set_tidy_delays(0, 600);
    f.rt.set_auto_tidy(true);
    let s = spawn(&f, "tests", "go");
    lock(&f.core.view).focused_agent = Some(s.id.clone());
    sub_ready(&f, &s);
    std::thread::sleep(Duration::from_millis(100));
    f.rt.tidy_due();
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::Ready,
        "you are looking at it: it stays"
    );
    lock(&f.core.view).focused_agent = Some(f.id.clone());
    f.rt.tidy_due();
    std::thread::sleep(Duration::from_millis(200));
    f.rt.tidy_due();
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::Ready,
        "just looked away: still in its grace"
    );
    // Looking again resets it.
    lock(&f.core.view).focused_agent = Some(s.id.clone());
    f.rt.tidy_due();
    lock(&f.core.view).focused_agent = Some(f.id.clone());
    f.rt.tidy_due();
    std::thread::sleep(Duration::from_millis(450));
    f.rt.tidy_due();
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::Ready,
        "the grace restarted when you looked again"
    );
    wait_for("stopped on the timer once the grace is over", || {
        f.rt.state(&s.id) == AcpTabState::NotStarted
    });
}

#[test]
fn a_tidied_subagent_you_reopen_stops_again_after_you_look_away() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.set_auto_tidy(true);
    let s = spawn(&f, "tests", "go");
    wait_for("tidied", || {
        f.rt.state(&s.id) == AcpTabState::NotStarted && !f.rt.blocks(&s.id, 0).is_empty()
    });
    lock(&f.core.view).focused_agent = Some(s.id.clone());
    assert!(f.rt.resume(&s.id), "opening it loads its conversation");
    wait_for("loaded", || f.rt.state(&s.id) == AcpTabState::Ready);
    std::thread::sleep(Duration::from_millis(100));
    f.rt.tidy_due();
    assert_eq!(
        f.rt.state(&s.id),
        AcpTabState::Ready,
        "open while you read it"
    );
    lock(&f.core.view).focused_agent = Some(f.id.clone());
    wait_for("stopped again once you looked away", || {
        f.rt.state(&s.id) == AcpTabState::NotStarted
    });
}

#[test]
fn stopped_subagents_stay_until_the_owner_writes_to_the_lead_again() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    let done = spawn(&f, "done", "go");
    wait_for("tidied", || {
        f.rt.state(&done.id) == AcpTabState::NotStarted && !f.rt.blocks(&done.id, 0).is_empty()
    });
    let typed = spawn(&f, "typed", "go");
    f.rt.prompt(&typed.id, "hey").unwrap();
    wait_for("typed-to one idle", || {
        f.rt.state(&typed.id) == AcpTabState::Ready
            && lock(&f.fake.seen).prompt_texts.iter().any(|t| t == "hey")
    });
    f.rt.set_keep_chips(false);
    lock(&f.core.store)
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .pending_wakes
        .clear();
    let names = || -> Vec<String> { f.rt.subagents(&f.id).into_iter().map(|s| s.name).collect() };
    f.rt.tidy_due();
    assert_eq!(
        names(),
        ["done", "typed"],
        "the owner may not have read it yet"
    );
    assert!(!f.rt.blocks(&done.id, 0).is_empty(), "and still can");
    f.rt.prompt(&f.id, "thanks").unwrap();
    wait_for("lead idle again", || {
        f.rt.state(&f.id) == AcpTabState::Ready
            && lock(&f.fake.seen)
                .prompt_texts
                .iter()
                .any(|t| t.contains("thanks"))
    });
    f.rt.tidy_due();
    assert_eq!(
        names(),
        ["typed"],
        "the chip is gone; the one you typed to stays"
    );
}

#[test]
fn chips_stay_while_the_lead_still_has_a_subagent_up() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.set_auto_tidy(true);
    f.rt.set_keep_chips(false);
    let busy = spawn(&f, "busy", "go");
    wait_for("running", || f.rt.state(&busy.id) == AcpTabState::Running);
    let chip = {
        let mut store = lock(&f.core.store);
        let ws = store
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .workspace_id
            .clone();
        store
            .add_acp_subagent(&ws, &AgentId(f.id.clone()), "old")
            .unwrap()
    };
    f.rt.tidy_due();
    assert!(
        f.rt.subagents(&f.id).iter().any(|s| s.id == chip.0),
        "the run is not over yet"
    );
}

#[test]
fn a_tidied_subagent_restarts_lazily_when_the_lead_messages_it() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.set_auto_tidy(true);
    let s = spawn(&f, "tests", "go");
    wait_for("tidied", || {
        f.rt.state(&s.id) == AcpTabState::NotStarted && !f.rt.blocks(&s.id, 0).is_empty()
    });
    f.rt.message_subagent(&f.id, "tests", "again").unwrap();
    wait_for("answered again", || {
        lock(&f.fake.seen).prompt_texts.iter().any(|t| t == "again")
    });
    let params = lock(&f.fake.seen).all_session_params.clone();
    let load = params
        .iter()
        .rev()
        .find(|p| p.get("sessionId").is_some())
        .expect("loaded the stored session");
    assert!(load["_meta"]["claudeCode"]["options"]["disallowedTools"]
        .as_array()
        .unwrap()
        .contains(&json!("Agent")));
    assert_eq!(load["mcpServers"], json!([]));
}

#[test]
fn a_tidied_subagent_leaves_the_tray_until_the_lead_talks_to_it_again() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    f.rt.set_auto_tidy(true);
    let s = spawn(&f, "tests", "go");
    wait_for("tidied", || {
        f.rt.state(&s.id) == AcpTabState::NotStarted && !f.rt.blocks(&s.id, 0).is_empty()
    });
    let sub = &f.rt.subagents(&f.id)[0];
    assert!(sub.tidied, "hidden from the tray mid-run");
    assert!(
        lock(&f.core.store)
            .agent(&AgentId(s.id.clone()))
            .unwrap()
            .acp
            .as_ref()
            .unwrap()
            .tidied,
        "kept across a restart"
    );
    f.rt.message_subagent(&f.id, "tests", "again").unwrap();
    assert!(
        !f.rt.subagents(&f.id)[0].tidied,
        "the lead resumed it: back in the tray"
    );
}

#[test]
fn wait_timeout_comes_from_the_argument_with_a_bounded_default() {
    use super::mcp::wait_timeout;
    assert_eq!(
        wait_timeout(&json!({})),
        Duration::from_secs(super::mcp::DEFAULT_WAIT_SECS)
    );
    assert_eq!(
        wait_timeout(&json!({"timeout_seconds": 0.5})),
        Duration::from_millis(500)
    );
    assert_eq!(
        wait_timeout(&json!({"timeout_seconds": 100000})),
        Duration::from_secs(120)
    );
    assert_eq!(
        wait_timeout(&json!({"timeout_seconds": -3})),
        Duration::from_secs(super::mcp::DEFAULT_WAIT_SECS)
    );
    assert_eq!(
        wait_timeout(&json!({"timeout_seconds": "soon"})),
        Duration::from_secs(super::mcp::DEFAULT_WAIT_SECS)
    );
}

// ---- per-agent git worktrees ----

fn have_git() -> bool {
    std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok()
}

fn git_in(dir: &Path, args: &[&str]) {
    let st = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
        ])
        .args(args)
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

/// `git init` the fixture's workspace dir with one commit; its path.
fn git_ws(f: &Fx) -> std::path::PathBuf {
    let dir = ws_path(f);
    git_in(&dir, &["init", "-q"]);
    git_in(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
    trust_in_hmux(f);
    dir
}

fn trust_in_hmux(f: &Fx) {
    let mut store = lock(&f.core.store);
    let agent = store.agent(&AgentId(f.id.clone())).unwrap();
    let ws = agent.workspace_id.clone();
    store.trust_workspace(&ws).unwrap();
}

#[test]
fn an_untrusted_project_gets_no_worktree() {
    if !have_git() {
        eprintln!("git missing: skipped");
        return;
    }
    let f = fx(Script::default());
    let ws = git_ws(&f);
    {
        let mut store = lock(&f.core.store);
        store.workspaces[0].trusted = false;
    }
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "always");
    let sub = f.rt.spawn_member(&f.id, "go", opts(None)).unwrap();
    wait_for("launch", || launch_cwd(&f, &sub.id).is_some());
    assert_eq!(launch_cwd(&f, &sub.id).unwrap(), ws);
    assert!(sub_worktree(&f, &sub.id).is_none());
}

/// The workspace path as the store keeps it (canonical).
fn ws_path(f: &Fx) -> std::path::PathBuf {
    let store = lock(&f.core.store);
    let a = store.agent(&AgentId(f.id.clone())).unwrap();
    store.workspace(&a.workspace_id).unwrap().path.clone()
}

fn set_folders(f: &Fx, mode: &str) {
    let mut s = f.core.settings();
    s.agent_folders = mode.into();
    f.core.update_settings(s).unwrap();
}

fn launch_cwd(f: &Fx, agent: &str) -> Option<std::path::PathBuf> {
    lock(&f.fake.seen)
        .cwds
        .iter()
        .find(|(a, _)| a == agent)
        .map(|(_, c)| c.clone())
}

fn sub_worktree(f: &Fx, sub: &str) -> Option<hmux_core::store::AgentWorktree> {
    lock(&f.core.store)
        .agent(&AgentId(sub.to_string()))
        .and_then(|a| a.acp.as_ref())
        .and_then(|i| i.worktree.clone())
}

fn opts(worktree: Option<bool>) -> SpawnOpts<'static> {
    SpawnOpts {
        name: Some("builder"),
        model: None,
        teammate: false,
        job: None,
        worktree,
    }
}

fn wt_root() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

#[test]
fn same_folder_setting_starts_in_project() {
    let f = fx(Script::default());
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    let sub = f.rt.spawn_member(&f.id, "go", opts(Some(true))).unwrap();
    wait_for("launch", || launch_cwd(&f, &sub.id).is_some());
    assert_eq!(launch_cwd(&f, &sub.id).unwrap(), ws_path(&f));
    assert!(sub_worktree(&f, &sub.id).is_none());
    assert!(sub.worktree_branch.is_none());
}

#[test]
fn always_setting_starts_in_own_worktree() {
    if !have_git() {
        eprintln!("git missing: skipped");
        return;
    }
    let f = fx(Script::default());
    let ws = git_ws(&f);
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "always");
    let sub = f.rt.spawn_member(&f.id, "go", opts(None)).unwrap();
    wait_for("launch", || launch_cwd(&f, &sub.id).is_some());
    let cwd = launch_cwd(&f, &sub.id).unwrap();
    assert!(cwd.starts_with(root.path()), "{cwd:?}");
    assert_ne!(cwd, ws);
    assert_eq!(sub.worktree_branch.as_deref(), Some("hmux/builder"));
    let wt = sub_worktree(&f, &sub.id).unwrap();
    assert_eq!(wt.path, cwd);
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(&ws)
        .args(["rev-parse", "--verify", "refs/heads/hmux/builder"])
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn lead_setting_uses_spawn_option() {
    if !have_git() {
        eprintln!("git missing: skipped");
        return;
    }
    let f = fx(Script::default());
    let ws = git_ws(&f);
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "lead");
    let a = f.rt.spawn_member(&f.id, "go", opts(None)).unwrap();
    let b = f.rt.spawn_member(&f.id, "go", opts(Some(true))).unwrap();
    wait_for("launches", || {
        launch_cwd(&f, &a.id).is_some() && launch_cwd(&f, &b.id).is_some()
    });
    assert_eq!(launch_cwd(&f, &a.id).unwrap(), ws);
    assert!(launch_cwd(&f, &b.id).unwrap().starts_with(root.path()));
    assert!(b.worktree_branch.is_some());
}

#[test]
fn always_in_non_git_project_falls_back() {
    let f = fx(Script::default());
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "always");
    let sub = f.rt.spawn_member(&f.id, "go", opts(None)).unwrap();
    wait_for("launch", || launch_cwd(&f, &sub.id).is_some());
    assert_eq!(launch_cwd(&f, &sub.id).unwrap(), ws_path(&f));
    assert!(sub_worktree(&f, &sub.id).is_none());
}

#[test]
fn deleting_clean_sub_removes_worktree() {
    if !have_git() {
        eprintln!("git missing: skipped");
        return;
    }
    let f = fx(Script::default());
    git_ws(&f);
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "always");
    let sub = f.rt.spawn_member(&f.id, "go", opts(None)).unwrap();
    let wt = sub_worktree(&f, &sub.id).unwrap();
    assert!(wt.path.is_dir());
    f.rt.remove_subagent(&f.id, &sub.id).unwrap();
    assert!(!wt.path.exists());
    assert!(pending_notes(&f).is_empty());
}

#[test]
fn deleting_changed_sub_keeps_branch_and_tells_lead() {
    if !have_git() {
        eprintln!("git missing: skipped");
        return;
    }
    let f = fx(Script::default());
    git_ws(&f);
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "always");
    let sub = f.rt.spawn_member(&f.id, "go", opts(None)).unwrap();
    let wt = sub_worktree(&f, &sub.id).unwrap();
    std::fs::write(wt.path.join("new.txt"), "x").unwrap();
    f.rt.remove_subagent(&f.id, &sub.id).unwrap();
    assert!(wt.path.is_dir());
    assert_eq!(
        pending_notes(&f),
        vec![NoteKind::KeptWorktree {
            sub: sub.name.clone(),
            branch: wt.branch.clone(),
            path: wt.path.to_string_lossy().into_owned()
        }]
    );
}

#[test]
fn removing_lead_keeps_changed_member_worktree() {
    if !have_git() {
        eprintln!("git missing: skipped");
        return;
    }
    let f = fx(Script::default());
    git_ws(&f);
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "always");
    let keep =
        f.rt.spawn_member(
            &f.id,
            "go",
            SpawnOpts {
                name: Some("keep"),
                ..opts(None)
            },
        )
        .unwrap();
    let clean =
        f.rt.spawn_member(
            &f.id,
            "go",
            SpawnOpts {
                name: Some("clean"),
                ..opts(None)
            },
        )
        .unwrap();
    let kwt = sub_worktree(&f, &keep.id).unwrap();
    let cwt = sub_worktree(&f, &clean.id).unwrap();
    std::fs::write(kwt.path.join("new.txt"), "x").unwrap();
    let list = f.rt.worktrees_for(std::slice::from_ref(&f.id));
    assert_eq!(list.len(), 2);
    f.rt.forget(&f.id);
    lock(&f.core.store).remove_agent(&AgentId(f.id.clone()));
    AcpRuntime::release_worktrees(list);
    assert!(kwt.path.is_dir());
    assert!(!cwt.path.exists());
}

#[test]
fn worktree_agent_starts_in_the_project_subfolder() {
    if !have_git() {
        eprintln!("git missing: skipped");
        return;
    }
    let f = fx(Script::default());
    let repo = git_ws(&f);
    // The workspace is a folder inside the repo (a monorepo package).
    let sub_dir = repo.join("packages").join("app");
    std::fs::create_dir_all(&sub_dir).unwrap();
    std::fs::write(sub_dir.join("x.txt"), "x").unwrap();
    git_in(&repo, &["add", "."]);
    git_in(&repo, &["commit", "-q", "-m", "pkg"]);
    {
        let mut store = lock(&f.core.store);
        let ws = store
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .workspace_id
            .clone();
        store.workspace_mut(&ws).unwrap().path = sub_dir.clone();
    }
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "always");
    let sub = f.rt.spawn_member(&f.id, "go", opts(None)).unwrap();
    wait_for("launch", || launch_cwd(&f, &sub.id).is_some());
    let cwd = launch_cwd(&f, &sub.id).unwrap();
    let wt = sub_worktree(&f, &sub.id).unwrap();
    assert_eq!(cwd, wt.path.join("packages").join("app"));
    assert!(cwd.join("x.txt").is_file());
}

#[test]
fn restarted_sub_resumes_in_its_worktree() {
    if !have_git() {
        eprintln!("git missing: skipped");
        return;
    }
    let f = fx(Script::default());
    git_ws(&f);
    let root = wt_root();
    f.rt.set_worktree_root(root.path().to_path_buf());
    set_folders(&f, "always");
    let sub = f.rt.spawn_member(&f.id, "go", opts(None)).unwrap();
    wait_for("first launch", || launch_cwd(&f, &sub.id).is_some());
    f.rt.stop(&sub.id);
    wait_for("stopped", || f.rt.state(&sub.id) != AcpTabState::Running);
    f.rt.prompt(&sub.id, "again").unwrap();
    wait_for("second launch", || {
        lock(&f.fake.seen)
            .cwds
            .iter()
            .filter(|(a, _)| a == &sub.id)
            .count()
            >= 2
    });
    let cwds: Vec<_> = lock(&f.fake.seen)
        .cwds
        .iter()
        .filter(|(a, _)| a == &sub.id)
        .map(|(_, c)| c.clone())
        .collect();
    assert_eq!(cwds[0], cwds[1]);
    assert!(cwds[1].starts_with(root.path()));
}

// ---- teammates ----

fn teams_on(f: &Fx) {
    let mut s = f.core.settings();
    s.agent_teams = true;
    f.core.update_settings(s).unwrap();
}

fn tm_opts(name: &'static str) -> SpawnOpts<'static> {
    SpawnOpts {
        name: Some(name),
        model: None,
        teammate: true,
        job: None,
        worktree: None,
    }
}

fn spawn_tm(f: &Fx, name: &'static str) -> SpawnedSub {
    f.rt.spawn_member(&f.id, "go", tm_opts(name)).unwrap()
}

fn sub_info(f: &Fx, id: &str) -> hmux_core::store::AcpAgentInfo {
    lock(&f.core.store)
        .agent(&AgentId(id.to_string()))
        .unwrap()
        .acp
        .clone()
        .unwrap()
}

fn env_of(server: &Value, name: &str) -> Option<String> {
    server[0]["env"]
        .as_array()?
        .iter()
        .find(|e| e["name"] == name)
        .and_then(|e| e["value"].as_str())
        .map(String::from)
}

#[test]
fn teammate_spawn_refused_when_teams_off() {
    let f = fx(Script::default());
    assert_eq!(
        f.rt.spawn_member(&f.id, "go", tm_opts("alpha"))
            .unwrap_err(),
        AcpError::TeamsOff
    );
    assert!(f.rt.subagents(&f.id).is_empty());
    assert_eq!(
        AcpError::TeamsOff.to_string(),
        "Agent teams are off in Settings"
    );
    assert_eq!(
        AcpError::MemberStopped("alpha".into()).to_string(),
        "\"alpha\" is stopped; ask the lead"
    );
}

#[test]
fn teammate_first_prompt_has_preamble() {
    let f = fx(Script::default());
    teams_on(&f);
    let s = spawn_tm(&f, "alpha");
    assert!(sub_info(&f, &s.id).teammate);
    wait_for("prompt", || !lock(&f.fake.seen).prompt_texts.is_empty());
    let p = lock(&f.fake.seen).prompt_texts[0].clone();
    assert!(p.starts_with("You are teammate \"alpha\""), "{p}");
    assert!(p.ends_with("\n\ngo"), "{p}");
    assert!(
        p.contains("team_message") && p.contains("task_claim"),
        "{p}"
    );
    assert!(
        p.contains("final reply reaches the lead automatically"),
        "{p}"
    );
    assert!(!p.contains("End each turn with a short summary"), "{p}");
}

#[test]
fn teammate_is_not_tidied() {
    let f = fx(Script::default());
    teams_on(&f);
    f.rt.set_auto_tidy(true);
    let plain = spawn(&f, "plain", "go");
    let tm = spawn_tm(&f, "alpha");
    wait_for("plain tidied", || {
        f.rt.state(&plain.id) == AcpTabState::NotStarted && !f.rt.blocks(&plain.id, 0).is_empty()
    });
    wait_for("teammate done", || {
        f.rt.blocks(&tm.id, 0).len() >= 2 && f.rt.state(&tm.id) == AcpTabState::Ready
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        f.rt.state(&tm.id),
        AcpTabState::Ready,
        "a teammate stays up"
    );
}

#[test]
fn teammate_gets_tools_server_with_role() {
    let f = fx(Script::default());
    teams_on(&f);
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    let tm = spawn_tm(&f, "alpha");
    let plain = spawn(&f, "plain", "go");
    // Its own session start issues a token too: let that happen first.
    sub_ready(&f, &tm);
    let srv = f.rt.mcp_servers(&tm.id);
    assert_eq!(env_of(&srv, "HMUX_MCP_ROLE").as_deref(), Some("teammate"));
    assert_eq!(env_of(&srv, "HMUX_MCP_FEATURES").as_deref(), Some("teams"));
    assert_eq!(
        env_of(&srv, "HMUX_AGENT_ID").as_deref(),
        Some(tm.id.as_str())
    );
    let tok = env_of(&srv, "HMUX_MCP_TOKEN").unwrap();
    assert!(f.rt.token_ok(&tm.id, &tok));
    assert_eq!(f.rt.mcp_servers(&plain.id), json!([]));
    let m = f.rt.session_meta(&tm.id);
    assert_eq!(
        m["claudeCode"]["options"]["allowedTools"],
        json!(["mcp__hmux__*"])
    );
    assert!(m["claudeCode"]["options"]["disallowedTools"].is_array());
}

#[test]
fn lead_features_follow_settings() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    let srv = f.rt.mcp_servers(&f.id);
    assert_eq!(env_of(&srv, "HMUX_MCP_ROLE").as_deref(), Some("lead"));
    assert_eq!(env_of(&srv, "HMUX_MCP_FEATURES").as_deref(), Some("terms"));
    teams_on(&f);
    set_folders(&f, "lead");
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("teams,worktree,terms")
    );
}

#[test]
fn stop_member_ends_and_message_restarts() {
    let f = fx(Script::default());
    teams_on(&f);
    let s = spawn_tm(&f, "alpha");
    sub_ready(&f, &s);
    f.rt.stop_member(&f.id, "alpha").unwrap();
    assert!(sub_info(&f, &s.id).ended);
    assert_eq!(f.rt.state(&s.id), AcpTabState::NotStarted);
    assert!(f.rt.subagents(&f.id)[0].ended);
    f.rt.message_subagent(&f.id, "alpha", "again").unwrap();
    wait_for("second prompt", || {
        lock(&f.fake.seen).prompt_texts.iter().any(|t| t == "again")
    });
    assert!(!sub_info(&f, &s.id).ended);
}

#[test]
fn stop_member_mid_turn_ends_a_lead_wait() {
    let f = fx(Script {
        sub_hang: true,
        ..Script::default()
    });
    teams_on(&f);
    let s = spawn_tm(&f, "alpha");
    wait_for("running", || f.rt.state(&s.id) == AcpTabState::Running);
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(rt.wait_subagent(&id, "alpha")).unwrap());
    wait_for("waiting", || f.rt.foreground_waits(&f.id) == 1);
    f.rt.stop_member(&f.id, "alpha").unwrap();
    assert!(
        rx.recv_timeout(Duration::from_secs(3)).unwrap().is_err(),
        "the wait ended"
    );
    assert!(sub_info(&f, &s.id).ended);
}

#[test]
fn owner_remove_tells_the_lead() {
    let f = fx(Script::default());
    let a = spawn(&f, "alpha", "go");
    sub_ready(&f, &a);
    f.rt.remove_by_owner(&f.id, "alpha").unwrap();
    assert_eq!(
        pending_notes(&f),
        vec![NoteKind::OwnerRemoved {
            sub: "alpha".into()
        }]
    );
    let b = spawn(&f, "beta", "go");
    sub_ready(&f, &b);
    let before = pending_notes(&f).len();
    f.rt.remove_subagent(&f.id, "beta").unwrap();
    assert_eq!(
        pending_notes(&f).len(),
        before,
        "the lead's own close leaves no note"
    );
}

#[test]
fn owner_typing_restarts_ended_teammate() {
    let f = fx(Script::default());
    teams_on(&f);
    let s = spawn_tm(&f, "alpha");
    sub_ready(&f, &s);
    f.rt.stop_member(&f.id, "alpha").unwrap();
    assert!(sub_info(&f, &s.id).ended);
    f.rt.prompt(&s.id, "hello").unwrap();
    assert!(!sub_info(&f, &s.id).ended);
    wait_for("prompt", || {
        lock(&f.fake.seen).prompt_texts.iter().any(|t| t == "hello")
    });
}

#[test]
fn teammate_turn_carries_its_pending_notes() {
    let f = fx(Script::default());
    teams_on(&f);
    let s = spawn_tm(&f, "alpha");
    sub_ready(&f, &s);
    {
        let mut store = lock(&f.core.store);
        store
            .agent_mut(&AgentId(s.id.clone()))
            .unwrap()
            .acp
            .as_mut()
            .unwrap()
            .pending_notes
            .push(NoteKind::PeerMessage {
                from: "beta".into(),
                text: "psst".into(),
            });
    }
    f.rt.prompt(&s.id, "hey").unwrap();
    wait_for("prompt", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t == "hey" || t.ends_with("hey"))
    });
    // The teammate's own turn, not a wake-up its lead may get once it answers.
    let t = lock(&f.fake.seen)
        .prompt_texts
        .iter()
        .rev()
        .find(|t| t.as_str() == "hey" || t.ends_with("hey"))
        .cloned()
        .unwrap();
    assert!(t.contains("<hmux-note>[Teammate"), "{t}");
}

#[test]
fn stop_then_immediate_message_leaves_the_teammate_running_not_ended() {
    let f = fx(Script::default());
    teams_on(&f);
    let s = spawn_tm(&f, "alpha");
    sub_ready(&f, &s);
    f.rt.stop_member(&f.id, "alpha").unwrap();
    f.rt.message_subagent(&f.id, "alpha", "right away").unwrap();
    assert!(!sub_info(&f, &s.id).ended);
    wait_for("prompt", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t == "right away")
    });
    assert!(!sub_info(&f, &s.id).ended);
}

// ---- team messaging, roster, tasks ----

fn two_mates(f: &Fx) -> (SpawnedSub, SpawnedSub) {
    teams_on(f);
    let a = spawn_tm(f, "alpha");
    let b = spawn_tm(f, "beta");
    sub_ready(f, &a);
    sub_ready(f, &b);
    // The lead's wakes for their first replies are prompts that reset the storm guard:
    // let them land before a test counts peer messages.
    wait_for("lead told of both", || {
        lead_prompts_with(f, r#"[Teammate "alpha" answered"#) == 1
            && lead_prompts_with(f, r#"[Teammate "beta" answered"#) == 1
    });
    wait_for("lead idle", || {
        f.rt.state(&f.id) == AcpTabState::Ready && lead_info(f).pending_wakes.is_empty()
    });
    (a, b)
}

fn peer_texts(f: &Fx) -> usize {
    lock(&f.fake.seen)
        .prompt_texts
        .iter()
        .filter(|t| t.contains("says: "))
        .count()
}

#[test]
fn peer_message_to_idle_teammate_starts_a_turn() {
    let f = fx(Script::default());
    let (a, b) = two_mates(&f);
    f.rt.team_message(&a.id, "beta", "hi").unwrap();
    wait_for("beta prompt", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t.contains("[Teammate \"alpha\" says: hi]"))
    });
    let copies: Vec<_> = pending_notes(&f)
        .into_iter()
        .filter(|n| matches!(n, NoteKind::PeerCopy { .. }))
        .collect();
    assert_eq!(
        copies,
        vec![NoteKind::PeerCopy {
            from: "alpha".into(),
            to: "beta".into(),
            text: "hi".into()
        }]
    );
    assert_eq!(f.rt.team_lead_of(&b.id).as_deref(), Some(f.id.as_str()));
}

#[test]
fn peer_message_to_busy_teammate_is_queued_then_sent() {
    let f = fx(Script {
        sub_hang: true,
        ..Script::default()
    });
    teams_on(&f);
    let a = spawn_tm(&f, "alpha");
    let b = spawn_tm(&f, "beta");
    wait_for("running", || f.rt.state(&b.id) == AcpTabState::Running);
    f.rt.team_message(&a.id, "beta", "hi").unwrap();
    assert_eq!(f.rt.queue(&b.id).len(), 1);
    assert_eq!(f.rt.queue(&b.id)[0].origin, Origin::Peer);
    f.rt.send_now(&b.id, f.rt.queue(&b.id)[0].id).unwrap();
    wait_for("sent", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t.contains("[Teammate \"alpha\" says: hi]"))
    });
}

#[test]
fn peer_message_to_not_started_teammate_starts_it() {
    let f = fx(Script::default());
    let (a, b) = two_mates(&f);
    f.rt.stop(&b.id);
    assert_eq!(f.rt.state(&b.id), AcpTabState::NotStarted);
    let launches = lock(&f.fake.seen)
        .cwds
        .iter()
        .filter(|(x, _)| x == &b.id)
        .count();
    f.rt.team_message(&a.id, "beta", "wake up").unwrap();
    wait_for("relaunch", || {
        lock(&f.fake.seen)
            .cwds
            .iter()
            .filter(|(x, _)| x == &b.id)
            .count()
            > launches
    });
    wait_for("prompt", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t.contains("[Teammate \"alpha\" says: wake up]"))
    });
}

#[test]
fn teammate_to_lead_message_has_no_copy() {
    let f = fx(Script::default());
    let (a, _b) = two_mates(&f);
    f.rt.team_message(&a.id, "Lead", "status?").unwrap();
    wait_for("lead prompt", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t.contains("[Teammate \"alpha\" says: status?]"))
    });
    assert!(!pending_notes(&f)
        .iter()
        .any(|n| matches!(n, NoteKind::PeerCopy { .. })));
}

#[test]
fn teammate_message_does_not_restart_an_owner_stopped_lead() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("lead ready", || {
        f.rt.state(&f.id) == AcpTabState::Ready && !f.rt.blocks(&f.id, 0).is_empty()
    });
    let (a, _b) = two_mates(&f);
    f.rt.stop(&f.id);
    wait_for("lead stopped", || {
        f.rt.state(&f.id) == AcpTabState::NotStarted
    });
    let launches = f.fake.launches.load(Ordering::SeqCst);
    f.rt.team_message(&a.id, "Lead", "status?").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        f.rt.state(&f.id),
        AcpTabState::NotStarted,
        "the owner stopped it: a teammate must not relaunch it"
    );
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), launches);
    assert!(
        pending_notes(&f)
            .iter()
            .any(|n| matches!(n, NoteKind::PeerMessage { from, .. } if from == "alpha")),
        "queued for its next start"
    );
}

#[test]
fn peer_finish_goes_to_lead_as_note_not_wake() {
    let f = fx(Script::default());
    let (a, b) = two_mates(&f);
    f.rt.team_message(&a.id, "beta", "hi").unwrap();
    wait_for("reply note", || {
        pending_notes(&f)
            .iter()
            .any(|n| matches!(n, NoteKind::SubReplied { sub, .. } if sub == "beta"))
    });
    assert!(lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .pending_wakes
        .is_empty());
    let _ = b;
}

#[test]
fn storm_guard_pauses_after_six() {
    let f = fx(Script::default());
    let (a, b) = two_mates(&f);
    for i in 0..7 {
        let (from, to) = if i % 2 == 0 {
            (&a.id, "beta")
        } else {
            (&b.id, "alpha")
        };
        f.rt.team_message(from, to, &format!("m{i}")).unwrap();
        if i < 6 {
            wait_for("turn started", || peer_texts(&f) > i);
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(peer_texts(&f), 6);
    let notes = pending_notes(&f);
    assert_eq!(
        notes
            .iter()
            .filter(|n| matches!(n, NoteKind::LoopPaused { .. }))
            .count(),
        1
    );
    // The 7th sits in beta pending notes (a -> b).
    let held = sub_info(&f, &b.id).pending_notes;
    assert!(
        held.iter()
            .any(|n| matches!(n, NoteKind::PeerMessage { text, .. } if text == "m6")),
        "{held:?}"
    );
    // An eighth does not repeat the pause note.
    f.rt.team_message(&a.id, "beta", "m7").unwrap();
    let n = pending_notes(&f)
        .iter()
        .filter(|n| matches!(n, NoteKind::LoopPaused { .. }))
        .count();
    assert_eq!(n, 1);
}

#[test]
fn owner_prompt_resets_storm_guard() {
    let f = fx(Script::default());
    let (a, b) = two_mates(&f);
    for i in 0..7 {
        let (from, to) = if i % 2 == 0 {
            (&a.id, "beta")
        } else {
            (&b.id, "alpha")
        };
        f.rt.team_message(from, to, &format!("m{i}")).unwrap();
        if i < 6 {
            wait_for("turn started", || peer_texts(&f) > i);
        }
    }
    f.rt.prompt(&a.id, "carry on").unwrap();
    wait_for("owner prompt", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t.ends_with("carry on"))
    });
    wait_for("idle", || {
        f.rt.state(&a.id) == AcpTabState::Ready && f.rt.state(&b.id) == AcpTabState::Ready
    });
    let before = peer_texts(&f);
    f.rt.team_message(&b.id, "alpha", "again").unwrap();
    wait_for("woken", || peer_texts(&f) > before);
}

#[test]
fn peer_message_to_ended_teammate_fails() {
    let f = fx(Script::default());
    let (a, _b) = two_mates(&f);
    f.rt.stop_member(&f.id, "beta").unwrap();
    assert_eq!(
        f.rt.team_message(&a.id, "beta", "hi").unwrap_err(),
        AcpError::MemberStopped("beta".into())
    );
    assert_eq!(
        f.rt.team_message(&a.id, "alpha", "hi").unwrap_err(),
        AcpError::Io("can't message yourself".into())
    );
}

#[test]
fn plain_subagent_is_not_a_team_member() {
    let f = fx(Script::default());
    let (a, _b) = two_mates(&f);
    let p = spawn(&f, "plain", "go");
    assert_eq!(f.rt.team_lead_of(&p.id), None);
    assert_eq!(f.rt.team_lead_of(&f.id).as_deref(), Some(f.id.as_str()));
    assert_eq!(
        f.rt.team_message(&a.id, "plain", "hi").unwrap_err(),
        AcpError::UnknownAgent
    );
}

#[test]
fn tasks_flow_through_the_lead() {
    let f = fx(Script::default());
    let (a, b) = two_mates(&f);
    let t =
        f.rt.task_add(&a.id, "write docs", Some("all of them"))
            .unwrap();
    assert_eq!(sub_info(&f, &f.id).team_tasks.len(), 1);
    f.rt.task_claim(&b.id, t.id).unwrap();
    let err = f.rt.task_claim(&a.id, t.id).unwrap_err();
    assert!(
        matches!(&err, AcpError::Task(m) if m.contains("beta")),
        "{err:?}"
    );
    let d = f.rt.task_done(&b.id, t.id, Some("ok")).unwrap();
    assert_eq!(d.status, hmux_core::team_tasks::TaskStatus::Done);
    assert_eq!(f.rt.team_tasks(&a.id).unwrap().len(), 1);
}

#[test]
fn roster_lists_lead_first_with_states() {
    let f = fx(Script::default());
    let (_a, _b) = two_mates(&f);
    f.rt.stop_member(&f.id, "beta").unwrap();
    let r = f.rt.team_roster(&f.id).unwrap();
    let got: Vec<_> = r
        .iter()
        .map(|e| (e.name.as_str(), e.role, e.state.as_str()))
        .collect();
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].1, "lead");
    assert_eq!(
        &got[1..],
        &[
            ("alpha", "teammate", "idle"),
            ("beta", "teammate", "stopped")
        ]
    );
}

#[test]
fn lead_team_message_is_lead_origin() {
    let f = fx(Script::default());
    let (_a, b) = two_mates(&f);
    f.rt.stop_member(&f.id, "beta").unwrap();
    assert!(sub_info(&f, &b.id).ended);
    f.rt.team_message(&f.id, "beta", "back to work").unwrap();
    assert!(
        !sub_info(&f, &b.id).ended,
        "a lead message starts a stopped teammate"
    );
    wait_for("prompt", || {
        lock(&f.fake.seen)
            .prompt_texts
            .iter()
            .any(|t| t == "back to work")
    });
    // Not a peer message: no peer wake counted, no copy to the lead.
    assert!(lock(&f.rt.0.subs.peer_wakes).is_empty());
    assert!(!pending_notes(&f)
        .iter()
        .any(|n| matches!(n, NoteKind::PeerCopy { .. })));
}

// ---- role-aware MCP tools ----

fn tm_token(f: &Fx, id: &str) -> String {
    f.rt.issue_token(id)
}

fn mcp_err_code(r: &Response) -> String {
    assert!(!r.ok);
    r.error.as_ref().unwrap().code.clone()
}

#[test]
fn teammate_cannot_spawn() {
    let f = fx(Script::default());
    teams_on(&f);
    let a = spawn_tm(&f, "alpha");
    let tok = tm_token(&f, &a.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&a.id, "spawn_agent", &tok, json!({"prompt": "go"})),
    )
    .unwrap();
    assert_eq!(mcp_err_code(&r), "unsupported");
    assert_eq!(r.error.unwrap().message, "not available to teammates");
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&a.id, "stop_agent", &tok, json!({"agent": "alpha"})),
    )
    .unwrap();
    assert_eq!(mcp_err_code(&r), "unsupported");
    let ok = super::mcp::handle(&f.rt, &mcp_req(&a.id, "team_roster", &tok, json!({}))).unwrap();
    assert!(mcp_text(&ok).contains("- alpha (teammate)"), "{ok:?}");
}

#[test]
fn plain_subagent_token_never_works() {
    let f = fx(Script::default());
    let p = spawn(&f, "plain", "go");
    let tok = f.rt.issue_token(&p.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&p.id, "list_agents", &tok, json!({}))).unwrap();
    assert_eq!(mcp_err_code(&r), "unauthorized");
    let r = super::mcp::handle(&f.rt, &mcp_req(&p.id, "team_roster", &tok, json!({}))).unwrap();
    assert_eq!(mcp_err_code(&r), "unauthorized");
}

#[test]
fn spawn_teammate_when_teams_off_is_teams_off() {
    let f = fx(Script::default());
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "spawn_agent",
            &tok,
            json!({"prompt": "go", "teammate": true}),
        ),
    )
    .unwrap();
    assert_eq!(mcp_err_code(&r), "teams_off");
    assert!(f.rt.subagents(&f.id).is_empty());
}

#[test]
fn spawn_teammate_via_mcp_says_so() {
    let f = fx(Script::default());
    teams_on(&f);
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "spawn_agent",
            &tok,
            json!({"prompt": "go", "teammate": true, "name": "alpha"}),
        ),
    )
    .unwrap();
    let t = mcp_text(&r);
    assert!(t.starts_with("Started teammate \"alpha\" (id "), "{t}");
    assert!(
        t.contains("shut it down with stop_agent when the team's work is done."),
        "{t}"
    );
    assert!(f.rt.subagents(&f.id)[0].teammate);
}

#[test]
fn existing_teammate_works_after_teams_switched_off() {
    let f = fx(Script::default());
    teams_on(&f);
    let a = spawn_tm(&f, "alpha");
    sub_ready(&f, &a);
    let mut s = f.core.settings();
    s.agent_teams = false;
    f.core.update_settings(s).unwrap();
    f.rt.prompt_from(&a.id, "owner says hi", &[], Origin::Owner)
        .unwrap();
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "team_message",
            &tok,
            json!({"to": "alpha", "text": "carry on"}),
        ),
    )
    .unwrap();
    assert!(r.ok, "{r:?}");
    let atok = f.rt.issue_token(&a.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &a.id,
            "team_message",
            &atok,
            json!({"to": "lead", "text": "ok"}),
        ),
    )
    .unwrap();
    assert!(r.ok, "{r:?}");
}

#[test]
fn stop_agent_keeps_the_agent() {
    let f = fx(Script::default());
    teams_on(&f);
    let a = spawn_tm(&f, "alpha");
    sub_ready(&f, &a);
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "stop_agent", &tok, json!({"agent": "alpha"})),
    )
    .unwrap();
    assert_eq!(
        mcp_text(&r),
        "Stopped \"alpha\". Its tab stays as a chip; message_agent starts it again."
    );
    assert!(sub_info(&f, &a.id).ended);
    assert_eq!(f.rt.subagents(&f.id).len(), 1);
}

#[test]
fn list_agents_marks_teammates() {
    let f = fx(Script::default());
    teams_on(&f);
    let a = spawn_tm(&f, "alpha");
    sub_ready(&f, &a);
    spawn(&f, "plain", "go");
    f.rt.stop_member(&f.id, "alpha").unwrap();
    let tok = f.rt.issue_token(&f.id);
    let t = mcp_text(
        &super::mcp::handle(&f.rt, &mcp_req(&f.id, "list_agents", &tok, json!({}))).unwrap(),
    );
    let line = t.lines().find(|l| l.contains("alpha")).unwrap();
    assert!(
        line.contains("[teammate]") && line.contains("stopped"),
        "{t}"
    );
    assert!(
        !t.lines()
            .find(|l| l.contains("plain"))
            .unwrap()
            .contains("[teammate]"),
        "{t}"
    );
}

#[test]
fn task_tools_render_plain_lines() {
    let f = fx(Script::default());
    teams_on(&f);
    let a = spawn_tm(&f, "alpha");
    sub_ready(&f, &a);
    let tok = f.rt.issue_token(&f.id);
    let call =
        |op: &str, args: Value| super::mcp::handle(&f.rt, &mcp_req(&f.id, op, &tok, args)).unwrap();
    assert_eq!(mcp_text(&call("team_tasks", json!({}))), "No tasks yet.");
    mcp_text(&call("task_add", json!({"title": "docs"})));
    let atok = f.rt.issue_token(&a.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&a.id, "task_claim", &atok, json!({"id": 1})),
    )
    .unwrap();
    assert!(mcp_text(&r).contains("#1 [claimed by alpha] docs"), "{r:?}");
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&a.id, "task_claim", &atok, json!({"id": 9})),
    )
    .unwrap();
    assert_eq!(mcp_err_code(&r), "task");
    assert!(mcp_text(&call("team_tasks", json!({}))).starts_with("#1 [claimed by alpha] docs"));
}

#[test]
fn teammate_tool_result_carries_its_queued_notes() {
    let f = fx(Script::default());
    let (a, b) = two_mates(&f);
    for i in 0..7 {
        let (from, to) = if i % 2 == 0 {
            (&a.id, "beta")
        } else {
            (&b.id, "alpha")
        };
        f.rt.team_message(from, to, &format!("m{i}")).unwrap();
        if i < 6 {
            wait_for("turn started", || peer_texts(&f) > i);
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    assert!(sub_info(&f, &b.id)
        .pending_notes
        .iter()
        .any(|n| matches!(n, NoteKind::PeerMessage { text, .. } if text == "m6")));
    let tok = f.rt.issue_token(&b.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&b.id, "team_tasks", &tok, json!({}))).unwrap();
    let t = mcp_text(&r);
    assert!(t.contains("m6"), "{t}");
    assert!(sub_info(&f, &b.id).pending_notes.is_empty());
}

fn use_setup(f: &Fx, on: bool) {
    f.core
        .update_settings(hmux_core::settings::Settings {
            use_default_settings: on,
            ..f.core.settings()
        })
        .unwrap();
}

#[test]
fn setup_off_keeps_isolation() {
    let f = fx(Script::default());
    use_setup(&f, false);
    ready(&f);
    let p = lock(&f.fake.seen).session_params.clone().unwrap();
    assert_eq!(
        p["_meta"]["claudeCode"]["options"]["settingSources"],
        json!([])
    );
}

#[test]
fn trusting_the_project_in_hmux_loads_its_settings() {
    let f = fx(sub_script());
    use_setup(&f, true);
    trust_in_hmux(&f);
    ready(&f);
    let seen = lock(&f.fake.seen);
    let opts = &seen.session_params.as_ref().unwrap()["_meta"]["claudeCode"]["options"];
    assert_eq!(opts["settingSources"], json!(["user", "project", "local"]));
}

#[test]
fn setup_on_loads_user_project_local_in_a_trusted_project() {
    let f = fx(sub_script());
    use_setup(&f, true);
    trust_project(&f);
    ready(&f);
    let lead = lock(&f.fake.seen).session_params.clone().unwrap();
    assert_eq!(
        lead["_meta"]["claudeCode"]["options"]["settingSources"],
        json!(["user", "project", "local"])
    );
    let s = spawn(&f, "tests", "go");
    sub_ready(&f, &s);
    let seen = lock(&f.fake.seen);
    let opts = &seen.session_params.as_ref().unwrap()["_meta"]["claudeCode"]["options"];
    assert_eq!(opts["settingSources"], json!(["user", "project", "local"]));
    assert!(
        opts["disallowedTools"]
            .as_array()
            .unwrap()
            .contains(&json!("Agent")),
        "{opts}"
    );
}

fn trust_project(f: &Fx) {
    let key = f._dir.path().canonicalize().unwrap();
    let answer = json!({"projects": {key.to_str().unwrap(): {"hasTrustDialogAccepted": true}}});
    let home = f._dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".claude.json"), answer.to_string()).unwrap();
}

/// The project's own `.claude/settings.json`.
fn project_settings(f: &Fx, v: Value) {
    let dir = f._dir.path().join(".claude");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.json"), v.to_string()).unwrap();
}

/// A tab with the setup on whose adapter reports `mode`, in a project that
/// sets a default mode when `project_mode`.
fn fx_in_mode(mode: &str, project_mode: bool, script: Script) -> Fx {
    let mut script = Script {
        config: sub_script().config,
        ..script
    };
    for o in &mut script.config {
        if o["id"] == "mode" {
            o["currentValue"] = json!(mode);
        }
    }
    let f = fx(script);
    use_setup(&f, true);
    if project_mode {
        project_settings(&f, json!({"permissions": {"defaultMode": "acceptEdits"}}));
    }
    f
}

fn modes_sent(f: &Fx) -> usize {
    let seen = lock(&f.fake.seen);
    seen.methods
        .iter()
        .filter(|m| *m == "session/set_mode")
        .count()
}

#[test]
fn setup_on_loads_only_the_owners_settings_in_an_untrusted_project() {
    let f = fx(sub_script());
    use_setup(&f, true);
    ready(&f);
    let sources = |f: &Fx| {
        lock(&f.fake.seen).session_params.clone().unwrap()["_meta"]["claudeCode"]["options"]
            ["settingSources"]
            .clone()
    };
    assert_eq!(sources(&f), json!(["user"]));
    // No mode of the project's own: Claude Code's default stands, as before.
    assert_eq!(modes_sent(&f), 0);
    let s = spawn(&f, "tests", "go");
    sub_ready(&f, &s);
    assert_eq!(sources(&f), json!(["user"]));
}

#[test]
fn an_untrusted_projects_mode_is_not_followed() {
    let f = fx_in_mode("acceptEdits", true, Script::default());
    ready(&f);
    assert_eq!(modes_sent(&f), 1);
    assert_eq!(
        lock(&f.fake.seen).set_mode.as_ref().unwrap()["modeId"],
        "default"
    );

    let f = fx_in_mode("acceptEdits", true, Script::default());
    trust_project(&f);
    ready(&f);
    assert_eq!(modes_sent(&f), 0, "trusted");

    let f = fx_in_mode("acceptEdits", false, Script::default());
    ready(&f);
    assert_eq!(modes_sent(&f), 0, "the owner's own default");
}

#[test]
fn a_resumed_session_in_an_untrusted_project_is_never_loosened() {
    for (mode, project_mode, sent) in [
        ("default", true, 0),
        ("plan", true, 0),
        ("plan", false, 0),
        ("bypassPermissions", false, 0),
        ("bypassPermissions", true, 1),
    ] {
        let f = fx_in_mode(
            mode,
            project_mode,
            Script {
                load: true,
                ..Script::default()
            },
        );
        // The owner's own, looser default must not be applied either.
        let home = f._dir.path().join("home/.claude");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(
            home.join("settings.json"),
            r#"{"permissions": {"defaultMode": "bypassPermissions"}}"#,
        )
        .unwrap();
        lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), Some("sess-1"));
        ready(&f);
        let seen = lock(&f.fake.seen);
        assert!(seen.methods.iter().any(|m| m == "session/load"));
        assert!(!seen.methods.iter().any(|m| m == "session/new"));
        if let Some(m) = &seen.set_mode {
            assert_eq!(m["modeId"], "default");
        }
        drop(seen);
        assert_eq!(modes_sent(&f), sent, "{mode} {project_mode}");
    }
}

#[test]
fn a_refused_pick_does_not_leave_an_untrusted_projects_mode() {
    let script = || Script {
        mode_error: true,
        ..Script::default()
    };
    let f = fx_in_mode("acceptEdits", true, script());
    f.rt.set_start_pick(&f.id, "mode", "auto").unwrap();
    // The fake refuses Manual too: asked once, and the tab still starts.
    ready(&f);
    assert_eq!(modes_sent(&f), 2);
    assert_eq!(
        lock(&f.fake.seen).set_mode.as_ref().unwrap()["modeId"],
        "default"
    );

    let f = fx_in_mode("acceptEdits", false, script());
    f.rt.set_start_pick(&f.id, "mode", "auto").unwrap();
    ready(&f);
    assert_eq!(modes_sent(&f), 1);
}

#[test]
fn setup_on_sends_no_remembered_mode_or_effort() {
    let f = fx(sub_script());
    use_setup(&f, true);
    f.core
        .update_settings(hmux_core::settings::Settings {
            claude_mode: "acceptEdits".into(),
            claude_effort: Some("low".into()),
            ..f.core.settings()
        })
        .unwrap();
    ready(&f);
    let seen = lock(&f.fake.seen);
    assert!(
        !seen.methods.iter().any(|m| m == "session/set_mode"),
        "{:?}",
        seen.methods
    );
    assert!(seen.set_mode.is_none());
    assert!(seen.set_configs.is_empty(), "{:?}", seen.set_configs);
}

#[test]
fn setup_on_still_applies_explicit_default_model() {
    let f = fx(sub_script());
    use_setup(&f, true);
    saved(&f, Some("opus"), Some("low"));
    ready(&f);
    assert_eq!(
        lock(&f.fake.seen).set_configs,
        [json!({"sessionId": "sess-1", "configId": "model", "value": "opus"})]
    );
}

#[test]
fn setup_on_footer_pick_is_not_saved() {
    let f = fx(sub_script());
    use_setup(&f, true);
    ready(&f);
    f.rt.set_config(&f.id, "effort", "low", true).unwrap();
    f.rt.set_config(&f.id, "mode", "bypassPermissions", true)
        .unwrap();
    wait_for("picks applied", || {
        let c = f.rt.config(&f.id);
        c.iter().any(|o| o.id == "effort" && o.current == "low")
            && c.iter()
                .any(|o| o.id == "mode" && o.current == "bypassPermissions")
    });
    assert_eq!(f.core.settings().claude_effort, None);
    assert_eq!(f.core.settings().claude_mode, "default");
}

#[test]
fn setup_on_subagent_still_gets_the_leads_mode() {
    let f = fx(sub_script());
    use_setup(&f, true);
    ready(&f);
    f.rt.set_config(&f.id, "mode", "bypassPermissions", true)
        .unwrap();
    wait_for("lead mode", || {
        f.rt.config(&f.id)
            .iter()
            .any(|o| o.id == "mode" && o.current == "bypassPermissions")
    });
    let s = spawn(&f, "tests", "go");
    sub_ready(&f, &s);
    assert_eq!(
        lock(&f.fake.seen).set_mode,
        Some(json!({"sessionId": "sess-1", "modeId": "bypassPermissions"}))
    );
}

// ---- Reconnecting to tmux-hosted adapters (relay lines, quiet replay) ----

/// What a test attacher's connection recorded.
struct Attached {
    /// Feeds more lines after the canned replay; dropping it is EOF.
    live: Option<std::io::PipeWriter>,
    /// Everything hmux wrote to the adapter.
    written: Arc<Mutex<Vec<u8>>>,
    killed: Arc<AtomicBool>,
}

impl Attached {
    fn send(&mut self, l: &str) {
        let w = self.live.as_mut().unwrap();
        writeln!(w, "{l}").unwrap();
        w.flush().unwrap();
    }
    fn written(&self) -> String {
        String::from_utf8(lock(&self.written).clone()).unwrap()
    }
}

struct RecWrite(Arc<Mutex<Vec<u8>>>);
impl Write for RecWrite {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        lock(&self.0).extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Install an attacher whose connections replay `streams[agent]` (one line each) and
/// stay open for live lines; agents not listed have no running adapter.
fn attach(f: &Fx, streams: Vec<(String, Vec<String>)>) -> HashMap<String, Attached> {
    attach_slow(f, streams, "", 0)
}

/// [`attach`] where connecting to `slow` takes `ms` (socket I/O, as a busy host's relay).
fn attach_slow(
    f: &Fx,
    streams: Vec<(String, Vec<String>)>,
    slow: &str,
    ms: u64,
) -> HashMap<String, Attached> {
    let mut handles = HashMap::new();
    let mut conns: HashMap<String, Spawned> = HashMap::new();
    for (agent, lines) in streams {
        let (r, mut w) = std::io::pipe().unwrap();
        for l in &lines {
            writeln!(w, "{l}").unwrap();
        }
        w.flush().unwrap();
        let written = Arc::new(Mutex::new(Vec::new()));
        let killed = Arc::new(AtomicBool::new(false));
        let k = killed.clone();
        conns.insert(
            agent.clone(),
            Spawned {
                stdin: Box::new(RecWrite(written.clone())),
                stdout: Box::new(r),
                stderr: Box::new(std::io::empty()),
                kill: Box::new(move || k.store(true, Ordering::SeqCst)),
                persistent: true,
                host_pid: 1,
            },
        );
        handles.insert(
            agent,
            Attached {
                live: Some(w),
                written,
                killed,
            },
        );
    }
    let conns = Mutex::new(conns);
    let slow = slow.to_string();
    f.rt.set_attacher(Arc::new(move |agent: &str| {
        if agent == slow {
            std::thread::sleep(Duration::from_millis(ms));
        }
        lock(&conns).remove(agent)
    }));
    handles
}

fn out(v: Value) -> String {
    format!(">{v}")
}
fn sent(v: Value) -> String {
    format!("<{v}")
}
const LIVE: &str = r#"{"live":true}"#;

fn prompt_req(id: u64, text: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "session/prompt", "params": {"sessionId": "sess-1", "prompt": [{"type": "text", "text": text}]}})
}
fn perm_req(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": {"sessionId": "sess-1",
        "toolCall": {"toolCallId": "t1", "title": "Write a.txt"},
        "options": [{"optionId": "allow-once", "name": "Yes", "kind": "allow_once"}]}})
}
fn chunk(text: &str) -> Value {
    update(
        "sess-1",
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}),
    )
}
fn end_turn(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "end_turn"}})
}
fn prompt_blocks(f: &Fx, id: &str) -> usize {
    f.rt.blocks(id, 0)
        .iter()
        .filter(|b| matches!(b.block, Block::Prompt { .. }))
        .count()
}

#[test]
fn reconnect_rebuilds_the_conversation_quietly() {
    let f = fx(Script::default());
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(7, "hello")),
                out(chunk("hi")),
                out(end_turn(7)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("idle", || {
        lock(&f.sink.statuses)
            .iter()
            .any(|(_, s)| *s == Status::Idle)
    });
    assert_eq!(texts(&f), ["hello", "hi"]);
    assert_eq!(prompt_blocks(&f, &f.id), 1);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
    assert_eq!(status(&f), Status::Idle);
    settle();
    assert!(lock(&f.banners.0).is_empty(), "no banners");
    assert!(!lock(&f.sink.statuses)
        .iter()
        .any(|(_, s)| matches!(s, Status::Done | Status::NeedsYou)));
    assert_eq!(h[&f.id].written(), "", "nothing is re-sent to the adapter");
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 0);
}

#[test]
fn reconnect_skips_agents_without_a_running_adapter() {
    let f = fx(Script::default());
    let _h = attach(&f, vec![]);
    assert_eq!(f.rt.reconnect_all(), 0);
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
}

#[test]
fn reconnect_mid_turn_then_the_turn_finishes_live() {
    let f = fx(Script::default());
    let mut h = attach(
        &f,
        vec![(f.id.clone(), vec![sent(prompt_req(3, "work")), LIVE.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    h.get_mut(&f.id).unwrap().send(&end_turn(3).to_string());
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    wait_for("done", || status(&f) == Status::Done);
    wait_for("Finished banner", || !lock(&f.banners.0).is_empty());
    settle();
    let banners = lock(&f.banners.0).clone();
    assert_eq!(banners.len(), 1, "one Finished banner: {banners:?}");
    assert_eq!(prompt_blocks(&f, &f.id), 1);
}

#[test]
fn reconnect_with_an_open_permission_card() {
    let f = fx(Script::default());
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![sent(prompt_req(2, "write")), out(perm_req(40)), LIVE.into()],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("needs you", || status(&f) == Status::NeedsYou);
    let AcpTabState::Permission { request_id, .. } = f.rt.state(&f.id) else {
        panic!("no card: {:?}", f.rt.state(&f.id))
    };
    assert_eq!(request_id, "40");
    assert!(
        lock(&f.banners.0).is_empty(),
        "no banner for a card opened while closed"
    );
    f.rt.answer_permission(&f.id, "40", "allow-once").unwrap();
    let w: Value = serde_json::from_str(h[&f.id].written().trim()).unwrap();
    assert_eq!(w["id"], json!(40));
    assert_eq!(w["result"]["outcome"]["optionId"], json!("allow-once"));
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
}

#[test]
fn answered_card_in_the_log_stays_answered() {
    let f = fx(Script::default());
    let answer = json!({"jsonrpc": "2.0", "id": 40, "result": {"outcome": {"outcome": "selected", "optionId": "allow-once"}}});
    let _h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(2, "write")),
                out(perm_req(40)),
                sent(answer),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
}

#[test]
fn eof_without_exited_after_reconnect_is_crashed() {
    let f = fx(Script::default());
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![out(chunk("x")), r#"!"boom\n""#.into(), LIVE.into()],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("idle", || status(&f) == Status::Idle);
    h.get_mut(&f.id).unwrap().live = None;
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
    let AcpTabState::Crashed { stderr_tail } = f.rt.state(&f.id) else {
        unreachable!()
    };
    assert!(stderr_tail.contains("boom"), "{stderr_tail}");
}

#[test]
fn exited_line_after_reconnect_ends_the_tab_like_eof() {
    let f = fx(Script::default());
    let _h = attach(
        &f,
        vec![(f.id.clone(), vec![LIVE.into(), r#"{"exited":1}"#.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
}

#[test]
fn detach_all_leaves_persistent_adapters_running() {
    let f = fx(Script {
        persistent: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || {
        f.rt.state(&f.id) == AcpTabState::Ready && texts(&f).len() == 2
    });
    f.rt.detach_all();
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
    settle();
    assert!(!f.fake.killed.load(Ordering::SeqCst), "kill not called");
    assert!(!lock(&f.sink.states)
        .iter()
        .any(|(_, s)| matches!(s, AcpTabState::Crashed { .. })));
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
}

#[test]
fn detach_all_still_ends_plain_adapters() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.detach_all();
    assert!(f.fake.killed.load(Ordering::SeqCst));
}

#[test]
fn a_subagent_turn_that_finished_while_closed_does_not_wake_the_lead() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    let sub = {
        let mut store = lock(&f.core.store);
        let ws = store
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .workspace_id
            .clone();
        store
            .add_acp_subagent(&ws, &AgentId(f.id.clone()), "helper")
            .unwrap()
            .0
    };
    let h = attach(
        &f,
        vec![(
            sub.clone(),
            vec![
                sent(prompt_req(4, "do it")),
                out(chunk("done it")),
                out(end_turn(4)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("sub idle", || {
        lock(&f.sink.statuses)
            .iter()
            .any(|(a, s)| *a == sub && *s == Status::Idle)
    });
    // An idle, untouched subagent nobody is looking at goes after the leave grace (0 here),
    // reconnected or not.
    wait_for("sub tidied", || h[&sub].killed.load(Ordering::SeqCst));
    settle();
    let info = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .clone()
        .unwrap();
    assert!(
        info.pending_wakes.is_empty(),
        "no wake: {:?}",
        info.pending_wakes
    );
    assert!(info.pending_notes.is_empty(), "no note");
    assert_eq!(f.rt.state(&sub), AcpTabState::NotStarted);
    assert_eq!(
        f.rt.state(&f.id),
        AcpTabState::NotStarted,
        "the lead is not started"
    );
}

fn lead_session_new(token: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/p", "mcpServers": [{"name": "hmux", "command": "hmux-hook", "args": ["mcp"], "env": [
        {"name": "HMUX_SOCKET", "value": "/s"}, {"name": "HMUX_MCP_TOKEN", "value": token}, {"name": "HMUX_MCP_ROLE", "value": "lead"}]}]}})
}

/// [`lead_session_new`] as hmux sends it for `agent`.
fn lead_session_new_for(agent: &str, token: &str) -> Value {
    let mut v = lead_session_new(token);
    v["params"]["mcpServers"][0]["env"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "HMUX_AGENT_ID", "value": agent}));
    v
}

#[test]
fn a_reconnected_lead_keeps_its_subagent_tools() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/s".into(), "hmux-hook".into());
    let _h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(lead_session_new_for(&f.id, "tok-old")),
                out(json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "sess-1"}})),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert!(
        f.rt.token_ok(&f.id, "tok-old"),
        "the still-running MCP server's token works"
    );
    assert!(!f.rt.token_ok(&f.id, "tok-other"));
    assert!(!f.rt.token_ok(&f.id, ""));
    let bad = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "spawn_agent", "tok-other", json!({"prompt": "go"})),
    )
    .unwrap();
    assert_eq!(
        bad.error.unwrap().message,
        "not this Claude tab's subagent tools",
        "a token was recovered: no restart message"
    );
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(
            &f.id,
            "spawn_agent",
            "tok-old",
            json!({"prompt": "go", "name": "tests", "background": true}),
        ),
    )
    .unwrap();
    assert!(mcp_text(&r).contains("tests"), "{}", mcp_text(&r));
    assert_eq!(f.rt.subagents(&f.id)[0].name, "tests");
}

/// A subagent of the fixture's lead, in the store only (as after a relaunch).
fn stored_sub(f: &Fx, name: &str) -> String {
    let mut store = lock(&f.core.store);
    let ws = store
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .workspace_id
        .clone();
    store
        .add_acp_subagent(&ws, &AgentId(f.id.clone()), name)
        .unwrap()
        .0
}

fn set_turn(f: &Fx, sub: &str, origin: &str, prompt_id: u64) {
    let mut store = lock(&f.core.store);
    store
        .agent_mut(&AgentId(sub.to_string()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .turn = Some(hmux_core::store::PersistedTurn {
        origin: origin.into(),
        prompt_id,
    });
    store.save().unwrap();
}

fn stored_turn(f: &Fx, sub: &str) -> Option<hmux_core::store::PersistedTurn> {
    lock(&f.core.store)
        .agent(&AgentId(sub.to_string()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .turn
        .clone()
}

fn lead_info(f: &Fx) -> hmux_core::store::AcpAgentInfo {
    lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .clone()
        .unwrap()
}

/// Prompts the lead was sent that carry `text`.
fn lead_prompts_with(f: &Fx, text: &str) -> usize {
    lock(&f.fake.seen)
        .prompt_texts
        .iter()
        .filter(|t| t.contains(text))
        .count()
}

const REPORT: &str = r#"[Subagent "helper" replied: done it]"#;

#[test]
fn a_subagent_mid_turn_at_reconnect_wakes_its_lead_when_it_finishes() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    let sub = stored_sub(&f, "helper");
    set_turn(&f, &sub, "lead", 4);
    let mut h = attach(
        &f,
        vec![(sub.clone(), vec![sent(prompt_req(4, "do it")), LIVE.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("sub running", || f.rt.state(&sub) == AcpTabState::Running);
    assert_eq!(
        f.rt.subagents(&f.id)[0].origin_running,
        Some(Origin::Lead),
        "the turn's origin is restored"
    );
    let live = h.get_mut(&sub).unwrap();
    live.send(&out(chunk("done it")));
    live.send(&out(end_turn(4)));
    wait_for("lead woken with the report", || {
        lead_prompts_with(&f, REPORT) == 1
    });
    wait_for("sub tidied", || h[&sub].killed.load(Ordering::SeqCst));
    assert_eq!(f.rt.state(&sub), AcpTabState::NotStarted);
    assert_eq!(stored_turn(&f, &sub), None, "handled: no longer stored");
    settle();
    assert_eq!(lead_prompts_with(&f, REPORT), 1, "woken once");
}

#[test]
fn a_subagent_turn_that_finished_while_closed_is_reported_once() {
    let f = fx(Script::default());
    // Tidy off: the host keeps running, so hmux can quit and reconnect to it again.
    f.rt.set_auto_tidy(false);
    let sub = stored_sub(&f, "helper");
    set_turn(&f, &sub, "lead", 4);
    let replay = vec![
        sent(prompt_req(4, "do it")),
        out(chunk("done it")),
        out(end_turn(4)),
        LIVE.into(),
    ];
    let _h = attach(&f, vec![(sub.clone(), replay.clone())]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("lead woken with the report", || {
        lead_prompts_with(&f, REPORT) == 1
    });
    assert_eq!(stored_turn(&f, &sub), None);
    settle();
    assert!(
        lock(&f.banners.0)
            .iter()
            .all(|b| !format!("{b:?}").contains("helper")),
        "no banner for the subagent's past turn"
    );
    // hmux quits and comes back again with the same log: the report is not sent twice.
    wait_for("lead idle", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.detach_all();
    let _h2 = attach(&f, vec![(sub.clone(), replay)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("sub replayed", || f.rt.state(&sub) == AcpTabState::Ready);
    settle();
    let info = lead_info(&f);
    assert!(
        info.pending_wakes.is_empty() && info.pending_notes.is_empty(),
        "{:?} {:?}",
        info.pending_wakes,
        info.pending_notes
    );
    assert_eq!(lead_prompts_with(&f, REPORT), 1, "reported once");
}

#[test]
fn reports_of_several_subagents_reconnecting_at_once_reach_the_lead_once_each() {
    let f = fx(Script::default());
    let names = ["s0", "s1", "s2", "s3"];
    let mut streams = Vec::new();
    for n in names {
        let sub = stored_sub(&f, n);
        set_turn(&f, &sub, "lead", 4);
        streams.push((
            sub,
            vec![
                sent(prompt_req(4, "do it")),
                out(chunk(&format!("{n} done"))),
                out(end_turn(4)),
                LIVE.into(),
            ],
        ));
    }
    let _h = attach(&f, streams);
    assert_eq!(f.rt.reconnect_all(), 4);
    let told = |n: &str| lead_prompts_with(&f, &format!(r#"[Subagent "{n}" replied: {n} done]"#));
    wait_for("lead told of all four", || {
        names.iter().all(|n| told(n) >= 1)
    });
    wait_for("lead idle", || {
        f.rt.state(&f.id) == AcpTabState::Ready && lead_info(&f).pending_wakes.is_empty()
    });
    settle();
    for n in names {
        assert_eq!(
            told(n),
            1,
            "{n} reported once: {:?}",
            lock(&f.fake.seen).prompt_texts
        );
    }
}

#[test]
fn a_reconnecting_lead_gets_its_subagents_reports_once_after_its_own_replay() {
    let f = fx(Script::default());
    store_sid(&f);
    let mut streams = vec![(
        f.id.clone(),
        vec![
            sent(prompt_req(3, "plan")),
            out(chunk("planned")),
            out(end_turn(3)),
        ],
    )];
    for n in ["s0", "s1"] {
        let sub = stored_sub(&f, n);
        set_turn(&f, &sub, "lead", 4);
        streams.push((
            sub,
            vec![
                sent(prompt_req(4, "do it")),
                out(chunk(&format!("{n} done"))),
                out(end_turn(4)),
                LIVE.into(),
            ],
        ));
    }
    let mut h = attach(&f, streams);
    assert_eq!(f.rt.reconnect_all(), 3);
    // Both subagents go live (their reports queued) while the lead is still replaying.
    wait_for("reports queued", || lead_info(&f).pending_wakes.len() == 2);
    wait_for("lead replayed", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(
        h[&f.id].written(),
        "",
        "nothing sent to a lead still replaying"
    );
    h.get_mut(&f.id).unwrap().send(LIVE);
    wait_for("wake sent", || h[&f.id].written().contains("s1 done"));
    settle();
    let w = h[&f.id].written();
    let prompts: Vec<&str> = w.lines().filter(|l| l.contains("session/prompt")).collect();
    assert_eq!(prompts.len(), 1, "one wake: {prompts:?}");
    for n in ["s0", "s1"] {
        assert_eq!(
            w.matches(&format!(r#"[Subagent \"{n}\" replied: {n} done]"#))
                .count(),
            1,
            "{n} once: {w}"
        );
    }
    assert!(
        f.rt.queue(&f.id).is_empty(),
        "nothing left in the lead's queue"
    );
}

/// A writer whose adapter is gone: every write fails.
struct DeadPipe;
impl Write for DeadPipe {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }
}

const WAKE: &str = r#"<hmux-note>[Subagent "helper" replied: done it]</hmux-note>"#;

#[test]
fn an_owed_report_stays_saved_until_the_prompt_carrying_it_is_written() {
    let f = fx(Script::default());
    store_sid(&f);
    // The lead is live, but the prompt never reaches its adapter (hmux hangs or dies first).
    let (r, mut w) = std::io::pipe().unwrap();
    writeln!(w, "{LIVE}").unwrap();
    let conn = Mutex::new(Some(Spawned {
        stdin: Box::new(DeadPipe),
        stdout: Box::new(r),
        stderr: Box::new(std::io::empty()),
        kill: Box::new(|| {}),
        persistent: true,
        host_pid: 1,
    }));
    f.rt.set_attacher(Arc::new(move |_: &str| lock(&conn).take()));
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("lead live", || {
        f.rt.state(&f.id) == AcpTabState::Ready && !lock(&f.rt.0.tabs)[&f.id].quiet
    });
    set_pending(
        &f,
        vec![NoteKind::OwnerToSub {
            sub: "helper".into(),
            text: "skip it".into(),
        }],
        vec![WAKE.into()],
    );
    f.rt.deliver_pending_all();
    wait_for("wake attempted", || {
        f.rt.state(&f.id) == AcpTabState::Running
    });
    settle();
    let disk = Store::load(&f.core.paths.store).unwrap();
    let info = disk
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .clone()
        .unwrap();
    assert_eq!(
        info.pending_wakes,
        vec![WAKE.to_string()],
        "the report is still owed after a crash"
    );
    assert_eq!(info.pending_notes.len(), 1, "so is the note");
    drop(w);
}

fn set_in_flight(f: &Fx, prompt_id: u64) {
    let mut store = lock(&f.core.store);
    let info = store
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap();
    info.in_flight = vec![hmux_core::store::InFlight {
        prompt_id,
        wakes: vec![WAKE.into()],
        notes: vec![NoteKind::OwnerToSub {
            sub: "helper".into(),
            text: "skip it".into(),
        }],
    }];
    store.save().unwrap();
}

#[test]
fn a_report_whose_prompt_was_written_before_a_crash_is_not_sent_again() {
    let f = fx(Script::default());
    store_sid(&f);
    // hmux wrote prompt 3 carrying the wake (it is in the host's log) and died before it saved that.
    set_in_flight(&f, 3);
    let carried = format!(
        "{}\n\n{WAKE}",
        super::notes::render_note(&NoteKind::OwnerToSub {
            sub: "helper".into(),
            text: "skip it".into()
        })
    );
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(3, &carried)),
                out(chunk("ok")),
                out(end_turn(3)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("lead live", || !lock(&f.rt.0.tabs)[&f.id].quiet);
    f.rt.deliver_pending_all();
    settle();
    let info = lead_info(&f);
    assert!(
        info.pending_wakes.is_empty() && info.pending_notes.is_empty() && info.in_flight.is_empty(),
        "{info:?}"
    );
    assert_eq!(
        h[&f.id].written(),
        "",
        "delivered once, by the hmux that wrote it"
    );
}

#[test]
fn a_report_in_flight_whose_prompt_never_reached_the_adapter_is_delivered_once() {
    let f = fx(Script::default());
    store_sid(&f);
    // hmux took the wake for prompt 3 and died before writing it: the log ends at prompt 2.
    set_in_flight(&f, 3);
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(2, "earlier")),
                out(end_turn(2)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("wake sent", || h[&f.id].written().contains("done it"));
    h.get_mut(&f.id).unwrap().send(&out(end_turn(3)));
    wait_for("lead idle", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.deliver_pending_all();
    settle();
    let w = h[&f.id].written();
    assert_eq!(
        w.lines().filter(|l| l.contains("session/prompt")).count(),
        1,
        "{w}"
    );
    assert!(w.contains("skip it"), "the note went with it: {w}");
    let info = lead_info(&f);
    assert!(
        info.pending_wakes.is_empty() && info.pending_notes.is_empty() && info.in_flight.is_empty(),
        "{info:?}"
    );
}

#[test]
fn reconnecting_never_removes_a_subagent_that_is_still_running() {
    let f = fx(Script::default());
    store_sid(&f);
    f.rt.set_auto_tidy(true);
    f.rt.set_keep_chips(false);
    // A chip left from an earlier run, and a subagent the lead started that was still working at the quit.
    let chip = stored_sub(&f, "s1");
    let long = stored_sub(&f, "long2");
    set_turn(&f, &long, "lead", 4);
    // The lead's own turn ended while hmux was closed; reconnecting to `long2` comes later.
    let mut h = attach_slow(
        &f,
        vec![
            (
                f.id.clone(),
                vec![
                    sent(prompt_req(3, "plan")),
                    out(chunk("planned")),
                    out(end_turn(3)),
                    LIVE.into(),
                ],
            ),
            (
                long.clone(),
                vec![sent(prompt_req(4, "count")), LIVE.into()],
            ),
        ],
        &long,
        400,
    );
    assert_eq!(f.rt.reconnect_all(), 2);
    wait_for("long2 running", || {
        f.rt.state(&long) == AcpTabState::Running
    });
    let ids: Vec<String> = f.rt.subagents(&f.id).into_iter().map(|s| s.id).collect();
    assert!(
        ids.contains(&long),
        "the running subagent was removed during the reconnect: {ids:?}"
    );
    assert!(!h[&long].killed.load(Ordering::SeqCst), "and stopped");
    assert!(
        ids.contains(&chip),
        "the run is not over while a subagent works"
    );
    let live = h.get_mut(&long).unwrap();
    live.send(&out(chunk("done it")));
    live.send(&out(end_turn(4)));
    wait_for("lead woken with the report", || {
        h[&f.id]
            .written()
            .contains(r#"[Subagent \"long2\" replied: done it]"#)
    });
}

#[test]
fn the_run_is_not_over_while_a_subagent_is_replaying_its_owed_turn() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    f.rt.set_keep_chips(false);
    let chip = stored_sub(&f, "chip");
    let owed = stored_sub(&f, "owed");
    set_turn(&f, &owed, "lead", 4);
    // Its host's log is still being replayed (no live marker yet).
    let _h = attach(&f, vec![(owed.clone(), vec![sent(prompt_req(4, "do it"))])]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("replaying", || f.rt.state(&owed) == AcpTabState::Running);
    f.rt.tidy_due();
    let ids: Vec<String> = f.rt.subagents(&f.id).into_iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        vec![chip.clone(), owed.clone()],
        "a subagent with a turn still to report keeps the run open"
    );
}

#[test]
fn a_saved_turn_with_no_adapter_does_not_keep_the_chips_forever() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    f.rt.set_keep_chips(false);
    let _chip = stored_sub(&f, "chip");
    let owed = stored_sub(&f, "owed");
    // A saved turn that can never end: no host, no adapter, not running.
    set_turn(&f, &owed, "lead", 4);
    f.rt.tidy_due();
    assert!(
        f.rt.subagents(&f.id).is_empty(),
        "the run is over: {:?}",
        f.rt.subagents(&f.id)
    );
}

#[test]
fn a_stale_saved_turn_is_forgotten_when_its_subagent_comes_up_idle() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    f.rt.set_keep_chips(false);
    let chip = stored_sub(&f, "chip");
    let sub = stored_sub(&f, "helper");
    lock(&f.core.store)
        .agent_mut(&AgentId(sub.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .owner_touched = true;
    // Saved as prompt 4, which never made it into the log (hmux died between the two).
    set_turn(&f, &sub, "lead", 4);
    let _h = attach(
        &f,
        vec![(
            sub.clone(),
            vec![
                sent(prompt_req(3, "earlier")),
                out(end_turn(3)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("sub live", || {
        f.rt.state(&sub) == AcpTabState::Ready && !lock(&f.rt.0.tabs)[&sub].quiet
    });
    assert_eq!(stored_turn(&f, &sub), None, "nothing to wait for");
    f.rt.tidy_due();
    let ids: Vec<String> = f.rt.subagents(&f.id).into_iter().map(|s| s.id).collect();
    assert!(!ids.contains(&chip), "the run is over: {ids:?}");
}

#[test]
fn without_a_tmux_host_saved_turns_are_not_reported_lost() {
    let f = fx(Script::default());
    let sub = stored_sub(&f, "helper");
    set_turn(&f, &sub, "lead", 4);
    // No attacher: hmux could not reach any host (hmux-hook missing), so it knows nothing.
    f.rt.idle_unreconnected();
    assert!(stored_turn(&f, &sub).is_some());
    assert!(lead_info(&f).pending_wakes.is_empty());
}

#[test]
fn a_subagent_turn_lost_with_its_host_while_closed_is_reported_and_settles() {
    let f = fx(Script::default());
    let sub = stored_sub(&f, "helper");
    set_turn(&f, &sub, "lead", 4);
    let _h = attach(&f, vec![]);
    assert_eq!(f.rt.reconnect_all(), 0);
    f.rt.idle_unreconnected();
    assert_eq!(
        stored_turn(&f, &sub),
        None,
        "nothing is left owed by a host that is gone"
    );
    let wakes = lead_info(&f).pending_wakes;
    assert!(
        wakes.len() == 1 && wakes[0].contains("helper") && wakes[0].contains("its adapter stopped"),
        "{wakes:?}"
    );
}

#[test]
fn a_new_report_with_the_same_text_as_a_delivered_one_is_delivered_once() {
    let f = fx(Script::default());
    store_sid(&f);
    // The lead's host log holds an earlier wake with this very text, delivered back then;
    // a new report with the same text is owed now.
    set_pending(&f, vec![], vec![WAKE.into()]);
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(3, WAKE)),
                out(chunk("ok")),
                out(end_turn(3)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("wake sent", || {
        h[&f.id].written().contains("session/prompt")
    });
    h.get_mut(&f.id).unwrap().send(&out(end_turn(4)));
    wait_for("lead idle", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.deliver_pending_all();
    settle();
    let w = h[&f.id].written();
    assert_eq!(
        w.lines().filter(|l| l.contains("session/prompt")).count(),
        1,
        "delivered exactly once: {w}"
    );
    assert!(lead_info(&f).pending_wakes.is_empty());
}

#[test]
fn only_the_leads_own_token_is_recovered_from_a_replayed_session() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/s".into(), "hmux-hook".into());
    // Another agent's server, and one that names no agent: neither is this lead's.
    let mut new = lead_session_new_for("someone-else", "tok-theirs");
    let anon = lead_session_new("tok-anon")["params"]["mcpServers"][0].clone();
    new["params"]["mcpServers"]
        .as_array_mut()
        .unwrap()
        .push(anon);
    let _h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(new),
                out(json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "sess-1"}})),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert!(!f.rt.token_ok(&f.id, "tok-theirs"));
    assert!(!f.rt.token_ok(&f.id, "tok-anon"));
    let bad = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "spawn_agent", "tok-theirs", json!({"prompt": "go"})),
    )
    .unwrap();
    assert_eq!(
        bad.error.unwrap().message,
        "hmux restarted; restart this tab to use subagents again"
    );
}

#[test]
fn a_turn_the_previous_hmux_already_reported_is_not_reported_again() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    let sub = stored_sub(&f, "helper");
    // Turn 4 was reported (and cleared); a stale turn id from an earlier turn does not match either.
    set_turn(&f, &sub, "lead", 2);
    let h = attach(
        &f,
        vec![(
            sub.clone(),
            vec![
                sent(prompt_req(4, "do it")),
                out(chunk("done it")),
                out(end_turn(4)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("sub idle", || {
        lock(&f.sink.statuses)
            .iter()
            .any(|(a, s)| *a == sub && *s == Status::Idle)
    });
    // Idle and untouched: closed after the leave grace (0 here) like any other.
    wait_for("sub tidied", || h[&sub].killed.load(Ordering::SeqCst));
    settle();
    let info = lead_info(&f);
    assert!(info.pending_wakes.is_empty() && info.pending_notes.is_empty());
    assert_eq!(lead_prompts_with(&f, REPORT), 0);
    assert_eq!(
        f.rt.state(&f.id),
        AcpTabState::NotStarted,
        "the lead is not started"
    );
}

#[test]
fn owner_typed_turn_at_reconnect_does_not_wake_the_lead() {
    let f = fx(Script::default());
    f.rt.set_auto_tidy(true);
    // One owner turn ended while hmux was closed, another is still running.
    let done = stored_sub(&f, "helper");
    set_turn(&f, &done, "owner", 4);
    let running = stored_sub(&f, "other");
    set_turn(&f, &running, "owner", 6);
    let mut h = attach(
        &f,
        vec![
            (
                done.clone(),
                vec![
                    sent(prompt_req(4, "do it")),
                    out(chunk("done it")),
                    out(end_turn(4)),
                    LIVE.into(),
                ],
            ),
            (
                running.clone(),
                vec![sent(prompt_req(6, "go on")), LIVE.into()],
            ),
        ],
    );
    assert_eq!(f.rt.reconnect_all(), 2);
    wait_for("running", || f.rt.state(&running) == AcpTabState::Running);
    let live = h.get_mut(&running).unwrap();
    live.send(&out(chunk("went on")));
    live.send(&out(end_turn(6)));
    wait_for("both noted", || lead_info(&f).pending_notes.len() == 2);
    settle();
    let info = lead_info(&f);
    assert!(
        info.pending_wakes.is_empty(),
        "no wake: {:?}",
        info.pending_wakes
    );
    let notes: Vec<String> = info
        .pending_notes
        .iter()
        .map(super::notes::render_note)
        .collect();
    assert!(
        notes.iter().any(|n| n.contains("done it")) && notes.iter().any(|n| n.contains("went on")),
        "{notes:?}"
    );
    assert_eq!(
        f.rt.state(&f.id),
        AcpTabState::NotStarted,
        "the lead is not started"
    );
    assert!(
        !h[&done].killed.load(Ordering::SeqCst) && !h[&running].killed.load(Ordering::SeqCst),
        "owner turns are not tidied"
    );
    assert_eq!(
        (stored_turn(&f, &done), stored_turn(&f, &running)),
        (None, None)
    );
}

/// hmux restarts: a fresh runtime over the same store (tabs, tokens and timers are gone),
/// set up as `fx` sets one up.
fn restarted(f: Fx) -> Fx {
    let (l, fake) = launcher(Script {
        lead_id: f.id.clone(),
        ..Script::default()
    });
    let rt = AcpRuntime::new(f.core.clone(), f.sink.clone(), l);
    rt.set_auto_tidy(false);
    rt.set_tidy_delays(0, 0);
    rt.set_keep_chips(true);
    Fx { rt, fake, ..f }
}

fn stored_owner_touched(f: &Fx, sub: &str) -> bool {
    lock(&f.core.store)
        .agent(&AgentId(sub.to_string()))
        .unwrap()
        .acp
        .as_ref()
        .unwrap()
        .owner_touched
}

#[test]
fn a_subagent_the_owner_typed_to_is_never_auto_closed_after_a_reconnect() {
    let f = fx(Script::default());
    let s = spawn(&f, "helper", "go");
    sub_ready(&f, &s);
    assert!(
        !stored_owner_touched(&f, &s.id),
        "the lead's turn alone does not count"
    );
    f.rt.prompt(&s.id, "and this too").unwrap();
    wait_for("owner turn done", || {
        f.rt.state(&s.id) == AcpTabState::Ready && prompt_blocks(&f, &s.id) == 2
    });
    assert!(stored_owner_touched(&f, &s.id), "kept in the store");
    let f = restarted(f);
    f.rt.set_auto_tidy(true);
    f.rt.set_keep_chips(false);
    // Its host kept running; the log has no turn hmux still owes anyone.
    let h = attach(
        &f,
        vec![(
            s.id.clone(),
            vec![
                sent(prompt_req(4, "and this too")),
                out(chunk("ok")),
                out(end_turn(4)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("sub ready", || f.rt.state(&s.id) == AcpTabState::Ready);
    for _ in 0..3 {
        f.rt.tidy_due();
        settle();
    }
    assert!(!h[&s.id].killed.load(Ordering::SeqCst), "never auto-closed");
    assert_eq!(f.rt.state(&s.id), AcpTabState::Ready);
    assert!(f.rt.subagents(&f.id)[0].owner_touched);
}

#[test]
fn a_stopped_subagent_the_owner_typed_to_keeps_its_chip_after_a_restart() {
    let f = fx(Script::default());
    let typed = stored_sub(&f, "typed");
    let plain = stored_sub(&f, "plain");
    lock(&f.core.store)
        .agent_mut(&AgentId(typed.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap()
        .owner_touched = true;
    f.rt.set_auto_tidy(true);
    f.rt.set_keep_chips(false);
    // The lead's run is over (idle, nothing owed, no subagent up): chips go, except the typed-to one.
    f.rt.tidy_due();
    let left: Vec<String> = f.rt.subagents(&f.id).into_iter().map(|s| s.id).collect();
    assert_eq!(left, vec![typed.clone()], "{plain} removed, {typed} kept");
    assert!(
        f.rt.subagents(&f.id)[0].owner_touched,
        "the lead's view says so before its tab exists"
    );
}

#[test]
fn a_reconnected_subagent_finishing_a_lead_turn_gets_the_finish_grace_and_reports_once() {
    let f = fx(Script::default());
    f.rt.set_tidy_delays(800, 0);
    f.rt.set_auto_tidy(true);
    let sub = stored_sub(&f, "helper");
    set_turn(&f, &sub, "lead", 4);
    let mut h = attach(
        &f,
        vec![(sub.clone(), vec![sent(prompt_req(4, "do it")), LIVE.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("sub running", || f.rt.state(&sub) == AcpTabState::Running);
    let live = h.get_mut(&sub).unwrap();
    live.send(&out(chunk("done it")));
    live.send(&out(end_turn(4)));
    wait_for("sub finished", || f.rt.state(&sub) == AcpTabState::Ready);
    let finished = Instant::now();
    wait_for("lead woken with the report", || {
        lead_prompts_with(&f, REPORT) == 1
    });
    std::thread::sleep(Duration::from_millis(300).saturating_sub(finished.elapsed()));
    assert!(
        !h[&sub].killed.load(Ordering::SeqCst),
        "up for the finish grace, not the leave grace"
    );
    wait_for("sub tidied after the finish grace", || {
        h[&sub].killed.load(Ordering::SeqCst)
    });
    assert!(
        finished.elapsed() >= Duration::from_millis(700),
        "closed after {:?}",
        finished.elapsed()
    );
    assert_eq!(stored_turn(&f, &sub), None);
    settle();
    assert_eq!(lead_prompts_with(&f, REPORT), 1, "reported once");
}

#[test]
fn a_lead_turn_that_finished_while_closed_gets_the_finish_grace_from_the_reconnect() {
    let f = fx(Script::default());
    f.rt.set_tidy_delays(800, 0);
    f.rt.set_auto_tidy(true);
    let sub = stored_sub(&f, "helper");
    set_turn(&f, &sub, "lead", 4);
    let h = attach(
        &f,
        vec![(
            sub.clone(),
            vec![
                sent(prompt_req(4, "do it")),
                out(chunk("done it")),
                out(end_turn(4)),
                LIVE.into(),
            ],
        )],
    );
    let start = Instant::now();
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("lead woken with the report", || {
        lead_prompts_with(&f, REPORT) == 1
    });
    std::thread::sleep(Duration::from_millis(300).saturating_sub(start.elapsed()));
    assert!(
        !h[&sub].killed.load(Ordering::SeqCst),
        "up for the finish grace"
    );
    wait_for("sub tidied after the finish grace", || {
        h[&sub].killed.load(Ordering::SeqCst)
    });
    assert!(
        start.elapsed() >= Duration::from_millis(700),
        "closed after {:?}",
        start.elapsed()
    );
    settle();
    assert_eq!(lead_prompts_with(&f, REPORT), 1, "reported once");
}

#[test]
fn a_reconnected_tab_answers_its_next_request_with_a_fresh_id() {
    let f = fx(Script::default());
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![sent(prompt_req(9, "a")), out(end_turn(9)), LIVE.into()],
        )],
    );
    {
        let mut store = lock(&f.core.store);
        store.set_acp_session_id(&AgentId(f.id.clone()), Some("sess-1"));
    }
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.prompt(&f.id, "b").unwrap();
    let w: Value = serde_json::from_str(h[&f.id].written().trim()).unwrap();
    assert_eq!(w["method"], json!("session/prompt"));
    assert_eq!(w["id"], json!(10));
}

#[test]
fn a_replay_cut_short_does_not_leave_the_tab_quiet() {
    let f = fx(Script::default());
    let mut h = attach(&f, vec![(f.id.clone(), vec![sent(prompt_req(1, "old"))])]);
    // No live marker: the connection ends mid-replay.
    h.get_mut(&f.id).unwrap().live = None;
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("done", || status(&f) == Status::Done);
    wait_for("Finished banner", || !lock(&f.banners.0).is_empty());
}

fn store_sid(f: &Fx) {
    lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), Some("sess-1"));
}

#[test]
fn a_prompt_typed_during_replay_is_sent_once_after_live() {
    let f = fx(Script::default());
    store_sid(&f);
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![sent(prompt_req(7, "old")), out(end_turn(7))],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("replayed", || {
        f.rt.state(&f.id) == AcpTabState::Ready && texts(&f) == ["old"]
    });
    // Still replaying: nothing may be written yet, whatever the state says.
    f.rt.prompt(&f.id, "next").unwrap();
    settle();
    assert_eq!(h[&f.id].written(), "", "nothing written while replaying");
    h.get_mut(&f.id).unwrap().send(LIVE);
    wait_for("sent", || h[&f.id].written().contains("next"));
    settle();
    let w = h[&f.id].written();
    assert_eq!(w.lines().count(), 1, "sent exactly once: {w}");
    let v: Value = serde_json::from_str(w.trim()).unwrap();
    assert_eq!(v["method"], json!("session/prompt"));
    assert_eq!(v["id"], json!(8));
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    assert_eq!(status(&f), Status::Running);
}

#[test]
fn a_prompt_typed_while_replay_is_starting_is_sent_after_live() {
    let f = fx(Script::default());
    store_sid(&f);
    let mut h = attach(&f, vec![(f.id.clone(), vec![])]);
    assert_eq!(f.rt.reconnect_all(), 1);
    f.rt.prompt(&f.id, "first").unwrap();
    f.rt.prompt(&f.id, "second").unwrap();
    h.get_mut(&f.id).unwrap().send(LIVE);
    wait_for("first sent", || h[&f.id].written().contains("first"));
    settle();
    assert_eq!(
        h[&f.id].written().lines().count(),
        1,
        "the second waits for the turn"
    );
    assert_eq!(f.rt.queue(&f.id).len(), 1);
}

#[test]
fn a_user_pick_pending_mid_turn_answered_live_keeps_the_turn_running() {
    let f = fx(Script::default());
    store_sid(&f);
    let pick = json!({"jsonrpc": "2.0", "id": 4, "method": "session/set_config_option", "params": {"sessionId": "sess-1", "configId": "model", "value": "opus"}});
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![sent(prompt_req(3, "work")), sent(pick), LIVE.into()],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    f.rt.prompt(&f.id, "queued").unwrap();
    assert_eq!(f.rt.queue(&f.id).len(), 1);
    let opts = json!([{"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "opus",
        "options": [{"value": "default", "name": "Default"}, {"value": "opus", "name": "Opus"}]}]);
    h.get_mut(&f.id)
        .unwrap()
        .send(&json!({"jsonrpc": "2.0", "id": 4, "result": {"configOptions": opts}}).to_string());
    wait_for("config", || {
        f.rt.config(&f.id).iter().any(|o| o.current == "opus")
    });
    settle();
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    assert_eq!(h[&f.id].written(), "", "nothing extra sent");
    assert_eq!(f.rt.queue(&f.id).len(), 1);
}

#[test]
fn an_unknown_adapter_request_replayed_is_not_answered_again() {
    let f = fx(Script::default());
    let req = json!({"jsonrpc": "2.0", "id": 77, "method": "fs/read_text_file", "params": {"path": "/x"}});
    let h = attach(&f, vec![(f.id.clone(), vec![out(req), LIVE.into()])]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(h[&f.id].written(), "");
}

#[test]
fn a_replayed_steer_shows_once_when_it_joined_the_turn() {
    let f = fx(Script::default());
    store_sid(&f);
    let steer = |id: u64, text: &str| {
        json!({"jsonrpc": "2.0", "id": id, "method": "_session/steering",
        "params": {"sessionId": "sess-1", "prompt": [{"type": "text", "text": text}, {"type": "resource_link", "uri": "file:///a/b.txt", "name": "b.txt"}]}})
    };
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(3, "work")),
                sent(steer(4, "also")),
                out(json!({"jsonrpc": "2.0", "id": 4, "result": {"outcome": "injected"}})),
                sent(steer(5, "late")),
                out(
                    json!({"jsonrpc": "2.0", "id": 5, "result": {"outcome": "promptRequired", "reason": "noRunningTurn"}}),
                ),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("replayed", || {
        prompt_texts(&f) == ["work", "also\n\n@b.txt"]
    });
    h.get_mut(&f.id).unwrap().send(LIVE);
    wait_for("running", || status(&f) == Status::Running);
    settle();
    assert_eq!(
        prompt_texts(&f),
        ["work", "also\n\n@b.txt"],
        "the refused one is not shown"
    );
    assert_eq!(h[&f.id].written(), "", "nothing sent again");
    assert!(f.rt.queue(&f.id).is_empty());
}

#[test]
fn a_queued_message_goes_to_claude_codes_queue_when_a_reconnect_finds_a_turn_running() {
    let f = fx(Script::default());
    store_sid(&f);
    let init_reply = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1,
        "agentCapabilities": {"loadSession": true, "_meta": {"claudeCode": {"promptQueueing": true}}}}});
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}});
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![sent(init), out(init_reply), sent(prompt_req(3, "work"))],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("replayed", || prompt_texts(&f) == ["work"]);
    // Typed while replaying (or left queued by the previous hmux).
    f.rt.prompt(&f.id, "later").unwrap();
    h.get_mut(&f.id).unwrap().send(LIVE);
    wait_for("sent", || prompt_lines(&h[&f.id].written(), "later") == 1);
    assert_eq!(queue_sent(&f), [("later".to_string(), true)]);
    let v: Value = serde_json::from_str(
        h[&f.id]
            .written()
            .lines()
            .find(|l| l.contains("later"))
            .unwrap(),
    )
    .unwrap();
    // The turn hands off to it.
    h.get_mut(&f.id).unwrap().send(&end_turn(3).to_string());
    wait_for("taken in", || prompt_texts(&f) == ["work", "later"]);
    assert!(f.rt.queue(&f.id).is_empty());
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    h.get_mut(&f.id)
        .unwrap()
        .send(&end_turn(v["id"].as_u64().unwrap()).to_string());
    wait_for("done", || f.rt.state(&f.id) == AcpTabState::Ready);
}

#[test]
fn a_replayed_prompt_sent_mid_turn_shows_once_claude_took_it_in() {
    let f = fx(Script::default());
    store_sid(&f);
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(3, "work")),
                sent(prompt_req(4, "also")),
                out(end_turn(3)),
                sent(prompt_req(5, "more")),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    settle();
    assert_eq!(
        prompt_texts(&f),
        ["work", "also"],
        "taken in once, in order"
    );
    assert_eq!(
        queue_sent(&f),
        [("more".to_string(), true)],
        "still waiting for Claude"
    );
    assert_eq!(h[&f.id].written(), "", "nothing sent again");
}

/// Regression: a message typed mid-turn, cancelled with the turn and re-sent by hmux
/// (all in the host's log) was queued again on every reconnect and sent once more.
#[test]
fn a_cancelled_queued_prompt_already_re_sent_is_not_sent_again_on_reconnect() {
    let f = fx(Script::default());
    store_sid(&f);
    let cancel =
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "sess-1"}});
    let cancelled =
        |id: u64| json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "cancelled"}});
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(3, "work")),
                sent(prompt_req(4, "later")), // typed mid-turn: into Claude Code's queue
                sent(cancel),
                out(cancelled(4)),
                out(cancelled(3)),
                sent(prompt_req(5, "later")), // hmux's own re-send of it, once the turn had ended
                out(end_turn(5)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("live", || f.rt.state(&f.id) != AcpTabState::Starting);
    settle();
    assert_eq!(h[&f.id].written(), "", "nothing sent again");
    assert!(
        f.rt.queue(&f.id).is_empty(),
        "nothing left waiting: {:?}",
        f.rt.queue(&f.id)
    );
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
}

/// What a stopped turn leaves in the host's log: "later" typed mid-turn and cancelled with it.
fn cancelled_with_the_turn() -> Vec<String> {
    let cancel =
        json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "sess-1"}});
    let cancelled =
        |id: u64| json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "cancelled"}});
    vec![
        sent(prompt_req(3, "work")),
        sent(prompt_req(4, "later")),
        sent(cancel),
        out(cancelled(4)),
        out(cancelled(3)),
    ]
}

/// The other half: hmux closed after the cancel and the log holds no re-send. The owner may
/// have removed the message since (the log can't say), so it is shown, never sent by itself.
#[test]
fn a_cancelled_queued_prompt_not_re_sent_is_held_on_reconnect() {
    let f = fx(Script::default());
    store_sid(&f);
    let mut lines = cancelled_with_the_turn();
    lines.push(LIVE.into());
    let mut h = attach(&f, vec![(f.id.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("ready", || {
        status(&f) == Status::Idle && f.rt.state(&f.id) == AcpTabState::Ready
    });
    settle();
    assert_eq!(h[&f.id].written(), "", "not sent by itself");
    assert_eq!(queue_sent(&f), [("later".to_string(), false)]);
    // A new message goes out, and its turn's end doesn't send the held one either.
    f.rt.prompt(&f.id, "fresh").unwrap();
    wait_for("fresh sent", || {
        prompt_lines(&h[&f.id].written(), "fresh") == 1
    });
    h.get_mut(&f.id).unwrap().send(&end_turn(5).to_string());
    wait_for("fresh done", || f.rt.state(&f.id) == AcpTabState::Ready);
    settle();
    assert_eq!(prompt_lines(&h[&f.id].written(), "later"), 0);
    // Only the owner's click sends it.
    f.rt.send_now(&f.id, f.rt.queue(&f.id)[0].id).unwrap();
    wait_for("later sent", || {
        prompt_lines(&h[&f.id].written(), "later") == 1
    });
    assert!(f.rt.queue(&f.id).is_empty());
}

#[test]
fn a_held_message_does_not_hold_back_one_typed_after_it() {
    let f = fx(Script::default());
    store_sid(&f);
    let mut lines = cancelled_with_the_turn();
    lines.push(sent(prompt_req(5, "busy")));
    lines.push(LIVE.into());
    let mut h = attach(&f, vec![(f.id.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    f.rt.prompt(&f.id, "fresh").unwrap();
    assert_eq!(queued_texts(&f), ["later", "fresh"]);
    h.get_mut(&f.id).unwrap().send(&end_turn(5).to_string());
    wait_for("fresh sent", || {
        prompt_lines(&h[&f.id].written(), "fresh") == 1
    });
    settle();
    assert_eq!(prompt_lines(&h[&f.id].written(), "later"), 0);
    assert_eq!(queued_texts(&f), ["later"]);
}

#[test]
fn a_held_message_never_goes_to_claude_codes_queue_by_itself() {
    let f = fx(Script::default());
    store_sid(&f);
    let init_reply = json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1,
        "agentCapabilities": {"loadSession": true, "_meta": {"claudeCode": {"promptQueueing": true}}}}});
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1}});
    let mut lines = vec![sent(init), out(init_reply)];
    lines.extend(cancelled_with_the_turn());
    lines.push(sent(prompt_req(5, "busy")));
    lines.push(LIVE.into());
    let h = attach(&f, vec![(f.id.clone(), lines)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    settle();
    assert_eq!(h[&f.id].written(), "");
    assert_eq!(queue_sent(&f), [("later".to_string(), false)]);
}

/// Regression: the disk filled up, so the host's log lost a turn's answer. Every prompt
/// after it then looked sent mid-turn, and all of them were sent again at a restart.
#[test]
fn prompts_after_a_lost_answer_are_not_sent_again_on_reconnect() {
    let f = fx(Script::default());
    store_sid(&f);
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(3, "work")), // its answer never reached the log
                sent(prompt_req(5, "try again")),
                out(end_turn(5)),
                sent(prompt_req(6, "yes")),
                out(end_turn(6)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("live", || {
        status(&f) == Status::Idle && f.rt.state(&f.id) == AcpTabState::Ready
    });
    settle();
    assert_eq!(h[&f.id].written(), "", "nothing sent again");
    assert!(f.rt.queue(&f.id).is_empty());
    assert_eq!(prompt_texts(&f), ["work", "try again", "yes"]);
}

#[test]
fn a_tab_left_running_by_a_lost_answer_recovers_with_the_next_turn() {
    let f = fx(Script::default());
    store_sid(&f);
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(3, "work")), // its answer never reached the log
                sent(prompt_req(5, "next")),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    h.get_mut(&f.id).unwrap().send(&end_turn(5).to_string());
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert!(f.rt.queue(&f.id).is_empty());
    assert_eq!(prompt_texts(&f), ["work", "next"]);
}

/// The host couldn't keep some lines: whether the turn before them ended is unknown.
#[test]
fn a_gap_in_the_log_leaves_no_turn_running_and_holds_what_was_waiting() {
    let f = fx(Script::default());
    store_sid(&f);
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(3, "work")),
                sent(prompt_req(4, "also")),
                out(perm_req(40)),
                r#"{"gap":true}"#.into(),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("ready", || {
        status(&f) == Status::Idle && f.rt.state(&f.id) == AcpTabState::Ready
    });
    settle();
    assert_eq!(h[&f.id].written(), "");
    assert_eq!(queue_sent(&f), [("also".to_string(), false)]);
}

fn prompt_lines(w: &str, text: &str) -> usize {
    w.lines()
        .filter(|l| l.contains("session/prompt") && l.contains(text))
        .count()
}

#[test]
fn a_prompt_typed_during_replay_waits_in_the_queue_when_live_comes_up_running() {
    let f = fx(Script::default());
    store_sid(&f);
    let mut h = attach(&f, vec![(f.id.clone(), vec![sent(prompt_req(3, "work"))])]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("replayed", || texts(&f) == ["work"]);
    f.rt.prompt(&f.id, "later").unwrap();
    h.get_mut(&f.id).unwrap().send(LIVE);
    wait_for("running", || status(&f) == Status::Running);
    wait_for("queued", || {
        f.rt.queue(&f.id).first().map(|q| q.text.as_str()) == Some("later")
    });
    assert_eq!(h[&f.id].written(), "");
    h.get_mut(&f.id).unwrap().send(&end_turn(3).to_string());
    wait_for("sent", || prompt_lines(&h[&f.id].written(), "later") == 1);
    settle();
    assert_eq!(
        prompt_lines(&h[&f.id].written(), "later"),
        1,
        "sent exactly once"
    );
    assert!(f.rt.queue(&f.id).is_empty());
}

#[test]
fn a_prompt_typed_during_replay_waits_in_the_queue_when_live_comes_up_with_a_card() {
    let f = fx(Script::default());
    store_sid(&f);
    let mut h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![sent(prompt_req(2, "write")), out(perm_req(40))],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("card replayed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    f.rt.prompt(&f.id, "later").unwrap();
    h.get_mut(&f.id).unwrap().send(LIVE);
    wait_for("needs you", || status(&f) == Status::NeedsYou);
    wait_for("queued", || {
        f.rt.queue(&f.id).first().map(|q| q.text.as_str()) == Some("later")
    });
    f.rt.answer_permission(&f.id, "40", "allow-once").unwrap();
    assert_eq!(prompt_lines(&h[&f.id].written(), "later"), 0);
    h.get_mut(&f.id).unwrap().send(&end_turn(2).to_string());
    wait_for("sent", || prompt_lines(&h[&f.id].written(), "later") == 1);
    settle();
    assert_eq!(
        prompt_lines(&h[&f.id].written(), "later"),
        1,
        "sent exactly once"
    );
}

// ---- Launching outside the tabs lock ----

#[test]
fn a_slow_launch_does_not_block_other_calls() {
    let f = fx(Script {
        launch_delay_ms: 800,
        ..Script::default()
    });
    let rt = f.rt.clone();
    let id = f.id.clone();
    let t = std::thread::spawn(move || rt.prompt(&id, "hi").unwrap());
    // The launcher is running (counted as it begins); ask the runtime meanwhile.
    wait_for("launch begun", || {
        f.fake.launches.load(Ordering::SeqCst) == 1
    });
    let at = Instant::now();
    assert_eq!(f.rt.state(&f.id), AcpTabState::Starting);
    let _ = f.rt.blocks(&f.id, 0);
    assert!(
        at.elapsed() < Duration::from_millis(300),
        "waited {:?} on the launch",
        at.elapsed()
    );
    t.join().unwrap();
    wait_for("reply", || {
        f.rt.state(&f.id) == AcpTabState::Ready && texts(&f) == ["hi", "hello"]
    });
}

#[test]
fn stopping_during_a_launch_ends_the_new_adapter() {
    let f = fx(Script {
        launch_delay_ms: 400,
        ..Script::default()
    });
    let rt = f.rt.clone();
    let id = f.id.clone();
    let t = std::thread::spawn(move || rt.prompt(&id, "hi").unwrap());
    wait_for("launch begun", || {
        f.fake.launches.load(Ordering::SeqCst) == 1
    });
    let at = Instant::now();
    f.rt.stop(&f.id);
    assert!(
        at.elapsed() < Duration::from_millis(300),
        "stop waited {:?} on the launch",
        at.elapsed()
    );
    t.join().unwrap();
    assert!(
        f.fake.killed.load(Ordering::SeqCst),
        "the late adapter is ended"
    );
    assert!(!f.rt.connected(&f.id));
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
    settle();
    assert!(
        lock(&f.fake.seen).prompt_texts.is_empty(),
        "nothing was sent to it"
    );
}

#[test]
fn removing_during_a_launch_ends_the_new_adapter() {
    let f = fx(Script {
        launch_delay_ms: 400,
        ..Script::default()
    });
    let rt = f.rt.clone();
    let id = f.id.clone();
    let t = std::thread::spawn(move || rt.prompt(&id, "hi").unwrap());
    wait_for("launch begun", || {
        f.fake.launches.load(Ordering::SeqCst) == 1
    });
    f.rt.forget(&f.id);
    t.join().unwrap();
    assert!(f.fake.killed.load(Ordering::SeqCst));
    assert!(!f.rt.connected(&f.id));
}

#[test]
fn a_restart_during_a_launch_ends_the_first_and_runs_the_second() {
    let f = fx(Script {
        launch_delay_ms: 300,
        ..Script::default()
    });
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let first = std::thread::spawn(move || rt.prompt(&id, "one").unwrap());
    wait_for("launch begun", || {
        f.fake.launches.load(Ordering::SeqCst) == 1
    });
    f.rt.stop(&f.id);
    let (rt, id) = (f.rt.clone(), f.id.clone());
    let second = std::thread::spawn(move || rt.prompt(&id, "two").unwrap());
    first.join().unwrap();
    second.join().unwrap();
    wait_for("reply", || {
        f.rt.state(&f.id) == AcpTabState::Ready && texts(&f) == ["two", "hello"]
    });
    assert_eq!(f.fake.launches.load(Ordering::SeqCst), 2);
    assert!(
        f.fake.killed.load(Ordering::SeqCst),
        "the first launch was ended"
    );
    assert_eq!(lock(&f.fake.seen).prompt_texts, ["two"]);
}

// ---- Dropped host connections ----

/// An attacher handing out `conns` in order for `agent` (each a replay, and
/// whether the host then drops the connection at once); None once they run out.
fn attach_seq(
    f: &Fx,
    agent: &str,
    conns: Vec<(Vec<String>, bool)>,
) -> (Vec<Attached>, Arc<AtomicUsize>) {
    let mut handles = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    for (lines, drop_now) in conns {
        let (r, mut w) = std::io::pipe().unwrap();
        for l in &lines {
            writeln!(w, "{l}").unwrap();
        }
        w.flush().unwrap();
        let written = Arc::new(Mutex::new(Vec::new()));
        let killed = Arc::new(AtomicBool::new(false));
        let k = killed.clone();
        queue.push_back(Spawned {
            stdin: Box::new(RecWrite(written.clone())),
            stdout: Box::new(r),
            stderr: Box::new(std::io::empty()),
            kill: Box::new(move || k.store(true, Ordering::SeqCst)),
            persistent: true,
            host_pid: 1,
        });
        handles.push(Attached {
            live: (!drop_now).then_some(w),
            written,
            killed,
        });
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let (n, agent, queue) = (calls.clone(), agent.to_string(), Mutex::new(queue));
    f.rt.set_attacher(Arc::new(move |a: &str| {
        if a != agent {
            return None;
        }
        n.fetch_add(1, Ordering::SeqCst);
        lock(&queue).pop_front()
    }));
    (handles, calls)
}

#[test]
fn a_dropped_host_connection_reconnects_instead_of_crashing() {
    let f = fx(Script::default());
    let first = vec![sent(prompt_req(3, "work")), out(chunk("a")), LIVE.into()];
    // The host's log holds a line the dropped connection never delivered.
    let second = vec![
        sent(prompt_req(3, "work")),
        out(chunk("a")),
        out(chunk("b")),
        LIVE.into(),
    ];
    let (mut h, calls) = attach_seq(&f, &f.id, vec![(first, false), (second, false)]);
    lock(&f.core.store).set_acp_session_id(&AgentId(f.id.clone()), Some("sess-1"));
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    h[0].live = None; // The host drops the connection; its session lives on.
    wait_for("reconnected", || calls.load(Ordering::SeqCst) == 2);
    wait_for("caught up", || texts(&f) == ["work", "ab"]);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    // Input goes to the new connection.
    f.rt.prompt(&f.id, "more").unwrap();
    h[1].send(&out(end_turn(3)));
    wait_for("next prompt sent", || h[1].written().contains("more"));
    assert!(
        !h[0].killed.load(Ordering::SeqCst),
        "the host was not killed"
    );
    assert!(!lock(&f.sink.states)
        .iter()
        .any(|(_, s)| matches!(s, AcpTabState::Crashed { .. })));
    assert_eq!(prompt_blocks(&f, &f.id), 2);
}

#[test]
fn a_host_that_keeps_dropping_the_connection_is_given_up() {
    let f = fx(Script::default());
    let conns = (0..5).map(|_| (vec![LIVE.to_string()], true)).collect();
    let (h, calls) = attach_seq(&f, &f.id, conns);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1 + MAX_REATTACHES as usize);
    assert!(
        h[MAX_REATTACHES as usize].killed.load(Ordering::SeqCst),
        "the last host was ended"
    );
    wait_for("stopped", || status(&f) == Status::Stopped);
}

#[test]
fn an_exited_host_is_not_reconnected() {
    let f = fx(Script::default());
    let (_h, calls) = attach_seq(
        &f,
        &f.id,
        vec![
            (vec![LIVE.into(), r#"{"exited":0}"#.into()], false),
            (vec![LIVE.into()], false),
        ],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

// ---- Ending hosts hmux is not connected to ----

fn record_kills(f: &Fx) -> Arc<Mutex<Vec<String>>> {
    let killed = Arc::new(Mutex::new(Vec::new()));
    let k = killed.clone();
    f.rt.set_killer(Arc::new(move |id: &str| lock(&k).push(id.to_string())));
    killed
}

#[test]
fn stop_and_remove_end_a_host_hmux_has_no_connection_to() {
    let f = fx(Script::default());
    let killed = record_kills(&f);
    f.rt.stop(&f.id);
    assert_eq!(*lock(&killed), std::slice::from_ref(&f.id));
    f.rt.forget(&f.id);
    assert_eq!(*lock(&killed), [f.id.clone(), f.id.clone()]);
}

#[test]
fn quitting_never_ends_a_host() {
    let f = fx(Script {
        persistent: true,
        ..Script::default()
    });
    let killed = record_kills(&f);
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || {
        f.rt.state(&f.id) == AcpTabState::Ready && texts(&f).len() == 2
    });
    f.rt.detach_all();
    assert!(lock(&killed).is_empty(), "{:?}", lock(&killed));
    assert!(!f.fake.killed.load(Ordering::SeqCst));
}

// ---- Through a real relay in tmux ----

#[test]
fn a_hosted_tab_runs_detaches_reconnects_and_stops_through_a_real_relay() {
    use hmux_core::tmux::Tmux;
    let Some(hook) = host::test_hook_bin() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    let ws = store.add_workspace("p", dir.path()).unwrap().0;
    let id = store.add_acp_agent(&ws, None, "claude").unwrap().0;
    let banners = Arc::new(Banners::default());
    let tmux = Tmux::for_tests(
        &format!("hmux-test-acprt-{}", std::process::id()),
        paths.tmux_conf.clone(),
    )
    .unwrap();
    struct EndServer(Tmux);
    impl Drop for EndServer {
        fn drop(&mut self) {
            let _ = self.0.kill_server();
        }
    }
    let _server = EndServer(tmux.clone());
    let core = Arc::new(CoreState::new(
        store,
        paths,
        Box::new(RecNotify(banners.clone())),
    ));
    core.update_settings(hmux_core::settings::Settings {
        use_default_settings: false,
        ..core.settings()
    })
    .unwrap();

    // Just enough ACP: initialize, session/new, any other request, and a one-line reply to a prompt.
    let pidfile = dir.path().join("adapter.pid");
    let script = dir.path().join("fake-acp.sh");
    hmux_test_util::write_executable(
        &script,
        format!(
            r#"#!/bin/sh
echo $$ > '{pid}'
while IFS= read -r l; do
  id=$(printf '%s' "$l" | sed -n 's/^{{[^{{]*"id":\([0-9]*\).*/\1/p')
  [ -z "$id" ] && continue
  case "$l" in
    *'"method":"initialize"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"loadSession":false}}}}}}\n' "$id" ;;
    *'"method":"session/new"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"s1"}}}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"pong"}}}}}}}}\n'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
    *) printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
  esac
done
"#,
            pid = pidfile.display()
        ),
    );
    let spec = launch::LaunchSpec {
        program: script,
        args: vec![],
        cwd: dir.path().to_path_buf(),
        env: vec![("PATH".into(), "/usr/bin:/bin".into())],
    };
    let root = dir.path().join("acp");
    let host = Arc::new(host::Host::new(tmux.clone(), root.clone(), hook));
    let launcher = host::host_launcher_with(host.clone(), move |_, _| Ok(spec.clone()));
    let runtime = |sink: Arc<RecSink>| {
        let rt = AcpRuntime::new(core.clone(), sink, launcher.clone());
        rt.set_auto_tidy(false);
        let (a, k) = (host.clone(), host.clone());
        rt.set_attacher(Arc::new(move |id: &str| a.attach(id)));
        rt.set_killer(Arc::new(move |id: &str| k.kill(id)));
        rt
    };
    let texts_of = |rt: &AcpRuntime| -> Vec<String> {
        rt.blocks(&id, 0)
            .into_iter()
            .filter_map(|b| match b.block {
                Block::Text { text } | Block::Prompt { text } => Some(text),
                _ => None,
            })
            .collect()
    };

    let rt = runtime(Arc::new(RecSink::default()));
    rt.prompt(&id, "ping").unwrap();
    wait_for("reply", || {
        rt.state(&id) == AcpTabState::Ready && texts_of(&rt) == ["ping", "pong"]
    });
    let pid: i32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // The finished turn's own banner is delivered asynchronously: let it land
    // before counting, or a slow runner counts it as an alert for the past.
    wait_for("first banner", || !lock(&banners.0).is_empty());

    // Quit: the adapter keeps running in its session.
    rt.detach_all();
    assert!(host.is_live(&id));
    // SAFETY: signal 0 only checks existence.
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0, "adapter ended at detach");
    let banners_before = lock(&banners.0).len();

    // Relaunch: a new runtime reconnects and rebuilds the tab from the relay's log.
    let sink = Arc::new(RecSink::default());
    let rt = runtime(sink.clone());
    assert_eq!(rt.reconnect_all(), 1);
    wait_for("rebuilt", || {
        rt.state(&id) == AcpTabState::Ready && texts_of(&rt) == ["ping", "pong"]
    });
    settle();
    assert_eq!(
        lock(&banners.0).len(),
        banners_before,
        "no alerts for the past"
    );
    assert!(!lock(&sink.statuses)
        .iter()
        .any(|(_, s)| matches!(s, Status::Done | Status::NeedsYou)));

    // Live again.
    rt.prompt(&id, "again").unwrap();
    wait_for("second reply", || {
        rt.state(&id) == AcpTabState::Ready && texts_of(&rt) == ["ping", "pong", "again", "pong"]
    });

    // Stop: session, adapter and tab dir all go.
    rt.stop(&id);
    assert!(!tmux.has_session(&host::session_name(&id)).unwrap());
    wait_for("adapter gone", || unsafe { libc::kill(pid, 0) } != 0);
    assert!(!root.join(&id).exists(), "tab dir left behind");
}

// ---- Follow-ups: drops during a replay, repeated drops, fresh hosted launches ----

#[test]
fn a_drop_during_the_quiet_replay_goes_on_rebuilding_then_goes_live() {
    let f = fx(Script::default());
    store_sid(&f);
    let log = vec![
        sent(prompt_req(3, "one")),
        out(chunk("a")),
        out(end_turn(3)),
        sent(prompt_req(4, "two")),
        out(chunk("b")),
        out(end_turn(4)),
    ];
    // The first connection drops two lines into the replay, before its live marker.
    let first = log[..2].to_vec();
    let (mut h, calls) = attach_seq(&f, &f.id, vec![(first, true), (log, false)]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("reconnected", || calls.load(Ordering::SeqCst) == 2);
    wait_for("rebuilt", || texts(&f) == ["one", "a", "two", "b"]);
    // Still replaying: typed input waits.
    f.rt.prompt(&f.id, "three").unwrap();
    settle();
    assert_eq!(h[1].written(), "", "nothing written while replaying");
    h[1].send(LIVE);
    wait_for("sent", || h[1].written().contains("three"));
    settle();
    assert_eq!(
        h[1].written().lines().count(),
        1,
        "sent once: {}",
        h[1].written()
    );
    assert_eq!(texts(&f), ["one", "a", "two", "b", "three"]);
    assert_eq!(prompt_blocks(&f, &f.id), 3);
    assert!(!lock(&f.rt.0.tabs)[&f.id].quiet, "the tab is live");
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    assert_eq!(status(&f), Status::Running);
    assert!(
        lock(&f.banners.0).is_empty(),
        "no alerts for the replayed turns"
    );
    // Live handling is back: the turn's end announces itself.
    h[1].send(&out(end_turn(5)));
    wait_for("done", || status(&f) == Status::Done);
}

#[test]
fn a_second_drop_before_the_replay_catches_up_handles_nothing_twice() {
    let f = fx(Script::default());
    let first = vec![sent(prompt_req(3, "work")), out(chunk("a")), LIVE.into()];
    // Drops again before its replay reaches what the first connection handled.
    let second = vec![sent(prompt_req(3, "work")), out(chunk("a"))];
    let third = vec![
        sent(prompt_req(3, "work")),
        out(chunk("a")),
        out(chunk("b")),
        out(chunk("c")),
        LIVE.into(),
    ];
    let (mut h, calls) = attach_seq(
        &f,
        &f.id,
        vec![(first, false), (second, true), (third, false)],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || status(&f) == Status::Running);
    h[0].send(&out(chunk("b")));
    wait_for("b", || texts(&f) == ["work", "ab"]);
    h[0].live = None;
    wait_for("reconnected twice", || calls.load(Ordering::SeqCst) == 3);
    wait_for("caught up", || texts(&f).concat().ends_with('c'));
    settle();
    assert_eq!(texts(&f), ["work", "abc"]);
}

#[test]
fn a_fresh_hosted_launch_does_not_reset_the_status() {
    let f = fx(Script {
        persistent: true,
        live_marker: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "one").unwrap();
    wait_for("done", || status(&f) == Status::Done);
    f.rt.stop(&f.id);
    f.rt.prompt(&f.id, "two").unwrap();
    wait_for("second turn", || {
        f.rt.state(&f.id) == AcpTabState::Ready
            && texts(&f).ends_with(&["two".to_string(), "hello".to_string()])
    });
    wait_for("done again", || status(&f) == Status::Done);
    let statuses: Vec<Status> = lock(&f.sink.statuses)
        .iter()
        .filter(|(a, _)| *a == f.id)
        .map(|(_, s)| *s)
        .collect();
    assert!(
        !statuses.contains(&Status::Idle),
        "a fresh launch set Idle: {statuses:?}"
    );
}

#[test]
fn a_sent_line_cut_by_a_drop_is_rebuilt_from_the_next_replay() {
    let f = fx(Script::default());
    store_sid(&f);
    let prompt = sent(prompt_req(3, "one"));
    let log = vec![prompt.clone(), out(chunk("a"))];
    let (mut h, calls) = attach_seq(&f, &f.id, vec![(log, false)]);
    // The first connection drops in the middle of the prompt line (no newline).
    let (r, mut w) = std::io::pipe().unwrap();
    write!(w, "{}", &prompt[..prompt.len() / 2]).unwrap();
    drop(w);
    let conns = Arc::new(Mutex::new(std::collections::VecDeque::from([Spawned {
        stdin: Box::new(std::io::sink()),
        stdout: Box::new(r),
        stderr: Box::new(std::io::empty()),
        kill: Box::new(|| {}),
        persistent: true,
        host_pid: 1,
    }])));
    // The cut stream first, then the attacher above with the full log.
    let rest = lock(&f.rt.0.attacher).clone().unwrap();
    f.rt.set_attacher(Arc::new(move |a: &str| {
        lock(&conns).pop_front().or_else(|| rest(a))
    }));
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("reconnected", || calls.load(Ordering::SeqCst) == 1);
    wait_for("rebuilt", || texts(&f) == ["one", "a"]);
    f.rt.prompt(&f.id, "held").unwrap();
    h[0].send(LIVE);
    wait_for("running", || status(&f) == Status::Running);
    settle();
    assert_eq!(prompt_blocks(&f, &f.id), 1);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    assert!(lock(&f.rt.0.tabs)[&f.id]
        .conn
        .as_ref()
        .unwrap()
        .pending
        .values()
        .any(|k| *k == Pending::Prompt));
    assert_eq!(
        h[0].written(),
        "",
        "held input not sent into the running turn"
    );
    assert_eq!(queued_texts(&f), ["held"]);
}

// ---- Claude's questions (elicitation/create) ----

fn colour_q() -> Value {
    json!({"mode": "form", "sessionId": "sess-1", "toolCallId": "t1", "message": "Which colour?", "requestedSchema": {"type": "object", "properties": {
        "question_0": {"type": "string", "title": "Colour", "oneOf": [{"const": "Red", "title": "Red"}, {"const": "Blue", "title": "Blue"}]},
        "question_0_custom": {"type": "string", "title": "Other"},
    }}})
}

fn elicit_req(id: u64) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "elicitation/create", "params": colour_q()})
}

fn question_card(f: &Fx) -> String {
    wait_for("question card", || {
        matches!(f.rt.state(&f.id), AcpTabState::Question { .. })
    });
    let AcpTabState::Question { request_id, .. } = f.rt.state(&f.id) else {
        unreachable!()
    };
    request_id
}

#[test]
fn initialize_advertises_form_elicitation() {
    let f = fx(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("initialized", || lock(&f.fake.seen).initialize.is_some());
    let init = lock(&f.fake.seen).initialize.clone().unwrap();
    assert_eq!(
        init["clientCapabilities"]["elicitation"],
        json!({"form": {}})
    );
    assert_eq!(init["clientCapabilities"]["terminal"], json!(false));
}

#[test]
fn question_request_shows_card_and_needs_you() {
    let f = fx(Script {
        question: Some(colour_q()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "ask me").unwrap();
    question_card(&f);
    let AcpTabState::Question {
        message, fields, ..
    } = f.rt.state(&f.id)
    else {
        unreachable!()
    };
    assert_eq!(message, "Which colour?");
    assert_eq!(
        fields.iter().map(|q| q.key.as_str()).collect::<Vec<_>>(),
        ["question_0", "question_0_custom"]
    );
    wait_for("needs you", || status(&f) == Status::NeedsYou);
}

#[test]
fn answer_question_accept_writes_content_and_resumes() {
    let f = fx(Script {
        question: Some(colour_q()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "ask me").unwrap();
    let rid = question_card(&f);
    wait_for("needs you", || status(&f) == Status::NeedsYou);
    f.rt.answer_question(
        &f.id,
        &rid,
        QuestionAnswer::Accept(json!({"question_0": "Blue"})),
    )
    .unwrap();
    wait_for("answered", || {
        texts(&f).last().map(String::as_str) == Some("answered")
    });
    wait_for("done", || status(&f) == Status::Done);
    assert_eq!(
        lock(&f.fake.seen).question_answers,
        [json!({"action": "accept", "content": {"question_0": "Blue"}})]
    );
}

#[test]
fn answer_question_decline_writes_decline() {
    let f = fx(Script {
        question: Some(colour_q()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "ask me").unwrap();
    let rid = question_card(&f);
    f.rt.answer_question(&f.id, &rid, QuestionAnswer::Decline)
        .unwrap();
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert_eq!(
        lock(&f.fake.seen).question_answers,
        [json!({"action": "decline"})]
    );
}

#[test]
fn cancel_answers_open_question_as_cancelled() {
    let f = fx(Script {
        question: Some(colour_q()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "ask me").unwrap();
    question_card(&f);
    f.rt.cancel(&f.id);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert_eq!(
        lock(&f.fake.seen).question_answers,
        [json!({"action": "cancel"})]
    );
    assert_ne!(status(&f), Status::NeedsYou);
}

#[test]
fn unsupported_form_is_declined_with_notice_and_no_card() {
    let url = json!({"mode": "url", "sessionId": "sess-1", "message": "Log in", "url": "https://example.com", "elicitationId": "e1"});
    let boolean = json!({"mode": "form", "sessionId": "sess-1", "message": "OK?", "requestedSchema": {"type": "object", "properties": {"ok": {"type": "boolean"}}}});
    for q in [url, boolean] {
        let f = fx(Script {
            question: Some(q),
            ..Script::default()
        });
        f.rt.prompt(&f.id, "ask me").unwrap();
        wait_for("declined", || {
            !lock(&f.fake.seen).question_answers.is_empty()
        });
        assert_eq!(
            lock(&f.fake.seen).question_answers,
            [json!({"action": "decline"})]
        );
        wait_for("notice", || !lock(&f.sink.notices).is_empty());
        assert_eq!(
            lock(&f.sink.notices).clone(),
            [(
                f.id.clone(),
                "Claude asked for input hmux can't show yet".to_string()
            )]
        );
        assert!(
            lock(&f.sink.config_errors).is_empty(),
            "not a refused config pick"
        );
        assert!(!matches!(f.rt.state(&f.id), AcpTabState::Question { .. }));
    }
}

#[test]
fn bad_answer_is_refused_and_card_stays() {
    let f = fx(Script {
        question: Some(colour_q()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "ask me").unwrap();
    let rid = question_card(&f);
    let r = f.rt.answer_question(
        &f.id,
        &rid,
        QuestionAnswer::Accept(json!({"question_0": "Green"})),
    );
    assert_eq!(r, Err(AcpError::BadAnswer("question_0".into())));
    let r =
        f.rt.answer_question(&f.id, &rid, QuestionAnswer::Accept(json!({"nope": "x"})));
    assert_eq!(r, Err(AcpError::BadAnswer("nope".into())));
    assert!(matches!(f.rt.state(&f.id), AcpTabState::Question { .. }));
    settle();
    assert!(lock(&f.fake.seen).question_answers.is_empty());
}

#[test]
fn stale_answer_is_refused_and_nothing_written() {
    let f = fx(Script {
        question: Some(colour_q()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "ask me").unwrap();
    let rid = question_card(&f);
    f.rt.cancel(&f.id);
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert_eq!(
        f.rt.answer_question(&f.id, &rid, QuestionAnswer::Decline),
        Err(AcpError::NoSuchPermission)
    );
    assert_eq!(
        f.rt.answer_question(&f.id, "nope", QuestionAnswer::Decline),
        Err(AcpError::NoSuchPermission)
    );
    settle();
    assert_eq!(
        lock(&f.fake.seen).question_answers,
        [json!({"action": "cancel"})]
    );
}

#[test]
fn question_after_permission_waits_its_turn() {
    let f = fx(Script::default());
    let h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![
                sent(prompt_req(2, "go")),
                out(perm_req(40)),
                out(elicit_req(41)),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("permission first", || {
        matches!(f.rt.state(&f.id), AcpTabState::Permission { .. })
    });
    f.rt.answer_permission(&f.id, "40", "allow-once").unwrap();
    assert_eq!(question_card(&f), "41");
    assert_eq!(status(&f), Status::NeedsYou);
    f.rt.answer_question(
        &f.id,
        "41",
        QuestionAnswer::Accept(json!({"question_0": "Red"})),
    )
    .unwrap();
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    let w: Vec<Value> = h[&f.id]
        .written()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(w.len(), 2, "{w:?}");
    assert_eq!(w[0]["id"], json!(40));
    assert_eq!(
        w[1],
        json!({"jsonrpc": "2.0", "id": 41, "result": {"action": "accept", "content": {"question_0": "Red"}}})
    );
    wait_for("running", || status(&f) == Status::Running);
}

#[test]
fn replayed_question_rebuilds_card_and_answered_one_does_not() {
    let f = fx(Script::default());
    let _h = attach(
        &f,
        vec![(
            f.id.clone(),
            vec![sent(prompt_req(2, "go")), out(elicit_req(41)), LIVE.into()],
        )],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("needs you", || status(&f) == Status::NeedsYou);
    assert_eq!(question_card(&f), "41");
    assert!(
        lock(&f.banners.0).is_empty(),
        "no banner for a question asked while closed"
    );

    // Another start of the server: a new id to answer it by, the same question.
    let again = fx(Script::default());
    let replay = |id| {
        let ask = out(elicit_req(id));
        vec![sent(prompt_req(2, "go")), ask, LIVE.into()]
    };
    let _h = attach(&again, vec![(again.id.clone(), replay(41))]);
    assert_eq!(again.rt.reconnect_all(), 1);
    wait_for("needs you", || status(&again) == Status::NeedsYou);
    let (a, b) = (one_card(&f), one_card(&again));
    assert_ne!(a.card_id, b.card_id);
    assert_eq!(a.lasting_id, b.lasting_id);
    let other = fx(Script::default());
    let _h = attach(&other, vec![(other.id.clone(), replay(42))]);
    assert_eq!(other.rt.reconnect_all(), 1);
    wait_for("needs you", || status(&other) == Status::NeedsYou);
    assert_ne!(one_card(&other).lasting_id, a.lasting_id);

    let g = fx(Script::default());
    let answer = json!({"jsonrpc": "2.0", "id": 41, "result": {"action": "decline"}});
    let _h = attach(
        &g,
        vec![(
            g.id.clone(),
            vec![
                sent(prompt_req(2, "go")),
                out(elicit_req(41)),
                sent(answer),
                LIVE.into(),
            ],
        )],
    );
    assert_eq!(g.rt.reconnect_all(), 1);
    wait_for("running", || status(&g) == Status::Running);
    assert_eq!(g.rt.state(&g.id), AcpTabState::Running);
}

// ---- ticket tools ----

struct FakeTicketTools {
    agents: Vec<String>,
    /// Ticket tabs whose run ended (no longer active, still history).
    history: Mutex<Vec<String>>,
    calls: Mutex<Vec<(String, String)>>,
    /// (agent, project, tool) of each board call.
    board: Mutex<Vec<(String, String, String)>>,
    board_err: Mutex<Option<String>>,
    /// Reviewer tabs (read-only agents of a ticket in review).
    reviewers: Mutex<Vec<String>>,
    /// Epic leads (ticket agents whose run is on an epic).
    leads: Mutex<Vec<String>>,
    /// Sub-task agents (ticket agents whose ticket has an epic).
    subtasks: Mutex<Vec<String>>,
    /// Planning chats of Backlog tickets.
    planners: Mutex<Vec<String>>,
    /// Ticket agents whose ticket a schedule created.
    scheduled: Mutex<Vec<String>>,
    /// Workspaces where chats can message ticket agents.
    chats_message: Mutex<Vec<String>>,
    /// (workspace, label, building agent) of each ticket.
    tickets: Mutex<Vec<(String, String, Option<String>)>>,
    /// Plan checkers.
    checkers: Mutex<Vec<String>>,
    /// Merger tabs.
    mergers: Mutex<Vec<String>>,
}

impl super::TicketTools for FakeTicketTools {
    fn chats_message_ticket_agents(&self, project: &str) -> bool {
        lock(&self.chats_message).iter().any(|p| p == project)
    }
    fn agent_of_ticket(&self, project: &str, ticket: &str) -> Option<Result<String, String>> {
        let ticket = ticket.trim().to_uppercase();
        if !ticket.starts_with("T-") {
            return None;
        }
        Some(
            match lock(&self.tickets)
                .iter()
                .find(|(p, l, _)| p == project && *l == ticket)
            {
                Some((_, _, Some(a))) => Ok(a.clone()),
                Some(_) => Err(format!(
                    "{ticket} has no running agent, so nothing was sent. Tell the user."
                )),
                None => Err(format!("There is no {ticket} on this board.")),
            },
        )
    }
    fn is_plan_checker(&self, agent_id: &str) -> bool {
        lock(&self.checkers).iter().any(|a| a == agent_id)
    }
    fn is_merger_agent(&self, agent_id: &str) -> bool {
        lock(&self.mergers).iter().any(|a| a == agent_id)
    }
    fn is_scheduled_agent(&self, agent_id: &str) -> bool {
        lock(&self.scheduled).iter().any(|a| a == agent_id)
    }
    fn is_subtask_agent(&self, agent_id: &str) -> bool {
        lock(&self.subtasks).iter().any(|a| a == agent_id)
    }
    fn overview_call(&self, agent_id: &str) -> Result<String, String> {
        if self.is_subtask_agent(agent_id)
            || self.is_epic_lead(agent_id)
            || self.is_reviewer_agent(agent_id)
        {
            lock(&self.calls).push((agent_id.into(), "epic_overview".into()));
            Ok("overview".into())
        } else {
            Err("This tab is not working on a ticket.".into())
        }
    }
    fn is_epic_lead(&self, agent_id: &str) -> bool {
        lock(&self.leads).iter().any(|a| a == agent_id)
    }
    fn epic_call(&self, agent_id: &str, tool: &str, _args: &Value) -> Result<String, String> {
        lock(&self.calls).push((agent_id.into(), tool.into()));
        Ok(format!("led {tool}"))
    }
    fn is_reviewer_agent(&self, agent_id: &str) -> bool {
        lock(&self.reviewers).iter().any(|a| a == agent_id)
    }
    fn review_call(&self, agent_id: &str, tool: &str, _args: &Value) -> Result<String, String> {
        lock(&self.calls).push((agent_id.into(), tool.into()));
        Ok(format!("reviewed {tool}"))
    }
    fn reviewer_allowed_tools(&self, _agent_id: &str) -> Vec<String> {
        vec!["Read".into(), "Bash(git diff:*)".into()]
    }
    fn is_planner_agent(&self, agent_id: &str) -> bool {
        lock(&self.planners).iter().any(|a| a == agent_id)
    }
    fn plan_call(&self, agent_id: &str, tool: &str, _args: &Value) -> Result<String, String> {
        lock(&self.calls).push((agent_id.into(), tool.into()));
        Ok(format!("planned {tool}"))
    }
    fn planner_allowed_tools(&self, _agent_id: &str) -> Vec<String> {
        vec!["Read".into(), "Grep".into()]
    }
    fn is_ticket_agent(&self, agent_id: &str) -> bool {
        self.agents.iter().any(|a| a == agent_id)
    }
    fn call(&self, agent_id: &str, tool: &str, _args: &Value) -> Result<String, String> {
        lock(&self.calls).push((agent_id.into(), tool.into()));
        Ok(format!("did {tool}"))
    }
    fn has_ticket_history(&self, agent_id: &str) -> bool {
        self.is_ticket_agent(agent_id) || lock(&self.history).iter().any(|a| a == agent_id)
    }
    fn board_call(
        &self,
        agent_id: &str,
        project: &str,
        tool: &str,
        _args: &Value,
    ) -> Result<String, String> {
        lock(&self.board).push((agent_id.into(), project.into(), tool.into()));
        match lock(&self.board_err).clone() {
            Some(e) => Err(e),
            None => Ok(format!("board did {tool}")),
        }
    }
}

fn ticket_tools_for(f: &Fx, agents: &[&str]) -> Arc<FakeTicketTools> {
    let t = Arc::new(FakeTicketTools {
        agents: agents.iter().map(|a| a.to_string()).collect(),
        history: Mutex::new(Vec::new()),
        calls: Mutex::new(Vec::new()),
        board: Mutex::new(Vec::new()),
        board_err: Mutex::new(None),
        reviewers: Mutex::new(Vec::new()),
        leads: Mutex::new(Vec::new()),
        subtasks: Mutex::new(Vec::new()),
        planners: Mutex::new(Vec::new()),
        scheduled: Mutex::new(Vec::new()),
        chats_message: Mutex::new(Vec::new()),
        tickets: Mutex::new(Vec::new()),
        checkers: Mutex::new(Vec::new()),
        mergers: Mutex::new(Vec::new()),
    });
    f.rt.set_ticket_tools(t.clone());
    t
}

#[test]
fn ticket_tools_refused_for_subagent() {
    let f = fx(Script::default());
    teams_on(&f);
    let tools = ticket_tools_for(&f, &[&f.id]);
    let tok = f.rt.issue_token(&f.id);
    let ok = super::mcp::handle(&f.rt, &mcp_req(&f.id, "ticket_get", &tok, json!({}))).unwrap();
    assert_eq!(mcp_text(&ok), "did ticket_get");
    // A plain subagent has no standing at all; a teammate is told it is unsupported.
    let plain = spawn(&f, "plain", "go");
    let ptok = f.rt.issue_token(&plain.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&plain.id, "ticket_get", &ptok, json!({}))).unwrap();
    assert!(!r.ok);
    let tm = spawn_tm(&f, "alpha");
    let ttok = f.rt.issue_token(&tm.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&tm.id, "ticket_get", &ttok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    assert_eq!(
        lock(&tools.calls).len(),
        1,
        "only the lead's call reached the engine"
    );
}

#[test]
fn ticket_feature_only_for_ticket_leads() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    let lead2 = {
        let mut store = lock(&f.core.store);
        let ws = store
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .workspace_id
            .clone();
        store.add_acp_agent(&ws, Some("Other"), "claude").unwrap().0
    };
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("terms"),
        "no engine wired yet"
    );
    let tools = ticket_tools_for(&f, &[&f.id]);
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("tickets,terms")
    );
    lock(&tools.scheduled).push(f.id.clone());
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("tickets,scheduled,terms")
    );
    lock(&tools.scheduled).clear();
    assert_eq!(
        env_of(&f.rt.mcp_servers(&lead2), "HMUX_MCP_FEATURES").as_deref(),
        Some("board,terms"),
        "a chat tab gets the board instead"
    );
    teams_on(&f);
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("teams,tickets,terms")
    );
}

#[test]
fn the_queue_rule_follows_the_setting_and_skips_ticket_agents() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    teams_on(&f);
    let queue = |id: &str| env_of(&f.rt.mcp_servers(id), "HMUX_MCP_QUEUE");
    assert_eq!(queue(&f.id).as_deref(), Some("1"), "no engine wired yet");
    let tm = spawn_tm(&f, "alpha");
    sub_ready(&f, &tm);
    assert_eq!(queue(&tm.id).as_deref(), Some("1"), "a teammate");
    let lead2 = {
        let mut store = lock(&f.core.store);
        let ws = store
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .workspace_id
            .clone();
        store.add_acp_agent(&ws, Some("Other"), "claude").unwrap().0
    };
    let reviewer = {
        let mut store = lock(&f.core.store);
        let ws = store
            .agent(&AgentId(f.id.clone()))
            .unwrap()
            .workspace_id
            .clone();
        store.add_acp_agent(&ws, Some("Rev"), "claude").unwrap().0
    };
    let tools = ticket_tools_for(&f, &[&f.id]);
    lock(&tools.reviewers).push(reviewer.clone());
    assert_eq!(queue(&lead2).as_deref(), Some("1"), "a plain chat");
    assert_eq!(queue(&f.id), None, "a ticket agent");
    assert_eq!(queue(&reviewer), None, "a reviewer");
    lock(&tools.history).push(lead2.clone());
    assert_eq!(
        queue(&lead2).as_deref(),
        Some("1"),
        "a chat that once worked a ticket"
    );
    let mut s = f.core.settings();
    s.queue_full_runs = false;
    f.core.update_settings(s).unwrap();
    assert_eq!(queue(&lead2), None, "switched off");
    assert_eq!(queue(&tm.id), None, "switched off");
}

#[test]
fn reviewer_gets_only_the_review_feature_and_read_only_session() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    teams_on(&f);
    let tools = ticket_tools_for(&f, &[]);
    lock(&tools.reviewers).push(f.id.clone());
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("review"),
        "no teams, tickets or board for a reviewer"
    );
    let meta = f.rt.session_meta(&f.id);
    let opts = &meta["claudeCode"]["options"];
    let disallowed: Vec<&str> = opts["disallowedTools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for t in [
        "Edit",
        "Write",
        "MultiEdit",
        "NotebookEdit",
        "Agent",
        "Task",
    ] {
        assert!(
            disallowed.contains(&t),
            "{t} must be denied: {disallowed:?}"
        );
    }
    let allowed: Vec<&str> = opts["allowedTools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(allowed, ["mcp__hmux__*", "Read", "Bash(git diff:*)"]);
}

#[test]
fn planner_gets_only_the_plan_feature_and_read_only_session() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    teams_on(&f);
    let tools = ticket_tools_for(&f, &[]);
    lock(&tools.planners).push(f.id.clone());
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("plan")
    );
    let meta = f.rt.session_meta(&f.id);
    let opts = &meta["claudeCode"]["options"];
    let list = |k: &str| -> Vec<String> {
        opts[k]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    };
    for t in [
        "Edit",
        "Write",
        "MultiEdit",
        "NotebookEdit",
        "Agent",
        "Task",
    ] {
        assert!(
            list("disallowedTools").iter().any(|d| d == t),
            "{t} must be denied"
        );
    }
    assert_eq!(list("allowedTools"), ["mcp__hmux__*", "Read", "Grep"]);
}

#[test]
fn a_planner_is_refused_every_tool_but_plan() {
    let f = fx(Script::default());
    teams_on(&f);
    let tools = ticket_tools_for(&f, &[]);
    lock(&tools.planners).push(f.id.clone());
    let tok = f.rt.issue_token(&f.id);
    for op in [
        "board_start",
        "board_update",
        "spawn_agent",
        "ticket_get",
        "team_message",
    ] {
        let r = super::mcp::handle(
            &f.rt,
            &mcp_req(&f.id, op, &tok, json!({"prompt": "go", "id": 1})),
        )
        .unwrap();
        assert_eq!(
            r.error.map(|e| e.code).as_deref(),
            Some("unsupported"),
            "{op} must be refused"
        );
    }
    assert!(lock(&tools.board).is_empty());
}

#[test]
fn plan_tools_route_only_for_a_planner_tab() {
    let f = fx(Script::default());
    let tools = ticket_tools_for(&f, &[]);
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "plan_ticket_get", &tok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    lock(&tools.planners).push(f.id.clone());
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "plan_ticket_get", &tok, json!({}))).unwrap();
    assert_eq!(mcp_text(&r), "planned plan_ticket_get");
}

#[test]
fn review_tools_route_only_for_a_reviewer_tab() {
    let f = fx(Script::default());
    teams_on(&f);
    let tools = ticket_tools_for(&f, &[]);
    let tok = f.rt.issue_token(&f.id);
    // A tab that is no reviewer is refused.
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "review_pass", &tok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    lock(&tools.reviewers).push(f.id.clone());
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "review_pass", &tok, json!({}))).unwrap();
    assert_eq!(mcp_text(&r), "reviewed review_pass");
    // A subagent or teammate of a reviewer never gets the tools.
    let plain = spawn(&f, "plain", "go");
    lock(&tools.reviewers).push(plain.id.clone());
    let ptok = f.rt.issue_token(&plain.id);
    let r =
        super::mcp::handle(&f.rt, &mcp_req(&plain.id, "review_pass", &ptok, json!({}))).unwrap();
    assert!(!r.ok);
    let tm = spawn_tm(&f, "alpha");
    let ttok = f.rt.issue_token(&tm.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&tm.id, "review_pass", &ttok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    assert_eq!(
        lock(&tools.calls).len(),
        1,
        "only the reviewer's call got through"
    );
}

#[test]
fn ticket_agent_is_not_given_review_tools() {
    let f = fx(Script::default());
    let tools = ticket_tools_for(&f, &[&f.id]);
    let tok = f.rt.issue_token(&f.id);
    let r =
        super::mcp::handle(&f.rt, &mcp_req(&f.id, "review_send_back", &tok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    assert!(lock(&tools.calls).is_empty());
}

#[test]
fn epic_overview_routes_for_subtask_agent_reviewer_and_lead_only() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    let tools = ticket_tools_for(&f, &[&f.id]);
    // Listing the features issues a fresh token, so each call takes the current one.
    let ask = |tool: &str| {
        let tok = f.rt.issue_token(&f.id);
        super::mcp::handle(&f.rt, &mcp_req(&f.id, tool, &tok, json!({})))
    };
    // A flat ticket's agent is refused.
    assert!(!ask("epic_overview").unwrap().ok);
    assert!(lock(&tools.calls).is_empty());
    // A sub-task's agent gets it, and the `epic_view` feature.
    lock(&tools.subtasks).push(f.id.clone());
    assert_eq!(mcp_text(&ask("epic_overview").unwrap()), "overview");
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("tickets,epic_view,terms")
    );
    // Its epic tools stay refused.
    let r = ask("epic_status").unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    // A reviewer gets it too.
    lock(&tools.subtasks).clear();
    lock(&tools.reviewers).push(f.id.clone());
    assert_eq!(mcp_text(&ask("epic_overview").unwrap()), "overview");
    // A tab with no ticket is refused.
    lock(&tools.reviewers).clear();
    assert!(!ask("epic_overview").unwrap().ok);
}

#[test]
fn epic_tools_route_only_for_an_epic_lead_and_feature_is_listed() {
    let f = fx(Script::default());
    teams_on(&f);
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    let tools = ticket_tools_for(&f, &[&f.id]);
    let tok = f.rt.issue_token(&f.id);
    // A plain ticket agent is refused and gets no `epic` feature.
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "epic_status", &tok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("teams,tickets,terms")
    );
    lock(&tools.leads).push(f.id.clone());
    // Building the server list rotates the tab's token.
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "epic_status", &tok, json!({}))).unwrap();
    assert_eq!(mcp_text(&r), "led epic_status");
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("teams,tickets,epic,terms")
    );
    // A teammate never gets them.
    let tm = spawn_tm(&f, "alpha");
    lock(&tools.leads).push(tm.id.clone());
    // Its start builds its server list too, which would outdate the token.
    wait_for("the teammate is up", || {
        !matches!(f.rt.state(&tm.id), AcpTabState::Starting)
    });
    let ttok = f.rt.issue_token(&tm.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&tm.id, "epic_status", &ttok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
}

// ---- board tools ----

fn ws_of(f: &Fx, id: &str) -> String {
    lock(&f.core.store)
        .agent(&AgentId(id.to_string()))
        .unwrap()
        .workspace_id
        .0
        .clone()
}

#[test]
fn lead_chat_tab_lists_board_feature_ticket_tab_does_not() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("terms"),
        "no engine, no board"
    );
    ticket_tools_for(&f, &[]);
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("board,terms")
    );
    let g = fx(Script::default());
    g.rt.enable_mcp("/sock".into(), "/hook".into());
    ticket_tools_for(&g, &[&g.id]);
    assert_eq!(
        env_of(&g.rt.mcp_servers(&g.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("tickets,terms")
    );
}

#[test]
fn ended_ticket_tab_gets_no_board_tools() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    let tools = ticket_tools_for(&f, &[]);
    lock(&tools.history).push(f.id.clone());
    assert_eq!(
        env_of(&f.rt.mcp_servers(&f.id), "HMUX_MCP_FEATURES").as_deref(),
        Some("terms")
    );
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "board_list", &tok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    assert!(lock(&tools.board).is_empty());
}

#[test]
fn board_call_routes_with_callers_workspace() {
    let f = fx(Script::default());
    let tools = ticket_tools_for(&f, &[]);
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "board_create", &tok, json!({"title": "x"})),
    )
    .unwrap();
    assert_eq!(mcp_text(&r), "board did board_create");
    assert_eq!(
        lock(&tools.board).clone(),
        [(f.id.clone(), ws_of(&f, &f.id), "board_create".to_string())]
    );
}

#[test]
fn board_tools_refused_for_subagent_teammate_and_ticket_tab() {
    let f = fx(Script::default());
    teams_on(&f);
    let tools = ticket_tools_for(&f, &[]);
    let plain = spawn(&f, "plain", "go");
    let ptok = f.rt.issue_token(&plain.id);
    assert!(
        !super::mcp::handle(&f.rt, &mcp_req(&plain.id, "board_list", &ptok, json!({})))
            .unwrap()
            .ok
    );
    let tm = spawn_tm(&f, "alpha");
    let ttok = f.rt.issue_token(&tm.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&tm.id, "board_list", &ttok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
    let g = fx(Script::default());
    let gt = ticket_tools_for(&g, &[&g.id]);
    let gtok = g.rt.issue_token(&g.id);
    let r = super::mcp::handle(&g.rt, &mcp_req(&g.id, "board_list", &gtok, json!({}))).unwrap();
    assert_eq!(
        r.error.unwrap().code,
        "unsupported",
        "a working ticket agent never gets the board"
    );
    assert!(lock(&tools.board).is_empty() && lock(&gt.board).is_empty());
}

#[test]
fn no_ticket_engine_no_board_calls() {
    let f = fx(Script::default());
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(&f.rt, &mcp_req(&f.id, "board_list", &tok, json!({}))).unwrap();
    assert_eq!(r.error.unwrap().code, "unsupported");
}

#[test]
fn board_tool_error_is_a_tool_error() {
    let f = fx(Script::default());
    let tools = ticket_tools_for(&f, &[]);
    *lock(&tools.board_err) = Some("x".into());
    let tok = f.rt.issue_token(&f.id);
    let r = super::mcp::handle(
        &f.rt,
        &mcp_req(&f.id, "board_delete", &tok, json!({"id": 1})),
    )
    .unwrap();
    assert!(!r.ok);
    let e = r.error.unwrap();
    assert_eq!((e.code.as_str(), e.message.as_str()), ("board", "x"));
}

// Needs macOS's /usr/sbin/lsof; CI's Linux runner has none there.
#[cfg(target_os = "macos")]
#[test]
fn a_background_bash_task_shows_until_stopped() {
    use std::os::unix::process::CommandExt;
    let f = fx(cfg_script());
    ready(&f);
    let dir = std::env::temp_dir().join(format!("hmux-bgrt-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tk1.output");
    let mut child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg("echo up; sleep 30")
        .stdout(std::fs::File::create(&path).unwrap())
        .process_group(0)
        .spawn()
        .unwrap();
    let gen = lock(&f.rt.0.tabs)[&f.id].conn.as_ref().unwrap().gen;
    f.rt.on_message(&f.id, gen, &update("sess-1", json!({"sessionUpdate": "tool_call", "toolCallId": "b1",
        "_meta": {"claudeCode": {"toolName": "Bash"}}, "rawInput": {"command": "npm run dev", "run_in_background": true}})));
    assert!(f.rt.bg_tasks(&f.id).is_empty());
    f.rt.on_message(&f.id, gen, &update("sess-1", json!({"sessionUpdate": "tool_call_update", "toolCallId": "b1", "status": "completed",
        "rawOutput": format!("Command running in background with ID: tk1. Output is being written to: {}", path.display())})));
    let tasks = f.rt.bg_tasks(&f.id);
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].command, "npm run dev");
    assert_eq!(f.rt.bg_running(&f.id), 1);
    assert_eq!(*lock(&f.sink.bg_events), vec![f.id.clone()]);
    std::thread::sleep(Duration::from_millis(150));
    f.rt.bg_poll();
    assert_eq!(
        f.rt.bg_running(&f.id),
        1,
        "still running while its shell holds the output"
    );
    let (text, _, _) = f.rt.bg_task_output(&f.id, "tk1", 0).unwrap();
    assert_eq!(text, "up\n");
    f.rt.stop_bg_task(&f.id, "tk1").unwrap();
    let _ = child.wait();
    f.rt.bg_poll();
    let t = &f.rt.bg_tasks(&f.id)[0];
    assert_eq!(t.state, bg_tasks::BgState::Stopped);
    assert!(t.end_at.is_some());
    assert_eq!(f.rt.bg_running(&f.id), 0);
    assert!(f.rt.stop_bg_task(&f.id, "tk1").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn send_now_on_a_prompt_claude_code_holds_stops_the_turn_and_sends_it_first() {
    let f = fx(Script {
        hang: true,
        queueing: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "first").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "held").unwrap();
    wait_for("held by Claude Code", || f.rt.queue(&f.id)[0].sent);
    f.rt.prompt(&f.id, "later").unwrap();
    let id = f.rt.queue(&f.id)[0].id;
    f.rt.send_now(&f.id, id).unwrap();
    wait_for("held sent next", || {
        prompt_texts(&f).last().is_some_and(|t| t == "held")
    });
    assert!(lock(&f.fake.seen)
        .methods
        .iter()
        .any(|m| m == "session/cancel"));
}

// ---- Codex and Grok defaults (T-76) ----

/// What an adapter may report: a mode option and a model option with bracketed ids.
fn bracket_cfg() -> Script {
    Script {
        config: vec![
            json!({"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": "agent",
                   "options": [{"value": "agent", "name": "Agent"}, {"value": "read-only", "name": "Read-only"}]}),
            json!({"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "composer-2.5[fast=true]",
                   "options": [{"value": "composer-2.5[fast=true]", "name": "composer-2.5"}, {"value": "gpt-5.2[reasoning=medium]", "name": "gpt-5.2"}]}),
        ],
        ..Script::default()
    }
}

fn save_codex_defaults(f: &Fx, model: Option<&str>, mode: &str) {
    f.core
        .update_settings(hmux_core::settings::Settings {
            codex_model: model.map(String::from),
            codex_mode: mode.into(),
            ..f.core.settings()
        })
        .unwrap();
}

#[test]
fn new_codex_session_gets_saved_mode_then_model() {
    let f = fx_codex(bracket_cfg());
    save_codex_defaults(&f, Some("gpt-5.2[reasoning=medium]"), "read-only");
    ready(&f);
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.set_mode,
        Some(json!({"sessionId": "sess-1", "modeId": "read-only"}))
    );
    assert_eq!(
        seen.set_configs,
        [json!({"sessionId": "sess-1", "configId": "model", "value": "gpt-5.2[reasoning=medium]"})]
    );
    let at = |m: &str| seen.methods.iter().position(|x| x == m).unwrap();
    assert!(at("session/set_mode") < at("session/set_config_option"));
    assert!(at("session/set_config_option") < at("session/prompt"));
}

#[test]
fn saved_codex_model_not_offered_is_skipped_quietly() {
    let f = fx_codex(bracket_cfg());
    save_codex_defaults(&f, Some("retired-model[x=1]"), "agent");
    ready(&f);
    assert!(lock(&f.fake.seen).set_configs.is_empty());
    assert_eq!(f.rt.config(&f.id)[1].current, "composer-2.5[fast=true]");
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
}

#[test]
fn codex_mode_already_current_sends_nothing() {
    let f = fx_codex(bracket_cfg());
    save_codex_defaults(&f, None, "agent");
    ready(&f);
    let seen = lock(&f.fake.seen);
    assert!(seen.set_mode.is_none());
    assert!(seen.set_configs.is_empty(), "Auto: no model pick either");
}

#[test]
fn codex_mode_the_adapter_does_not_offer_is_skipped() {
    let f = fx_codex(Script::default());
    save_codex_defaults(&f, None, "read-only");
    ready(&f);
    assert!(lock(&f.fake.seen).set_mode.is_none());
}

#[test]
fn resumed_codex_session_keeps_its_own_model_and_mode() {
    let script = Script {
        load: true,
        ..bracket_cfg()
    };
    let f = fx_codex(script.clone());
    ready(&f);
    save_codex_defaults(&f, Some("gpt-5.2[reasoning=medium]"), "read-only");
    // A relaunch over the same store: the stored session is loaded, not created.
    let (l, fake) = launcher(script);
    let rt = AcpRuntime::new(f.core.clone(), f.sink.clone(), l);
    assert!(rt.resume(&f.id));
    wait_for("loaded", || rt.state(&f.id) == AcpTabState::Ready);
    let seen = lock(&fake.seen);
    assert!(seen.methods.iter().any(|m| m == "session/load"));
    assert!(!seen.methods.iter().any(|m| m == "session/new"));
    assert!(
        seen.set_mode.is_none(),
        "mode untouched: {:?}",
        seen.methods
    );
    assert!(seen.set_configs.is_empty());
}

/// A fixture whose only tab is a Codex tab.
fn fx_codex(script: Script) -> Fx {
    let f = fx(script);
    let mut store = lock(&f.core.store);
    let a = store.agent_mut(&AgentId(f.id.clone())).unwrap();
    a.acp.as_mut().unwrap().agent = "codex".into();
    drop(store);
    f
}

fn codex_cfg() -> Script {
    let opt = |id: &str, category: &str, current: &str, values: &[&str]| {
        let options: Vec<_> = values
            .iter()
            .map(|v| json!({"value": v, "name": v}))
            .collect();
        json!({"id": id, "name": id, "category": category, "type": "select", "currentValue": current, "options": options})
    };
    Script {
        config: vec![
            opt("model", "model", "gpt-5.5", &["gpt-5.5", "gpt-6-luna"]),
            opt(
                "reasoning_effort",
                "thought_level",
                "medium",
                &["low", "medium", "high"],
            ),
            opt(
                "mode",
                "mode",
                "agent",
                &["read-only", "workspace-write", "agent"],
            ),
        ],
        ..Script::default()
    }
}

#[test]
fn new_codex_session_gets_codex_defaults_and_nothing_of_claudes() {
    let f = fx_codex(codex_cfg());
    f.core
        .update_settings(hmux_core::settings::Settings {
            codex_model: Some("gpt-6-luna".into()),
            codex_mode: "read-only".into(),
            ..f.core.settings()
        })
        .unwrap();
    ready(&f);
    let seen = lock(&f.fake.seen);
    assert_eq!(seen.launch_agents, ["codex"]);
    let p = seen.session_params.as_ref().unwrap();
    assert_eq!(p["_meta"], json!({}));
    assert_eq!(p["mcpServers"], json!([]));
    assert_eq!(
        seen.set_mode,
        Some(json!({"sessionId": "sess-1", "modeId": "read-only"}))
    );
    assert_eq!(
        seen.set_configs,
        [json!({"sessionId": "sess-1", "configId": "model", "value": "gpt-6-luna"})]
    );
}

#[test]
fn an_unusable_model_is_replaced_even_on_resume_but_a_saved_pick_wins() {
    let tab = |fresh: bool, replace: Option<&str>| Tab {
        config: AcpConfigOption::parse_all(&json!(codex_cfg().config)).unwrap(),
        fresh_defaults: fresh,
        replace_model: replace.map(String::from),
        ..Tab::default()
    };
    let next = |saved: Option<&str>, mut t: Tab| {
        AcpRuntime::next_own_model(saved.map(String::from), &mut t).map(|(_, m)| m)
    };
    let luna = Some("gpt-6-luna".to_string());
    assert_eq!(next(None, tab(true, Some("gpt-6-luna"))), luna);
    assert_eq!(next(None, tab(false, Some("gpt-6-luna"))), luna, "resumed");
    assert_eq!(next(Some("gpt-5.5"), tab(true, Some("gpt-6-luna"))), luna);
    assert_eq!(next(Some("gpt-6-luna"), tab(true, Some("other"))), luna);
    assert_eq!(next(Some("gpt-6-luna"), tab(false, None)), None);
    assert_eq!(next(None, tab(true, None)), None);
}

#[test]
fn a_codex_tabs_effort_pick_is_not_saved_as_claudes() {
    let f = fx_codex(codex_cfg());
    f.core
        .update_settings(hmux_core::settings::Settings {
            use_default_settings: false,
            ..f.core.settings()
        })
        .unwrap();
    ready(&f);
    wait_for("idle", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.set_config(&f.id, "reasoning_effort", "high", true)
        .unwrap();
    wait_for("picked", || {
        lock(&f.core.store).agent(&AgentId(f.id.clone())).is_some()
            && f.rt
                .tabs()
                .get(&f.id)
                .is_some_and(|t| t.picks.is_empty() && t.start_picks.is_some())
    });
    assert_eq!(f.core.settings().claude_effort, None);
}

#[test]
fn claude_tab_ignores_codex_defaults() {
    let f = fx(Script {
        config: bracket_cfg().config,
        ..Script::default()
    });
    save_codex_defaults(&f, Some("gpt-5.2[reasoning=medium]"), "read-only");
    ready(&f);
    let seen = lock(&f.fake.seen);
    assert_eq!(
        seen.set_mode,
        Some(json!({"sessionId": "sess-1", "modeId": "default"})),
        "Claude's own mode"
    );
    assert!(seen.set_configs.is_empty());
}

#[test]
fn codex_tab_ignores_claude_default_model() {
    let f = fx_codex(Script {
        config: vec![
            json!({"id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "default",
                   "options": [{"value": "default", "name": "Default"}, {"value": "sonnet", "name": "Sonnet"}, {"value": "claude-sonnet-5-5", "name": "Sonnet 5.5"}]}),
        ],
        ..Script::default()
    });
    f.core
        .update_settings(hmux_core::settings::Settings {
            default_model: Some("claude-sonnet-5-5".into()),
            claude_mode: "plan".into(),
            ..f.core.settings()
        })
        .unwrap();
    ready(&f);
    let seen = lock(&f.fake.seen);
    assert!(seen.set_configs.is_empty(), "{:?}", seen.set_configs);
    assert!(seen.set_mode.is_none());
}

// ---- The tmux server hosting every adapter dies ----

#[test]
fn a_tab_lost_with_the_tmux_server_is_no_crash_and_goes_on_when_revived() {
    let f = fx(Script {
        load: true,
        crash_with: Some("hangup".into()),
        ..Script::default()
    });
    f.rt.set_server_died(Arc::new(|| true));
    f.rt.prompt(&f.id, "build it").unwrap();
    wait_for("gone", || {
        lock(&f.fake.seen).prompt_texts.len() == 1 && f.rt.state(&f.id) == AcpTabState::NotStarted
    });
    settle();
    assert!(
        !lock(&f.sink.ticket_events)
            .iter()
            .any(|e| e.starts_with("tab_exited")),
        "its ticket would be blocked"
    );
    let status = || {
        let store = lock(&f.core.store);
        store.agent(&AgentId(f.id.clone())).unwrap().status
    };
    assert_ne!(status(), Status::Stopped);

    f.rt.revive(&f.id, Some(("go on", Origin::Owner))).unwrap();
    wait_for("told to go on", || {
        let texts = &lock(&f.fake.seen).prompt_texts;
        texts.len() == 2 && texts[1].contains("cut off the turn you were in")
    });
    assert!(lock(&f.fake.seen)
        .methods
        .iter()
        .any(|m| m == "session/load"));

    // Not coming back after all: now it is reported like any exit.
    wait_for("gone again", || {
        f.rt.state(&f.id) == AcpTabState::NotStarted && !f.rt.connected(&f.id)
    });
    f.rt.give_up(&f.id, "tmux keeps dying");
    assert_eq!(status(), Status::Stopped);
    assert!(lock(&f.sink.ticket_events)
        .iter()
        .any(|e| e == &format!("tab_exited {} tmux keeps dying", f.id)));
}

#[test]
fn a_revived_subagent_still_reports_to_its_lead() {
    let f = fx(Script {
        load: true,
        crash_with: Some("hangup".into()),
        ..Script::default()
    });
    f.rt.set_server_died(Arc::new(|| true));
    let s = spawn(&f, "tests", "go");
    wait_for("gone", || {
        !lock(&f.fake.seen).prompt_texts.is_empty() && f.rt.state(&s.id) == AcpTabState::NotStarted
    });
    settle();
    let turn = || {
        let store = lock(&f.core.store);
        let a = store.agent(&AgentId(s.id.clone())).unwrap();
        a.acp.as_ref().unwrap().turn.clone()
    };
    // The lead heard nothing, and the turn is still owed to it.
    assert_eq!(turn().unwrap().origin, "lead");
    assert_eq!(lock(&f.fake.seen).prompt_texts.len(), 1);
    f.rt.revive(&s.id, Some(("go on", Origin::Lead))).unwrap();
    wait_for("told to go on", || {
        let seen = lock(&f.fake.seen);
        seen.prompt_texts.len() == 2 && seen.prompt_texts[1].ends_with("go on")
    });
    assert_eq!(turn().unwrap().origin, "lead");
}

// A tab whose background command (a build, a dev server) still goes is Running, and so is
// one in a turn Claude Code started itself when the command ended. One Finished at the end.

fn live_gen(f: &Fx) -> u64 {
    lock(&f.rt.0.tabs)[&f.id].conn.as_ref().unwrap().gen
}

fn says(f: &Fx, text: &str) {
    f.rt.on_message(
        &f.id,
        live_gen(f),
        &update(
            "sess-1",
            json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}),
        ),
    );
}

/// What the adapter sends when a turn Claude started itself ends (as recorded, v0.113.0).
fn own_turn_ends(f: &Fx) {
    f.rt.on_message(
        &f.id,
        live_gen(f),
        &update(
            "sess-1",
            json!({"sessionUpdate": "usage_update", "used": 10, "size": 100,
                "_meta": {"_claude/origin": {"kind": "task-notification", "producer": "session-task"}}}),
        ),
    );
}

fn finished_count(f: &Fx) -> usize {
    lock(&f.banners.0).len()
}

#[test]
fn a_turn_claude_starts_itself_is_running_until_its_end_marker() {
    let f = fx(cfg_script());
    ready(&f);
    says(&f, "the build is done");
    assert_eq!(status(&f), Status::Running);
    f.rt.settle_after_bg(Duration::ZERO);
    assert_eq!(status(&f), Status::Running, "mid-turn is not finished");
    own_turn_ends(&f);
    assert_eq!(status(&f), Status::Done);
}

/// The adapter compacts a tab left idle by itself; no end marker follows (as recorded, v0.113.0).
fn idle_compaction(f: &Fx) {
    let meta = json!({"claudeCode": {"toolName": "compact"}});
    for u in [
        json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Compact conversation",
            "kind": "think", "status": "in_progress", "_meta": meta}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed", "_meta": meta}),
        json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "_meta": meta,
            "rawOutput": {"trigger": "idle", "preTokens": 209264, "postTokens": 18764, "durationMs": 22944}}),
        json!({"sessionUpdate": "usage_update", "used": 18764, "size": 1000000,
            "_meta": {"_claude/model": "claude-opus-5-6"}}),
    ] {
        f.rt.on_message(&f.id, live_gen(f), &update("sess-1", u));
    }
}

#[test]
fn an_idle_compaction_is_not_a_turn() {
    let f = fx(cfg_script());
    ready(&f);
    let (before, finished) = (status(&f), finished_count(&f));
    idle_compaction(&f);
    assert_eq!(status(&f), before, "the tab stays at rest");
    assert!(!f.rt.in_turn(&f.id));
    assert_eq!(finished_count(&f), finished, "no Finished for it");
    // A turn Claude starts after it still counts.
    says(&f, "the build is done");
    assert_eq!(status(&f), Status::Running);
    own_turn_ends(&f);
    assert_eq!(status(&f), Status::Done);
}

#[test]
fn output_right_after_a_stopped_turn_is_not_a_new_turn() {
    let f = fx(cfg_script());
    ready(&f);
    f.rt.cancel(&f.id);
    says(&f, "tail");
    assert_eq!(status(&f), Status::Done);
}

#[test]
fn stopping_a_turn_claude_started_itself_ends_it() {
    let f = fx(cfg_script());
    ready(&f);
    says(&f, "looking");
    assert_eq!(status(&f), Status::Running);
    f.rt.cancel(&f.id);
    assert_eq!(status(&f), Status::Done);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
}

/// Starts a background task whose output this process holds open until the file drops.
#[cfg(target_os = "macos")]
fn bg_task(f: &Fx, id: &str) -> (std::fs::File, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("hmux-bgstatus-{}-{}", std::process::id(), f.id));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{id}.output"));
    let file = std::fs::File::create(&path).unwrap();
    f.rt.on_message(&f.id, live_gen(f), &update("sess-1", json!({"sessionUpdate": "tool_call", "toolCallId": id,
        "_meta": {"claudeCode": {"toolName": "Bash"}}, "rawInput": {"command": "make", "run_in_background": true}})));
    f.rt.on_message(&f.id, live_gen(f), &update("sess-1", json!({"sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed",
        "rawOutput": format!("Command running in background with ID: {id}. Output is being written to: {}", path.display())})));
    assert_eq!(f.rt.bg_running(&f.id), 1);
    (file, dir)
}

#[cfg(target_os = "macos")]
#[test]
fn a_background_command_keeps_the_tab_running_until_claudes_follow_up_ends() {
    let f = fx(cfg_script());
    ready(&f);
    let (file, dir) = bg_task(&f, "bs1");
    let before = finished_count(&f);
    f.rt.prompt(&f.id, "build it").unwrap();
    wait_for("turn sent", || prompt_texts(&f) == ["hi", "build it"]);
    wait_for("turn settled", || f.rt.state(&f.id) == AcpTabState::Ready);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(status(&f), Status::Running, "the build still goes");
    assert!(f.rt.only_waits_for_bg(&f.id));
    assert_eq!(finished_count(&f), before, "no Finished yet");

    drop(file);
    f.rt.bg_poll();
    assert_eq!(f.rt.bg_running(&f.id), 0);
    f.rt.settle_after_bg(Duration::from_secs(60));
    assert_eq!(
        status(&f),
        Status::Running,
        "Claude gets to read the result"
    );
    says(&f, "it built");
    assert!(!f.rt.only_waits_for_bg(&f.id), "it is at work again");
    own_turn_ends(&f);
    assert_eq!(status(&f), Status::Done);
    assert!(!f.rt.only_waits_for_bg(&f.id));
    assert_eq!(finished_count(&f), before + 1, "one Finished");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn a_background_command_that_ends_without_a_follow_up_finishes_after_the_grace() {
    let f = fx(cfg_script());
    ready(&f);
    let (file, dir) = bg_task(&f, "bs2");
    own_turn_ends(&f);
    assert_eq!(status(&f), Status::Running);
    f.rt.settle_after_bg(Duration::ZERO);
    assert_eq!(
        status(&f),
        Status::Running,
        "a dev server counts as running"
    );
    drop(file);
    f.rt.bg_poll();
    f.rt.settle_after_bg(Duration::ZERO);
    assert_eq!(status(&f), Status::Done);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- a restart waits for the tab's work ----

#[test]
fn a_restart_of_an_idle_tab_does_not_wait() {
    let f = fx(cfg_script());
    ready(&f);
    assert!(!f.rt.restart_when_done(&f.id));
    assert!(!f.rt.restart_waits(&f.id));
}

#[test]
fn a_restart_mid_turn_leaves_the_turn_alone() {
    let f = fx(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    let gen = live_gen(&f);
    assert!(f.rt.restart_when_done(&f.id));
    f.rt.restart_due();
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running);
    assert_eq!(live_gen(&f), gen, "the same adapter");
    assert!(f.rt.restart_waits(&f.id));
    assert_eq!(*lock(&f.sink.restart_events), vec![f.id.clone()]);
}

#[test]
fn a_waiting_restart_runs_once_when_the_turn_ends() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    says(&f, "looking");
    assert!(f.rt.restart_when_done(&f.id));
    own_turn_ends(&f);
    f.rt.restart_due();
    wait_for("restarted", || {
        f.rt.state(&f.id) == AcpTabState::Ready && live_gen(&f) != gen
    });
    assert!(!f.rt.restart_waits(&f.id));
    let gen = live_gen(&f);
    f.rt.restart_due();
    assert_eq!(live_gen(&f), gen, "only once");
}

#[test]
fn a_cancelled_restart_never_comes() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    says(&f, "looking");
    assert!(f.rt.restart_when_done(&f.id));
    f.rt.cancel_restart(&f.id);
    assert!(!f.rt.restart_waits(&f.id));
    own_turn_ends(&f);
    f.rt.restart_due();
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
    assert_eq!(live_gen(&f), gen);
    assert_eq!(lock(&f.sink.restart_events).len(), 2, "the view is told");
}

#[test]
fn stopping_a_tab_ends_its_waiting_restart() {
    let f = fx(cfg_script());
    ready(&f);
    says(&f, "looking");
    assert!(f.rt.restart_when_done(&f.id));
    f.rt.stop(&f.id);
    assert!(!f.rt.restart_waits(&f.id));
    f.rt.restart_due();
    assert_eq!(f.rt.state(&f.id), AcpTabState::NotStarted);
}

#[cfg(target_os = "macos")]
#[test]
fn a_waiting_restart_lets_background_commands_and_claudes_follow_up_end() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    let (file, dir) = bg_task(&f, "rw1");
    own_turn_ends(&f);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Ready);
    assert!(f.rt.restart_when_done(&f.id), "the command counts as work");
    f.rt.restart_due();
    assert_eq!(live_gen(&f), gen, "the command still runs");
    drop(file);
    f.rt.bg_poll();
    f.rt.settle_after_bg(Duration::from_secs(60));
    f.rt.restart_due();
    assert_eq!(live_gen(&f), gen, "Claude gets to read the result");
    says(&f, "it built");
    f.rt.restart_due();
    assert_eq!(live_gen(&f), gen, "and to finish what it says");
    own_turn_ends(&f);
    f.rt.restart_due();
    wait_for("restarted", || {
        f.rt.state(&f.id) == AcpTabState::Ready && live_gen(&f) != gen
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn restarting_over_a_background_command_leaves_the_tab_idle_and_the_command_stopped() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    let (file, dir) = bg_task(&f, "rw2");
    own_turn_ends(&f);
    assert_eq!(status(&f), Status::Running);
    f.rt.reload(&f.id);
    drop(file);
    wait_for("restarted", || {
        f.rt.state(&f.id) == AcpTabState::Ready && live_gen(&f) != gen
    });
    assert_eq!(status(&f), Status::Idle, "nothing runs any more");
    f.rt.bg_poll();
    f.rt.settle_after_bg(Duration::ZERO);
    let states: Vec<_> = f.rt.bg_tasks(&f.id).iter().map(|t| t.state).collect();
    assert_eq!(states, vec![super::bg_tasks::BgState::Stopped]);
    assert_eq!(status(&f), Status::Idle);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn restarting_mid_turn_leaves_the_tab_idle() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    says(&f, "looking");
    assert_eq!(status(&f), Status::Running);
    f.rt.reload(&f.id);
    wait_for("restarted", || {
        f.rt.state(&f.id) == AcpTabState::Ready && live_gen(&f) != gen
    });
    assert_eq!(status(&f), Status::Idle);
}

// ---- restarts and lost work ----

/// T-39: a background command runs, the turn has ended, the account changes.
#[cfg(target_os = "macos")]
#[test]
fn an_account_change_waits_for_a_background_command() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    let (file, dir) = bg_task(&f, "ac1");
    own_turn_ends(&f);
    f.rt.reload_all();
    assert_eq!(live_gen(&f), gen, "the command still runs");
    assert!(f.rt.restart_waits(&f.id), "and the owner is told");
    drop(file);
    f.rt.bg_poll();
    f.rt.settle_after_bg(Duration::ZERO);
    f.rt.restart_due();
    wait_for("restarted on the new account", || {
        f.rt.state(&f.id) == AcpTabState::Ready && live_gen(&f) != gen
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// The reload asked for mid-turn still waits for the command that turn left behind.
#[cfg(target_os = "macos")]
#[test]
fn an_account_change_mid_turn_waits_for_the_command_it_leaves() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    says(&f, "starting the checks");
    f.rt.reload_all();
    let (file, dir) = bg_task(&f, "ac2");
    own_turn_ends(&f);
    f.rt.restart_due();
    assert_eq!(live_gen(&f), gen, "the command still runs");
    assert!(f.rt.restart_waits(&f.id));
    drop(file);
    let _ = std::fs::remove_dir_all(&dir);
}

fn board_events(f: &Fx, kind: &str) -> usize {
    ticket_events(f)
        .iter()
        .filter(|e| e.starts_with(kind))
        .count()
}

#[cfg(target_os = "macos")]
#[test]
fn a_background_command_that_ends_without_a_follow_up_is_a_turn_end_for_the_board() {
    let f = fx(cfg_script());
    ready(&f);
    let (file, dir) = bg_task(&f, "te1");
    own_turn_ends(&f);
    let before = board_events(&f, "turn_ended");
    f.rt.settle_after_bg(Duration::ZERO);
    assert_eq!(board_events(&f, "turn_ended"), before, "it still runs");
    drop(file);
    f.rt.bg_poll();
    f.rt.settle_after_bg(Duration::ZERO);
    assert_eq!(board_events(&f, "turn_ended"), before + 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn a_restart_over_work_says_what_was_lost_once() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    let (file, dir) = bg_task(&f, "lw1");
    own_turn_ends(&f);
    f.rt.reload(&f.id);
    assert_eq!(board_events(&f, "work_lost"), 1);
    assert!(f.rt.has_lost(&f.id));
    let lost = f.rt.take_lost(&f.id).expect("something was lost");
    assert!(lost.contains("`make`"), "{lost}");
    assert_eq!(f.rt.take_lost(&f.id), None, "told once");
    wait_for("restarted", || {
        f.rt.state(&f.id) == AcpTabState::Ready && live_gen(&f) != gen
    });
    drop(file);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn a_stop_by_the_owner_leaves_nothing_to_tell() {
    let f = fx(cfg_script());
    ready(&f);
    let (file, dir) = bg_task(&f, "os1");
    own_turn_ends(&f);
    f.rt.stop(&f.id);
    f.rt.reload(&f.id);
    assert_eq!(board_events(&f, "work_lost"), 0);
    assert!(!f.rt.has_lost(&f.id));
    drop(file);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_restart_mid_turn_loses_the_turn_and_an_idle_one_nothing() {
    let f = fx(cfg_script());
    ready(&f);
    f.rt.reload(&f.id);
    assert_eq!(board_events(&f, "work_lost"), 0, "it was idle");
    wait_for("restarted", || f.rt.state(&f.id) == AcpTabState::Ready);
    says(&f, "looking");
    f.rt.reload(&f.id);
    assert_eq!(board_events(&f, "work_lost"), 1);
    assert!(f.rt.take_lost(&f.id).unwrap().contains("turn"));
}

/// What the store holds for a tab whose adapter outlived, or did not outlive, hmux.
fn left_unfinished(f: &Fx, commands: &[&str], account_due: bool) {
    let mut store = lock(&f.core.store);
    let info = store
        .agent_mut(&AgentId(f.id.clone()))
        .unwrap()
        .acp
        .as_mut()
        .unwrap();
    info.session_id = Some("sess-1".into());
    info.work.commands = commands.iter().map(|c| c.to_string()).collect();
    info.account_due = account_due;
}

/// hmux restarted and the adapter is gone: its command is lost with it.
#[test]
fn work_of_an_adapter_gone_over_an_hmux_restart_is_lost() {
    let f = fx(cfg_script());
    left_unfinished(&f, &["make"], false);
    assert!(f.rt.has_lost(&f.id));
    assert!(f.rt.take_lost(&f.id).unwrap().contains("`make`"));
    assert!(!f.rt.has_lost(&f.id));
}

/// The adapter lived on, but its command ended while hmux was closed and no
/// turn followed.
#[test]
fn a_command_that_ended_while_hmux_was_closed_is_still_a_turn_end() {
    let f = fx(Script::default());
    left_unfinished(&f, &["make"], false);
    let _h = attach(&f, vec![(f.id.clone(), vec![LIVE.into()])]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("waiting again", || {
        f.rt.state(&f.id) == AcpTabState::Ready && lock(&f.rt.0.tabs)[&f.id].after.waiting()
    });
    f.rt.settle_after_bg(Duration::ZERO);
    assert_eq!(board_events(&f, "turn_ended"), 1);
    assert!(!f.rt.has_lost(&f.id), "nothing was cut off");
}

#[test]
fn an_account_change_still_waits_after_an_hmux_restart() {
    let f = fx(Script::default());
    left_unfinished(&f, &["make"], true);
    let _h = attach(&f, vec![(f.id.clone(), vec![LIVE.into()])]);
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("waiting to restart", || f.rt.restart_waits(&f.id));
}

#[test]
fn a_crash_mid_turn_leaves_the_turn_to_be_told() {
    let f = fx(Script {
        crash_with: Some("boom".into()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("crashed", || {
        matches!(f.rt.state(&f.id), AcpTabState::Crashed { .. })
    });
    assert!(f.rt.take_lost(&f.id).unwrap().contains("turn"));
}

/// A message held back for the reload is not stuck behind a command that may
/// never end.
#[cfg(target_os = "macos")]
#[test]
fn a_queued_message_still_goes_when_the_reload_waits_for_a_command() {
    let f = fx(Script::default());
    left_unfinished(&f, &[], false);
    let mut h = attach(
        &f,
        vec![(f.id.clone(), vec![sent(prompt_req(3, "work")), LIVE.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "and then this").unwrap();
    f.rt.reload_all();
    let (file, dir) = bg_task(&f, "qm1");
    let h = h.get_mut(&f.id).unwrap();
    h.send(&end_turn(3).to_string());
    wait_for("sent", || h.written().contains("and then this"));
    assert!(f.rt.restart_waits(&f.id));
    drop(file);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The chat's Stop, not the tab's: the command runs on, but the owner stopped
/// the agent, so a restart must not wake it.
#[cfg(target_os = "macos")]
#[test]
fn a_chat_stop_over_a_background_command_leaves_nothing_to_tell() {
    let f = fx(cfg_script());
    ready(&f);
    let gen = live_gen(&f);
    let (file, dir) = bg_task(&f, "cs1");
    own_turn_ends(&f);
    f.rt.cancel(&f.id);
    assert!(!f.rt.has_lost(&f.id));
    f.rt.reload_all();
    assert!(f.rt.restart_waits(&f.id), "the command is still waited for");
    assert_eq!(live_gen(&f), gen);
    f.rt.reload(&f.id);
    assert_eq!(board_events(&f, "work_lost"), 0);
    assert!(!f.rt.has_lost(&f.id));
    drop(file);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_chat_stop_the_adapter_never_answers_leaves_nothing_to_tell() {
    let f = fx(cfg_script());
    left_unfinished(&f, &[], false);
    let _h = attach(
        &f,
        vec![(f.id.clone(), vec![sent(prompt_req(3, "work")), LIVE.into()])],
    );
    assert_eq!(f.rt.reconnect_all(), 1);
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.cancel(&f.id);
    assert_eq!(f.rt.state(&f.id), AcpTabState::Running, "no answer");
    assert!(!f.rt.has_lost(&f.id));
    f.rt.reload(&f.id);
    assert_eq!(board_events(&f, "work_lost"), 0);
    assert!(!f.rt.has_lost(&f.id));
}

#[cfg(target_os = "macos")]
#[test]
fn a_prompt_after_a_chat_stop_records_work_again() {
    let f = fx(cfg_script());
    ready(&f);
    let (file, dir) = bg_task(&f, "cs2");
    own_turn_ends(&f);
    f.rt.cancel(&f.id);
    f.rt.prompt(&f.id, "go on").unwrap();
    wait_for("turn settled", || {
        prompt_texts(&f) == ["hi", "go on"] && f.rt.state(&f.id) == AcpTabState::Ready
    });
    f.rt.reload(&f.id);
    assert_eq!(board_events(&f, "work_lost"), 1);
    assert!(f.rt.take_lost(&f.id).unwrap().contains("`make`"));
    drop(file);
    let _ = std::fs::remove_dir_all(&dir);
}

/// T-39 over a tmux death: the agent only waited on a command, and hears which.
#[test]
fn a_tab_revived_after_the_tmux_server_died_is_told_what_it_lost() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    left_unfinished(&f, &["make"], false);
    f.rt.revive(&f.id, Some(("go on", Origin::Owner))).unwrap();
    wait_for("told", || lock(&f.fake.seen).prompt_texts.len() == 1);
    let text = lock(&f.fake.seen).prompt_texts[0].clone();
    assert!(text.contains("background command `make`"), "{text}");
    assert!(!f.rt.has_lost(&f.id), "once");
}

#[test]
fn a_tab_revived_with_nothing_on_record_gets_the_plain_message() {
    let f = fx(Script {
        load: true,
        ..Script::default()
    });
    left_unfinished(&f, &[], false);
    f.rt.revive(&f.id, Some(("go on", Origin::Owner))).unwrap();
    wait_for("told", || lock(&f.fake.seen).prompt_texts == ["go on"]);
}

// ---- rule suggestions ----

fn learning(f: &Fx) -> &crate::about_you::AboutYou {
    let dir = f.core.paths.data_dir.clone();
    let about = crate::about_you::AboutYou::new(&dir, Some(dir.join("claude")), Box::new(|_| {}));
    assert!(f.core.about_you.set(about).is_ok());
    f.core.about_you.get().unwrap()
}

fn features(f: &Fx, id: &str) -> Option<String> {
    env_of(&f.rt.mcp_servers(id), "HMUX_MCP_FEATURES")
}

#[test]
fn lead_and_ticket_tabs_list_the_rules_feature() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    learning(&f);
    ticket_tools_for(&f, &[]);
    assert_eq!(features(&f, &f.id).as_deref(), Some("board,rules,terms"));
    let g = fx(Script::default());
    g.rt.enable_mcp("/sock".into(), "/hook".into());
    learning(&g);
    ticket_tools_for(&g, &[&g.id]);
    assert_eq!(features(&g, &g.id).as_deref(), Some("tickets,rules,terms"));
}

#[test]
fn planner_reviewer_and_teammate_do_not_list_rules() {
    let f = fx(Script::default());
    teams_on(&f);
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    learning(&f);
    let tools = ticket_tools_for(&f, &[]);
    let tm = spawn_tm(&f, "alpha");
    sub_ready(&f, &tm);
    assert_eq!(features(&f, &tm.id).as_deref(), Some("teams"));
    lock(&tools.planners).push(f.id.clone());
    assert_eq!(features(&f, &f.id).as_deref(), Some("plan"));
    lock(&tools.planners).clear();
    lock(&tools.reviewers).push(f.id.clone());
    assert_eq!(features(&f, &f.id).as_deref(), Some("review"));
}

#[test]
fn learning_off_lists_no_rules_feature() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    learning(&f).set_enabled(false).unwrap();
    assert_eq!(features(&f, &f.id).as_deref(), Some("terms"));
}

#[test]
fn a_lead_suggests_a_rule() {
    let f = fx(Script::default());
    let tok = f.rt.issue_token(&f.id);
    let req = |text: &str| mcp_req(&f.id, "suggest_rule", &tok, json!({ "text": text }));
    let r = super::mcp::handle(&f.rt, &req("Be brief")).unwrap();
    assert_eq!(mcp_err_code(&r), "unsupported", "no store yet");
    let about = learning(&f);
    let r = super::mcp::handle(&f.rt, &req("Be brief")).unwrap();
    assert!(mcp_text(&r).starts_with("Suggested."), "{r:?}");
    assert_eq!(about.dto().suggestions[0].agent_id, f.id);
    let r = super::mcp::handle(&f.rt, &req(" ")).unwrap();
    assert_eq!(mcp_err_code(&r), "rules");
}

#[test]
fn a_teammate_and_a_reviewer_are_refused_suggest_rule() {
    let f = fx(Script::default());
    teams_on(&f);
    let about = learning(&f);
    let tools = ticket_tools_for(&f, &[]);
    let tm = spawn_tm(&f, "alpha");
    let call = |id: &str| {
        let tok = f.rt.issue_token(id);
        let req = mcp_req(id, "suggest_rule", &tok, json!({"text": "Be brief"}));
        mcp_err_code(&super::mcp::handle(&f.rt, &req).unwrap())
    };
    assert_eq!(call(&tm.id), "unsupported");
    lock(&tools.reviewers).push(f.id.clone());
    assert_eq!(call(&f.id), "unsupported");
    assert!(about.dto().suggestions.is_empty());
}

#[test]
fn a_lead_lists_sims_only_while_agents_may_use_them() {
    let f = fx(Script::default());
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    assert_eq!(features(&f, &f.id).as_deref(), Some("terms"), "no probe");
    let xcode = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let has = xcode.clone();
    let probe = move || has.load(std::sync::atomic::Ordering::SeqCst);
    assert!(f.core.sim_probe.set(Box::new(probe)).is_ok());
    assert_eq!(features(&f, &f.id).as_deref(), Some("terms"), "no Xcode");
    xcode.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(features(&f, &f.id).as_deref(), Some("sims,terms"));
    let tools = ticket_tools_for(&f, &[]);
    lock(&tools.planners).push(f.id.clone());
    assert_eq!(features(&f, &f.id).as_deref(), Some("plan"));
    lock(&tools.planners).clear();
    assert_eq!(features(&f, &f.id).as_deref(), Some("board,sims,terms"));
    let off = hmux_core::settings::Settings {
        agent_simulators: false,
        ..f.core.settings()
    };
    f.core.update_settings(off).unwrap();
    assert_eq!(features(&f, &f.id).as_deref(), Some("board,terms"));
}

#[test]
fn a_lead_lists_terms_unless_the_owner_switched_them_off() {
    let f = fx(Script::default());
    teams_on(&f);
    f.rt.enable_mcp("/sock".into(), "/hook".into());
    assert_eq!(features(&f, &f.id).as_deref(), Some("teams,terms"));
    let tm = spawn_tm(&f, "alpha");
    assert_eq!(features(&f, &tm.id).as_deref(), Some("teams"));
    let tools = ticket_tools_for(&f, &[]);
    lock(&tools.planners).push(f.id.clone());
    assert_eq!(features(&f, &f.id).as_deref(), Some("plan"));
    lock(&tools.planners).clear();
    let off = hmux_core::settings::Settings {
        agent_terminals: false,
        ..f.core.settings()
    };
    f.core.update_settings(off).unwrap();
    assert_eq!(features(&f, &f.id).as_deref(), Some("teams,board"));
}

#[test]
fn claude_leads_and_ticket_agents_may_use_panes() {
    let f = fx(Script::default());
    teams_on(&f);
    assert!(f.rt.may_use_panes(&f.id), "no ticket engine yet");
    let tools = ticket_tools_for(&f, &[&f.id]);
    assert!(f.rt.may_use_panes(&f.id), "a ticket's agent");
    let tm = spawn_tm(&f, "alpha");
    assert!(!f.rt.may_use_panes(&tm.id), "a teammate");
    let sub = f.rt.spawn_subagent(&f.id, None, "go", None).unwrap();
    assert!(!f.rt.may_use_panes(&sub.id), "a subagent");
    lock(&tools.planners).push(f.id.clone());
    assert!(!f.rt.may_use_panes(&f.id), "a planner");
    lock(&tools.planners).clear();
    lock(&tools.reviewers).push(f.id.clone());
    assert!(!f.rt.may_use_panes(&f.id), "a reviewer");
    assert!(!f.rt.may_use_panes("anope"));
    let c = fx_codex(Script::default());
    assert!(!c.rt.may_use_panes(&c.id), "a Codex chat");
}

// ---- open cards from afar, and the one list of questions ----

use crate::api::questions::{answer as answer_open, list as list_open, Ask, Reply};
use crate::tickets::{db::Db, engine::TicketEngine, fake_host::FakeHost, CreatedBy, NewTicket};

fn one_card(f: &Fx) -> OpenCard {
    wait_for("a card", || f.rt.open_cards().len() == 1);
    f.rt.open_cards().remove(0)
}

#[test]
fn open_cards_lists_a_question_and_a_permission() {
    let f = fx(Script {
        question: Some(colour_q()),
        sub_permission: true,
        ..Script::default()
    });
    assert_eq!(f.rt.open_cards(), vec![]);
    f.rt.prompt(&f.id, "ask me").unwrap();
    let c = one_card(&f);
    assert_eq!((c.agent_id, c.card), (f.id.clone(), f.rt.state(&f.id)));
    assert!(f
        .rt
        .answer_card(
            &f.id,
            &c.card_id,
            CardReply::Fields(json!({"question_0": "Blue"}))
        )
        .unwrap());
    wait_for("answered", || {
        texts(&f).last().map(String::as_str) == Some("answered")
    });

    let g = fx(Script {
        permission: true,
        ..Script::default()
    });
    g.rt.prompt(&g.id, "write").unwrap();
    let c = one_card(&g);
    assert!(matches!(c.card, AcpTabState::Permission { .. }));
    assert!(g
        .rt
        .answer_card(&g.id, &c.card_id, CardReply::Option("reject".into()))
        .unwrap());
    wait_for("sent", || {
        lock(&g.fake.seen).permission_answers
            == [json!({"outcome": {"outcome": "selected", "optionId": "reject"}})]
    });
}

#[test]
fn a_card_id_is_not_reused() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    let allow = || CardReply::Option("allow-once".into());
    f.rt.prompt(&f.id, "one").unwrap();
    let first = one_card(&f);
    assert!(f.rt.answer_card(&f.id, &first.card_id, allow()).unwrap());
    wait_for("done", || f.rt.state(&f.id) == AcpTabState::Ready);
    assert!(!f.rt.answer_card(&f.id, &first.card_id, allow()).unwrap());

    // The fake adapter asks with the same request id again.
    f.rt.prompt(&f.id, "two").unwrap();
    let second = one_card(&f);
    assert_eq!(first.card, second.card);
    assert_ne!(first.card_id, second.card_id);
    assert!(!f.rt.answer_card(&f.id, &first.card_id, allow()).unwrap());
    assert_eq!(f.rt.open_cards(), vec![second.clone()]);
    assert_eq!(lock(&f.fake.seen).permission_answers.len(), 1);
    assert!(f.rt.answer_card(&f.id, &second.card_id, allow()).unwrap());
}

#[test]
fn the_second_card_shows_once_the_first_is_answered() {
    let f = fx(Script {
        two_permissions: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "go").unwrap();
    let first = one_card(&f);
    f.rt.answer_card(
        &f.id,
        &first.card_id,
        CardReply::Option("allow-once".into()),
    )
    .unwrap();
    wait_for("the next card", || {
        f.rt.open_cards()
            .first()
            .is_some_and(|c| c.card_id != first.card_id)
    });
    let AcpTabState::Permission { request_id, .. } = one_card(&f).card else {
        panic!()
    };
    assert_eq!(request_id, "901");
}

#[test]
fn a_reply_of_the_wrong_kind_is_an_error() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "write").unwrap();
    one_card(&f);
    let key = list_open(&f.core, None, Some(&f.rt)).unwrap()[0]
        .key
        .clone();
    let send = |key: &str, r: Reply| answer_open(None, Some(&f.rt), key, r);
    for r in [
        Reply::Approve,
        Reply::Skip,
        Reply::Text { text: "x".into() },
        Reply::Option {
            option_id: "nope".into(),
        },
    ] {
        assert!(send(&key, r.clone()).is_err(), "{r:?}");
    }
    assert!(send("nonsense", Reply::Skip).is_err());
    assert_eq!(f.rt.open_cards().len(), 1, "still open");
    let allow = || Reply::Option {
        option_id: "allow-once".into(),
    };
    assert_eq!(send(&key, allow()), Ok(true));
    assert_eq!(send(&key, allow()), Ok(false), "answering twice");
}

#[test]
fn a_subagents_question_names_its_lead() {
    let f = fx(Script {
        sub_permission: true,
        ..Script::default()
    });
    spawn(&f, "tests", "go");
    one_card(&f);
    let q = list_open(&f.core, None, Some(&f.rt)).unwrap().remove(0);
    let lead = lock(&f.core.store)
        .agent(&AgentId(f.id.clone()))
        .unwrap()
        .name
        .clone();
    assert_eq!(q.from, format!("tests · {lead}"));
    assert_eq!(q.workspace_name, "p");
}

#[test]
fn a_card_names_its_agent() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "write").unwrap();
    one_card(&f);
    let q = list_open(&f.core, None, Some(&f.rt)).unwrap().remove(0);
    assert_eq!(serde_json::to_value(&q).unwrap()["agentId"], f.id);

    let f = fx(Script {
        sub_permission: true,
        ..Script::default()
    });
    spawn(&f, "tests", "go");
    let card = one_card(&f);
    let q = list_open(&f.core, None, Some(&f.rt)).unwrap().remove(0);
    assert_ne!(card.agent_id, f.id);
    assert_eq!(q.agent_id, Some(card.agent_id), "its own, not its lead's");
}

#[test]
fn open_questions_puts_the_longest_waiting_first() {
    let f = fx(Script {
        permission: true,
        ..Script::default()
    });
    // A board on a second workspace, with one ticket at work.
    let repo = tempfile::tempdir().unwrap();
    let wt = tempfile::tempdir().unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "t"],
        &["config", "user.email", "t@t"],
        &["commit", "-q", "--allow-empty", "-m", "init"],
    ] {
        let st = std::process::Command::new("git")
            .arg("-C")
            .arg(repo.path())
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    }
    let dir = repo.path().canonicalize().unwrap();
    let ws = lock(&f.core.store).add_workspace("board", &dir).unwrap().0;
    let host = Arc::new(FakeHost::new(Some(dir), wt.path().to_path_buf()));
    let eng = TicketEngine::new(Db::open_in_memory().unwrap(), host);
    eng.create(&ws.0, ticket_named("Add widget")).unwrap();
    eng.idle();

    f.rt.prompt(&f.id, "write").unwrap();
    let card = one_card(&f);
    // The fake board's clock is its own: only the order by time is checked.
    let tree = eng.with_db(|db| db.active_run(&ws.0, 1)).unwrap().unwrap();
    std::fs::create_dir_all(&tree.worktree_path).unwrap();
    std::fs::write(tree.worktree_path.join("a.png"), b"a").unwrap();
    let option = |name: &str| json!({"name": name, "line": "so", "picture": "a.png"});
    let args = json!({"question": "which?", "options": [option("Cards"), option("List")]});
    let ask = {
        let eng = eng.clone();
        std::thread::spawn(move || {
            crate::acp_runtime::TicketTools::call(&eng, "agent-1", "ticket_ask", &args)
        })
    };
    let all = || list_open(&f.core, Some(&eng), Some(&f.rt)).unwrap();
    wait_for("both", || all().len() == 2);
    let l = all();
    assert!(l[0].asked_ms <= l[1].asked_ms);
    let t = l.iter().find(|q| q.from == "T-1").unwrap();
    assert_eq!(t.workspace_name, "board");
    assert!(
        matches!(&t.ask, Ask::Ticket { question, approval: false, .. } if question == "which?")
    );
    let c = l.iter().find(|q| q.from != "T-1").unwrap();
    assert_eq!(
        (c.asked_ms, c.workspace_name.as_str()),
        (card.opened_ms, "p")
    );

    let wire = serde_json::to_value(t).unwrap();
    assert_eq!(wire["ticketId"], 1);
    assert_eq!(wire["ticketTitle"], "Add widget");
    assert_eq!(wire["options"][1]["name"], "List");
    assert_eq!(wire["options"][0]["picture"], "a.png");
    // The fake board's tab is not in the store: as one that was closed.
    assert_eq!(wire.get("agentId"), None);
    let run = eng.with_db(|db| db.last_run(&ws.0, 1)).unwrap().unwrap();
    let run = crate::tickets::Run {
        agent_id: f.id.clone(),
        // Ended: the asking tab's own run stays the active one.
        ended_ms: Some(run.started_ms),
        ..run
    };
    eng.with_db(|db| db.insert_run(&run)).unwrap();
    let of_run = all().into_iter().find(|q| q.key == t.key).unwrap();
    assert_eq!(of_run.agent_id, Some(f.id.clone()), "its last run's tab");
    assert_eq!(wire["kind"], "ticket");
    assert_eq!(wire["workspaceId"], ws.0);
    let text = |s: &str| Reply::Text { text: s.into() };
    let send = |r: Reply| answer_open(Some(&eng), Some(&f.rt), &t.key, r);
    assert!(send(Reply::Skip).is_err());
    assert_eq!(send(text("this")), Ok(true));
    assert_eq!(send(text("again")), Ok(false));
    assert_eq!(ask.join().unwrap().unwrap(), "this");
    assert_eq!(all().len(), 1);
}

fn ticket_named(title: &str) -> NewTicket {
    NewTicket {
        title: title.into(),
        description: "d".into(),
        acceptance: "a".into(),
        created_by: CreatedBy::User,
        proposed: false,
        screenshots: vec![],
        starts_after: Vec::new(),
        kind: Default::default(),
        parent_id: None,
    }
}

#[path = "asks_tests.rs"]
mod asks;

#[path = "linked_asks_tests.rs"]
mod linked_asks;

#[test]
fn spawn_keeps_a_teammates_job_and_no_other() {
    use hmux_core::job::Job;
    let f = fx(Script::default());
    teams_on(&f);
    let tok = f.rt.issue_token(&f.id);
    let spawn = |args: Value| {
        let req = mcp_req(&f.id, "spawn_agent", &tok, args);
        assert!(super::mcp::handle(&f.rt, &req).unwrap().ok);
        let id = f.rt.subagents(&f.id).pop().unwrap().id;
        sub_info(&f, &id).job
    };
    let tm = |job: &str| json!({"prompt": "go", "teammate": true, "job": job});
    assert_eq!(spawn(tm("tests")), Some(Job::Tests));
    assert_eq!(spawn(tm("wizard")), None);
    assert_eq!(spawn(json!({"prompt": "go", "job": "tests"})), None);
}

#[test]
fn each_teammate_starts_with_a_character_of_its_own() {
    let f = fx(Script::default());
    teams_on(&f);
    let tok = f.rt.issue_token(&f.id);
    let spawn = |args: Value| {
        let req = mcp_req(&f.id, "spawn_agent", &tok, args);
        assert!(super::mcp::handle(&f.rt, &req).unwrap().ok);
        let id = f.rt.subagents(&f.id).pop().unwrap().id;
        sub_info(&f, &id).look
    };
    let a = spawn(json!({"prompt": "go", "teammate": true})).unwrap();
    let b = spawn(json!({"prompt": "go", "teammate": true})).unwrap();
    assert_ne!(a, b);
    assert!(hmux_core::look::LOOKS.contains(&a.as_str()));
    assert_eq!(spawn(json!({"prompt": "go"})), None, "a plain subagent");
}

#[test]
fn closed_teammate_stays_ended_until_spoken_to() {
    let f = fx(Script::default());
    teams_on(&f);
    let s = spawn_tm(&f, "alpha");
    sub_ready(&f, &s);
    f.rt.close_teammate(&s.id).unwrap();
    assert_eq!(f.rt.state(&s.id), AcpTabState::NotStarted);
    assert!(f.rt.subagents(&f.id)[0].ended);
    let disk = Store::load(&f.core.paths.store).unwrap();
    let saved = disk.agent(&AgentId(s.id.clone())).unwrap();
    assert!(saved.acp.as_ref().unwrap().ended);
    f.rt.message_subagent(&f.id, "alpha", "again").unwrap();
    assert!(!sub_info(&f, &s.id).ended);
}

#[test]
fn close_teammate_refuses_anyone_else() {
    let f = fx(Script::default());
    teams_on(&f);
    let plain =
        f.rt.spawn_subagent(&f.id, Some("helper"), "go", None)
            .unwrap();
    sub_ready(&f, &plain);
    let before = f.rt.state(&plain.id);
    assert!(f.rt.close_teammate(&plain.id).is_err());
    assert!(f.rt.close_teammate(&f.id).is_err());
    assert_eq!(f.rt.state(&plain.id), before);
    assert!(!sub_info(&f, &plain.id).ended);
}

#[test]
fn a_teammates_lead_turn_says_answered_and_the_owners_stays_a_reply() {
    let f = fx(Script::default());
    teams_on(&f);
    let s = spawn_tm(&f, "alpha");
    wait_for("lead told", || {
        lead_prompts_with(&f, r#"[Teammate "alpha" answered: hello]"#) == 1
    });
    wait_for("lead idle", || f.rt.state(&f.id) == AcpTabState::Ready);
    f.rt.prompt(&s.id, "mine").unwrap();
    wait_for("owner turn noted", || pending_notes(&f).len() == 2);
    assert!(matches!(pending_notes(&f)[1], NoteKind::SubReplied { .. }));
}

#[test]
fn a_teammates_failed_lead_turn_says_it_did_not_finish() {
    let f = fx(Script {
        crash_with: Some("boom".into()),
        ..Script::default()
    });
    teams_on(&f);
    spawn_tm(&f, "alpha");
    wait_for("lead told", || {
        lead_prompts_with(&f, r#"[Teammate "alpha" did not finish: "#) == 1
    });
}

/// A Local tab, its Ollama answering with a model that sees and one that doesn't.
fn fx_local(script: Script) -> Fx {
    let value = |m: &str| json!({"value": format!("ollama/{m}"), "name": m});
    let f = fx_agent(
        "local",
        Script {
            load: true,
            config: vec![json!({
                "id": "model", "name": "Model", "category": "model", "type": "select",
                "currentValue": "ollama/qwen3:14b",
                "options": [value("gemma4:26b"), value("qwen3:14b")],
            })],
            ..script
        },
    );
    f.rt.set_ollama(&ollama_with(&["gemma4:26b", "qwen3:14b"]));
    f.rt.set_ollama_installed(|| true);
    f.core
        .update_settings(hmux_core::settings::Settings {
            local_model: Some("gemma4:26b".into()),
            ..f.core.settings()
        })
        .unwrap();
    f
}

/// A fake Ollama holding `models`; only the gemma ones see.
fn ollama_with(models: &[&str]) -> String {
    let list: Vec<Value> = models
        .iter()
        .map(|m| json!({"name": m, "size": 1}))
        .collect();
    crate::ollama::tests::fake(move |path, body| match path {
        "/api/tags" => json!({ "models": list }).to_string(),
        _ if body.contains("gemma") => {
            json!({"capabilities": ["completion", "tools", "vision"]}).to_string()
        }
        _ => json!({"capabilities": ["completion", "tools"]}).to_string(),
    })
}

#[test]
fn local_starts_on_its_saved_model() {
    let f = fx_local(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("reply", || texts(&f) == ["hi", "hello"]);
    let seen = lock(&f.fake.seen);
    assert_eq!(seen.launch_agents, ["local:ask:gemma4:26b"]);
    assert_eq!(
        seen.set_config.as_ref().unwrap()["value"],
        "ollama/gemma4:26b"
    );
    let at = |m: &str| seen.methods.iter().position(|x| x == m).unwrap();
    assert!(at("session/set_config_option") < at("session/prompt"));
    let store = lock(&f.core.store);
    let info = store.agent(&AgentId(f.id.clone())).unwrap().acp.clone();
    assert_eq!(
        info.unwrap().model.as_deref(),
        Some("gemma4:26b"),
        "kept with the tab"
    );
}

#[test]
fn a_local_tabs_mode_is_its_own_and_applies_from_the_next_start() {
    let f = fx_local(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || status(&f) == Status::Done);
    assert!(f.rt.set_config(&f.id, "mode", "yolo", false).is_err());
    f.rt.set_config(&f.id, "mode", "full", false).unwrap();
    assert_eq!(f.core.settings().local_mode, "ask", "not the default");
    f.rt.prompt(&f.id, "again").unwrap();
    wait_for("second reply", || texts(&f).len() == 4);
    assert_eq!(
        lock(&f.fake.seen).launch_agents,
        ["local:ask:gemma4:26b", "local:full:gemma4:26b"]
    );
    let store = lock(&f.core.store);
    let dto = crate::dto::AgentDto::from(store.agent(&AgentId(f.id.clone())).unwrap());
    assert_eq!(dto.acp_model.as_deref(), Some("gemma4:26b"));
    assert_eq!(dto.acp_mode.as_deref(), Some("full"));
}

#[test]
fn a_deleted_model_asks_for_another() {
    let f = fx_local(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || status(&f) == Status::Done);
    f.rt.set_ollama(&ollama_with(&["qwen3:14b"]));
    let before = lock(&f.fake.seen).methods.len();
    assert_eq!(
        f.rt.prompt(&f.id, "again").unwrap_err(),
        AcpError::LocalModelGone("gemma4:26b".into())
    );
    assert_eq!(
        lock(&f.fake.seen).methods.len(),
        before,
        "no other model is set"
    );
    // Picking another one carries on.
    f.rt.set_config(&f.id, "model", "ollama/qwen3:14b", false)
        .unwrap();
    f.rt.prompt(&f.id, "again").unwrap();
    wait_for("second reply", || texts(&f).len() == 4);
}

#[test]
fn an_unstarted_local_tab_can_pick_a_model_and_never_a_cloud_one() {
    let f = fx_local(Script::default());
    assert_eq!(
        f.rt.set_config(&f.id, "model", "ollama/big:cloud", false)
            .unwrap_err(),
        AcpError::LocalModelGone("big:cloud".into())
    );
    f.rt.set_config(&f.id, "model", "ollama/qwen3:14b", false)
        .unwrap();
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("reply", || texts(&f) == ["hi", "hello"]);
    assert_eq!(lock(&f.fake.seen).launch_agents, ["local:ask:qwen3:14b"]);
}

#[test]
fn another_model_means_a_new_opencode() {
    let f = fx_local(Script::default());
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ready", || status(&f) == Status::Done);
    f.rt.set_config(&f.id, "model", "ollama/qwen3:14b", false)
        .unwrap();
    f.rt.prompt(&f.id, "again").unwrap();
    wait_for("second reply", || texts(&f).len() == 4);
    assert_eq!(
        lock(&f.fake.seen).launch_agents,
        ["local:ask:gemma4:26b", "local:ask:qwen3:14b"]
    );
}

#[test]
fn a_model_is_not_picked_mid_reply() {
    let f = fx_local(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "one").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    assert_eq!(
        f.rt.set_config(&f.id, "model", "ollama/qwen3:14b", false),
        Err(AcpError::Busy)
    );
}

#[test]
fn nothing_goes_to_a_model_opencode_did_not_take() {
    let f = fx_local(Script {
        config_error: Some("no such model".into()),
        ..Script::default()
    });
    f.rt.prompt(&f.id, "secret").unwrap();
    wait_for("held", || f.rt.queue(&f.id).len() == 1);
    assert_eq!(f.rt.queue(&f.id)[0].text, "secret");
    assert!(lock(&f.fake.seen).prompt_texts.is_empty());
}

#[test]
fn opening_a_local_tab_starts_nothing_while_ollama_is_away() {
    let f = fx_local(Script::default());
    f.rt.set_ollama("http://127.0.0.1:1");
    // Said why, for the tab to show.
    assert_eq!(f.rt.try_resume(&f.id), Err(AcpError::OllamaNotRunning));
    let garbled = crate::ollama::tests::fake(|_, _| "not json".to_string());
    f.rt.set_ollama(&garbled);
    let why = f.rt.try_resume(&f.id).unwrap_err().to_string();
    assert!(why.starts_with("Ollama didn't answer"), "{why}");
    assert!(lock(&f.fake.seen).launch_agents.is_empty());
}

#[test]
fn a_missing_ollama_is_not_called_a_stopped_one() {
    let f = fx_local(Script::default());
    f.rt.set_ollama("http://127.0.0.1:1");
    f.rt.set_ollama_installed(|| false);
    assert_eq!(f.rt.try_resume(&f.id), Err(AcpError::OllamaNotInstalled));
    assert_eq!(
        f.rt.prompt(&f.id, "hi").unwrap_err().to_string(),
        "Ollama isn't installed"
    );
    assert!(lock(&f.fake.seen).launch_agents.is_empty());
}

#[test]
fn an_image_needs_a_model_that_sees() {
    let f = fx_local(Script::default());
    let shot = f._dir.path().join("shot.png");
    std::fs::write(&shot, b"png").unwrap();
    let files = [shot.display().to_string()];
    f.rt.set_config(&f.id, "model", "ollama/qwen3:14b", false)
        .unwrap();
    assert_eq!(
        f.rt.prompt_with_files(&f.id, "look", &files).unwrap_err(),
        AcpError::NoVision("qwen3:14b".into())
    );
    assert!(lock(&f.fake.seen).methods.is_empty(), "nothing sent");
    f.rt.set_config(&f.id, "model", "ollama/gemma4:26b", false)
        .unwrap();
    f.rt.prompt_with_files(&f.id, "look", &files).unwrap();
    wait_for("sent", || lock(&f.fake.seen).last_prompt.is_some());
    assert_eq!(
        lock(&f.fake.seen).last_prompt.as_ref().unwrap()[1]["type"],
        "image"
    );
}

#[test]
fn a_second_message_waits_for_the_turn() {
    let f = fx_local(Script {
        hang: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "one").unwrap();
    wait_for("running", || f.rt.state(&f.id) == AcpTabState::Running);
    f.rt.prompt(&f.id, "two").unwrap();
    assert_eq!(f.rt.queue(&f.id).len(), 1);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(lock(&f.fake.seen).prompt_texts, ["one"]);
}

#[test]
fn ollama_gone_mid_turn_ends_the_turn() {
    let f = fx_local(Script {
        transport_error: true,
        ..Script::default()
    });
    f.rt.prompt(&f.id, "hi").unwrap();
    wait_for("ended", || {
        texts(&f).last().map(String::as_str) == Some("Error: Ollama isn't running")
    });
    wait_for("ready", || f.rt.state(&f.id) == AcpTabState::Ready);
    // Gone: refused. Back: it goes out.
    f.rt.set_ollama("http://127.0.0.1:1");
    assert!(matches!(
        f.rt.prompt(&f.id, "again"),
        Err(AcpError::OllamaNotRunning)
    ));
    f.rt.set_ollama(&ollama_with(&["gemma4:26b"]));
    f.rt.prompt(&f.id, "again").unwrap();
    wait_for("sent", || lock(&f.fake.seen).prompt_texts.len() == 2);
}
#[path = "saved_queue_tests.rs"]
mod saved_queue;
