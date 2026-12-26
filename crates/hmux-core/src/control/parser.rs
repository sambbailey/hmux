//! Control-mode lines to events (see CONTROL MODE in tmux(1)).

/// What one line (or one finished reply block) from tmux means to us.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Raw program output of one pane.
    Output { pane: String, data: Vec<u8> },
    /// The reply to one of our own commands, in the order we sent them.
    Reply { lines: Vec<Vec<u8>>, ok: bool },
    /// The session's window has another active pane.
    PaneChanged { pane: String },
    /// Panes were split, closed, zoomed or resized.
    LayoutChanged,
    /// The active pane's program ended; tmux wrote that on its screen.
    PaneDied,
    /// The client is ending (session gone, or detached).
    Exit,
}

/// Name of our subscription to `#{pane_dead}`.
pub const DEAD: &str = "hmux-dead";

#[derive(Debug, Default)]
pub struct Parser {
    block: Option<Block>,
}

#[derive(Debug)]
struct Block {
    /// The `time number flags` its `%end` or `%error` repeats.
    id: Vec<u8>,
    ours: bool,
    lines: Vec<Vec<u8>>,
}

impl Parser {
    /// Feed one line without its line ending.
    pub fn line(&mut self, line: &[u8]) -> Option<Event> {
        if let Some(b) = &mut self.block {
            let ok = match (line.strip_prefix(b"%end "), line.strip_prefix(b"%error ")) {
                (Some(id), _) if id == b.id => true,
                (_, Some(id)) if id == b.id => false,
                _ => {
                    b.lines.push(line.to_vec());
                    return None;
                }
            };
            let b = self.block.take()?;
            return b.ours.then_some(Event::Reply { lines: b.lines, ok });
        }
        if let Some(rest) = line.strip_prefix(b"%output ") {
            let i = rest.iter().position(|b| *b == b' ')?;
            return Some(Event::Output {
                pane: word(&rest[..i]),
                data: unescape(&rest[i + 1..]),
            });
        }
        if let Some(id) = line.strip_prefix(b"%begin ") {
            self.block = Some(Block {
                id: id.to_vec(),
                ours: id.ends_with(b" 1"),
                lines: Vec::new(),
            });
            return None;
        }
        if let Some(rest) = line.strip_prefix(b"%window-pane-changed ") {
            let pane = rest.split(|b| *b == b' ').nth(1)?;
            return Some(Event::PaneChanged { pane: word(pane) });
        }
        if let Some(rest) = line.strip_prefix(b"%subscription-changed ") {
            let died = rest.starts_with(DEAD.as_bytes()) && rest.ends_with(b" : 1");
            return died.then_some(Event::PaneDied);
        }
        if line.starts_with(b"%layout-change ") {
            return Some(Event::LayoutChanged);
        }
        (line == b"%exit" || line.starts_with(b"%exit ")).then_some(Event::Exit)
    }
}

fn word(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// tmux writes bytes below 0x20 and the backslash as `\ooo`.
fn unescape(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.iter().position(|b| *b == b'\\') {
        out.extend_from_slice(&rest[..i]);
        match rest.get(i + 1..i + 4) {
            Some(d) if d.iter().all(|b| (b'0'..=b'7').contains(b)) => {
                out.push(
                    d.iter()
                        .fold(0u8, |a, b| a.wrapping_mul(8).wrapping_add(b - b'0')),
                );
                rest = &rest[i + 4..];
            }
            _ => {
                out.push(b'\\');
                rest = &rest[i + 1..];
            }
        }
    }
    out.extend_from_slice(rest);
    out
}

/// Drops `ESC k title ESC \`: shells set titles that way under TERM=tmux*.
/// tmux itself would consume it; xterm.js would print the title.
#[derive(Debug, Default)]
pub struct TitleFilter {
    /// The last byte was an ESC, not passed on yet.
    esc: bool,
    title: bool,
}

impl TitleFilter {
    pub fn push(&mut self, data: &[u8], out: &mut Vec<u8>) {
        for &b in data {
            let esc = std::mem::replace(&mut self.esc, b == 0x1b);
            if self.title {
                if (esc && b == b'\\') || b == 0x07 {
                    self.title = false;
                }
            } else if esc && b == b'k' {
                self.title = true;
            } else {
                if esc {
                    out.push(0x1b);
                }
                if b != 0x1b {
                    out.push(b);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(lines: &[&str]) -> Vec<Event> {
        let mut p = Parser::default();
        lines.iter().filter_map(|l| p.line(l.as_bytes())).collect()
    }

    fn output(pane: &str, data: &[u8]) -> Event {
        Event::Output {
            pane: pane.into(),
            data: data.to_vec(),
        }
    }

    #[test]
    fn output_is_unescaped_and_keeps_utf8() {
        assert_eq!(
            feed(&["%output %0 a\\033[1m\\134 ❯\\015\\012"]),
            [output("%0", "a\x1b[1m\\ ❯\r\n".as_bytes())]
        );
    }

    #[test]
    fn output_keeps_leading_and_trailing_spaces() {
        assert_eq!(feed(&["%output %0   x  "]), [output("%0", b"  x  ")]);
    }

    #[test]
    fn utf8_split_across_outputs_survives() {
        let c = "❯".as_bytes();
        let mut p = Parser::default();
        let mut got = Vec::new();
        for part in [&c[..1], &c[1..]] {
            let line = [b"%output %0 ".as_slice(), part].concat();
            if let Some(Event::Output { data, .. }) = p.line(&line) {
                got.extend(data);
            }
        }
        assert_eq!(got, c);
    }

    #[test]
    fn replies_are_ours_only_and_say_whether_they_failed() {
        assert_eq!(
            feed(&[
                "%begin 5 7 0",
                "not ours",
                "%end 5 7 0",
                "%begin 5 8 1",
                "one",
                "",
                "%end 5 8 1",
                "%begin 5 9 1",
                "no such pane",
                "%error 5 9 1",
            ]),
            [
                Event::Reply {
                    lines: vec![b"one".to_vec(), vec![]],
                    ok: true
                },
                Event::Reply {
                    lines: vec![b"no such pane".to_vec()],
                    ok: false
                },
            ]
        );
    }

    #[test]
    fn block_end_must_match_its_begin() {
        assert_eq!(
            feed(&["%begin 5 9 1", "%end 1 2 1", "%output %0 x", "%end 5 9 1"]),
            [Event::Reply {
                lines: vec![b"%end 1 2 1".to_vec(), b"%output %0 x".to_vec()],
                ok: true
            }]
        );
    }

    #[test]
    fn live_output_that_looks_like_protocol_is_text() {
        assert_eq!(
            feed(&["%output %3 %end 5 9 1"]),
            [output("%3", b"%end 5 9 1")]
        );
    }

    #[test]
    fn pane_layout_and_exit_notifications() {
        assert_eq!(
            feed(&[
                "%window-pane-changed @0 %12",
                "%layout-change @0 c08a,100x30,0,0,0 a87d,100x30,0,0,0 *Z",
                "%sessions-changed",
                "%subscription-changed hmux-dead $1 @0 0 %12 : 0",
                "%subscription-changed other $1 @0 0 %12 : 1",
                "%subscription-changed hmux-dead $1 @0 0 %12 : 1",
                "%exit",
            ]),
            [
                Event::PaneChanged { pane: "%12".into() },
                Event::LayoutChanged,
                Event::PaneDied,
                Event::Exit
            ]
        );
    }

    #[test]
    fn drops_tmux_titles_even_split_across_chunks() {
        let mut f = TitleFilter::default();
        let mut out = Vec::new();
        f.push(b"a\x1bkec", &mut out);
        f.push(b"ho\x1b", &mut out);
        f.push(b"\\b\x1b[1mc\x1b", &mut out);
        f.push(b"[0m\x1b\x1b[A", &mut out);
        assert_eq!(out, b"ab\x1b[1mc\x1b[0m\x1b\x1b[A");
    }
}
