//! `hmux full-run -- <cmd…>`: wait for a turn in the machine's full-test-run
//! queue, run the command, give the turn back. Exits with the command's code.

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
    let env = turn.env();
    if env.is_empty() {
        command
            .env_remove(full_run::HELD_ENV)
            .env_remove(full_run::SLOT_ENV);
    }
    command.envs(env);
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
    let inherited = full_run::inherited();
    let (limit, note) = full_run::limit();
    if let Some(note) = note {
        eprintln!("hmux: {note}");
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let what = format!("{command} in {}", cwd.display());
    let taken = full_run::try_take(&path, limit, &what, inherited.as_ref()).and_then(|t| match t {
        Some(t) => Ok(Some(t)),
        None => {
            let others: Vec<String> = (1..=limit)
                .filter_map(|n| full_run::holder(&full_run::slot_path(&path, n)))
                .map(|(_, what)| what)
                .collect();
            let others = others.join("; ");
            eprintln!("hmux: waiting for another full run to finish: {others}");
            full_run::wait(
                &path,
                || full_run::limit().0,
                &what,
                inherited.as_ref(),
                || true,
            )
        }
    });
    let slot = match taken {
        Ok(t) => t.unwrap_or_else(Slot::unqueued),
        Err(e) => {
            eprintln!("hmux: full-run queue unusable, running anyway: {e}");
            Slot::unqueued()
        }
    };
    trim_cache(&slot);
    slot
}

/// Clear this turn's check cache when it is over the cap (see `check_cache`).
fn trim_cache(slot: &Slot) {
    use hmux_core::check_cache;
    let Some(root) = check_cache::real_root() else {
        return;
    };
    let cap = check_cache::CAP_GB * hmux_core::disk::GB;
    if let Some(freed) = check_cache::trim(slot, &root, cap) {
        eprintln!(
            "hmux: cleared the check cache of slot {}: {:.1} GB, over the {} GB cap",
            slot.number(),
            freed as f64 / hmux_core::disk::GB as f64,
            check_cache::CAP_GB
        );
    }
}
