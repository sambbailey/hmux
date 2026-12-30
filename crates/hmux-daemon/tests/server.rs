//! The daemon over a real loopback socket.

use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hmux_core::hook_event::{HookEvent, HookMessage};
use hmux_core::ids::AgentId;
use hmux_core::paths::Paths;
use hmux_core::status::Status;
use hmux_core::store::{AgentKind, Store};
use hmux_core::tmux::Tmux;
use hmux_daemon::attention::{Attention, Clock, Opener, Server, GRACE};
use hmux_daemon::host::{AttentionNotifier, DaemonHost, HubNotifier};
use hmux_daemon::hub::Hub;
use hmux_daemon::protocol::{split_pty_frame, Ask, ClientFrame, ServerFrame, PROTOCOL_VERSION};
use hmux_daemon::server::{serve, ServerHandle};
use hmux_daemon::sim::SimHub;
use hmux_runtime::acp_runtime::TicketTools;
use hmux_runtime::app_state::{AppState, CoreState};
use hmux_runtime::hooks_runtime::{handle_msg_with, AppSink};
use hmux_runtime::host::Host;
use hmux_runtime::notify::{About, Banner, Notifier, TicketRef};
use hmux_runtime::sim_control::{self, Caller, Denied};
use hmux_runtime::tickets::db::Db;
use hmux_runtime::tickets::engine::TicketEngine;
use hmux_runtime::tickets::host::AppTicketHost;
use hmux_runtime::tickets::{CreatedBy, NewTicket, Ticket, TicketKind, TicketState};
use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

struct Fx {
    handle: ServerHandle,
    host: DaemonHost,
    tmux: Tmux,
    _dir: tempfile::TempDir,
}

impl Drop for Fx {
    fn drop(&mut self) {
        self.handle.shutdown();
        let _ = self.tmux.kill_server();
    }
}

const TOKEN: &str = "test-token";
const BUILD: &str = "6-7";

fn fx() -> Fx {
    fx_with(|hub| Box::new(HubNotifier::new(hub)), |host| host)
}

/// `f` finishes the host before it is served.
fn fx_with(
    notifier: impl FnOnce(Arc<Hub>) -> Box<dyn Notifier>,
    f: impl FnOnce(DaemonHost) -> DaemonHost,
) -> Fx {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    paths.ensure().unwrap();
    hmux_core::tmux::sweep_dead_test_servers();
    let socket = format!(
        "hmux-test-daemon-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    );
    let tmux = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
    let kill = Tmux::for_tests(&socket, paths.tmux_conf.clone()).unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    store.add_workspace("Scran", dir.path()).unwrap();
    let hub = Arc::new(Hub::default());
    let core = Arc::new(CoreState::new(store, paths, notifier(hub.clone())));
    let poller = Arc::new(hmux_runtime::usage_poller::Poller::new(core.clone()));
    let state = Arc::new(AppState::new(core, tmux));
    let host = f(DaemonHost::with_hub(state, poller, hub));
    let handle = serve(
        host.clone(),
        "127.0.0.1:0".parse().unwrap(),
        TOKEN.into(),
        BUILD.into(),
    )
    .unwrap();
    Fx {
        handle,
        host,
        tmux: kill,
        _dir: dir,
    }
}

struct Client {
    ws: WebSocket<TcpStream>,
}

impl Client {
    fn connect(addr: SocketAddr) -> Client {
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let (ws, _) = tungstenite::client(format!("ws://{addr}"), stream).unwrap();
        Client { ws }
    }

    fn send(&mut self, f: ClientFrame) {
        self.ws
            .send(Message::Text(serde_json::to_string(&f).unwrap().into()))
            .unwrap();
    }

    /// The next text frame (binary frames are returned via `next_binary`).
    fn recv(&mut self) -> ServerFrame {
        loop {
            match self.ws.read().unwrap() {
                Message::Text(t) => return serde_json::from_str(&t).unwrap(),
                Message::Close(_) => panic!("closed"),
                _ => {}
            }
        }
    }

    fn recv_closed(&mut self) -> bool {
        loop {
            match self.ws.read() {
                Ok(Message::Close(_)) | Err(_) => return true,
                Ok(_) => {}
            }
        }
    }

    fn hello(&mut self) {
        self.send(ClientFrame::Hello {
            protocol: PROTOCOL_VERSION,
            token: TOKEN.into(),
            client: "test".into(),
        });
        assert!(matches!(self.recv(), ServerFrame::Welcome { .. }));
    }

    fn call(&mut self, id: u64, method: &str, args: Value) -> ServerFrame {
        self.send(ClientFrame::Call {
            id,
            method: method.into(),
            args,
        });
        loop {
            match self.recv() {
                ServerFrame::Event { .. } => continue,
                f => return f,
            }
        }
    }
}

#[test]
fn refuses_a_non_loopback_bind() {
    let f = fx();
    let err = serve(
        f.host.clone(),
        "0.0.0.0:0".parse().unwrap(),
        TOKEN.into(),
        BUILD.into(),
    )
    .err()
    .expect("must refuse");
    assert!(err.to_string().contains("loopback"), "{err}");
}

#[test]
fn call_get_state_round_trips() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    let ServerFrame::Result { id, ok } = c.call(1, "get_state", json!({})) else {
        panic!("not a result");
    };
    assert_eq!(id, 1);
    assert_eq!(ok["workspaces"][0]["name"], "Scran");
}

#[test]
fn an_unknown_method_answers_not_found_with_the_call_id() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    let ServerFrame::Error { id, code, .. } = c.call(9, "nope", json!({})) else {
        panic!("not an error");
    };
    assert_eq!((id, code.as_str()), (Some(9), "not_found"));
}

#[test]
fn a_wrong_token_gets_an_error_then_the_connection_closes() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.send(ClientFrame::Hello {
        protocol: PROTOCOL_VERSION,
        token: "wrong".into(),
        client: "t".into(),
    });
    let ServerFrame::Error { code, .. } = c.recv() else {
        panic!("not an error");
    };
    assert_eq!(code, "unauthorized");
    assert!(c.recv_closed());
}

#[test]
fn a_protocol_mismatch_names_both_versions() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.send(ClientFrame::Hello {
        protocol: PROTOCOL_VERSION + 5,
        token: TOKEN.into(),
        client: "t".into(),
    });
    let ServerFrame::Error { code, message, .. } = c.recv() else {
        panic!("not an error");
    };
    assert_eq!(code, "protocol_mismatch");
    assert!(
        message.contains(&(PROTOCOL_VERSION + 5).to_string()),
        "{message}"
    );
}

#[test]
fn two_clients_both_receive_events() {
    let f = fx();
    let mut a = Client::connect(f.handle.addr());
    let mut b = Client::connect(f.handle.addr());
    a.hello();
    b.hello();
    a.send(ClientFrame::Subscribe);
    b.send(ClientFrame::Subscribe);
    // A subscribe has no reply: a round trip on each connection proves it landed.
    a.call(1, "get_state", json!({}));
    b.call(1, "get_state", json!({}));
    let ws = {
        let ServerFrame::Result { ok, .. } = a.call(2, "get_state", json!({})) else {
            panic!()
        };
        ok["workspaces"][0]["id"].as_str().unwrap().to_string()
    };
    a.send(ClientFrame::Call {
        id: 3,
        method: "rename_workspace".into(),
        args: json!({"workspaceId": ws, "name": "Renamed"}),
    });
    for c in [&mut a, &mut b] {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(Instant::now() < end, "no event");
            if let ServerFrame::Event { event, .. } = c.recv() {
                if event == "workspaces-changed" {
                    break;
                }
            }
        }
    }
}

#[test]
fn output_leaves_without_waiting() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    c.send(ClientFrame::Subscribe);
    c.call(1, "get_state", json!({}));
    let mut took: Vec<Duration> = (0..21)
        .map(|_| {
            // At a different point of the server's wait each time.
            std::thread::sleep(Duration::from_millis(7));
            let t = Instant::now();
            f.host.emit("probe", json!({}));
            while !matches!(c.recv(), ServerFrame::Event { event, .. } if event == "probe") {}
            t.elapsed()
        })
        .collect();
    took.sort();
    assert!(took[10] < Duration::from_millis(5), "{took:?}");
}

#[test]
fn a_terminal_streams_output_and_takes_input() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    let ServerFrame::Result { ok: ws, .. } = c.call(1, "get_state", json!({})) else {
        panic!()
    };
    let ws = ws["workspaces"][0]["id"].as_str().unwrap().to_string();
    let ServerFrame::Result { ok: agent, .. } = c.call(
        2,
        "create_agent",
        json!({"workspaceId": ws, "kind": "shell"}),
    ) else {
        panic!()
    };
    let agent_id = agent["id"].as_str().unwrap().to_string();
    c.send(ClientFrame::PtyOpen {
        id: 5,
        agent_id: agent_id.clone(),
        cols: 80,
        rows: 24,
        native: false,
    });
    c.send(ClientFrame::PtyInput {
        id: 5,
        data: "echo hmux-$((20+22))\n".into(),
        binary: false,
    });
    let mut seen = Vec::new();
    let mut opened = false;
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        match c.ws.read().unwrap() {
            Message::Text(t) => {
                if matches!(
                    serde_json::from_str::<ServerFrame>(&t).unwrap(),
                    ServerFrame::PtyOpened { id: 5, .. }
                ) {
                    opened = true;
                }
            }
            Message::Binary(b) => {
                let (id, bytes) = split_pty_frame(&b).unwrap();
                assert_eq!(id, 5);
                seen.extend_from_slice(bytes);
                if String::from_utf8_lossy(&seen).contains("hmux-42") {
                    break;
                }
            }
            _ => {}
        }
    }
    assert!(opened, "pty_opened");
    assert!(String::from_utf8_lossy(&seen).contains("hmux-42"));
    c.send(ClientFrame::PtyClose { id: 5 });
}

/// The next binary frame: stream, kind, payload.
fn sim_message(c: &mut Client) -> (u32, u8, Vec<u8>) {
    loop {
        if let Message::Binary(b) = c.ws.read().unwrap() {
            let (id, m) = split_pty_frame(&b).unwrap();
            return (id, m[0], m[1..].to_vec());
        }
    }
}

#[test]
fn a_simulator_streams_pictures_and_takes_input() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("helper");
    // Info, then a full picture for each line it is given.
    let script = "#!/bin/sh\nprintf '\\000\\000\\000\\003\\001{}'\n\
                  while read -r l; do echo \"$l\" >> \"$0.log\"; \
                  printf '\\000\\000\\000\\003\\002ok'; done\necho end >> \"$0.log\"\n";
    std::fs::write(&helper, script).unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let hub = SimHub::new(helper, Arc::new(|_, _| Ok(())), Arc::new(|_| {}));
    let f = fx_with(|hub| Box::new(HubNotifier::new(hub)), |h| h.with_sims(hub));
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    c.send(ClientFrame::SimOpen {
        id: 5,
        udid: "4CB7547A-2115-4210-B9E6-27E6E3EEE855".into(),
        max_height: 900,
    });
    assert_eq!(sim_message(&mut c), (5, 1, b"{}".to_vec()));
    c.send(ClientFrame::SimInput {
        id: 5,
        event: json!({"t": "home"}),
    });
    assert_eq!(sim_message(&mut c), (5, 2, b"ok".to_vec()));
    // The connection ends: nobody watches any more.
    drop(c);
    eventually("the video is off", || {
        std::fs::read_to_string(dir.path().join("helper.log"))
            .unwrap()
            .contains(r#""on":false"#)
    });
}

#[test]
fn input_from_a_pane_takes_over() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let helper = dir.path().join("helper");
    let script = "#!/bin/sh\nwhile read -r l; do :; done\n";
    std::fs::write(&helper, script).unwrap();
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let hub = SimHub::new(helper, Arc::new(|_, _| Ok(())), Arc::new(|_| {}));
    let f = fx_with(|hub| Box::new(HubNotifier::new(hub)), |h| h.with_sims(hub));
    let udid = "4CB7547A-2115-4210-B9E6-27E6E3EEE855";
    let tap = || {
        let by = Caller {
            agent_id: "a1",
            name: "Fix login",
        };
        sim_control::act(&f.host, udid, by, false, |_| Ok(vec![]))
    };
    assert_eq!(tap(), Ok(Ok(())));
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    c.send(ClientFrame::SimOpen {
        id: 5,
        udid: udid.into(),
        max_height: 900,
    });
    c.send(ClientFrame::SimInput {
        id: 5,
        event: json!({"t": "touch", "phase": "down", "x": 0.5, "y": 0.5}),
    });
    eventually("the owner has it", || tap() == Err(Denied::TakenOver));
}

#[test]
fn a_server_without_simulators_says_so() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    c.send(ClientFrame::SimOpen {
        id: 5,
        udid: "4CB7547A-2115-4210-B9E6-27E6E3EEE855".into(),
        max_height: 900,
    });
    let (id, kind, m) = sim_message(&mut c);
    assert_eq!((id, kind), (5, 4));
    assert!(String::from_utf8(m).unwrap().contains("unsupported"));
}

#[test]
fn a_refused_terminal_is_named_by_its_stream() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    c.send(ClientFrame::PtyOpen {
        id: 9,
        agent_id: "nope".into(),
        cols: 80,
        rows: 24,
        native: false,
    });
    c.send(ClientFrame::PtyInput {
        id: 4,
        data: "x".into(),
        binary: false,
    });
    for want in [9, 4] {
        let v = serde_json::to_value(c.recv()).unwrap();
        assert_eq!(v["code"], "pty_failed", "{v}");
        assert_eq!(v["stream"], want, "{v}");
    }
}

#[test]
fn claude_tab_events_reach_a_subscribed_client() {
    use hmux_runtime::acp_runtime::{app::AppAcpSink, AcpSink};
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    c.send(ClientFrame::Subscribe);
    // A subscribe has no reply: a round trip proves it landed.
    c.call(1, "get_state", json!({}));
    // What the Claude-tab runtime does as a turn streams in.
    let sink = AppAcpSink(f.host.clone());
    sink.blocks_changed("agent-1", 3);
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < end, "no acp-blocks event");
        if let ServerFrame::Event { event, data } = c.recv() {
            if event == "acp-blocks" {
                assert_eq!(data["agentId"], "agent-1");
                assert_eq!(data["from"], 3);
                break;
            }
        }
    }
}

#[test]
fn a_banner_on_the_daemon_reaches_subscribed_clients_as_an_event() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    c.send(ClientFrame::Subscribe);
    c.call(1, "get_state", json!({}));
    let n = HubNotifier::new(f.host.hub().clone());
    n.notify(Banner {
        agent_id: "a1".into(),
        title: "Done".into(),
        body: "built it".into(),
        sound: true,
        tone: Default::default(),
        ticket: Some(TicketRef {
            workspace_id: "w1".into(),
            ticket_id: 7,
        }),
        needs_owner: None,
    });
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < end, "no remote-banner event");
        if let ServerFrame::Event { event, data } = c.recv() {
            if event == "remote-banner" {
                assert_eq!(
                    data,
                    json!({"agentId": "a1", "title": "Done", "body": "built it", "sound": true,
                           "ticket": {"workspaceId": "w1", "ticketId": 7}})
                );
                break;
            }
        }
    }
}

#[test]
fn two_clients_on_one_agent_both_get_its_terminal_output() {
    let f = fx();
    let mut a = Client::connect(f.handle.addr());
    let mut b = Client::connect(f.handle.addr());
    a.hello();
    b.hello();
    let ServerFrame::Result { ok: st, .. } = a.call(1, "get_state", json!({})) else {
        panic!()
    };
    let ws = st["workspaces"][0]["id"].as_str().unwrap().to_string();
    let ServerFrame::Result { ok: agent, .. } = a.call(
        2,
        "create_agent",
        json!({"workspaceId": ws, "kind": "shell"}),
    ) else {
        panic!()
    };
    let agent_id = agent["id"].as_str().unwrap().to_string();
    for c in [&mut a, &mut b] {
        c.send(ClientFrame::PtyOpen {
            id: 1,
            agent_id: agent_id.clone(),
            cols: 80,
            rows: 24,
            native: false,
        });
    }
    // Wait until both are attached before typing.
    for c in [&mut a, &mut b] {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            assert!(Instant::now() < end, "pty_opened");
            match c.ws.read().unwrap() {
                Message::Text(t)
                    if matches!(
                        serde_json::from_str::<ServerFrame>(&t).unwrap(),
                        ServerFrame::PtyOpened { id: 1, .. }
                    ) =>
                {
                    break
                }
                _ => {}
            }
        }
    }
    // A types; B must see the result, and A must still be attached.
    a.send(ClientFrame::PtyInput {
        id: 1,
        data: "echo shared-$((40+2))\n".into(),
        binary: false,
    });
    for (name, c) in [("a", &mut a), ("b", &mut b)] {
        let mut seen = Vec::new();
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end && !String::from_utf8_lossy(&seen).contains("shared-42") {
            if let Message::Binary(bytes) = c.ws.read().unwrap() {
                seen.extend_from_slice(split_pty_frame(&bytes).unwrap().1);
            }
        }
        assert!(
            String::from_utf8_lossy(&seen).contains("shared-42"),
            "client {name} saw {:?}",
            String::from_utf8_lossy(&seen)
        );
    }
}

/// True when the server closed the connection, false when it just stayed quiet.
fn closed_by_server(ws: &mut WebSocket<TcpStream>) -> bool {
    ws.get_mut()
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    loop {
        match ws.read() {
            Ok(Message::Close(_)) => return true,
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return false
            }
            Err(_) => return true,
        }
    }
}

#[test]
fn a_big_message_before_hello_is_refused() {
    let f = fx();
    let stream = TcpStream::connect(f.handle.addr()).unwrap();
    let (mut ws, _) = tungstenite::client(format!("ws://{}", f.handle.addr()), stream).unwrap();
    // Nobody has proved they know the token: the server will not buffer megabytes for them.
    let _ = ws.send(Message::Text("x".repeat(200_000).into()));
    assert!(
        closed_by_server(&mut ws),
        "server kept a connection that sent 200 kB before hello"
    );
}

#[test]
fn a_big_message_is_fine_after_hello() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    // A pasted image travels as base64 in a call: far over the pre-hello limit.
    let big = "y".repeat(2_000_000);
    let ServerFrame::Error { id, code, .. } = c.call(7, "no_such_method", json!({"data": big}))
    else {
        panic!("expected an error answer")
    };
    assert_eq!((id, code.as_str()), (Some(7), "not_found"));
}

#[test]
fn only_so_many_unauthenticated_connections_are_held() {
    use hmux_daemon::server::MAX_PREAUTH;
    use std::io::Read;
    let f = fx();
    // Raw sockets that never speak: each would otherwise hold a thread forever.
    let held: Vec<TcpStream> = (0..MAX_PREAUTH)
        .map(|_| TcpStream::connect(f.handle.addr()).unwrap())
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let mut extra = TcpStream::connect(f.handle.addr()).unwrap();
    extra
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut b = [0u8; 1];
    assert!(
        matches!(extra.read(&mut b), Ok(0) | Err(_)) && {
            // EOF or reset, not a timeout
            extra.read(&mut b).map(|n| n == 0).unwrap_or(true)
        },
        "the connection over the limit should be closed at once"
    );
    drop(held);
    std::thread::sleep(Duration::from_millis(500));
    let mut c = Client::connect(f.handle.addr());
    c.hello(); // slots free again
}

#[test]
fn opened_reports_the_mode() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    let ServerFrame::Result { ok: ws, .. } = c.call(1, "get_state", json!({})) else {
        panic!()
    };
    let ws = ws["workspaces"][0]["id"].as_str().unwrap().to_string();
    let args = json!({"workspaceId": ws, "kind": "shell"});
    let ServerFrame::Result { ok: agent, .. } = c.call(2, "create_agent", args) else {
        panic!()
    };
    for (id, ask) in [(5, true), (6, false)] {
        c.send(ClientFrame::PtyOpen {
            id,
            agent_id: agent["id"].as_str().unwrap().into(),
            cols: 80,
            rows: 24,
            native: ask,
        });
        let (mut mode, mut first) = (None, None);
        while mode.is_none() || first.is_none() {
            match c.ws.read().unwrap() {
                Message::Text(t) => {
                    if let ServerFrame::PtyOpened {
                        id: got, native, ..
                    } = serde_json::from_str(&t).unwrap()
                    {
                        assert_eq!(got, id);
                        mode = Some(native);
                    }
                }
                Message::Binary(b) => {
                    let (got, bytes) = split_pty_frame(&b).unwrap();
                    if got == id && first.is_none() {
                        first = Some(bytes.starts_with(b"\x1bc"));
                    }
                }
                _ => {}
            }
        }
        assert_eq!((mode, first), (Some(ask), Some(ask)));
    }
}

/// Open `agent` on a new connection: the session it says it is.
fn opened_session(f: &Fx, agent: &str) -> String {
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    c.send(ClientFrame::PtyOpen {
        id: 1,
        agent_id: agent.into(),
        cols: 80,
        rows: 24,
        native: false,
    });
    loop {
        if let ServerFrame::PtyOpened { session, .. } = c.recv() {
            return session.expect("no session");
        }
    }
}

#[test]
fn opened_names_the_session_until_it_is_started_anew() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    let ServerFrame::Result { ok: state, .. } = c.call(1, "get_state", json!({})) else {
        panic!()
    };
    let args = json!({"workspaceId": state["workspaces"][0]["id"], "kind": "shell"});
    let ServerFrame::Result { ok: agent, .. } = c.call(2, "create_agent", args) else {
        panic!()
    };
    let agent = agent["id"].as_str().unwrap();
    let first = opened_session(&f, agent);
    assert_eq!(opened_session(&f, agent), first);
    // The only session: its tmux server may end with it, and count from 0 again.
    let r = c.call(3, "restart_agent", json!({ "agentId": agent }));
    assert!(matches!(r, ServerFrame::Result { .. }), "{r:?}");
    assert_ne!(opened_session(&f, agent), first);
}

/// A Claude tab that is working.
fn running_agent(f: &Fx) -> String {
    let mut store = f.host.state().store.lock().unwrap();
    let ws = store.workspaces[0].id.clone();
    let id = store.add_agent(&ws, None, AgentKind::Claude).unwrap();
    store.agent_mut(&id).unwrap().status = Status::Running;
    id.0
}

fn hook(f: &Fx, agent: &str, event: HookEvent) {
    let msg = HookMessage {
        agent_id: agent.into(),
        event,
        ts_ms: 1,
        pane: None,
        sub: None,
        origin: None,
    };
    let mut sink = AppSink(f.host.clone());
    handle_msg_with(&f.host.state().core, msg, &mut sink, &|_| true);
}

/// Every event sent before the answer to a `get_state` made now.
fn events(c: &mut Client) -> Vec<(String, Value)> {
    const ID: u64 = 1_000_000;
    c.send(ClientFrame::Call {
        id: ID,
        method: "get_state".into(),
        args: json!({}),
    });
    let mut seen = Vec::new();
    loop {
        match c.recv() {
            ServerFrame::Event { event, data } => seen.push((event, data)),
            ServerFrame::Result { id: ID, .. } => return seen,
            _ => {}
        }
    }
}

fn status(f: &Fx, agent: &str) -> Status {
    let store = f.host.state().store.lock().unwrap();
    store.agent(&AgentId(agent.into())).unwrap().status
}

/// The app's own connection and the page's, the window active and `agent` on screen.
fn watching(f: &Fx, agent: &str) -> (Client, Client) {
    let mut link = Client::connect(f.handle.addr());
    let mut page = Client::connect(f.handle.addr());
    link.hello();
    page.hello();
    page.send(ClientFrame::Subscribe);
    link.send(ClientFrame::AppActive { active: true });
    link.call(1, "get_state", json!({}));
    page.call(1, "set_focused_agent", json!({ "agentId": agent }));
    (link, page)
}

/// The alerts among a connection's events: the event and its tab.
fn alerted(c: &mut Client) -> Vec<String> {
    let of = |(event, data): (String, Value)| match event.as_str() {
        "agent-toast" | "remote-banner" => Some(format!("{event} {}", data["agentId"])),
        _ => None,
    };
    events(c).into_iter().filter_map(of).collect()
}

/// This machine's app and window, and another Mac's window: a tab alerts on the
/// one it is used from.
#[test]
fn a_tabs_alerts_go_only_to_the_mac_it_is_used_from() {
    let at = Attended::new();
    let f = &at.f;
    let agent = running_agent(f);
    let mut link = Client::connect(f.handle.addr());
    link.send(ClientFrame::Hello {
        protocol: PROTOCOL_VERSION,
        token: TOKEN.into(),
        client: hmux_daemon::attention::APP_LINK.into(),
    });
    assert!(matches!(link.recv(), ServerFrame::Welcome { .. }));
    let (mut page, mut far) = (
        Client::connect(f.handle.addr()),
        Client::connect(f.handle.addr()),
    );
    page.hello();
    far.hello();
    for c in [&mut link, &mut page, &mut far] {
        c.send(ClientFrame::Subscribe);
        events(c);
    }
    far.call(1, "claude_wanted", json!({ "appId": "far-1" }));
    let ask = || {
        let tool_name = "Bash".into();
        hook(f, &agent, HookEvent::ToolFinished);
        hook(f, &agent, HookEvent::PermissionRequested { tool_name });
    };
    let both = ["remote-banner", "agent-toast"].map(|e| format!("{e} \"{agent}\""));
    let toast = both.to_vec();
    let away = |link: &mut Client| {
        let ServerFrame::Result { ok, .. } = link.call(2, "get_state", json!({})) else {
            panic!("no state")
        };
        let agents = ok["workspaces"][0]["agents"].as_array().unwrap().clone();
        let a = agents.iter().find(|a| a["id"] == agent.as_str()).unwrap();
        a["alertsElsewhere"] == true
    };

    // Nobody has used it, and nobody was in front: this machine's.
    ask();
    assert_eq!(
        (alerted(&mut page), alerted(&mut far)),
        (toast.clone(), vec![])
    );
    assert!(!away(&mut link));

    // Whether the call itself works does not matter here.
    far.call(3, "acp_prompt", json!({ "agentId": agent, "text": "hi" }));
    ask();
    assert_eq!(alerted(&mut far), toast);
    assert_eq!((alerted(&mut page), alerted(&mut link)), (vec![], vec![]));
    assert!(away(&mut link));

    // That Mac goes: nothing is lost.
    drop(far);
    eventually("the other Mac is gone", || {
        f.host.hub().subscriber_count() < 3 || {
            f.host.hub().publish("tick", json!({}));
            false
        }
    });
    ask();
    assert_eq!(alerted(&mut page), toast);
    assert!(!away(&mut link));
}

/// What the server holds: active, the agent in front, overlay open.
fn view(f: &Fx) -> (bool, Option<String>, bool) {
    let v = f.host.state().view.lock().unwrap();
    (v.app_active, v.focused_agent.clone(), v.overlay_open)
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn opening_a_finished_agents_tab_clears_its_dot() {
    let f = fx();
    let a = running_agent(&f);
    let (mut link, mut page) = (
        Client::connect(f.handle.addr()),
        Client::connect(f.handle.addr()),
    );
    link.hello();
    page.hello();
    page.send(ClientFrame::Subscribe);
    link.send(ClientFrame::AppActive { active: true });
    link.call(1, "get_state", json!({}));
    hook(&f, &a, HookEvent::Stopped { last_message: None });
    assert_eq!(status(&f, &a), Status::Done, "nobody was looking at it");
    events(&mut page);
    page.call(2, "set_focused_agent", json!({ "agentId": a }));
    assert_eq!(status(&f, &a), Status::Idle);
}

#[test]
fn the_agent_on_screen_raises_no_banner_and_no_sound() {
    let f = fx();
    let a = running_agent(&f);
    let (mut link, mut page) = watching(&f, &a);
    hook(
        &f,
        &a,
        HookEvent::PermissionRequested {
            tool_name: "Bash".into(),
        },
    );
    hook(&f, &a, HookEvent::PromptSubmitted);
    hook(&f, &a, HookEvent::Stopped { last_message: None });
    let seen = events(&mut page);
    assert!(
        !seen
            .iter()
            .any(|(e, _)| e == "remote-banner" || e == "agent-toast"),
        "{seen:?}"
    );
    assert_eq!(status(&f, &a), Status::Idle, "no green dot either");

    // The same ask with the window in the background does raise one.
    link.send(ClientFrame::AppActive { active: false });
    link.call(2, "get_state", json!({}));
    hook(
        &f,
        &a,
        HookEvent::PermissionRequested {
            tool_name: "Bash".into(),
        },
    );
    assert!(events(&mut page).iter().any(|(e, _)| e == "remote-banner"));
}

#[test]
fn a_dropped_connection_brings_the_banners_back() {
    let f = fx();
    let a = running_agent(&f);
    let (link, mut page) = watching(&f, &a);
    drop(link);
    eventually("still active", || !view(&f).0);
    events(&mut page);
    hook(
        &f,
        &a,
        HookEvent::PermissionRequested {
            tool_name: "Bash".into(),
        },
    );
    assert!(events(&mut page).iter().any(|(e, _)| e == "remote-banner"));

    // The page's connection takes what it reported with it.
    let f = fx();
    let a = running_agent(&f);
    let (_link, mut page) = watching(&f, &a);
    page.call(2, "set_overlay_open", json!({ "open": true }));
    hook(&f, &a, HookEvent::PromptSubmitted);
    f.host
        .state()
        .store
        .lock()
        .unwrap()
        .agent_mut(&AgentId(a.clone()))
        .unwrap()
        .status = Status::Done;
    drop(page);
    eventually("still reported", || {
        let (_, focused, overlay) = view(&f);
        focused.is_none() && !overlay
    });
    assert_eq!(status(&f, &a), Status::Done, "nobody looked at it");
}

#[test]
fn an_old_connection_does_not_clear_the_next_ones_report() {
    let f = fx();
    let a = running_agent(&f);
    let report = || {
        let mut c = Client::connect(f.handle.addr());
        c.hello();
        c.send(ClientFrame::AppActive { active: true });
        c.call(1, "set_focused_agent", json!({ "agentId": a }));
        c
    };
    let first = report();
    let _second = report();
    drop(first);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(view(&f), (true, Some(a.clone()), false));
}

#[test]
fn tab_switches_are_taken_in_order() {
    let f = fx();
    let a = running_agent(&f);
    let mut page = Client::connect(f.handle.addr());
    page.hello();
    // Held while the calls arrive: any that overtake each other would pile up here.
    let held = f.host.state().view.lock().unwrap();
    for i in 0..200u64 {
        for (id, agent) in [(2 * i + 1, None), (2 * i + 2, Some(&a))] {
            page.send(ClientFrame::Call {
                id,
                method: "set_focused_agent".into(),
                args: json!({ "agentId": agent }),
            });
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    drop(held);
    for want in 1..=400u64 {
        let ServerFrame::Result { id, .. } = page.recv() else {
            panic!("not a result");
        };
        assert_eq!(id, want, "answered out of order");
    }
    assert_eq!(view(&f).1, Some(a));
}

#[test]
fn a_view_call_with_bad_arguments_does_not_take_over_the_report() {
    let f = fx();
    let a = running_agent(&f);
    let (_link, page) = watching(&f, &a);
    let mut other = Client::connect(f.handle.addr());
    other.hello();
    for (id, method) in [
        (1, "set_focused_agent"),
        (2, "set_overlay_open"),
        (3, "set_usage_card_open"),
    ] {
        let answer = other.call(id, method, json!({ "open": "yes", "agentId": 3 }));
        assert!(matches!(answer, ServerFrame::Error { .. }), "{answer:?}");
    }
    drop(page);
    eventually("the page's report stayed", || view(&f).1.is_none());
}

fn set_status(f: &Fx, agent: &str, status: Status) {
    let mut store = f.host.state().store.lock().unwrap();
    store.agent_mut(&AgentId(agent.into())).unwrap().status = status;
}

/// A second workspace whose tab is `agent`, the first one's being `first`.
fn second_workspace(f: &Fx, first: &str) -> (String, String, String) {
    let dir = f._dir.path().join("other");
    std::fs::create_dir(&dir).unwrap();
    let mut store = f.host.state().store.lock().unwrap();
    let one = store.workspaces[0].id.clone();
    let (two, _) = store.add_workspace("Other", &dir).unwrap();
    let agent = store.add_agent(&two, None, AgentKind::Claude).unwrap();
    store.set_last_agent(&one, Some(&AgentId(first.into())));
    store.set_last_agent(&two, Some(&agent));
    (one.0, two.0, agent.0)
}

#[test]
fn taking_over_the_report_does_not_keep_the_old_ones_agent() {
    let f = fx();
    let a = running_agent(&f);
    let (_link, old) = watching(&f, &a);
    set_status(&f, &a, Status::Done);
    // The page again, before its old connection has ended: the overlay first.
    let mut new = Client::connect(f.handle.addr());
    new.hello();
    new.call(1, "set_overlay_open", json!({ "open": false }));
    drop(old);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(view(&f), (true, None, false));
    assert_eq!(status(&f, &a), Status::Done, "nobody looked at it");
}

#[test]
fn taking_over_the_report_does_not_keep_the_old_ones_overlay() {
    let f = fx();
    let a = running_agent(&f);
    let (_link, mut old) = watching(&f, &a);
    old.call(2, "set_overlay_open", json!({ "open": true }));
    let mut new = Client::connect(f.handle.addr());
    new.hello();
    new.call(1, "set_focused_agent", json!({ "agentId": a }));
    drop(old);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(view(&f), (true, Some(a), false));
}

#[test]
fn workspace_switches_are_taken_in_order_and_go_with_their_connection() {
    let f = fx();
    let a = running_agent(&f);
    let (one, two, b) = second_workspace(&f, &a);
    let mut page = Client::connect(f.handle.addr());
    page.hello();
    // Held while the calls arrive: any that overtake each other would pile up here.
    let held = f.host.state().view.lock().unwrap();
    for i in 0..100u64 {
        for (id, ws) in [(2 * i + 1, &one), (2 * i + 2, &two)] {
            page.send(ClientFrame::Call {
                id,
                method: "select_workspace".into(),
                args: json!({ "workspaceId": ws }),
            });
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    drop(held);
    for want in 1..=200u64 {
        let ServerFrame::Result { id, .. } = page.recv() else {
            panic!("not a result");
        };
        assert_eq!(id, want, "answered out of order");
    }
    assert_eq!(view(&f).1, Some(b));
    drop(page);
    eventually("the switch stayed", || view(&f).1.is_none());
}

#[test]
fn a_created_workspaces_focus_goes_with_its_connection() {
    let f = fx();
    let a = running_agent(&f);
    second_workspace(&f, &a);
    let path = f._dir.path().to_str().unwrap().to_string();
    let args = json!({ "name": "", "path": path });
    let mut page = Client::connect(f.handle.addr());
    page.hello();
    let ServerFrame::Result { ok, .. } = page.call(1, "create_workspace", args) else {
        panic!("not a result");
    };
    assert_eq!(ok["name"], "Scran");
    assert_eq!(view(&f).1, Some(a));
    drop(page);
    eventually("the focus stayed", || view(&f).1.is_none());
}

#[test]
fn a_workspace_created_after_its_connection_dropped_leaves_no_agent_in_front() {
    let f = fx();
    let a = running_agent(&f);
    second_workspace(&f, &a);
    let path = f._dir.path().to_str().unwrap().to_string();
    let mut page = Client::connect(f.handle.addr());
    page.hello();
    // Held so that the call is still running when the connection ends.
    let held = f.host.state().store.lock().unwrap();
    page.send(ClientFrame::Call {
        id: 1,
        method: "create_workspace".into(),
        args: json!({ "name": "", "path": path }),
    });
    std::thread::sleep(Duration::from_millis(200));
    drop(page);
    std::thread::sleep(Duration::from_millis(500));
    drop(held);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(view(&f).1, None);
}

#[test]
fn a_dropped_connection_closes_the_usage_card() {
    let f = fx();
    let open = || f.host.poller().card_open();
    let report = || {
        let mut c = Client::connect(f.handle.addr());
        c.hello();
        c.call(1, "set_usage_card_open", json!({ "open": true }));
        c
    };
    let first = report();
    assert!(open());
    let second = report();
    drop(first);
    std::thread::sleep(Duration::from_millis(500));
    assert!(open(), "the newer connection's card was closed");
    drop(second);
    eventually("the card stayed open", || !open());
}

#[test]
fn taking_over_the_report_does_not_keep_the_old_ones_card() {
    let f = fx();
    let mut old = Client::connect(f.handle.addr());
    old.hello();
    old.call(1, "set_usage_card_open", json!({ "open": true }));
    let mut new = Client::connect(f.handle.addr());
    new.hello();
    new.call(1, "set_overlay_open", json!({ "open": false }));
    assert!(!f.host.poller().card_open());
}

#[test]
fn usage_card_calls_are_taken_in_order() {
    let f = fx();
    let mut page = Client::connect(f.handle.addr());
    page.hello();
    for id in 1..=400u64 {
        page.send(ClientFrame::Call {
            id,
            method: "set_usage_card_open".into(),
            args: json!({ "open": id % 2 == 0 }),
        });
    }
    for want in 1..=400u64 {
        let ServerFrame::Result { id, .. } = page.recv() else {
            panic!("not a result");
        };
        assert_eq!(id, want, "answered out of order");
    }
    assert!(f.host.poller().card_open());
}

/// Send `ask` on a socket that has said no hello, and read the answer.
fn control(addr: SocketAddr, token: &str, ask: Ask) -> (WebSocket<TcpStream>, ServerFrame) {
    let stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let (mut ws, _) = tungstenite::client(format!("ws://{addr}"), stream).unwrap();
    let frame = ClientFrame::Control {
        token: token.into(),
        ask,
    };
    ws.send(Message::Text(serde_json::to_string(&frame).unwrap().into()))
        .unwrap();
    let answer = loop {
        if let Message::Text(t) = ws.read().unwrap() {
            break serde_json::from_str(&t).unwrap();
        }
    };
    (ws, answer)
}

#[test]
fn a_control_frame_names_the_build_and_only_the_token_can_ask_to_exit() {
    let fx = fx();
    let addr = fx.handle.addr();
    let want = ServerFrame::Control {
        version: env!("CARGO_PKG_VERSION").into(),
        protocol: PROTOCOL_VERSION,
        build: BUILD.into(),
    };
    assert_eq!(control(addr, TOKEN, Ask::Version).1, want);
    assert!(!fx.handle.exit_asked(Duration::from_millis(100)));
    let (mut ws, refused) = control(addr, "nope", Ask::Exit);
    let ServerFrame::Error { code, .. } = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(code, "unauthorized");
    assert!(matches!(ws.read(), Ok(Message::Close(_)) | Err(_)));
    assert!(!fx.handle.exit_asked(Duration::from_millis(200)));
    assert_eq!(control(addr, TOKEN, Ask::Exit).1, want);
    assert!(fx.handle.exit_asked(Duration::from_secs(5)));
}

/// Counts instead of opening the app.
#[derive(Clone, Default)]
struct Opens(Arc<AtomicUsize>);

impl Opener for Opens {
    fn open(&self) {
        self.0.fetch_add(1, SeqCst);
    }
}

/// Moves only when told to.
struct HandClock(Instant, Mutex<Duration>);

impl Clock for HandClock {
    fn now(&self) -> Instant {
        self.0 + *self.1.lock().unwrap()
    }
}

struct Attended {
    f: Fx,
    attention: Arc<Attention>,
    clock: Arc<HandClock>,
    opens: Opens,
}

impl Attended {
    fn new() -> Attended {
        Attended::with(|h| h)
    }

    fn with(set: impl FnOnce(DaemonHost) -> DaemonHost) -> Attended {
        let opens = Opens::default();
        let clock = Arc::new(HandClock(Instant::now(), Mutex::default()));
        let attention = Arc::new(Attention::new(Box::new(opens.clone()), clock.clone()));
        let f = fx_with(
            |_| Box::new(AttentionNotifier::new(attention.clone())),
            |h| set(h).with_attention(attention.clone()),
        );
        Attended {
            f,
            attention,
            clock,
            opens,
        }
    }

    /// Whether hmux is opened now, long after the last link was lost.
    fn opens(&self) -> bool {
        *self.clock.1.lock().unwrap() += GRACE;
        let before = self.opens.0.load(SeqCst);
        self.attention.tick();
        self.opens.0.load(SeqCst) > before
    }

    fn raise(&self, title: &str, about: About) {
        self.attention.raised(Banner {
            agent_id: String::new(),
            title: title.into(),
            body: "b".into(),
            sound: false,
            tone: Default::default(),
            ticket: None,
            needs_owner: Some(about),
        });
    }

    /// Connected and subscribed, calling itself `name`.
    fn client(&self, name: &str) -> Client {
        let mut c = Client::connect(self.f.handle.addr());
        c.send(ClientFrame::Hello {
            protocol: PROTOCOL_VERSION,
            token: TOKEN.into(),
            client: name.into(),
        });
        assert!(matches!(c.recv(), ServerFrame::Welcome { .. }));
        c.send(ClientFrame::Subscribe);
        events(&mut c);
        c
    }
}

/// (title, alert id) of the banners `c` was sent.
fn alerts(c: &mut Client) -> Vec<(String, String)> {
    let text = |v: &Value| v.as_str().unwrap().to_string();
    events(c)
        .into_iter()
        .filter(|(e, _)| e == "remote-banner")
        .map(|(_, d)| (text(&d["title"]), text(&d["alertId"])))
        .collect()
}

#[test]
fn only_the_apps_own_link_counts_as_the_app() {
    let t = Attended::new();
    let mut page = t.client("hmux-app");
    t.raise("asks", About::Everyone);
    assert_eq!(alerts(&mut page).len(), 1);
    assert!(t.opens());
    let _link = t.client("hmux-app-link");
    t.raise("asks", About::Everyone);
    assert!(!t.opens());
}

#[test]
fn a_new_link_is_sent_what_is_kept_until_it_says_shown() {
    let t = Attended::new();
    t.raise("asks", About::Everyone);
    let mut link = t.client("hmux-app-link");
    t.attention.tick();
    let got = alerts(&mut link);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "asks");

    let bad = link.call(1, "alert_shown", json!({}));
    assert!(matches!(bad, ServerFrame::Error { code, .. } if code == "invalid_args"));
    let ok = link.call(2, "alert_shown", json!({ "alertId": got[0].1 }));
    assert!(matches!(ok, ServerFrame::Result { .. }), "{ok:?}");
    let mut next = t.client("hmux-app-link");
    t.attention.tick();
    assert_eq!(alerts(&mut next), []);
}

/// The other Mac sleeps behind a tunnel that stays open: what it was sent and
/// never took is this machine's again.
#[test]
fn a_mac_that_goes_silent_loses_its_alerts_to_this_one() {
    let t = Attended::with(|h| h.with_ping_every(Duration::from_millis(100)));
    let agent = running_agent(&t.f);
    let mut far = t.client("hmux-app");
    far.call(1, "claude_wanted", json!({ "appId": "far-1" }));
    far.call(2, "acp_prompt", json!({ "agentId": agent, "text": "hi" }));
    let tool_name = "Bash".into();
    hook(&t.f, &agent, HookEvent::ToolFinished);
    hook(&t.f, &agent, HookEvent::PermissionRequested { tool_name });
    // From here on `far` reads nothing, so it answers no ping.
    eventually("the silent Mac was not given up on", || t.opens());
    let mut link = t.client("hmux-app-link");
    t.attention.tick();
    assert_eq!(alerts(&mut link).len(), 1);
}

#[test]
fn an_alert_another_mac_was_sent_does_not_open_this_one() {
    let t = Attended::new();
    let mut far = t.client("hmux-app");
    far.call(1, "claude_wanted", json!({ "appId": "far-1" }));
    far.send(ClientFrame::AppActive { active: true });
    events(&mut far);
    t.raise("asks", About::Everyone);
    assert_eq!(alerts(&mut far).len(), 1);
    assert!(!t.opens());
}

/// Reading a tab on another Mac marks it read, and moves its alerts there.
#[test]
fn a_tab_opened_on_another_mac_is_seen_and_alerts_there() {
    let t = Attended::new();
    let agent = running_agent(&t.f);
    let (_link, mut page) = watching(&t.f, "");
    let mut far = t.client("hmux-app");
    far.call(1, "claude_wanted", json!({ "appId": "far-1" }));
    let done = |f: &Fx| {
        let mut store = f.host.state().store.lock().unwrap();
        store.agent_mut(&AgentId(agent.clone())).unwrap().status = Status::Done;
    };
    done(&t.f);
    far.send(ClientFrame::AppActive { active: true });
    far.call(2, "set_focused_agent", json!({ "agentId": agent }));
    assert_eq!(status(&t.f, &agent), Status::Idle);
    // It goes to the back: news of the tab is news again.
    far.send(ClientFrame::AppActive { active: false });
    events(&mut far);
    let tool_name = "Bash".into();
    hook(&t.f, &agent, HookEvent::ToolFinished);
    hook(&t.f, &agent, HookEvent::PermissionRequested { tool_name });
    assert_eq!(alerted(&mut far).len(), 2);
    assert_eq!(alerted(&mut page), Vec::<String>::new());
    // Back at this machine, whose window was in front all along.
    done(&t.f);
    page.call(3, "set_focused_agent", json!({ "agentId": agent }));
    assert_eq!(status(&t.f, &agent), Status::Idle);
}

/// Each Mac has its own tab on screen: what one of them shows, covers or
/// closes says nothing about the other.
#[test]
fn going_back_to_a_mac_brings_back_what_it_shows() {
    let t = Attended::new();
    let (a, b) = (running_agent(&t.f), running_agent(&t.f));
    let (mut link, mut page) = watching(&t.f, &a);
    let mut far = t.client("hmux-app");
    far.call(1, "claude_wanted", json!({ "appId": "far-1" }));
    let front = |c: &mut Client, active| {
        c.send(ClientFrame::AppActive { active });
        events(c);
    };
    front(&mut far, true);
    far.call(2, "set_focused_agent", json!({ "agentId": b }));
    assert_eq!(view(&t.f), (true, Some(b.clone()), false));

    // This one goes to the back: the other is still in front.
    front(&mut link, false);
    assert!(view(&t.f).0);
    // The other leaves its tab, and this one comes back: its own is seen.
    far.call(3, "set_focused_agent", json!({ "agentId": null }));
    far.call(4, "set_overlay_open", json!({ "open": true }));
    front(&mut far, false);
    set_status(&t.f, &a, Status::Done);
    set_status(&t.f, &b, Status::Done);
    front(&mut link, true);
    assert_eq!(view(&t.f), (true, Some(a.clone()), false));
    assert_eq!(status(&t.f, &a), Status::Idle);
    assert_eq!(status(&t.f, &b), Status::Done, "nobody looked at it");

    // Now without its window coming to the front anew: writing is enough.
    front(&mut far, true);
    assert_eq!(view(&t.f), (true, None, true));
    page.call(5, "acp_prompt", json!({ "agentId": a, "text": "hi" }));
    assert_eq!(view(&t.f), (true, Some(a.clone()), false));

    // The other Mac's end takes only its own.
    front(&mut far, true);
    drop(far);
    eventually("this one's view did not come back", || {
        view(&t.f) == (true, Some(a.clone()), false)
    });
}

/// The app was killed: its socket ends without a goodbye.
#[test]
fn a_link_that_just_ends_is_noticed() {
    let t = Attended::new();
    let link = t.client("hmux-app-link");
    t.raise("asks", About::Everyone);
    assert!(!t.opens());
    drop(link);
    eventually("the lost link was not noticed", || t.opens());
}

#[test]
fn an_ask_toasted_by_an_app_that_then_ends_opens_it() {
    let t = Attended::new();
    let agent = running_agent(&t.f);
    // Any number no connection of this server has.
    let link = u64::MAX;
    t.f.host.app_link_up(link);
    t.f.host.report_active(link, true);
    let mut page = t.client("hmux-app");
    let tool_name = "Bash".into();
    hook(&t.f, &agent, HookEvent::PermissionRequested { tool_name });
    let sent = events(&mut page);
    assert!(sent.iter().any(|(e, _)| e == "agent-toast"), "{sent:?}");
    assert!(sent.iter().all(|(e, _)| e != "remote-banner"), "{sent:?}");
    t.f.host.connection_ended(link);
    assert!(t.opens());
}

#[test]
fn a_daemon_without_attention_knows_no_alert_shown() {
    let f = fx();
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    let r = c.call(1, "alert_shown", json!({ "alertId": "1" }));
    assert!(matches!(r, ServerFrame::Error { code, .. } if code == "not_found"));
}

fn new_ticket(title: &str) -> NewTicket {
    NewTicket {
        title: title.into(),
        description: String::new(),
        acceptance: String::new(),
        created_by: CreatedBy::User,
        proposed: false,
        screenshots: vec![],
        starts_after: None,
        kind: TicketKind::default(),
        parent_id: None,
    }
}

#[test]
fn an_agent_and_a_ticket_need_the_owner_only_while_they_say_so() {
    let f = fx();
    let agent = running_agent(&f);
    let about = About::Agent(agent.clone());
    assert!(!f.host.still_needed(&about));
    let tool_name = "Bash".into();
    hook(&f, &agent, HookEvent::PermissionRequested { tool_name });
    assert_eq!(status(&f, &agent), Status::NeedsYou);
    assert!(f.host.still_needed(&about));
    assert!(!f.host.still_needed(&About::Agent("gone".into())));
    // Not here, once its Claude runs on another Mac: that one alerts.
    {
        let mut store = f.host.state().store.lock().unwrap();
        let ws = store.workspaces[0].id.clone();
        let far = store.add_acp_agent(&ws, None, "claude").unwrap();
        let a = store.agent_mut(&far).unwrap();
        a.status = Status::NeedsYou;
        drop(store);
        let about = About::Agent(far.0.clone());
        assert!(f.host.still_needed(&about));
        let mut store = f.host.state().store.lock().unwrap();
        let a = store.agent_mut(&far).unwrap();
        a.acp.as_mut().unwrap().run_on = Some(hmux_core::store::RunOn {
            app_id: "app-1".into(),
            name: "Studio".into(),
        });
        drop(store);
        assert!(!f.host.still_needed(&about));
    }

    let host = Arc::new(AppTicketHost::new(f.host.clone()));
    let engine = TicketEngine::new(Db::open_in_memory().unwrap(), host);
    f.host.set_engine(engine.clone());
    let id = engine
        .with_db(|db| db.create_ticket("w1", new_ticket("Fix"), 1))
        .unwrap()
        .id;
    let about = About::Ticket(TicketRef {
        workspace_id: "w1".into(),
        ticket_id: id,
    });
    assert!(!f.host.still_needed(&about));
    let block = |t: &mut Ticket| {
        t.state = TicketState::Blocked;
        Ok(vec![])
    };
    engine.with_db(|db| db.transition("w1", id, block)).unwrap();
    assert!(f.host.still_needed(&about));
}

#[test]
fn a_ticket_question_is_listed_and_answered_once_over_the_socket() {
    let f = fx();
    let agent = running_agent(&f);
    let ws = f.host.state().store.lock().unwrap().workspaces[0]
        .id
        .0
        .clone();
    let host = Arc::new(AppTicketHost::new(f.host.clone()));
    let engine = TicketEngine::new(Db::open_in_memory().unwrap(), host);
    f.host.set_engine(engine.clone());
    let id = engine
        .with_db(|db| db.create_ticket(&ws, new_ticket("Fix"), 1))
        .unwrap()
        .id;
    let run = json!({
        "id": 0, "ticket_id": id, "project_id": ws, "agent_id": agent,
        "branch": "b", "worktree_path": "/nowhere", "base_sha": "", "config_json": "{}",
        "started_ms": 1, "ended_ms": null, "outcome": null, "nudges": 0,
        "check_failures": 0, "created_count": 0, "reviewed_sha": null,
    });
    let run = serde_json::from_value(run).unwrap();
    engine.with_db(|db| db.insert_run(&run)).unwrap();
    let start = |t: &mut Ticket| {
        t.state = TicketState::InProgress;
        Ok(vec![])
    };
    engine.with_db(|db| db.transition(&ws, id, start)).unwrap();

    // The agent's own call, waiting for the owner.
    let asking = {
        let engine = engine.clone();
        std::thread::spawn(move || {
            engine.call(&agent, "ticket_ask", &json!({"question": "Which port?"}))
        })
    };
    let mut c = Client::connect(f.handle.addr());
    c.hello();
    let list = |c: &mut Client| match c.call(1, "open_questions", json!({})) {
        ServerFrame::Result { ok, .. } => ok,
        other => panic!("{other:?}"),
    };
    let since = Instant::now();
    let mut open = list(&mut c);
    while open == json!([]) && since.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
        open = list(&mut c);
    }
    assert_eq!(open[0]["kind"], "ticket");
    assert_eq!(open[0]["question"], "Which port?");
    assert_eq!(open[0]["workspaceName"], "Scran");

    let args = json!({"key": open[0]["key"], "reply": {"type": "text", "text": "8080"}});
    let mut answer = |args: &Value| match c.call(2, "answer_open_question", args.clone()) {
        ServerFrame::Result { ok, .. } => ok,
        other => panic!("{other:?}"),
    };
    assert_eq!(answer(&args), json!({"answered": true}));
    assert_eq!(asking.join().unwrap().unwrap(), "8080");
    assert_eq!(answer(&args), json!({"answered": false}));
    assert_eq!(list(&mut c), json!([]));
}
