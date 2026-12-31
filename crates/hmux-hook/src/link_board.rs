//! `hmux-hook link-board`: one board call from a linked Mac, over ssh, handed
//! to the hmux on this machine (see [`hmux_core::link_board`]).

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::Duration;

use hmux_core::ipc::{self, Request, PROTOCOL_VERSION};
use hmux_core::link_board::{Answer, Call, LINKED_CHAT, OP, READY};
use hmux_core::paths::Paths;
use serde_json::json;

/// Shorter than the Mac waits, so it hears why.
const TIMEOUT: Duration = Duration::from_secs(110);

pub fn run() -> i32 {
    let Ok(paths) = Paths::from_env() else {
        return 1;
    };
    serve(
        &paths.data_dir,
        &paths.socket,
        std::io::stdin().lock(),
        std::io::stdout(),
        TIMEOUT,
    )
}

fn serve(
    data_dir: &Path,
    socket: &Path,
    mut input: impl BufRead,
    mut out: impl Write,
    timeout: Duration,
) -> i32 {
    let mut say = |line: &str| writeln!(out, "{line}").and_then(|_| out.flush()).is_ok();
    if !say(READY) {
        return 1;
    }
    let mut line = String::new();
    // Cut off half way: the Mac did not finish sending, so nothing is done.
    if input.read_line(&mut line).is_err() || !line.ends_with('\n') {
        return 1;
    }
    let answer = match serde_json::from_str::<Call>(&line) {
        Ok(call) => ask(data_dir, socket, &call, timeout),
        Err(_) => Answer::Err("could not read the call".into()),
    };
    let line = serde_json::to_string(&answer).unwrap_or_default();
    i32::from(!say(&line))
}

fn ask(data_dir: &Path, socket: &Path, call: &Call, timeout: Duration) -> Answer {
    let token = std::fs::read_to_string(data_dir.join("daemon-token")).unwrap_or_default();
    // Told apart from an answer that never came: here nothing was done.
    if std::os::unix::net::UnixStream::connect(socket).is_err() {
        return Answer::Err("hmux is not running on that machine.".into());
    }
    let req = Request {
        v: PROTOCOL_VERSION,
        id: 1,
        agent_id: LINKED_CHAT.into(),
        op: OP.into(),
        args: json!({ "token": token.trim(), "call": call }),
        pane: None,
        session_id: None,
    };
    match ipc::request(socket, &req, timeout) {
        Ok(r) if r.ok => Answer::Ok(
            r.data
                .as_ref()
                .and_then(|d| d["text"].as_str())
                .unwrap_or_default()
                .to_string(),
        ),
        Ok(r) => Answer::Err(r.error.map_or_else(|| "failed".into(), |e| e.message)),
        Err(_) => Answer::Unsure,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(input: &str, dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        serve(
            dir,
            &dir.join("s.sock"),
            input.as_bytes(),
            &mut out,
            Duration::from_secs(5),
        );
        let out = String::from_utf8(out).unwrap();
        out.lines().map(String::from).collect()
    }

    fn call() -> String {
        let c = Call {
            workspace: "w1".into(),
            tool: "board_list".into(),
            args: json!({}),
        };
        format!("{}\n", serde_json::to_string(&c).unwrap())
    }

    /// Answers one request with `reply`, or hangs up on it.
    fn hmux(dir: &Path, reply: Option<ipc::Response>) -> std::thread::JoinHandle<Request> {
        let l = std::os::unix::net::UnixListener::bind(dir.join("s.sock")).unwrap();
        std::thread::spawn(move || loop {
            let (mut s, _) = l.accept().unwrap();
            let mut line = String::new();
            std::io::BufReader::new(&s).read_line(&mut line).unwrap();
            // The first connection only asks whether anyone is there.
            let Ok(req) = serde_json::from_str::<Request>(&line) else {
                continue;
            };
            if let Some(r) = &reply {
                writeln!(s, "{}", serde_json::to_string(r).unwrap()).unwrap();
            }
            return req;
        })
    }

    #[test]
    fn it_hands_the_call_over_with_the_token() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("daemon-token"), "secret\n").unwrap();
        let h = hmux(
            d.path(),
            Some(ipc::Response::ok(1, json!({"text": "the board"}))),
        );
        let out = lines(&call(), d.path());
        assert_eq!(out, [READY, r#"{"ok":"the board"}"#]);
        let req = h.join().unwrap();
        assert_eq!(
            (req.op.as_str(), &req.args["token"]),
            (OP, &json!("secret"))
        );
        assert_eq!(req.args["call"]["tool"], "board_list");
    }

    #[test]
    fn a_closed_hmux_a_refusal_and_a_lost_answer_differ() {
        let d = tempfile::tempdir().unwrap();
        assert!(lines(&call(), d.path())[1].contains("not running"));
        let d = tempfile::tempdir().unwrap();
        let h = hmux(d.path(), Some(ipc::Response::err(1, "board", "no")));
        assert_eq!(lines(&call(), d.path())[1], r#"{"err":"no"}"#);
        h.join().unwrap();
        let d = tempfile::tempdir().unwrap();
        let h = hmux(d.path(), None);
        assert_eq!(lines(&call(), d.path())[1], r#""unsure""#);
        h.join().unwrap();
    }

    #[test]
    fn a_call_cut_off_half_way_does_nothing() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(lines(call().trim_end(), d.path()), [READY]);
    }
}
