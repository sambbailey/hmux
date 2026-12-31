//! Judging a terminal by what it shows: is it at a prompt, does it ask for a
//! password, is a person typing. Over ssh there is nothing else to go by, so
//! these are guesses, kept here with their patterns and tests.

use std::ffi::CString;
use std::sync::LazyLock;
use std::time::Duration;

use hmux_core::tmux::TermScreen;
use regex::bytes::Regex as BytesRegex;
use regex::Regex;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// What asks for something only the owner may type, in any case.
const SECRET: &str = r"(?i)password|passphrase|passcode|\bPIN\b|verification code|one-time code";
/// The questions of sudo and ssh, whole: inside a full-screen program (a remote
/// tmux) only these count, not a file with the word in it.
const SECRET_IN_FULL: &str =
    r"^(?:\[sudo\] password for \S+|\S+'s password|Enter passphrase for .+):$";
/// The end of a shell's prompt: what follows was typed there.
const SHELL_ENDS: [&str; 4] = ["$ ", "# ", "% ", "❯ "];
/// A shown line is taken as it stands after this long without a change.
const STILL: Duration = Duration::from_millis(300);
/// So long without a change, a short unfinished line is probably a prompt.
const STILL_LONG: Duration = Duration::from_secs(5);
/// Longer lines are output.
const PROMPT_MAX: usize = 120;
/// What a terminal sends by itself: focus, answers about itself, its size and
/// colours; and mouse movement and the wheel (button numbers from 32).
const REPLIES: &str = r"(?x-u)^(?:
      \x1b\[[IO]
    | \x1b\[[?>=]?[\d;]*[cnRtu]
    | \x1b\[\??[\d;]*\$y
    | \x1b[\]P_][^\x07\x1b]*(?:\x07|\x1b\\)
    | \x1b\[<(?:3[2-9]|[4-9]\d|\d{3,});\d+;\d+[Mm]
    | \x1b\[M[\x40-\xff][\x00-\xff]{2}
)*$";
/// The cursor's line cut in two at the cursor.
fn at_cursor(s: &TermScreen) -> (&str, &str) {
    let line = s.lines.get(s.cursor_y as usize).map_or("", String::as_str);
    let mut cells = 0;
    for (i, c) in line.char_indices() {
        if cells >= s.cursor_x as usize {
            return line.split_at(i);
        }
        cells += c.width().unwrap_or(0);
    }
    (line, "")
}

/// The cursor's line up to the cursor, each number as `0` (a clock or a
/// counter in a prompt changes), trailing spaces cut.
pub fn prompt_of(s: &TermScreen) -> String {
    normal(at_cursor(s).0)
}

/// `line` the way [`prompt_of`] gives it.
pub fn normal(line: &str) -> String {
    let mut out = String::new();
    for c in line.trim_end().chars() {
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('0') {
            out.push('0');
        }
    }
    out
}

/// The cursor's line, when the cursor stands at its end.
fn open_line(s: &TermScreen) -> Option<&str> {
    let (before, after) = at_cursor(s);
    let line = before.trim_end();
    (after.trim().is_empty() && !line.is_empty() && line.width() <= s.cursor_x as usize)
        .then_some(line)
}

/// It ends with the branch, as oh-my-zsh's own theme does.
pub fn git_prompt(line: &str) -> bool {
    line.contains(" git:(") && line.ends_with([')', '✗'])
}

/// The cursor stands after what ends most shells' prompts. Not after `50%`.
pub fn like_a_prompt(s: &TermScreen) -> bool {
    let line = if s.alternate { None } else { open_line(s) };
    line.is_some_and(|l| {
        let percent = l.strip_suffix('%');
        l.ends_with(['$', '#', '❯', '>'])
            || git_prompt(l)
            || percent.is_some_and(|l| !l.ends_with(|c: char| c.is_ascii_digit()))
    })
}

/// It asks for a password, a passphrase or a code.
pub fn asks_secret(s: &TermScreen) -> bool {
    static ASKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(SECRET).expect("a valid pattern"));
    static IN_FULL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(SECRET_IN_FULL).expect("a valid pattern"));
    let Some(line) = open_line(s) else {
        return false;
    };
    // sudo may show a `*` for each key.
    let line = line.trim_end_matches(['*', '•']).trim_end();
    if s.alternate {
        return IN_FULL.is_match(line);
    }
    line.ends_with([':', '?'])
        && ASKS
            .find(line)
            .is_some_and(|m| !SHELL_ENDS.iter().any(|end| line[..m.start()].contains(end)))
}

/// The terminal itself hides typing: a local program reads a password (ECHO
/// off, ICANON on; a shell's own line editor turns both off). Over ssh that
/// setting is on the other machine. False on any error.
pub fn typing_hidden(tty: &str) -> bool {
    let Ok(path) = CString::new(tty) else {
        return false;
    };
    // SAFETY: `path` ends in NUL; the descriptor is closed below, and termios
    // is plain data that tcgetattr fills in.
    unsafe {
        let fd = libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_NOCTTY | libc::O_NONBLOCK | libc::O_CLOEXEC,
        );
        if fd < 0 {
            return false;
        }
        let mut t: libc::termios = std::mem::zeroed();
        let ok = libc::tcgetattr(fd, &mut t) == 0;
        libc::close(fd);
        ok && t.c_lflag & libc::ECHO == 0 && t.c_lflag & libc::ICANON != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rest {
    /// Back at the prompt the command was typed at.
    Finished,
    /// It looks like a prompt, but not that one.
    Maybe,
    Running,
}

/// Whether the last command is over. `prompt` is [`prompt_of`] from before the
/// command; `still` is how long nothing has changed on the screen.
pub fn rest(s: &TermScreen, prompt: Option<&str>, still: Duration) -> Rest {
    if s.alternate {
        return Rest::Running;
    }
    if still >= STILL && prompt.is_some_and(|p| !p.is_empty() && prompt_of(s) == p) {
        return Rest::Finished;
    }
    if still >= STILL_LONG && open_line(s).is_some_and(|l| l.width() <= PROMPT_MAX) {
        return Rest::Maybe;
    }
    Rest::Running
}

/// False for what a terminal sends by itself, and for the wheel and mouse
/// movement.
pub fn typed_by_person(data: &[u8]) -> bool {
    static SENT: LazyLock<BytesRegex> =
        LazyLock::new(|| BytesRegex::new(REPLIES).expect("a valid pattern"));
    !SENT.is_match(data)
}

/// tmux's name for a key such as `enter`, `ctrl+c`, `alt+b` or `f5`.
pub fn key_name(key: &str) -> Result<String, String> {
    let lower = key.to_ascii_lowercase();
    let named = match lower.as_str() {
        "enter" => "Enter",
        "tab" => "Tab",
        "shift+tab" => "BTab",
        "esc" | "escape" => "Escape",
        "space" => "Space",
        "backspace" => "BSpace",
        "delete" => "DC",
        "up" => "Up",
        "down" => "Down",
        "left" => "Left",
        "right" => "Right",
        "pageup" => "PPage",
        "pagedown" => "NPage",
        "home" => "Home",
        "end" => "End",
        _ => "",
    };
    if !named.is_empty() {
        return Ok(named.into());
    }
    if (1..=12).any(|n| lower == format!("f{n}")) {
        return Ok(lower.to_ascii_uppercase());
    }
    // One character; not `;`, which would end tmux's command.
    let one = |s: &str| {
        let mut chars = s.chars();
        let c = chars.next().filter(|c| c.is_ascii_graphic() && *c != ';');
        c.filter(|_| chars.next().is_none())
    };
    if let Some(c) = lower.strip_prefix("ctrl+").and_then(one) {
        if c.is_ascii_lowercase() || "@[]\\^_".contains(c) {
            return Ok(format!("C-{c}"));
        }
    }
    // Its case counts, so from `key`.
    if let Some(c) = lower.starts_with("alt+").then(|| &key[4..]).and_then(one) {
        return Ok(format!("M-{c}"));
    }
    Err(format!(
        "\"{key}\" is no key here. Use enter, tab, shift+tab, esc, space, backspace, delete, up, \
         down, left, right, pageup, pagedown, home, end, f1 to f12, or ctrl+ or alt+ a character."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAID: Duration = Duration::from_secs(1);
    const LONG: Duration = Duration::from_secs(5);

    /// A screen showing `text`, the cursor right after it.
    fn after(text: &str) -> TermScreen {
        let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        let last = lines.last().unwrap();
        let (cursor_x, cursor_y) = (last.chars().count() as u32, lines.len() as u32 - 1);
        for l in &mut lines {
            *l = l.trim_end().to_string();
        }
        lines.resize(24, String::new());
        TermScreen {
            lines,
            cursor_x,
            cursor_y,
            cols: 200,
            rows: 24,
            ..Default::default()
        }
    }

    #[test]
    fn secret_prompts() {
        for t in [
            "[sudo] password for sam: ",
            "sam@host's password: ",
            "$ su\nPassword:",
            "Enter passphrase for key '/x': ",
            "Enter PIN for authenticator: ",
            "Verification code: ",
            "(current) UNIX password: ",
            "[sudo] password for sam: ****",
            "[sudo: authenticate] Password: ",
            "Password for 'https://sam@example.com': ",
        ] {
            assert!(asks_secret(&after(t)), "{t}");
        }
    }

    #[test]
    fn not_secret_prompts() {
        for t in [
            "Reset your password: done\n",
            "$ echo password:",
            "sam@box:~# passwd --help password:",
            "~ ❯ password:",
            "Password accepted",
            "Shopping list: ",
            "",
        ] {
            assert!(!asks_secret(&after(t)), "{t}");
        }
        let mut middle = after("Password: ");
        middle.cursor_x = 3;
        assert!(!asks_secret(&middle));
        let full = TermScreen {
            alternate: true,
            ..after("Password: ")
        };
        assert!(!asks_secret(&full));
    }

    #[test]
    fn a_command_asks_inside_a_full_screen_program() {
        // A remote tmux: its panes are on the alternate screen.
        let full = |t: &str| TermScreen {
            alternate: true,
            ..after(t)
        };
        for t in [
            "$ sudo dnf up\n[sudo] password for sam: ",
            "[sudo] password for sam: ***",
            "sam@box's password: ",
            "Enter passphrase for key '/home/sam/.ssh/id_ed25519': ",
        ] {
            assert!(asks_secret(&full(t)), "{t}");
        }
        for t in [
            "password: ",
            "db_password:",
            "# [sudo] password for sam: no",
        ] {
            assert!(!asks_secret(&full(t)), "{t}");
        }
    }

    #[test]
    fn a_git_branch_ends_a_prompt() {
        for t in ["➜  x git:(main) ", "➜  x git:(feat/a) ✗ "] {
            assert!(like_a_prompt(&after(t)), "{t}");
        }
        for t in ["Continue (y/n) ", "3 tests ✗ "] {
            assert!(!like_a_prompt(&after(t)), "{t}");
        }
    }

    #[test]
    fn finished() {
        let is = |now: &str, before: Option<&str>, still| {
            let before = before.map(|b| prompt_of(&after(b)));
            rest(&after(now), before.as_deref(), still)
        };
        assert_eq!(is("$ ls\nx\n$ ", Some("$ "), SAID), Rest::Finished);
        assert_eq!(is("12:03 ~ $ ", Some("12:01 ~ $ "), SAID), Rest::Finished);
        assert_eq!(is("[10] $ ", Some("[9] $ "), SAID), Rest::Finished);
        assert_eq!(is("$ ls\nx\n$ ", Some("$ "), Duration::ZERO), Rest::Running);
        assert_eq!(is("~/src $ ", Some("~ $ "), LONG), Rest::Maybe);
        assert_eq!(is("~/src $ ", Some("~ $ "), SAID), Rest::Running);
        assert_eq!(is("Continue? [Y/n] ", Some("~ $ "), LONG), Rest::Maybe);
        assert_eq!(is("built\n", Some("~ $ "), LONG * 9), Rest::Running);
        assert_eq!(is("$ ", None, LONG), Rest::Maybe);
        // A program that reads line by line shows no prompt at all.
        assert_eq!(is("hi\n", Some(""), LONG), Rest::Running);
        assert_eq!(is(&"x".repeat(121), Some("$ "), LONG), Rest::Running);
        let full = TermScreen {
            alternate: true,
            ..after("$ ")
        };
        assert_eq!(rest(&full, Some("$"), LONG), Rest::Running);
    }

    #[test]
    fn a_prompt_ends_at_the_cursor() {
        // A right-hand prompt after the cursor; a wide character before it.
        let mut s = after("~ $                    14:02");
        s.cursor_x = 4;
        assert_eq!(prompt_of(&s), "~ $");
        let mut s = after("🙂 $ ls");
        s.cursor_x = 5;
        assert_eq!(prompt_of(&s), "🙂 $");
        s.cursor_y = 99;
        assert_eq!(prompt_of(&s), "");
    }

    #[test]
    fn terminal_replies_are_not_typing() {
        for d in [
            "",
            "\x1b[I",
            "\x1b[O",
            "\x1b[?62;4c",
            "\x1b[>0;276;0c",
            "\x1b[0n",
            "\x1b[12;40R",
            "\x1b[8;50;200t",
            "\x1b[?1u",
            "\x1b]11;rgb:0000/0000/0000\x07",
            "\x1b]11;rgb:0000/0000/0000\x1b\\",
            "\x1bP>|xterm.js(5.5.0)\x1b\\",
            "\x1b[?2026;2$y",
            "\x1b[<35;10;5M",
            "\x1b[<64;10;5M",
            "\x1b[<65;10;5M",
            "\x1b[I\x1b[<35;10;5M\x1b[<35;11;5M",
        ] {
            assert!(!typed_by_person(d.as_bytes()), "{d:?}");
        }
        assert!(
            !typed_by_person(b"\x1b[M\x43\xe1\x21"),
            "old mouse movement"
        );
    }

    #[test]
    fn typing_is_typing() {
        for d in [
            "a",
            "\r",
            "\x03",
            "\x1b",
            "\x1b[A",
            "\x1bOA",
            "\x1b[200~x\x1b[201~",
            "\x1b[<0;10;5M",
            "\x1b[Ia",
        ] {
            assert!(typed_by_person(d.as_bytes()), "{d:?}");
        }
        assert!(typed_by_person(b"\x1b[M\x20\x21\x21"), "old mouse click");
    }

    #[test]
    fn what_ends_like_a_prompt() {
        for t in ["$ ", "root@vm:~# ", "sam@mac ~ % ", "~ ❯ ", "mysql> "] {
            assert!(like_a_prompt(&after(t)), "{t}");
        }
        for t in ["", "Done.", " 50%", "Continue? [y/N] ", "$ echo hi"] {
            assert!(!like_a_prompt(&after(t)), "{t}");
        }
        let mut s = after("$ ");
        s.alternate = true;
        assert!(!like_a_prompt(&s));
    }

    #[test]
    fn key_names() {
        for (key, name) in [
            ("enter", "Enter"),
            ("Enter", "Enter"),
            ("tab", "Tab"),
            ("shift+tab", "BTab"),
            ("esc", "Escape"),
            ("backspace", "BSpace"),
            ("delete", "DC"),
            ("up", "Up"),
            ("left", "Left"),
            ("pageup", "PPage"),
            ("pagedown", "NPage"),
            ("home", "Home"),
            ("end", "End"),
            ("f1", "F1"),
            ("f12", "F12"),
            ("ctrl+c", "C-c"),
            ("ctrl+C", "C-c"),
            ("ctrl+]", "C-]"),
            ("alt+b", "M-b"),
            ("alt+B", "M-B"),
        ] {
            assert_eq!(key_name(key).as_deref(), Ok(name), "{key}");
        }
        for bad in [
            "",
            "f0",
            "f13",
            "f01",
            "ctrl+",
            "kill-server",
            "ctrl+;x",
            "ctrl+;",
            "alt+;",
            "alt+é",
            "-t",
            "ctrl+alt+x",
        ] {
            assert!(key_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hidden_typing_is_seen() {
        let (mut main, mut sub) = (0, 0);
        let mut name = [0 as libc::c_char; 128];
        // SAFETY: valid out-pointers, and `name` is longer than any tty's name.
        let tty = unsafe {
            let null = std::ptr::null_mut();
            assert_eq!(
                libc::openpty(&mut main, &mut sub, null, null.cast(), null.cast()),
                0
            );
            assert_eq!(libc::ttyname_r(sub, name.as_mut_ptr(), name.len()), 0);
            std::ffi::CStr::from_ptr(name.as_ptr()).to_str().unwrap()
        };
        let set = |hidden: bool, lines: bool| {
            // SAFETY: `sub` is an open terminal.
            unsafe {
                let mut t: libc::termios = std::mem::zeroed();
                assert_eq!(libc::tcgetattr(sub, &mut t), 0);
                let mut flag =
                    |f: libc::tcflag_t, on: bool| if on { t.c_lflag |= f } else { t.c_lflag &= !f };
                flag(libc::ECHO, !hidden);
                flag(libc::ICANON, lines);
                assert_eq!(libc::tcsetattr(sub, libc::TCSANOW, &t), 0);
            }
        };
        set(false, true);
        assert!(!typing_hidden(tty));
        set(true, true);
        assert!(typing_hidden(tty));
        set(true, false);
        assert!(!typing_hidden(tty), "a shell's line editor");
        assert!(!typing_hidden("/dev/nope"));
        // SAFETY: opened above.
        unsafe { (libc::close(main), libc::close(sub)) };
    }
}
