//! Debug builds only: lets a script set the app up and drive it in the iOS
//! Simulator, where nothing can type or tap from outside. Does nothing unless
//! its environment variables are set.

use hmux_remotes::remotes::{RemoteInput, Remotes};
use tauri::{App, Manager};

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// `HMUX_PHONE_SSH_PORT`: an sshd of the test's own.
pub fn ssh_port() -> Option<u16> {
    var("HMUX_PHONE_SSH_PORT")?.parse().ok()
}

/// `HMUX_PHONE_QUIET_ALERTS`: alerts that iOS allows without asking.
#[cfg(target_os = "ios")]
pub fn quiet_alerts() -> bool {
    var("HMUX_PHONE_QUIET_ALERTS").is_some()
}

pub fn prepare(app: &App, remotes: &Remotes, public_key: &str) {
    if let Some(f) = var("HMUX_PHONE_KEY_FILE") {
        let _ = std::fs::write(f, public_key);
    }
    add(remotes);
    // `HMUX_PHONE_EVAL`: a script for the page, once it has loaded.
    if let (Some(js), Some(w)) = (var("HMUX_PHONE_EVAL"), app.get_webview_window("main")) {
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(4));
            let _ = w.eval(js);
        });
    }
}

/// `HMUX_PHONE_REMOTE`: `user@host:port`, with its token in `HMUX_PHONE_TOKEN_FILE`.
fn add(remotes: &Remotes) -> Option<()> {
    let at = var("HMUX_PHONE_REMOTE")?;
    let token = std::fs::read_to_string(var("HMUX_PHONE_TOKEN_FILE")?).ok()?;
    let (user, rest) = at.split_once('@')?;
    let (host, port) = rest.split_once(':')?;
    let input = RemoteInput {
        name: "MacBook".into(),
        ssh_host: host.into(),
        ssh_user: Some(user.into()),
        daemon_port: port.parse().ok()?,
        claude_here: None,
    };
    remotes.add(&input, &token).ok().map(|_| ())
}
