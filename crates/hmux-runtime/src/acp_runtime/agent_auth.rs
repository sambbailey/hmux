//! Whether the user is logged in to an agent's own command line. hmux never
//! handles the login itself and never keeps the account email.

/// What the command line's own status command said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStatus {
    LoggedIn,
    LoggedOut,
}

/// Parse a status line (`Logged in using ChatGPT` or `Not logged in`).
/// Anything unrecognised counts as logged out.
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
}
