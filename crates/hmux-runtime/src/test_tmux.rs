//! What tests with a real tmux server share.

use std::time::{Duration, Instant};

use hmux_core::tmux::{is_tmux_process, Tmux};

/// End the server and wait for its process to go: `kill-server` returns first, and
/// a look or a start in between finds one that lives but does not answer.
pub(crate) fn kill_and_wait(tmux: &Tmux) {
    let pid = tmux.server_id().unwrap().map(|s| s.pid);
    tmux.kill_server().unwrap();
    let end = Instant::now() + Duration::from_secs(60);
    while pid.is_some_and(is_tmux_process) {
        assert!(Instant::now() < end, "the server did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}
