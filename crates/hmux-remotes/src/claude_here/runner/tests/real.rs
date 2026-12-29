//! The whole chain with the real adapter and hook, ssh being the only fake.
//! It uses the Claude login of this machine and costs two short prompts, so it
//! is run by hand:
//!
//! ```text
//! cargo build -p hmux-hook
//! HMUX_REAL_ADAPTER=<hmux-acp> HMUX_REAL_HOOK=<target/debug/hmux-hook> \
//! HMUX_REAL_CLAUDE=<claude> \
//!   cargo test -p hmux-remotes real_adapter -- --ignored --nocapture
//! ```
//!
//! What Claude says is never printed: it may name the account.

use super::*;
use serde_json::Value;
use std::process::ChildStdin;

/// The remote's hmux: an ACP client on the bridge's stdio.
struct Hmux {
    bridge: Child,
    input: ChildStdin,
    lines: mpsc::Receiver<String>,
    id: u64,
}

/// What one request brought with it.
#[derive(Default)]
struct Turn {
    result: Value,
    said: String,
    tools: Vec<String>,
}

impl Hmux {
    fn start(hook: &Path, dir: &Path) -> Hmux {
        let mut bridge = Command::new(hook)
            .args(["acp-bridge", "--dir"])
            .arg(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        until("the bridge", || {
            dir.join("bridge.sock").exists().then_some(())
        });
        let input = bridge.stdin.take().unwrap();
        let out = BufReader::new(bridge.stdout.take().unwrap());
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        Hmux {
            bridge,
            input,
            lines,
            id: 0,
        }
    }

    fn send(&mut self, v: Value) {
        writeln!(self.input, "{v}").unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Turn {
        self.id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": self.id, "method": method, "params": params}));
        let mut turn = Turn::default();
        loop {
            let line = self
                .lines
                .recv_timeout(Duration::from_secs(180))
                .unwrap_or_else(|_| panic!("no answer to {method}"));
            let msg: Value = serde_json::from_str(&line).unwrap();
            if msg["method"] == "session/request_permission" {
                let allow = msg["params"]["options"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|o| o["kind"] == "allow_once")
                    .expect("an allow option")["optionId"]
                    .clone();
                self.send(json!({"jsonrpc": "2.0", "id": msg["id"], "result":
                    {"outcome": {"outcome": "selected", "optionId": allow}}}));
                continue;
            }
            let update = &msg["params"]["update"];
            match update["sessionUpdate"].as_str() {
                Some("agent_message_chunk") => {
                    turn.said += update["content"]["text"].as_str().unwrap_or_default()
                }
                Some("tool_call") => turn.tools.extend(
                    update["_meta"]["claudeCode"]["toolName"]
                        .as_str()
                        .map(String::from),
                ),
                _ => {}
            }
            if msg["id"] == self.id && msg.get("method").is_none() {
                assert!(msg.get("error").is_none(), "{method}: {}", msg["error"]);
                turn.result = msg["result"].clone();
                return turn;
            }
        }
    }

    fn session(&mut self) -> String {
        let params = json!({"_meta": {"claudeCode": {"options": {"model": "sonnet"}}}});
        let new = self.request("session/new", params);
        new.result["sessionId"].as_str().unwrap().to_string()
    }

    fn prompt(&mut self, session: &str, text: &str) -> Turn {
        let params = json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]});
        self.request("session/prompt", params)
    }
}

impl Drop for Hmux {
    fn drop(&mut self) {
        let _ = self.bridge.kill();
        let _ = self.bridge.wait();
    }
}

#[test]
#[ignore = "uses the real adapter and Claude login; see the module docs"]
fn real_adapter_works_on_the_remote() {
    let var = |name: &str| PathBuf::from(std::env::var(name).expect(name));
    let (adapter, hook) = (var("HMUX_REAL_ADAPTER"), var("HMUX_REAL_HOOK"));
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    script(&d.join("ssh"), SSH);
    let project = d.join("project");
    let far = d.join("far");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&far).unwrap();
    fs::write(project.join("notes.txt"), "alpha\n").unwrap();

    let (tx, ends) = mpsc::channel();
    let on_end: OnEnd = Arc::new(move |_, _, _, end| {
        let _ = tx.send(end);
    });
    let runner = Runner::new(d.join("data"), hook.clone(), on_end).with_ssh(d.join("ssh"));
    let mut hmux = Hmux::start(&hook, &far);
    let mut command = Command::new(adapter);
    command.arg("claude");
    // Run from inside Claude Code, its variables must not reach this one.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("CLAUDE") {
            command.env_remove(k);
        }
    }
    command.env("CLAUDE_CODE_EXECUTABLE", var("HMUX_REAL_CLAUDE"));
    let target = Target {
        host: "box".into(),
        user: None,
        daemon_port: 1,
    };
    let wanted = Wanted {
        agent_id: "agent-1".into(),
        root: project.to_string_lossy().into(),
        dir: far.to_string_lossy().into(),
        hook: hook.to_string_lossy().into(),
        mcp_env: [("HMUX_MCP_ROLE".to_string(), "lead".to_string())].into(),
        project_rules: String::new(),
    };
    runner.start("r1", target, wanted, 1, command).unwrap();
    hmux.request("initialize", json!({"protocolVersion": 1}));

    let first = hmux.session();
    let turn = hmux.prompt(
        &first,
        "Use your tools: read notes.txt, change the word alpha to beta in it, then run \
         `wc -c notes.txt`. Reply with one short line.",
    );
    println!("first session's tools: {:?}", turn.tools);
    let notes = fs::read_to_string(project.join("notes.txt")).unwrap();
    assert_eq!(notes, "beta\n");
    assert!(turn.tools.iter().any(|t| t == "mcp__remote__Bash"));
    assert!(turn.tools.iter().all(|t| t.starts_with("mcp__")));

    let second = hmux.session();
    assert_ne!(first, second);
    let turn = hmux.prompt(
        &second,
        "Read notes.txt with your file tool and say the word in it. Then list every absolute \
         filesystem path written in your system prompt or context, one per line.",
    );
    println!("second session's tools: {:?}", turn.tools);
    assert!(turn.tools.iter().any(|t| t == "mcp__remote__Read"));
    assert!(turn.said.contains("beta"), "the word was not read");
    assert!(
        turn.said.contains(project.to_str().unwrap()),
        "the paths were not listed"
    );
    for part in ["/.claude", "/memory"] {
        assert!(!turn.said.contains(part), "Claude was told of {part}");
    }

    let cwd = d.join("data/remote-claude/r1/agent-1/cwd");
    assert_eq!(fs::read_dir(cwd).unwrap().count(), 0);
    assert!(ends.try_recv().is_err(), "the run ended");
    runner.stop_all();
}
