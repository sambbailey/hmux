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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    Prod,
    Dev,
}

impl Flavor {
    /// `"prod"` / `"dev"` (UI, logs).
    pub fn as_str(self) -> &'static str {
        match self {
            Flavor::Prod => "prod",
            Flavor::Dev => "dev",
        }
    }

    /// App name shown to the user (bundle name, window title, dialogs).
    pub fn product_name(self) -> &'static str {
        match self {
            Flavor::Prod => "hmux",
            Flavor::Dev => "hmux Dev",
        }
    }

    /// macOS bundle identifier; injected into agents as `HMUX_APP_ID` so the
    /// hook relaunches the app that owns the agent.
    pub fn app_id(self) -> &'static str {
        match self {
            Flavor::Prod => PROD_APP_ID,
            Flavor::Dev => DEV_APP_ID,
        }
    }

    /// Directory name under the platform data dir.
    pub fn data_dir_name(self) -> &'static str {
        match self {
            Flavor::Prod => "hmux",
            Flavor::Dev => "hmux-dev",
        }
    }

    /// Default tmux socket name (`tmux -L <name>`).
    pub fn tmux_socket(self) -> &'static str {
        match self {
            Flavor::Prod => "hmux",
            Flavor::Dev => "hmux-dev",
        }
    }

    /// Whether the app installs/repairs its hooks in Claude Code's settings.
    /// Dev never does: it relies on prod's installed hook, which routes by
    /// the agent's `HMUX_SOCKET`/`HMUX_SPOOL`, so it reaches the dev app.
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
