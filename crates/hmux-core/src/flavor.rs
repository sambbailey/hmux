//! Build flavours: the everyday **prod** app and a side-by-side **dev** app.
//!
//! The flavour is chosen at compile time by the app crate (cargo feature
//! `dev` on `src-tauri`); hmux-core stays flavour-agnostic so both are tested
//! in one `cargo test`. The two flavours never share state: each has its own
//! data dir (store, settings, hook socket, spool) and its own tmux server.

/// Bundle identifier of the prod app. Also the hook's relaunch target when
/// an agent's env has no `HMUX_APP_ID` (agents started by older builds).
pub const PROD_APP_ID: &str = "com.hmux.app";
/// Bundle identifier of the dev app.
pub const DEV_APP_ID: &str = "com.hmux.app.dev";
/// Bundle identifier of the QA app: a third copy, so a tester can run it
/// next to prod and dev (the app allows one running copy per bundle id).
pub const QA_APP_ID: &str = "com.hmux.app.qa";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Prod,
    Dev,
    Qa,
}

impl Flavor {
    /// `"prod"` / `"dev"` (UI, logs).
    pub fn as_str(self) -> &'static str {
        match self {
            Flavor::Prod => "prod",
            Flavor::Dev => "dev",
            Flavor::Qa => "qa",
        }
    }

    /// App name shown to the user (bundle name, window title, dialogs).
    pub fn product_name(self) -> &'static str {
        match self {
            Flavor::Prod => "hmux",
            Flavor::Dev => "hmux Dev",
            Flavor::Qa => "hmux QA",
        }
    }

    /// macOS bundle identifier; injected into agents as `HMUX_APP_ID` so the
    /// hook relaunches the app that owns the agent.
    pub fn app_id(self) -> &'static str {
        match self {
            Flavor::Prod => PROD_APP_ID,
            Flavor::Dev => DEV_APP_ID,
            Flavor::Qa => QA_APP_ID,
        }
    }

    /// Directory name under the platform data dir.
    pub fn data_dir_name(self) -> &'static str {
        match self {
            Flavor::Prod => "hmux",
            Flavor::Dev => "hmux-dev",
            Flavor::Qa => "hmux-qa",
        }
    }

    /// Default tmux socket name (`tmux -L <name>`).
    pub fn tmux_socket(self) -> &'static str {
        match self {
            Flavor::Prod => "hmux",
            Flavor::Dev => "hmux-dev",
            Flavor::Qa => "hmux-qa",
        }
    }

    /// Whether the app installs/repairs its hooks in Claude Code's settings.
    /// Dev and QA never do: they rely on prod's installed hook, which routes
    /// by the agent's `HMUX_SOCKET`/`HMUX_SPOOL`, so it reaches the right app.
    pub fn manages_hooks(self) -> bool {
        self == Flavor::Prod
    }

    /// Whether the Agmen/Mavvy → hmux data-dir and tmux-socket migrations
    /// run. Never in dev: they would move prod's (or legacy) live state.
    pub fn runs_legacy_migration(self) -> bool {
        self == Flavor::Prod
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qa_is_isolated_from_prod_and_dev() {
        let f = Flavor::Qa;
        assert_eq!(f.as_str(), "qa");
        assert_eq!(f.product_name(), "hmux QA");
        assert_eq!(f.app_id(), "com.hmux.app.qa");
        assert_eq!(f.data_dir_name(), "hmux-qa");
        assert_eq!(f.tmux_socket(), "hmux-qa");
        assert!(!f.manages_hooks(), "never writes Claude Code's config");
        assert!(!f.runs_legacy_migration());
        for other in [Flavor::Prod, Flavor::Dev] {
            assert_ne!(f.app_id(), other.app_id());
            assert_ne!(f.data_dir_name(), other.data_dir_name());
            assert_ne!(f.tmux_socket(), other.tmux_socket());
            assert_ne!(f.product_name(), other.product_name());
        }
    }

    #[test]
    fn prod_is_todays_behaviour() {
        let f = Flavor::Prod;
        assert_eq!(f.as_str(), "prod");
        assert_eq!(f.product_name(), "hmux");
        assert_eq!(f.app_id(), "com.hmux.app");
        assert_eq!(f.data_dir_name(), "hmux");
        assert_eq!(f.tmux_socket(), "hmux");
        assert!(f.manages_hooks());
        assert!(f.runs_legacy_migration());
    }

    #[test]
    fn dev_is_isolated_from_prod() {
        let f = Flavor::Dev;
        assert_eq!(f.as_str(), "dev");
        assert_eq!(f.product_name(), "hmux Dev");
        assert_eq!(f.app_id(), "com.hmux.app.dev");
        assert_eq!(f.data_dir_name(), "hmux-dev");
        assert_eq!(f.tmux_socket(), "hmux-dev");
        assert!(!f.manages_hooks());
        assert!(!f.runs_legacy_migration());
        for (d, p) in [
            (f.app_id(), Flavor::Prod.app_id()),
            (f.data_dir_name(), Flavor::Prod.data_dir_name()),
            (f.tmux_socket(), Flavor::Prod.tmux_socket()),
        ] {
            assert_ne!(d, p);
        }
    }
}
