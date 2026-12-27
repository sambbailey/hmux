//! A terminal tab's pane through tmux *control mode*.
//!
//! `tmux attach` redraws a screen for its client, so history and selection
//! live in tmux. In control mode tmux forwards the program's raw output
//! instead, and xterm.js keeps the history itself.

pub mod flow;
pub mod parser;
pub mod snapshot;

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};

use flow::{Action, Flow};
use parser::{Event, Parser, TitleFilter, DEAD};

/// Bytes per `send-keys` line.
const KEYS_PER_LINE: usize = 400;
const READ: usize = 256 * 1024;
/// Most output handed on in one piece.
const BATCH: usize = 256 * 1024;
/// Pause after a large piece, so output keeps pace with the screen.
const FRAME: Duration = Duration::from_millis(8);
/// How often the screen is captured during a flood.
const TICK: Duration = Duration::from_millis(50);
/// More lines than this between two captures is still a flood.
const FLOOD_LINES: i64 = 200;
/// How long to wait for a snapshot before asking again; doubles each time.
const RETRY: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// Starts the reply to each of our questions; no program prints it alone on
/// a screen.
const MARK: &str = "hmux-control-7f3a9c";

/// The command side, shared by the session handle and the driver thread.
struct Commands {
    stdin: ChildStdin,
    /// The session, for questions about whichever pane is active.
    session: String,
    /// The pane followed, once known: keys go there.
    pane: Option<String>,
    colors: Option<([u8; 3], [u8; 3])>,
    /// This viewer's size.
    size: (u16, u16),
}

impl Commands {
    fn send(&mut self, lines: &str) -> anyhow::Result<()> {
        self.stdin.write_all(lines.as_bytes())?;
        self.stdin.flush()?;
        Ok(())
    }

    fn send_colors(&mut self) -> anyhow::Result<()> {
        let (Some(pane), Some((fg, bg))) = (&self.pane, self.colors) else {
            return Ok(());
        };
        let mut lines = String::new();
        for (osc, c) in [(10, fg), (11, bg)] {
            let rgb = c.map(|v| format!("{v:02x}{v:02x}")).join("/");
            // tmux's double quotes read \033 as ESC and \\ as a backslash.
            lines += &format!("refresh-client -r \"{pane}:\\033]{osc};rgb:{rgb}\\033\\\\\"\n");
        }
        self.send(&lines)
    }
}

/// A running control client following the active pane of one session.
pub struct ControlSession {
    child: Arc<Mutex<Child>>,
    commands: Arc<Mutex<Commands>>,
}

/// `attach_argv` is the plain attach command line (see `Tmux::attach_argv`).
/// `on_data` gets terminal bytes, `backlog` says how many of them are still
/// queued for the viewer, `on_exit` runs once when the client ends.
pub fn spawn(
    attach_argv: &[String],
    cols: u16,
    rows: u16,
    on_data: impl FnMut(&[u8]) + Send + 'static,
    backlog: impl Fn() -> usize + Send + 'static,
    on_exit: impl FnOnce() + Send + 'static,
) -> anyhow::Result<ControlSession> {
    let (prog, args) = attach_argv.split_first().context("empty argv")?;
    let session = attach_argv.last().context("no session")?;
    let mut cmd = Command::new(prog);
    for a in args {
        if a == "attach-session" {
            cmd.arg("-C");
        }
        cmd.arg(a);
    }
    let mut child = cmd
        .env("TERM", "xterm-256color")
        .env_remove("TMUX")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("spawning tmux control client")?;
    let stdin = child.stdin.take().context("control stdin")?;
    let stdout = child.stdout.take().context("control stdout")?;
    let mut commands = Commands {
        stdin,
        session: format!("={session}:"),
        pane: None,
        colors: None,
        size: (cols, rows),
    };
    // Someone may have left the pane in copy mode, which would eat the keys.
    let leave_copy_mode = format!("copy-mode -q -t '{}'\n", commands.session);
    // tmux writes "Pane is dead" on its own screen without telling clients.
    let watch = format!("refresh-client -B '{DEAD}::#{{pane_dead}}'\n");
    commands.send(&format!(
        "refresh-client -C {cols}x{rows}\n{leave_copy_mode}{watch}"
    ))?;

    let session = ControlSession {
        child: Arc::new(Mutex::new(child)),
        commands: Arc::new(Mutex::new(commands)),
    };
    // Bounded: when the driver is busy the reader stops, and tmux holds the rest.
    let (tx, rx) = sync_channel(8);
    std::thread::Builder::new()
        .name("hmux-control-reader".into())
        .spawn(move || read_all(stdout, |b| tx.send(b).is_ok()))
        .context("spawning control reader")?;
    let mut driver = Driver {
        commands: session.commands.clone(),
        on_data,
        backlog,
        titles: TitleFilter::default(),
        flow: Flow::default(),
        state: State::Waiting,
        question: 0,
        snapshot: 0,
        retry: RETRY,
        retry_at: Instant::now() + RETRY,
        paused: None,
        fits: true,
        window: format!("{cols}x{rows}"),
        collecting: None,
        history: None,
        screen: Vec::new(),
        out: Vec::new(),
        zoom_tried: false,
    };
    let child = session.child.clone();
    std::thread::Builder::new()
        .name("hmux-control".into())
        .spawn(move || {
            driver.run(&rx);
            // Stops the reader if it was the driver that gave up.
            drop(rx);
            if let Ok(mut c) = child.lock() {
                let _ = c.kill();
                let _ = c.wait();
            }
            on_exit();
        })
        .context("spawning control driver")?;
    Ok(session)
}

fn read_all(mut stdout: ChildStdout, mut send: impl FnMut(Vec<u8>) -> bool) {
    let mut buf = vec![0u8; READ];
    loop {
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if !send(buf[..n].to_vec()) {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
}

impl ControlSession {
    fn commands(&self) -> anyhow::Result<std::sync::MutexGuard<'_, Commands>> {
        self.commands
            .lock()
            .map_err(|_| anyhow!("control commands poisoned"))
    }

    pub fn write(&self, data: &[u8]) -> anyhow::Result<()> {
        let mut c = self.commands()?;
        let target = c.pane.as_ref().unwrap_or(&c.session);
        let mut lines = String::with_capacity(data.len() * 3 + 256);
        // Two viewers can differ in size; the one typed in last sets it, as
        // with a plain attach. Keys sent this way don't count as typing for
        // tmux, but switching to the session does.
        lines += &format!(
            "if-shell -F -t '{0}' '#{{!=:#{{window_width}}x#{{window_height}},{1}x{2}}}' \
             \"switch-client -t '{0}' ; refresh-client -C {1}x{2}\"\n",
            c.session, c.size.0, c.size.1
        );
        for chunk in data.chunks(KEYS_PER_LINE) {
            lines += &format!("send-keys -t '{target}' -H");
            for b in chunk {
                lines += &format!(" {b:x}");
            }
            lines.push('\n');
        }
        c.send(&lines)
    }

    pub fn resize(&self, cols: u16, rows: u16) -> anyhow::Result<()> {
        let mut c = self.commands()?;
        c.size = (cols, rows);
        c.send(&format!("refresh-client -C {cols}x{rows}\n"))
    }

    /// The colours tmux reports when a program asks (OSC 10 / 11).
    pub fn set_colors(&self, fg: [u8; 3], bg: [u8; 3]) -> anyhow::Result<()> {
        let mut c = self.commands()?;
        c.colors = Some((fg, bg));
        c.send_colors()
    }
}

impl Drop for ControlSession {
    fn drop(&mut self) {
        // Ends the client only; the session keeps running. The driver holds
        // this lock only once the client is gone anyway.
        if let Ok(mut c) = self.child.try_lock() {
            let _ = c.kill();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Until a snapshot arrives, output is already in it: drop it.
    Waiting,
    Live,
    /// A flood: tmux is paused and the screen is captured every [`TICK`].
    Paused {
        next: Instant,
        asked: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    Snapshot,
    Screen,
    Layout,
}

impl Question {
    fn replies(self) -> usize {
        match self {
            Question::Snapshot => snapshot::REPLIES,
            Question::Screen => 2,
            Question::Layout => 1,
        }
    }
}

/// The lines tmux printed in answer to one command.
type Reply = Vec<Vec<u8>>;

struct Driver<D, B> {
    commands: Arc<Mutex<Commands>>,
    on_data: D,
    backlog: B,
    titles: TitleFilter,
    flow: Flow,
    state: State,
    /// Number of the last question asked.
    question: u64,
    /// The last snapshot asked for; earlier ones are out of date.
    snapshot: u64,
    /// Waiting for a snapshot: when to ask again, and how long after that.
    retry_at: Instant,
    retry: Duration,
    /// The pane tmux was told to pause; it stays so until told otherwise.
    paused: Option<String>,
    /// The window has this viewer's size (another viewer may have set its own).
    fits: bool,
    /// The window's size when the layout was last looked at, as `80x24`.
    window: String,
    collecting: Option<(Question, u64, Vec<Reply>)>,
    /// Lines of history at the last capture.
    history: Option<i64>,
    /// The last captured screen, to see whether it changes.
    screen: Vec<Vec<Vec<u8>>>,
    out: Vec<u8>,
    /// Zooming was tried for this pane, so a refusal cannot loop.
    zoom_tried: bool,
}

impl<D: FnMut(&[u8]), B: Fn() -> usize> Driver<D, B> {
    fn run(&mut self, rx: &Receiver<Vec<u8>>) {
        let mut parser = Parser::default();
        let mut line = Vec::new();
        self.ask_snapshot("");
        loop {
            let wake = match self.state {
                State::Live => None,
                State::Waiting => Some(self.retry_at),
                State::Paused { next, .. } => Some(next),
            };
            let chunk = match wake {
                None => match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => break,
                },
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
            };
            for part in chunk
                .iter()
                .flat_map(|c| c.split_inclusive(|b| *b == b'\n'))
            {
                line.extend_from_slice(part);
                if line.last() != Some(&b'\n') {
                    continue;
                }
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                if let Some(e) = parser.line(&line) {
                    self.event(e);
                }
                line.clear();
            }
            self.flush();
            self.tick();
        }
        self.flush();
    }

    fn event(&mut self, e: Event) {
        match e {
            Event::Output { pane, data } => self.output(&pane, &data),
            Event::Reply { lines, ok } => self.reply(lines, ok),
            Event::PaneChanged { .. } => {
                self.zoom_tried = false;
                self.ask_snapshot("");
            }
            Event::LayoutChanged => self.ask(
                Question::Layout,
                "",
                "display-message -p -t '{}' '#{pane_id} #{window_panes} #{window_zoomed_flag} \
                 #{window_width}x#{window_height} {size} #{alternate_on}'",
            ),
            Event::PaneDied => self.ask_snapshot(""),
            Event::Exit => {}
        }
    }

    fn output(&mut self, pane: &str, data: &[u8]) {
        if self.state != State::Live || self.pane().as_deref() != Some(pane) {
            return;
        }
        let before = self.out.len();
        self.titles.push(data, &mut self.out);
        let backlog = (self.backlog)() + before;
        if self.flow.on_output(data.len(), backlog, Instant::now()) == Action::Pause {
            self.screen.clear();
            self.history = None;
            self.paused = Some(pane.to_string());
            self.state = State::Paused {
                next: Instant::now(),
                asked: false,
            };
            self.send(&format!("refresh-client -A '{pane}:pause'\n"));
        }
    }

    fn flush(&mut self) {
        for piece in self.out.chunks(BATCH) {
            (self.on_data)(piece);
        }
        if self.out.len() > 8 * 1024 {
            std::thread::sleep(FRAME);
        }
        self.out.clear();
    }

    /// While paused, capture the screen every [`TICK`]. A snapshot that does
    /// not come (the question failed) is asked for again.
    fn tick(&mut self) {
        if self.state == State::Waiting && self.retry_at <= Instant::now() {
            self.retry = (self.retry * 2).min(RETRY_MAX);
            return self.ask_snapshot("");
        }
        let State::Paused { next, asked: false } = self.state else {
            if let State::Paused { next, .. } = &mut self.state {
                // Still waiting for the last capture: look again later.
                if *next <= Instant::now() {
                    *next = Instant::now() + TICK;
                }
            }
            return;
        };
        let now = Instant::now();
        if next > now {
            return;
        }
        self.state = State::Paused {
            next: now + TICK,
            asked: true,
        };
        self.ask(
            Question::Screen,
            "",
            "display-message -p -t '{}' '#{pane_id} #{cursor_x} #{cursor_y} #{history_size} #{history_bytes}' ; \
             capture-pane -p -e -t '{}'",
        );
    }

    /// Ask for everything about the active pane, after the command lines in
    /// `first`. Until it arrives, output is dropped.
    fn ask_snapshot(&mut self, first: &str) {
        self.state = State::Waiting;
        self.retry_at = Instant::now() + self.retry;
        self.flow.restart();
        // Whatever the reason for asking: nothing else ends tmux's pause.
        if let Some(pane) = self.paused.take() {
            self.send(&format!("refresh-client -A '{pane}:continue'\n"));
        }
        let commands = snapshot::commands("{}");
        self.ask(Question::Snapshot, first, commands.trim_end());
        self.snapshot = self.question;
    }

    /// `{}` in `commands` is the session, `{size}` this viewer's size. All on one line: tmux answers the
    /// parts back to back, and skips the rest if one fails.
    fn ask(&mut self, q: Question, first: &str, commands: &str) {
        self.question += 1;
        let Ok(mut c) = self.commands.lock() else {
            return;
        };
        let commands = commands
            .replace("'{}'", &format!("'{}'", c.session))
            .replace("{size}", &format!("{}x{}", c.size.0, c.size.1));
        // A failed write means the client is gone; the reader reports that.
        let _ = c.send(&format!(
            "{first}display-message -p '{MARK} {q:?} {}' ; {commands}\n",
            self.question
        ));
    }

    /// A failed write means the client is gone; the reader reports that.
    fn send(&self, lines: &str) {
        if let Ok(mut c) = self.commands.lock() {
            let _ = c.send(lines);
        }
    }

    fn pane(&self) -> Option<String> {
        self.commands.lock().ok()?.pane.clone()
    }

    fn reply(&mut self, lines: Vec<Vec<u8>>, ok: bool) {
        if let [l] = lines.as_slice() {
            if let Some(rest) = l.strip_prefix(MARK.as_bytes()) {
                let rest = String::from_utf8_lossy(rest).into_owned();
                let mut w = rest.split_whitespace();
                let q = match w.next() {
                    Some("Snapshot") => Question::Snapshot,
                    Some("Screen") => Question::Screen,
                    _ => Question::Layout,
                };
                let n = w.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                self.collecting = Some((q, n, Vec::new()));
                return;
            }
        }
        let Some((q, n, mut got)) = self.collecting.take() else {
            return;
        };
        if ok {
            got.push(lines);
            if got.len() < q.replies() {
                self.collecting = Some((q, n, got));
                return;
            }
        }
        match q {
            // An older one may show the pane before it was zoomed.
            Question::Snapshot if n != self.snapshot => {}
            Question::Snapshot => self.show_snapshot(&got),
            Question::Screen => self.show_screen(got),
            Question::Layout => self.check_layout(&got),
        }
    }

    fn show_snapshot(&mut self, replies: &[Vec<Vec<u8>>]) {
        let Ok(s) = snapshot::build(replies) else {
            return;
        };
        if self.state != State::Waiting {
            return;
        }
        if s.panes > 1 && !s.zoomed && !self.zoom_tried {
            return self.zoom(&s.pane);
        }
        if s.zoomed {
            // It worked: a later unzoom may be undone again.
            self.zoom_tried = false;
        }
        self.out.clear();
        self.out.extend_from_slice(&s.bytes);
        self.titles = TitleFilter::default();
        self.state = State::Live;
        self.flow.snapshot_sent(self.out.len());
        self.retry = RETRY;
        if let Ok(mut c) = self.commands.lock() {
            if c.pane.as_ref() != Some(&s.pane) {
                c.pane = Some(s.pane);
                let _ = c.send_colors();
            }
        }
    }

    /// Teammates share the lead's window: make the active pane fill the tab.
    fn zoom(&mut self, pane: &str) {
        self.zoom_tried = true;
        self.ask_snapshot(&format!(
            "if-shell -F -t '{pane}' '#{{window_zoomed_flag}}' '' \"resize-pane -Z -t '{pane}'\"\n"
        ));
    }

    fn check_layout(&mut self, replies: &[Vec<Vec<u8>>]) {
        let Some(line) = replies.first().and_then(|r| r.first()) else {
            return;
        };
        let line = String::from_utf8_lossy(line).into_owned();
        let mut w = line.split(' ');
        let (pane, panes, zoomed) = (w.next().unwrap_or(""), w.next(), w.next());
        let window = w.next().unwrap_or("").to_string();
        let fits = w.next() == Some(window.as_str());
        let full_screen = w.next() == Some("1");
        let resized = std::mem::replace(&mut self.window, window.clone()) != window;
        let fitted = std::mem::replace(&mut self.fits, fits);
        if self.pane().is_some_and(|p| p != pane) {
            self.zoom_tried = false;
            self.ask_snapshot("");
        } else if panes.is_some_and(|n| n != "1") && zoomed == Some("0") && !self.zoom_tried {
            self.zoom(pane);
        } else if zoomed == Some("1") {
            self.zoom_tried = false;
        }
        // What came while it did not fit was laid out for another viewer's size.
        // And a resize moves lines between tmux's history and its screen in ways
        // xterm does not follow; a full-screen program has none and redraws itself.
        if fits
            && self.state != State::Waiting
            && (!fitted || (resized && self.state == State::Live && !full_screen))
        {
            self.ask_snapshot("");
        }
    }

    fn show_screen(&mut self, replies: Vec<Vec<Vec<u8>>>) {
        let State::Paused { next, .. } = self.state else {
            return;
        };
        self.state = State::Paused { next, asked: false };
        if replies.len() < Question::Screen.replies() {
            return;
        }
        let changed = replies != self.screen;
        let history = replies[0].first().and_then(|l| {
            let l = String::from_utf8_lossy(l);
            l.split(' ').nth(3)?.parse::<i64>().ok()
        });
        let flooding = match (self.history, history) {
            (Some(a), Some(b)) => (a - b).abs() > FLOOD_LINES,
            _ => true,
        };
        self.history = history;
        self.screen = replies;
        match self
            .flow
            .on_tick(changed, flooding, (self.backlog)(), Instant::now())
        {
            Action::Repaint => {
                for (i, row) in self.screen[1].iter().enumerate() {
                    self.out
                        .extend_from_slice(format!("\x1b[{};1H\x1b[0m", i + 1).as_bytes());
                    self.out.extend_from_slice(row);
                    self.out.extend_from_slice(b"\x1b[0m\x1b[K");
                }
            }
            Action::Resume => self.ask_snapshot(""),
            Action::None | Action::Pause => {}
        }
    }
}
