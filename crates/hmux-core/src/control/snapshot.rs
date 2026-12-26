//! Rebuild a pane in xterm.js from what tmux holds: history, screen, cursor
//! and modes.

use anyhow::{bail, Context};

/// History lines in a snapshot; the terminal keeps as many itself.
pub const HISTORY: u32 = 10_000;
/// Number of replies [`commands`] produces.
pub const REPLIES: usize = 5;

/// A pane, ready to show. `bytes` starts with a terminal reset, so it can
/// replace whatever the terminal showed before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub pane: String,
    /// Panes in its window, and whether one of them is zoomed.
    pub panes: u32,
    pub zoomed: bool,
    pub bytes: Vec<u8>,
}

/// Read back by position in [`build`].
const META: &str = "#{pane_id} #{window_panes} #{window_zoomed_flag} #{cursor_x} #{cursor_y} \
#{alternate_on} #{alternate_saved_x} #{alternate_saved_y} #{cursor_flag} #{insert_flag} \
#{keypad_cursor_flag} #{keypad_flag} #{wrap_flag} #{mouse_standard_flag} #{mouse_button_flag} \
#{mouse_all_flag} #{mouse_sgr_flag} #{scroll_region_upper} #{scroll_region_lower} \
#{pane_height} #{history_size}";

/// One command line asking for everything about `target`. A single line, so
/// tmux handles no output between its parts.
pub fn commands(target: &str) -> String {
    let t = format!("-t '{target}'");
    format!(
        "display-message -p {t} '{META}' ; \
         capture-pane -p -e -J -S -{HISTORY} -E -1 {t} ; \
         capture-pane -p -e -J -S -{HISTORY} {t} ; \
         capture-pane -p -e -q -a {t} ; \
         capture-pane -p -e {t}\n"
    )
}

/// Build from the [`REPLIES`] replies to [`commands`].
pub fn build(replies: &[Vec<Vec<u8>>]) -> anyhow::Result<Snapshot> {
    let [meta, history, all, saved, screen] = replies else {
        bail!("expected {REPLIES} replies, got {}", replies.len());
    };
    let meta = String::from_utf8_lossy(meta.first().context("no such pane")?).into_owned();
    let mut words = meta.split(' ');
    let pane = words
        .next()
        .filter(|p| p.starts_with('%'))
        .context("no such pane")?;
    let mut n = || {
        words
            .next()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let (panes, zoomed) = (n(), n() == 1);
    let (x, y) = (n(), n());
    let (alternate, saved_x, saved_y) = (n() == 1, n(), n());
    let (cursor, insert, cursor_keys, keypad, wrap) = (n(), n(), n(), n(), n());
    let (mouse, mouse_drag, mouse_all, mouse_sgr) = (n(), n(), n(), n());
    let (upper, lower, height, history_size) = (n(), n(), n(), n());

    // tmux writes line-drawing cells as SO..SI, which reads the G1 set.
    let mut out = b"\x1bc\x1b)0".to_vec();
    if alternate {
        // A full-screen app: the shell's history and screen go under it, so
        // quitting the app shows them again.
        if history_size > 0 {
            put(history, &mut out);
            out.extend_from_slice(b"\r\n");
        }
        put(saved, &mut out);
        out.extend_from_slice(b"\x1b[0m");
        out.extend_from_slice(format!("\x1b[{};{}H", saved_y + 1, saved_x + 1).as_bytes());
        out.extend_from_slice(b"\x1b[?1049h\x1b[H");
        put(screen, &mut out);
    } else {
        put(all, &mut out);
    }
    out.extend_from_slice(b"\x1b[0m");
    if height > 0 && (upper > 0 || lower + 1 < height) {
        out.extend_from_slice(format!("\x1b[{};{}r", upper + 1, lower + 1).as_bytes());
    }
    out.extend_from_slice(format!("\x1b[{};{}H", y + 1, x + 1).as_bytes());
    for (on, seq) in [
        (cursor == 0, "\x1b[?25l"),
        (insert == 1, "\x1b[4h"),
        (cursor_keys == 1, "\x1b[?1h"),
        (keypad == 1, "\x1b="),
        (wrap == 0, "\x1b[?7l"),
        (mouse == 1, "\x1b[?1000h"),
        (mouse_drag == 1, "\x1b[?1002h"),
        (mouse_all == 1, "\x1b[?1003h"),
        (mouse_sgr == 1, "\x1b[?1006h"),
        // tmux 3.5a cannot say whether bracketed paste is on. Shells and
        // Claude Code all turn it on, so assume it.
        (true, "\x1b[?2004h"),
    ] {
        if on {
            out.extend_from_slice(seq.as_bytes());
        }
    }
    Ok(Snapshot {
        pane: pane.to_string(),
        panes,
        zoomed,
        bytes: out,
    })
}

fn put(lines: &[Vec<u8>], out: &mut Vec<u8>) {
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(l);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Order as in META; the defaults describe a plain shell pane.
    fn meta(over: &[(&str, &str)]) -> Vec<Vec<u8>> {
        let mut v = vec![
            ("pane", "%4"),
            ("panes", "1"),
            ("zoomed", "0"),
            ("x", "2"),
            ("y", "1"),
            ("alt", "0"),
            ("saved_x", "0"),
            ("saved_y", "0"),
            ("cursor", "1"),
            ("insert", "0"),
            ("ckeys", "0"),
            ("keypad", "0"),
            ("wrap", "1"),
            ("m1000", "0"),
            ("m1002", "0"),
            ("m1003", "0"),
            ("m1006", "0"),
            ("upper", "0"),
            ("lower", "1"),
            ("height", "2"),
            ("history", "1"),
        ];
        for (k, x) in over {
            v.iter_mut().find(|(n, _)| n == k).unwrap().1 = x;
        }
        vec![v
            .iter()
            .map(|(_, x)| *x)
            .collect::<Vec<_>>()
            .join(" ")
            .into_bytes()]
    }

    fn lines(s: &str) -> Vec<Vec<u8>> {
        s.split('\n').map(|l| l.as_bytes().to_vec()).collect()
    }

    fn text(s: &Snapshot) -> String {
        String::from_utf8(s.bytes.clone()).unwrap()
    }

    #[test]
    fn shell_pane_is_history_screen_then_cursor() {
        let s = build(&[
            meta(&[]),
            lines("old"),
            lines("old\n$ ls\n$ "),
            vec![],
            lines("$ ls\n$ "),
        ])
        .unwrap();
        assert_eq!((s.pane.as_str(), s.panes, s.zoomed), ("%4", 1, false));
        assert_eq!(
            text(&s),
            "\x1bc\x1b)0old\r\n$ ls\r\n$ \x1b[0m\x1b[2;3H\x1b[?2004h"
        );
    }

    #[test]
    fn snapshot_starts_with_a_reset() {
        let s = build(&[meta(&[]), vec![], lines("$ "), vec![], lines("$ ")]).unwrap();
        assert!(s.bytes.starts_with(b"\x1bc\x1b)0"));
    }

    #[test]
    fn alternate_screen_restores_the_shell_under_it() {
        let m = meta(&[
            ("alt", "1"),
            ("saved_x", "5"),
            ("m1002", "1"),
            ("m1006", "1"),
            ("cursor", "0"),
        ]);
        let s = build(&[
            m,
            lines("old"),
            lines("old\nVIM\n~"),
            lines("$ vim\n"),
            lines("VIM\n~"),
        ])
        .unwrap();
        assert_eq!(
            text(&s),
            "\x1bc\x1b)0old\r\n$ vim\r\n\x1b[0m\x1b[1;6H\x1b[?1049h\x1b[HVIM\r\n~\x1b[0m\x1b[2;3H\
             \x1b[?25l\x1b[?1002h\x1b[?1006h\x1b[?2004h"
        );
    }

    #[test]
    fn alternate_screen_without_history_adds_no_blank_line() {
        // With no history tmux answers the history capture with a screen line.
        let m = meta(&[("alt", "1"), ("history", "0")]);
        let s = build(&[
            m,
            lines("VIM"),
            lines("VIM\n~"),
            lines("$ vim\n"),
            lines("VIM\n~"),
        ])
        .unwrap();
        assert!(
            text(&s).starts_with("\x1bc\x1b)0$ vim\r\n\x1b[0m"),
            "{:?}",
            text(&s)
        );
    }

    #[test]
    fn scroll_region_and_team_panes_are_reported() {
        let m = meta(&[
            ("upper", "1"),
            ("lower", "3"),
            ("height", "10"),
            ("panes", "3"),
            ("zoomed", "1"),
        ]);
        let s = build(&[m, vec![], lines("a"), vec![], lines("a")]).unwrap();
        assert!(text(&s).contains("\x1b[2;4r\x1b[2;3H"));
        assert_eq!((s.panes, s.zoomed), (3, true));
    }

    #[test]
    fn a_missing_pane_is_an_error() {
        assert!(build(&[vec![], vec![], vec![], vec![], vec![]]).is_err());
        assert!(build(&[meta(&[])]).is_err());
    }

    #[test]
    fn commands_are_one_line_for_the_target() {
        let c = commands("%4");
        assert_eq!(c.matches('\n').count(), 1);
        assert_eq!(c.matches("-t '%4'").count(), REPLIES);
    }
}
