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

    /// Localhost port reserved for the flavour's hmux daemon, so prod, dev and
    /// QA servers can run side by side. The remote-daemon default stays 7777
    /// (`hmux-daemon`'s `DEFAULT_PORT`).
    pub fn server_port(self) -> u16 {
        match self {
            Flavor::Prod => 47600,
            Flavor::Dev => 47601,
            Flavor::Qa => 47602,
        }
    }

    /// Shortest time between automatic plan-usage checks. All flavours share
    /// one Claude login, and its usage endpoint answers 429 when asked too
    /// often: dev and QA hold back so prod's checks get through.
    pub fn usage_min_interval_ms(self) -> u64 {
        match self {
            Flavor::Prod => 0,
            Flavor::Dev | Flavor::Qa => 30 * 60_000,
        }
    }

    /// launchd label of the flavour's daemon agent: `<app id>.server`.
    pub fn server_label(self) -> String {
        format!("{}.server", self.app_id())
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

    #[test]
    fn each_flavour_has_its_own_server_port_and_label() {
        assert_eq!(Flavor::Prod.server_port(), 47600);
        assert_eq!(Flavor::Dev.server_port(), 47601);
        assert_eq!(Flavor::Qa.server_port(), 47602);
        assert_eq!(Flavor::Qa.server_label(), "com.hmux.app.qa.server");
        assert_eq!(Flavor::Prod.server_label(), "com.hmux.app.server");
        assert_eq!(Flavor::Dev.server_label(), "com.hmux.app.dev.server");
    }

    #[test]
    fn only_dev_and_qa_hold_back_usage_checks() {
        assert_eq!(Flavor::Prod.usage_min_interval_ms(), 0);
        assert_eq!(Flavor::Dev.usage_min_interval_ms(), 30 * 60_000);
        assert_eq!(Flavor::Qa.usage_min_interval_ms(), 30 * 60_000);
    }
}
