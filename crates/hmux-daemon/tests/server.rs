//! The daemon over a real loopback socket.

use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hmux_core::paths::Paths;
use hmux_core::store::Store;
use hmux_core::tmux::Tmux;
use hmux_daemon::host::DaemonHost;
use hmux_daemon::protocol::{split_pty_frame, ClientFrame, ServerFrame, PROTOCOL_VERSION};
use hmux_daemon::server::{serve, ServerHandle};
use hmux_runtime::app_state::{AppState, CoreState};
use hmux_runtime::notify::{Banner, Notifier};
use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

struct NoNotify;
impl Notifier for NoNotify {
    fn request_permission(&self) {}
    fn notify(&self, _b: Banner) {}
}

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

fn fx() -> Fx {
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
    let tmux = Tmux::new(&socket, paths.tmux_conf.clone()).unwrap();
    let kill = Tmux::new(&socket, paths.tmux_conf.clone()).unwrap();
    let mut store = Store::load(&paths.store).unwrap();
    store.add_workspace("Scran", dir.path()).unwrap();
    let core = Arc::new(CoreState::new(store, paths, Box::new(NoNotify)));
    let poller = Arc::new(hmux_runtime::usage_poller::Poller::new(core.clone()));
    let state = Arc::new(AppState::new(core, tmux));
    let host = DaemonHost::new(state, poller);
    let handle = serve(host.clone(), "127.0.0.1:0".parse().unwrap(), TOKEN.into()).unwrap();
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
    let err = serve(f.host.clone(), "0.0.0.0:0".parse().unwrap(), TOKEN.into())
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
    use hmux_daemon::host::HubNotifier;
    use hmux_runtime::notify::TicketRef;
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
        ticket: Some(TicketRef {
            workspace_id: "w1".into(),
            ticket_id: 7,
        }),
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
