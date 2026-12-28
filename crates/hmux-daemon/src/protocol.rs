//! The wire protocol between the app and the daemon: JSON text frames for
//! calls, results and events; binary frames for terminal bytes.
//!
//! A connection starts with `hello` (protocol version and token). Until it
//! is accepted only `control` is answered, and a refused hello closes the
//! connection without a `welcome`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Bumped on any change a mismatched app or daemon could misread.
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    Hello {
        protocol: u32,
        token: String,
        client: String,
    },
    /// Run API method `method`; answered by a `result` or `error` with the same `id`.
    Call {
        id: u64,
        method: String,
        args: Value,
    },
    /// Start receiving events.
    Subscribe,
    /// Attach a terminal; answered by `pty_opened` and then binary frames
    /// tagged with `id`.
    PtyOpen {
        id: u32,
        agent_id: String,
        cols: u16,
        rows: u16,
        /// The client can keep the history itself (a native stream).
        #[serde(default)]
        native: bool,
    },
    PtyInput {
        id: u32,
        data: String,
        /// `data` is raw bytes, one per character.
        #[serde(default)]
        binary: bool,
    },
    PtyResize {
        id: u32,
        cols: u16,
        rows: u16,
    },
    PtyClose {
        id: u32,
    },
    /// Show a simulator: binary frames tagged with `id`, each a message of
    /// `hmux-sim` (see tools/hmux-sim/wire.h). `id` is not one of a terminal.
    SimOpen {
        id: u32,
        udid: String,
        max_height: u32,
    },
    SimSize {
        id: u32,
        max_height: u32,
    },
    /// What the owner did in the picture, as `hmux-sim` takes it.
    SimInput {
        id: u32,
        event: Value,
    },
    SimClose {
        id: u32,
    },
    /// The app's window is visible and focused, or not. No reply.
    AppActive {
        active: bool,
    },
    /// Needs only the token, before `hello` or after it; answered by
    /// `control`. These two frames never change again, so that any app can
    /// ask any server.
    Control {
        token: String,
        ask: Ask,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Version,
    /// Answer, then end; tmux and the agents keep running.
    Exit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    Welcome {
        protocol: u32,
        daemon_version: String,
    },
    Result {
        id: u64,
        ok: Value,
    },
    Error {
        /// The call this answers; none for connection-level errors.
        id: Option<u64>,
        code: String,
        message: String,
        /// The terminal a `pty_failed` is about; an older daemon does not say.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stream: Option<u32>,
    },
    Event {
        event: String,
        data: Value,
    },
    PtyOpened {
        id: u32,
        generation: u64,
        /// Which kind of stream it is; an older daemon does not say: classic.
        #[serde(default)]
        native: bool,
        /// The same for as long as the agent's tmux session lives, another
        /// once it is started anew. None: not known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
    },
    PtyClosed {
        id: u32,
    },
    Control {
        version: String,
        protocol: u32,
        build: String,
    },
}

/// What to do with a frame, as decided by the [`Session`].
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Send this frame; nothing else to do.
    Reply(ServerFrame),
    /// Send this frame, then close the connection.
    Close(ServerFrame),
    /// An authenticated frame for the server to act on.
    Proceed(ClientFrame),
}

/// One connection's handshake state.
pub struct Session {
    token: String,
    ready: bool,
}

impl Session {
    pub fn new(token: String) -> Session {
        Session {
            token,
            ready: false,
        }
    }

    /// Whether a `hello` has been accepted.
    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn on_frame(&mut self, f: ClientFrame) -> Outcome {
        match (self.ready, f) {
            (_, ClientFrame::Control { token, ask }) => {
                if !tokens_equal(&token, &self.token) {
                    return Outcome::Close(unauthorized());
                }
                Outcome::Proceed(ClientFrame::Control { token, ask })
            }
            (
                false,
                ClientFrame::Hello {
                    protocol, token, ..
                },
            ) => {
                if protocol != PROTOCOL_VERSION {
                    return Outcome::Close(error(
                        "protocol_mismatch",
                        format!(
                            "app speaks protocol {protocol}, daemon speaks {PROTOCOL_VERSION}: \
                             update the older one"
                        ),
                    ));
                }
                if !tokens_equal(&token, &self.token) {
                    return Outcome::Close(unauthorized());
                }
                self.ready = true;
                Outcome::Reply(ServerFrame::Welcome {
                    protocol: PROTOCOL_VERSION,
                    daemon_version: env!("CARGO_PKG_VERSION").into(),
                })
            }
            (false, _) => Outcome::Close(error("hello_required", "send hello first".into())),
            (true, ClientFrame::Hello { .. }) => Outcome::Reply(error(
                "already_connected",
                "hello was already accepted".into(),
            )),
            (true, other) => Outcome::Proceed(other),
        }
    }
}

fn unauthorized() -> ServerFrame {
    error("unauthorized", "wrong token".into())
}

fn error(code: &str, message: String) -> ServerFrame {
    ServerFrame::Error {
        id: None,
        code: code.into(),
        message,
        stream: None,
    }
}

/// Compare tokens without stopping at the first difference.
pub fn tokens_equal(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// A binary frame: the stream id (big endian) then the terminal's bytes.
pub fn pty_frame(stream: u32, bytes: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(4 + bytes.len());
    v.extend_from_slice(&stream.to_be_bytes());
    v.extend_from_slice(bytes);
    v
}

pub fn split_pty_frame(frame: &[u8]) -> Option<(u32, &[u8])> {
    let (id, rest) = frame.split_first_chunk::<4>()?;
    Some((u32::from_be_bytes(*id), rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hello(protocol: u32, token: &str) -> ClientFrame {
        ClientFrame::Hello {
            protocol,
            token: token.into(),
            client: "test".into(),
        }
    }

    #[test]
    fn pty_open_without_native_is_classic() {
        let open = json!({"type": "pty_open", "id": 1, "agent_id": "a", "cols": 80, "rows": 24});
        let ClientFrame::PtyOpen { native, .. } = serde_json::from_value(open).unwrap() else {
            panic!()
        };
        assert!(!native);
        let input = json!({"type": "pty_input", "id": 1, "data": "x"});
        let ClientFrame::PtyInput { binary, .. } = serde_json::from_value(input).unwrap() else {
            panic!()
        };
        assert!(!binary);
        // An older daemon's answer.
        let opened = json!({"type": "pty_opened", "id": 1, "generation": 2});
        let read = serde_json::from_value(opened.clone()).unwrap();
        let ServerFrame::PtyOpened {
            native, session, ..
        } = &read
        else {
            panic!()
        };
        assert_eq!((*native, session), (false, &None));
        assert!(serde_json::to_value(&read)
            .unwrap()
            .get("session")
            .is_none());
    }

    #[test]
    fn hello_wrong_protocol_is_rejected_with_both_versions() {
        let mut s = Session::new("tok".into());
        let out = s.on_frame(hello(PROTOCOL_VERSION + 1, "tok"));
        let Outcome::Close(ServerFrame::Error { code, message, .. }) = out else {
            panic!("{out:?}");
        };
        assert_eq!(code, "protocol_mismatch");
        assert!(message.contains(&PROTOCOL_VERSION.to_string()), "{message}");
        assert!(
            message.contains(&(PROTOCOL_VERSION + 1).to_string()),
            "{message}"
        );
    }

    #[test]
    fn hello_wrong_token_closes_without_welcome() {
        let mut s = Session::new("tok".into());
        let out = s.on_frame(hello(PROTOCOL_VERSION, "nope"));
        let Outcome::Close(ServerFrame::Error { code, .. }) = out else {
            panic!("{out:?}");
        };
        assert_eq!(code, "unauthorized");
    }

    #[test]
    fn call_before_hello_is_rejected() {
        let mut s = Session::new("tok".into());
        let out = s.on_frame(ClientFrame::Call {
            id: 1,
            method: "get_state".into(),
            args: json!({}),
        });
        let Outcome::Close(ServerFrame::Error { code, .. }) = out else {
            panic!("{out:?}");
        };
        assert_eq!(code, "hello_required");
    }

    #[test]
    fn good_hello_welcomes_then_calls_proceed() {
        let mut s = Session::new("tok".into());
        let Outcome::Reply(ServerFrame::Welcome { protocol, .. }) =
            s.on_frame(hello(PROTOCOL_VERSION, "tok"))
        else {
            panic!("no welcome");
        };
        assert_eq!(protocol, PROTOCOL_VERSION);
        let call = ClientFrame::Call {
            id: 7,
            method: "get_state".into(),
            args: json!({}),
        };
        assert!(matches!(s.on_frame(call), Outcome::Proceed(_)));
    }

    #[test]
    fn a_second_hello_is_an_error_but_keeps_the_session() {
        let mut s = Session::new("tok".into());
        s.on_frame(hello(PROTOCOL_VERSION, "tok"));
        let out = s.on_frame(hello(PROTOCOL_VERSION, "tok"));
        assert!(matches!(out, Outcome::Reply(ServerFrame::Error { .. })));
    }

    fn control(token: &str, ask: Ask) -> ClientFrame {
        ClientFrame::Control {
            token: token.into(),
            ask,
        }
    }

    #[test]
    fn control_needs_only_the_token() {
        let mut s = Session::new("tok".into());
        for ask in [Ask::Version, Ask::Exit] {
            let f = control("tok", ask);
            assert_eq!(s.on_frame(f.clone()), Outcome::Proceed(f));
        }
        assert!(!s.ready(), "control is no hello");
        s.on_frame(hello(PROTOCOL_VERSION, "tok"));
        let f = control("tok", Ask::Version);
        assert_eq!(s.on_frame(f.clone()), Outcome::Proceed(f));
        for hello_first in [false, true] {
            let mut s = Session::new("tok".into());
            if hello_first {
                s.on_frame(hello(PROTOCOL_VERSION, "tok"));
            }
            let out = s.on_frame(control("nope", Ask::Exit));
            let Outcome::Close(ServerFrame::Error { code, .. }) = out else {
                panic!("{out:?}");
            };
            assert_eq!(code, "unauthorized");
        }
    }

    #[test]
    fn the_control_frames_are_spelled_out() {
        for (ask, word) in [(Ask::Version, "version"), (Ask::Exit, "exit")] {
            let text = format!(r#"{{"type":"control","token":"t","ask":"{word}"}}"#);
            assert_eq!(serde_json::to_string(&control("t", ask)).unwrap(), text);
            let read: ClientFrame = serde_json::from_str(&text).unwrap();
            assert_eq!(read, control("t", ask));
        }
        let answer = ServerFrame::Control {
            version: "1.2.3".into(),
            protocol: 1,
            build: "6-7".into(),
        };
        let text = r#"{"type":"control","version":"1.2.3","protocol":1,"build":"6-7"}"#;
        assert_eq!(serde_json::to_string(&answer).unwrap(), text);
        assert_eq!(serde_json::from_str::<ServerFrame>(text).unwrap(), answer);
    }

    #[test]
    fn frames_round_trip_as_tagged_json() {
        let f = ClientFrame::Call {
            id: 3,
            method: "get_state".into(),
            args: json!({"a": 1}),
        };
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(v["type"], "call");
        assert_eq!(serde_json::from_value::<ClientFrame>(v).unwrap(), f);
        let e = ServerFrame::Event {
            event: "agent-status".into(),
            data: json!({"agentId": "a"}),
        };
        assert_eq!(serde_json::to_value(&e).unwrap()["type"], "event");
    }

    #[test]
    fn pty_frames_carry_the_stream_id_in_four_bytes() {
        let b = pty_frame(0x0102_0304, b"hi");
        assert_eq!(&b[..4], &[1, 2, 3, 4]);
        assert_eq!(&b[4..], b"hi");
        assert_eq!(split_pty_frame(&b), Some((0x0102_0304, &b"hi"[..])));
        assert_eq!(split_pty_frame(&[1, 2]), None);
    }

    #[test]
    fn token_comparison_is_exact() {
        assert!(tokens_equal("abc", "abc"));
        assert!(!tokens_equal("abc", "abd"));
        assert!(!tokens_equal("abc", "abcd"));
        assert!(!tokens_equal("", "a"));
    }
}
