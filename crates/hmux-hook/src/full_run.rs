//! `hmux full-run -- <cmd…>`: wait for the machine's one full-test-run turn,
//! run the command, give the turn back. Exits with the command's code.

use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};

use hmux_core::full_run::{self, Slot};

static CHILD: AtomicI32 = AtomicI32::new(0);

/// Pass a stop on to the command, and keep the turn until it is gone.
extern "C" fn forward(signal: libc::c_int) {
    let pid = CHILD.load(Ordering::SeqCst);
    if pid > 0 {
        // SAFETY: kill is async-signal-safe.
        unsafe { libc::kill(pid, signal) };
    }
}

pub fn main(args: &[String]) -> i32 {
    // How scripts ask whether this hmux has the command at all.
    if args == ["--supported"] {
        return 0;
    }
    let cmd = args.strip_prefix(&["--".to_string()]).unwrap_or(args);
    let Some((program, rest)) = cmd.split_first() else {
        eprintln!("hmux: usage: hmux full-run [--] <cmd…>");
        return 1;
    };
    let turn = turn(&cmd.join(" "));
    let mut command = Command::new(program);
    command.args(rest);
    if let Some(pid) = turn.holder_pid() {
        command.env(full_run::HELD_ENV, pid);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("hmux: could not run {program}: {e}");
            return 127;
        }
    };
    CHILD.store(child.id() as i32, Ordering::SeqCst);
    let handler = forward as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        // SAFETY: the handler only loads an atomic and calls kill.
        unsafe { libc::signal(signal, handler) };
    }
    match child.wait() {
        Ok(s) => s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0)),
        Err(e) => {
            eprintln!("hmux: lost the command: {e}");
            1
        }
    }
}

/// The turn, saying so first if it has to wait for one.
fn turn(command: &str) -> Slot {
    let path = full_run::default_path();
    let inherited = std::env::var(full_run::HELD_ENV).ok();
    let cwd = std::env::current_dir().unwrap_or_default();
    let what = format!("{command} in {}", cwd.display());
    let taken = full_run::try_take(&path, &what, inherited.as_deref()).and_then(|t| match t {
        Some(t) => Ok(Some(t)),
        None => {
            let other = full_run::holder(&path).map_or_else(String::new, |(_, w)| w);
            eprintln!("hmux: waiting for another full run to finish: {other}");
            full_run::wait(&path, &what, inherited.as_deref(), || true)
        }
    });
    match taken {
        Ok(t) => t.unwrap_or_else(Slot::unqueued),
        Err(e) => {
            eprintln!("hmux: full-run queue unusable, running anyway: {e}");
            Slot::unqueued()
        }
    }
}
