//! Is the user logged in to Cursor? Read from `cursor-agent status`; hmux
//! never handles the login itself and never keeps the account email.

use std::ffi::OsStr;
use std::path::Path;

use super::launch::find_cursor_agent;

/// What `cursor-agent status` said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStatus {
    LoggedIn,
    LoggedOut,
}

/// Parse `cursor-agent status` output (`✓ Logged in as <email>` or `Not logged in`).
/// The email is dropped here. Anything unrecognised counts as logged out.
pub fn parse_status(text: &str) -> AuthStatus {
    let logged_in = text.lines().any(|l| {
        let l = l.trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
        l.to_ascii_lowercase().starts_with("logged in")
    });
    if logged_in {
        AuthStatus::LoggedIn
    } else {
        AuthStatus::LoggedOut
    }
}

/// Run `cursor-agent status`. `Err` when it isn't installed or won't run.
pub fn status(path_env: Option<&OsStr>, home: Option<&Path>) -> Result<AuthStatus, String> {
    let bin = find_cursor_agent(path_env, home).ok_or("cursor-agent isn't installed")?;
    let mut cmd = std::process::Command::new(bin);
    cmd.arg("status");
    if let Some(p) = path_env {
        cmd.env("PATH", p);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("cursor-agent status: {e}"))?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok(parse_status(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_status_logged_in() {
        assert_eq!(
            parse_status("\n✓ Logged in as someone@example.com\n"),
            AuthStatus::LoggedIn
        );
    }

    #[test]
    fn parse_status_logged_out() {
        assert_eq!(parse_status("Not logged in\n"), AuthStatus::LoggedOut);
        assert_eq!(parse_status(""), AuthStatus::LoggedOut);
    }

    #[test]
    fn status_without_install_is_an_error() {
        assert!(status(
            Some(OsStr::new("/nonexistent")),
            Some(Path::new("/nowhere"))
        )
        .is_err());
    }
}
