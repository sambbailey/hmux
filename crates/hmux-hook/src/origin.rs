//! Which Claude Code process ran this hook (see [`HookMessage::origin`]).
//!
//! [`HookMessage::origin`]: hmux_core::hook_event::HookMessage::origin

use hmux_core::hook_event::Origin;

/// Longest ancestry walked (a process tree is never this deep in practice).
const MAX_DEPTH: usize = 64;

/// This hook's [`Origin`]: its first ancestor that is not a shell (Claude Code
/// may run hooks through `sh -c` or the user's shell), and that process's
/// ancestors. `None` when the process table can't be read.
pub fn current() -> Option<Origin> {
    resolve(std::process::id(), &proc_info)
}

/// [`current`] over `info(pid) -> (ppid, command name)`.
fn resolve(me: u32, info: &dyn Fn(u32) -> Option<(u32, String)>) -> Option<Origin> {
    let (mut pid, _) = info(me)?;
    // Skip the shells between this hook and Claude.
    for _ in 0..MAX_DEPTH {
        let (ppid, name) = info(pid)?;
        if !is_shell(&name) {
            break;
        }
        pid = ppid;
    }
    let claude_pid = pid;
    let mut ancestors = Vec::new();
    while ancestors.len() < MAX_DEPTH {
        let Some((ppid, _)) = info(pid) else { break };
        if ppid == 0 {
            break;
        }
        ancestors.push(ppid);
        pid = ppid;
    }
    Some(Origin {
        claude_pid,
        ancestors,
    })
}

fn is_shell(name: &str) -> bool {
    let base = name
        .rsplit('/')
        .next()
        .unwrap_or(name)
        .trim_start_matches('-');
    matches!(
        base,
        "sh" | "bash" | "zsh" | "dash" | "fish" | "ksh" | "mksh" | "csh" | "tcsh"
    )
}

/// The parent pid and command name of `pid`.
#[cfg(target_os = "macos")]
fn proc_info(pid: u32) -> Option<(u32, String)> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is a properly sized, writable proc_bsdinfo.
    let n = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDTBSDINFO,
            0,
            (&mut info as *mut libc::proc_bsdinfo).cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    let comm: Vec<u8> = info
        .pbi_comm
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    Some((info.pbi_ppid, String::from_utf8_lossy(&comm).into_owned()))
}

/// The parent pid and command name of `pid`.
#[cfg(target_os = "linux")]
fn proc_info(pid: u32) -> Option<(u32, String)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // `pid (comm) state ppid ...`; comm may itself contain parentheses.
    let (open, close) = (stat.find('(')?, stat.rfind(')')?);
    let name = stat.get(open + 1..close)?.to_string();
    let ppid = stat
        .get(close + 1..)?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some((ppid, name))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn proc_info(_pid: u32) -> Option<(u32, String)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// hook 10 ← sh 9 ← claude 8 ← zsh 7 ← claude 6 ← tmux 5 ← launchd 1.
    fn table(pid: u32) -> Option<(u32, String)> {
        let (ppid, name) = match pid {
            10 => (9, "hmux-hook"),
            9 => (8, "sh"),
            8 => (7, "2.1.3"),
            7 => (6, "/bin/zsh"),
            6 => (5, "claude"),
            5 => (1, "tmux"),
            1 => (0, "launchd"),
            _ => return None,
        };
        Some((ppid, name.to_string()))
    }

    #[test]
    fn the_origin_is_the_first_ancestor_that_is_not_a_shell() {
        let o = resolve(10, &table).unwrap();
        assert_eq!(
            o,
            Origin {
                claude_pid: 8,
                ancestors: vec![7, 6, 5, 1]
            }
        );
    }

    #[test]
    fn a_hook_run_directly_by_claude_has_claude_as_origin() {
        // claude 6 ran hook 11 with no shell in between.
        let t = |pid| {
            if pid == 11 {
                Some((6, "hmux-hook".to_string()))
            } else {
                table(pid)
            }
        };
        assert_eq!(
            resolve(11, &t).unwrap(),
            Origin {
                claude_pid: 6,
                ancestors: vec![5, 1]
            }
        );
    }

    #[test]
    fn login_shells_count_as_shells() {
        let t = |pid| match pid {
            12 => Some((13, "hmux-hook".to_string())),
            13 => Some((6, "-zsh".to_string())),
            p => table(p),
        };
        assert_eq!(resolve(12, &t).unwrap().claude_pid, 6);
    }

    #[test]
    fn an_unreadable_process_table_gives_no_origin() {
        assert_eq!(resolve(99, &table), None);
    }

    #[test]
    fn the_real_process_has_an_origin() {
        // Under `cargo test` the first non-shell ancestor is cargo (or similar).
        let o = current().expect("process table readable");
        assert_ne!(o.claude_pid, std::process::id());
    }
}
