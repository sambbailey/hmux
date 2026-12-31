//! The control-mode client against a real tmux on a private socket.

use hmux_core::control::{self, ControlSession};
use hmux_core::tmux::{SessionSpec, Tmux};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const S: &str = "hmx-wctl-a1";

/// How long to wait for something that must happen. It only catches a hang: a
/// loaded machine is many times slower, so nothing here measures speed.
const HANG: Duration = Duration::from_secs(120);

/// The most spins or slow lines the program may print after a flood before its
/// history shows. Counted by the program, so a slow machine does not matter.
const HELD: u32 = 1_000;

struct Guard {
    tmux: Tmux,
    socket: String,
    dir: tempfile::TempDir,
}

impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.tmux.kill_server();
    }
}

impl Guard {
    /// A session running `script` in sh.
    fn new(script: &str) -> Guard {
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("hmux.tmux.conf");
        std::fs::write(&conf, include_str!("../assets/hmux.tmux.conf")).unwrap();
        hmux_core::tmux::sweep_dead_test_servers();
        let mut b = [0u8; 4];
        getrandom::fill(&mut b).unwrap();
        let socket = format!(
            "hmux-test-ctl-{}-{:08x}",
            std::process::id(),
            u32::from_ne_bytes(b)
        );
        let mut tmux = Tmux::for_tests(&socket, conf).unwrap();
        tmux.set_timeout(HANG);
        tmux.new_session(&SessionSpec {
            name: S.into(),
            cwd: PathBuf::from("/tmp"),
            env: vec![],
            command: ["sh", "-c", script].map(String::from).to_vec(),
        })
        .unwrap();
        Guard { tmux, socket, dir }
    }

    fn raw(&self, args: &[&str]) -> String {
        let out = Command::new(self.tmux.bin())
            .args(["-L", &self.socket])
            .args(args)
            .env_remove("TMUX")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn view(&self, cols: u16, rows: u16) -> View {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let exited = Arc::new(AtomicBool::new(false));
        let (b, e) = (buf.clone(), exited.clone());
        let session = control::spawn(
            &self.tmux.attach_argv(S),
            cols,
            rows,
            move |d| b.lock().unwrap().extend_from_slice(d),
            || 0,
            move || e.store(true, Ordering::SeqCst),
        )
        .unwrap();
        View {
            session,
            buf,
            exited,
        }
    }

    /// What tmux itself shows, for failure messages.
    fn screen(&self) -> String {
        self.raw(&["capture-pane", "-p", "-t", S])
    }

    /// Let the program's `read` go on.
    fn go(&self) {
        self.raw(&["send-keys", "-t", S, "Enter"]);
    }
}

struct View {
    session: ControlSession,
    buf: Arc<Mutex<Vec<u8>>>,
    exited: Arc<AtomicBool>,
}

fn until(f: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < HANG {
        let asked = Instant::now();
        if f() {
            return true;
        }
        // Reading a long flood takes a while: leave the CPU to it.
        std::thread::sleep(asked.elapsed().max(Duration::from_millis(20)));
    }
    false
}

impl View {
    /// What the terminal holds for plain line output: the text since the last
    /// reset, without escape sequences.
    fn text(&self) -> String {
        let b = self.buf.lock().unwrap();
        let from = b
            .windows(2)
            .rposition(|w| w == b"\x1bc")
            .map_or(0, |i| i + 2);
        let s = String::from_utf8_lossy(&b[from..]).into_owned();
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c != '\x1b' {
                out.push(c);
                continue;
            }
            match it.next() {
                Some('[') => {
                    it.by_ref().find(|c| ('@'..='~').contains(c));
                }
                Some(')') => {
                    it.next();
                }
                _ => {}
            }
        }
        out.replace('\r', "")
    }

    fn sees(&self, s: &str) -> bool {
        until(|| self.text().contains(s))
    }

    /// Where the last snapshot put the cursor, as tmux counts (from 0).
    fn cursor(&self) -> Option<String> {
        let b = self.buf.lock().unwrap();
        let s = String::from_utf8_lossy(&b).into_owned();
        s.rsplit("\x1b[").find_map(|p| {
            let (y, x) = p.split_once('H')?.0.split_once(';')?;
            let (y, x) = (y.parse::<u32>().ok()?, x.parse::<u32>().ok()?);
            Some(format!("{},{}", x - 1, y - 1))
        })
    }

    fn numbers(&self) -> Vec<u32> {
        self.text()
            .lines()
            .filter_map(|l| l.strip_prefix('n')?.split(' ').next()?.parse().ok())
            .collect()
    }

    /// The count in the first "spin N" held.
    fn first_spin(&self) -> Option<u32> {
        let t = self.text();
        let (_, rest) = t.split_once("spin ")?;
        rest.split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()
    }
}

const COUNT: &str = r#"count() { awk -v a=$1 -v b=$2 'BEGIN { p = " the quick brown fox jumps over the lazy dog and keeps on"; for (i = a; i <= b; i++) print "n" i p }'; }; "#;

#[test]
fn attach_replays_history_then_live() {
    let g = Guard::new(&format!(
        "{COUNT} count 1 300; read x; count 301 600; echo DONE; sleep 60"
    ));
    assert!(until(|| g
        .raw(&["capture-pane", "-p", "-t", S])
        .contains("n300")));
    let v = g.view(80, 24);
    assert!(v.sees("n300"));
    g.go();
    assert!(v.sees("DONE"), "{}", v.text());
    assert_eq!(v.numbers(), (1..=600).collect::<Vec<_>>());
}

#[test]
fn flood_ends_with_the_last_10000_lines() {
    let g = Guard::new(&format!(
        "{COUNT} read x; count 1 200000; echo DONE; sleep 60"
    ));
    let v = g.view(80, 24);
    std::thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    g.go();
    // The preview during a pause shows DONE too, without line ends: only the
    // final snapshot has the last number on a line of its own.
    let done = || v.text().contains("DONE") && v.numbers().last() == Some(&200_000);
    assert!(until(done), "{} numbers", v.numbers().len());
    let n = v.numbers();
    assert!(
        n.windows(2).all(|w| w[1] == w[0] + 1),
        "gap in {} lines",
        n.len()
    );
    assert!(n.len() >= 9_000, "{}", n.len());
    // Paused: far less than the 13 MB printed went through. On a busy machine
    // it prints slower, and up to 256 KB per 50 ms may pass.
    let sent = v.buf.lock().unwrap().len();
    let slow = start.elapsed().as_millis() as usize * 256 * 1024 / 50;
    assert!(sent < 4_000_000 + slow, "{sent}, allowed for time: {slow}");
}

#[test]
fn follows_the_active_pane() {
    let g = Guard::new("echo LEAD; cat");
    let v = g.view(80, 24);
    assert!(v.sees("LEAD"));
    g.raw(&["split-window", "-d", "-t", S, "echo MATE; cat"]);
    let mate = g
        .raw(&["list-panes", "-t", S, "-F", "#{pane_id}"])
        .lines()
        .nth(1)
        .unwrap()
        .to_string();
    let height = |p: &str| {
        g.raw(&["display-message", "-p", "-t", p, "#{pane_height}"])
            .trim()
            .to_string()
    };
    g.tmux.focus_pane(S, &mate, true).unwrap();
    assert!(v.sees("MATE"), "{}", v.text());
    assert!(!v.text().contains("LEAD"), "{}", v.text());
    v.session.write(b"to-mate\r").unwrap();
    assert!(v.sees("to-mate"));
    assert!(until(|| height(&mate) == "24"), "{}", height(&mate));
    g.tmux.focus_pane(S, "%0", false).unwrap();
    assert!(
        until(|| v.text().contains("LEAD") && !v.text().contains("MATE")),
        "{}",
        v.text()
    );
    assert!(!v.text().contains("to-mate"));
    // hmux unzooms to return to the lead; it must still fill the tab.
    assert!(until(|| height("%0") == "24"), "{}", height("%0"));
}

/// Switching panes makes tmux report the unzoom and the change together, so
/// several snapshots are on their way at once: the last one must win.
#[test]
fn switching_panes_shows_the_pane_at_full_height() {
    let g = Guard::new("seq 1 200; echo LEAD; cat");
    let v = g.view(80, 24);
    assert!(v.sees("LEAD"));
    let mate = g
        .raw(&[
            "split-window",
            "-d",
            "-P",
            "-F",
            "#{pane_id}",
            "-t",
            S,
            "seq 1 50; echo MATE; cat",
        ])
        .trim()
        .to_string();
    let screen = |p: &str| {
        g.raw(&["capture-pane", "-p", "-t", p])
            .trim_end()
            .to_string()
    };
    let shown = || v.text().trim_end().to_string();
    let matches = |p: &str, how: &str| {
        assert!(
            until(|| {
                let now = g.raw(&[
                    "display-message",
                    "-p",
                    "-t",
                    p,
                    "#{pane_height} #{cursor_x},#{cursor_y}",
                ]);
                let cursor = v.cursor().unwrap_or_default();
                now.trim() == format!("24 {cursor}") && shown().ends_with(&screen(p))
            }),
            "{how} {p}, cursor {:?}\nshown:\n{}\ntmux:\n{}",
            v.cursor(),
            shown(),
            screen(p)
        );
    };
    // Printed before the switch, so the cursor comes from the snapshot alone.
    assert!(until(|| screen(&mate).ends_with("MATE")));
    for _ in 0..5 {
        g.raw(&["select-pane", "-t", &mate]);
        matches(&mate, "select-pane");
        g.raw(&["select-pane", "-t", "%0"]);
        matches("%0", "select-pane");
        g.tmux.focus_pane(S, &mate, true).unwrap();
        matches(&mate, "focus_pane");
        g.tmux.focus_pane(S, "%0", false).unwrap();
        matches("%0", "focus_pane");
    }
}

/// A shell that floods until told to stop, so the flood outlasts whatever the
/// test does meanwhile however slow the machine is; then echoes what it is sent.
struct LongFlood {
    g: Guard,
    v: View,
    stop: tempfile::TempDir,
}

fn long_flood() -> LongFlood {
    let stop = tempfile::tempdir().unwrap();
    let g = Guard::new(&format!(
        "{COUNT} read x; i=1; while [ ! -e '{}' ]; do count $i $((i+49999)); i=$((i+50000)); done; echo DONE; cat",
        stop.path().join("stop").display()
    ));
    let v = g.view(80, 24);
    std::thread::sleep(Duration::from_millis(300));
    g.go();
    // Under way: far more than a screen has gone by.
    assert!(until(|| v.numbers().last() > Some(&1_000)));
    LongFlood { g, v, stop }
}

impl LongFlood {
    fn catches_up(&self) {
        let v = &self.v;
        std::fs::write(self.stop.path().join("stop"), "").unwrap();
        let screen = || self.g.raw(&["capture-pane", "-p", "-t", "%0"]);
        assert!(until(|| screen().contains("DONE")));
        let last = screen()
            .lines()
            .rev()
            .find_map(|l| l.strip_prefix('n')?.split(' ').next()?.parse::<u32>().ok())
            .unwrap();
        assert!(
            until(|| v.numbers().last() == Some(&last)),
            "last number {:?}, not {last}",
            v.numbers().last()
        );
        v.session.write(b"still-live\r").unwrap();
        assert!(v.sees("still-live"));
    }
}

#[test]
fn a_split_during_a_flood_does_not_freeze_the_tab() {
    let f = long_flood();
    f.g.raw(&["split-window", "-d", "-t", S, "cat"]);
    f.catches_up();
}

#[test]
fn a_teammate_opened_during_a_flood_does_not_freeze_the_tab() {
    let f = long_flood();
    let mate = f.g.raw(&[
        "split-window",
        "-d",
        "-P",
        "-F",
        "#{pane_id}",
        "-t",
        S,
        "echo MATE; cat",
    ]);
    f.g.tmux.focus_pane(S, mate.trim(), true).unwrap();
    assert!(f.v.sees("MATE"));
    f.g.tmux.focus_pane(S, "%0", false).unwrap();
    f.catches_up();
}

#[test]
fn a_spinner_after_a_flood_does_not_hold_back_the_history() {
    let g = Guard::new(&format!(
        "{COUNT} read x; count 1 200000; i=1; while :; do printf \"\\rspin $i\"; i=$((i+1)); sleep 0.04; done"
    ));
    let v = g.view(80, 24);
    std::thread::sleep(Duration::from_millis(300));
    g.go();
    assert!(
        until(|| v.numbers().last() == Some(&200_000) && v.first_spin().is_some()),
        "last number {:?}, first spin {:?}\ntmux's screen:\n{}",
        v.numbers().last(),
        v.first_spin(),
        g.screen()
    );
    // The first spin held is how far the spinner had got when the history came.
    let spin = v.first_spin().unwrap();
    assert!(spin <= HELD, "history held back until spin {spin}");
}

#[test]
fn slow_lines_after_a_flood_do_not_hold_back_the_history() {
    let g = Guard::new(&format!(
        "{COUNT} read x; count 1 200000; i=200001; while :; do count $i $i; i=$((i+1)); sleep 0.02; done"
    ));
    let v = g.view(80, 24);
    std::thread::sleep(Duration::from_millis(300));
    g.go();
    let live = || {
        let n = v.numbers();
        n.len() >= 9_000 && n.last() > Some(&200_050) && n.windows(2).all(|w| w[1] == w[0] + 1)
    };
    assert!(
        until(live),
        "last {:?}, gaps {:?}\ntmux's screen:\n{}",
        v.numbers().last(),
        v.numbers()
            .windows(2)
            .filter(|w| w[1] != w[0] + 1)
            .collect::<Vec<_>>(),
        g.screen()
    );
    let last = *v.numbers().last().unwrap();
    assert!(
        last <= 200_000 + HELD,
        "history held back until line {last}"
    );
}

/// As with a plain attach: the viewer typed in last sets the size.
#[test]
fn typing_takes_the_size_back_from_another_viewer() {
    let g = Guard::new("echo READY; cat");
    let size = || {
        g.raw(&[
            "display-message",
            "-p",
            "-t",
            S,
            "#{pane_width}x#{pane_height}",
        ])
        .trim()
        .to_string()
    };
    let a = g.view(120, 40);
    assert!(a.sees("READY"));
    assert!(until(|| size() == "120x40"), "{}", size());
    let b = g.view(60, 15);
    assert!(b.sees("READY"));
    assert!(until(|| size() == "60x15"), "{}", size());
    let resets = |v: &View| {
        let b = v.buf.lock().unwrap();
        b.windows(2).filter(|w| *w == b"\x1bc").count()
    };
    let before = resets(&a);
    a.session.write(b"from-a\r").unwrap();
    assert!(until(|| size() == "120x40"), "{}", size());
    // What A showed was laid out for B: it is drawn again.
    assert!(until(|| resets(&a) > before));
    b.session.write(b"from-b\r").unwrap();
    assert!(until(|| size() == "60x15"), "{}", size());
    // Alone and typing on: no more redraws.
    std::thread::sleep(Duration::from_millis(500));
    let before = resets(&b);
    for _ in 0..5 {
        b.session.write(b"x").unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(resets(&b), before);
}

#[test]
fn a_failed_snapshot_is_asked_for_again() {
    let g = Guard::new("echo LEAD; cat");
    let v = g.view(80, 24);
    assert!(v.sees("LEAD"));
    let mate = g.raw(&[
        "split-window",
        "-d",
        "-P",
        "-F",
        "#{pane_id}",
        "-t",
        S,
        "echo MATE; cat",
    ]);
    // Under another name the questions about the session fail.
    g.raw(&["rename-session", "-t", S, "elsewhere"]);
    g.raw(&["select-pane", "-t", mate.trim()]);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!v.text().contains("MATE"));
    g.raw(&["rename-session", "-t", "elsewhere", S]);
    assert!(v.sees("MATE"));
}

#[test]
fn a_1mb_paste_arrives_complete() {
    let g = Guard::new("cat");
    let out = g.dir.path().join("paste");
    g.raw(&[
        "respawn-pane",
        "-k",
        "-t",
        S,
        &format!(
            "stty raw -echo; echo READY; head -c 1000000 > '{}'; echo SAVED; sleep 60",
            out.display()
        ),
    ]);
    let v = g.view(80, 24);
    assert!(v.sees("READY"));
    let data: Vec<u8> = "abc ❯ déf\t\r~'\\;"
        .bytes()
        .cycle()
        .take(1_000_000)
        .collect();
    v.session.write(&data).unwrap();
    assert!(v.sees("SAVED"), "{}", v.text());
    assert!(std::fs::read(&out).unwrap() == data, "pasted bytes differ");
}

#[test]
fn resize_during_a_flood_matches_tmux() {
    let g = Guard::new(&format!(
        "{COUNT} read x; count 1 200000; echo DONE; sleep 60"
    ));
    let v = g.view(80, 24);
    std::thread::sleep(Duration::from_millis(300));
    g.go();
    std::thread::sleep(Duration::from_millis(60));
    v.session.resize(120, 40).unwrap();
    assert!(until(
        || v.text().contains("DONE") && v.numbers().last() == Some(&200_000)
    ));
    assert!(v.numbers().len() >= 9_000);
    assert_eq!(
        g.raw(&[
            "display-message",
            "-p",
            "-t",
            S,
            "#{pane_width}x#{pane_height}"
        ])
        .trim(),
        "120x40"
    );
    let tmux = g.raw(&["capture-pane", "-p", "-t", S]);
    let shown = v.text();
    let tail: Vec<&str> = shown
        .trim_end()
        .lines()
        .rev()
        .take(20)
        .map(str::trim_end)
        .collect();
    let want: Vec<&str> = tmux
        .trim_end()
        .lines()
        .rev()
        .take(20)
        .map(str::trim_end)
        .collect();
    assert_eq!(tail, want);
}

#[test]
fn kill_session_while_paused_calls_on_exit() {
    let g = Guard::new("read x; while :; do seq 1 100000; done");
    let v = g.view(80, 24);
    std::thread::sleep(Duration::from_millis(300));
    g.go();
    std::thread::sleep(Duration::from_millis(500));
    assert!(!v.exited.load(Ordering::SeqCst));
    g.raw(&["kill-session", "-t", S]);
    assert!(until(|| v.exited.load(Ordering::SeqCst)));
}

#[test]
fn a_program_that_ends_shows_that_it_did() {
    let g = Guard::new("echo UP; read x");
    let v = g.view(80, 24);
    assert!(v.sees("UP"));
    g.go();
    assert!(until(|| v.text().contains("Pane is dead")), "{}", v.text());
}

#[test]
fn drop_keeps_the_session() {
    let g = Guard::new("echo UP; cat");
    let v = g.view(80, 24);
    assert!(v.sees("UP"));
    let exited = v.exited.clone();
    drop(v);
    assert!(until(|| exited.load(Ordering::SeqCst)));
    assert!(until(|| g.raw(&["list-clients"]).trim().is_empty()));
    g.raw(&["has-session", "-t", S]);
}

#[test]
fn programs_see_the_theme_colours() {
    let g = Guard::new("cat");
    let out = g.dir.path().join("reply");
    let v = g.view(80, 24);
    v.session
        .set_colors([0x11, 0x22, 0x33], [0xfa, 0xfb, 0xfc])
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    g.raw(&[
        "respawn-pane", "-k", "-t", S,
        &format!("stty raw -echo; printf '\\033]10;?\\033\\\\\\033]11;?\\033\\\\'; dd bs=1 count=50 of='{}' 2>/dev/null; echo SAVED; sleep 60", out.display()),
    ]);
    assert!(v.sees("SAVED"), "{}", v.text());
    let r = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert!(
        r.contains("]10;rgb:1111/2222/3333") && r.contains("]11;rgb:fafa/fbfb/fcfc"),
        "{r:?}"
    );
}

/// tmux moves history back onto the screen when a pane grows and rewraps it when
/// the width changes; xterm does not do either the same way.
#[test]
fn resizing_shows_the_pane_as_tmux_holds_it() {
    let g = Guard::new(&format!("{COUNT} count 1 60; printf 'END> '; sleep 60"));
    let v = g.view(60, 24);
    assert!(v.sees("END> "), "{}", v.text());
    let resets = || {
        let b = v.buf.lock().unwrap();
        b.windows(2).filter(|w| *w == b"\x1bc").count()
    };
    for (cols, rows) in [(60, 40), (100, 40), (100, 20)] {
        std::thread::sleep(Duration::from_millis(300));
        let before = resets();
        v.session.resize(cols, rows).unwrap();
        assert!(until(|| resets() > before), "{cols}x{rows}: not redrawn");
        let cursor = || {
            g.raw(&["display-message", "-p", "-t", S, "#{cursor_x},#{cursor_y}"])
                .trim()
                .to_string()
        };
        assert!(
            until(|| v.cursor() == Some(cursor())),
            "{cols}x{rows}: {:?} is not {}",
            v.cursor(),
            cursor()
        );
        assert_eq!(v.numbers(), (1..=60).collect::<Vec<_>>());
    }
    // The size it has already: nothing to redraw.
    std::thread::sleep(Duration::from_millis(500));
    let before = resets();
    v.session.resize(100, 20).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(resets(), before);
}

/// A full-screen program draws itself again; a redraw from here would flicker.
#[test]
fn resizing_a_full_screen_program_does_not_redraw_it() {
    let g = Guard::new("printf '\\033[?1049hFULL'; sleep 60");
    let v = g.view(80, 24);
    assert!(v.sees("FULL"), "{}", v.text());
    std::thread::sleep(Duration::from_millis(500));
    let resets = || {
        let b = v.buf.lock().unwrap();
        b.windows(2).filter(|w| *w == b"\x1bc").count()
    };
    let before = resets();
    v.session.resize(100, 40).unwrap();
    assert!(until(|| g
        .raw(&[
            "display-message",
            "-p",
            "-t",
            S,
            "#{pane_width}x#{pane_height}"
        ])
        .trim()
        == "100x40"));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(resets(), before);
}
