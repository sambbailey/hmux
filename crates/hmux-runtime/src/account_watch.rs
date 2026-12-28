//! Notices a Claude account change from `~/.claude.json`, which Claude Code
//! rewrites on login: a `/login` in a terminal tab gives hmux no window focus to
//! check on, and one made while hmux was closed is only seen by comparing with the
//! account it last saw. hmux reads who is logged in, never credentials.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::acp_runtime::auth::Who;
use crate::eventlog;

/// The logged-in account, as Claude Code's config names it.
#[derive(Debug, Clone, PartialEq)]
struct Account {
    /// Account and organization ids: one login can have several organizations, each
    /// with its own limits.
    id: String,
    who: Who,
}

/// `None` when logged out, or the file is missing or unreadable.
fn read_account(config: &Path) -> Option<Account> {
    let v: Value = serde_json::from_slice(&std::fs::read(config).ok()?).ok()?;
    let field = |k: &str| v["oauthAccount"][k].as_str().map(str::to_string);
    let account = field("accountUuid")?;
    let org = field("organizationUuid");
    Some(Account {
        id: format!("{account}/{}", org.as_deref().unwrap_or("")),
        who: (true, field("emailAddress"), org),
    })
}

/// Claude Code's config file: in `CLAUDE_CONFIG_DIR` if set, else the home folder.
pub fn default_config() -> Option<PathBuf> {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .map(|d| d.join(".claude.json"))
}

fn saved_path(data_dir: &Path) -> PathBuf {
    data_dir.join("claude-account")
}

/// The account hmux last saw, as of the last run.
pub fn saved_account(data_dir: &Path) -> Option<String> {
    std::fs::read_to_string(saved_path(data_dir)).ok()
}

pub struct AccountWatch {
    config: PathBuf,
    /// Keeps the last account's ids across restarts.
    saved: PathBuf,
    last: Option<String>,
    read_at: Option<SystemTime>,
}

impl AccountWatch {
    pub fn new(config: PathBuf, data_dir: &Path) -> AccountWatch {
        AccountWatch {
            last: saved_account(data_dir),
            config,
            saved: saved_path(data_dir),
            read_at: None,
        }
    }

    /// The last account seen.
    pub fn account(&self) -> Option<&str> {
        self.last.as_deref()
    }

    /// The new account, once, when it differs from the last one seen. Being logged
    /// out is no change: the next login is compared with the account before it.
    pub fn check(&mut self) -> Option<Who> {
        let modified = std::fs::metadata(&self.config).ok()?.modified().ok()?;
        if self.read_at == Some(modified) {
            return None;
        }
        let now = read_account(&self.config);
        self.read_at = Some(modified);
        let now = now?;
        if self.last.as_ref() == Some(&now.id) {
            return None;
        }
        if let Err(e) = hmux_core::atomic::write(&self.saved, now.id.as_bytes()) {
            eventlog::log(format!("Claude account not saved: {e:#}"));
        }
        let first = self.last.replace(now.id).is_none();
        (!first).then_some(now.who)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fx {
        dir: tempfile::TempDir,
        writes: u64,
    }

    impl Fx {
        fn new() -> Fx {
            Fx {
                dir: tempfile::tempdir().unwrap(),
                writes: 0,
            }
        }
        fn config(&self) -> PathBuf {
            self.dir.path().join(".claude.json")
        }
        fn write(&mut self, text: &str) {
            std::fs::write(self.config(), text).unwrap();
            // Two writes in one test can share a timestamp.
            self.writes += 1;
            let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(self.writes);
            let f = std::fs::File::options().write(true).open(self.config());
            f.unwrap().set_modified(at).unwrap();
        }
        fn login(&mut self, account: &str, org: &str) {
            self.write(&format!(
                r#"{{"oauthAccount":{{"accountUuid":"{account}","organizationUuid":"{org}","emailAddress":"{account}@x.com"}}}}"#
            ));
        }
        fn watch(&self) -> AccountWatch {
            AccountWatch::new(self.config(), self.dir.path())
        }
    }

    fn who(account: &str, org: &str) -> Option<Who> {
        Some((true, Some(format!("{account}@x.com")), Some(org.into())))
    }

    #[test]
    fn a_new_account_or_organization_is_reported_once() {
        let mut f = Fx::new();
        f.login("a", "o1");
        let mut w = f.watch();
        assert_eq!(w.check(), None, "the first one seen");
        f.login("b", "o2");
        assert_eq!(w.check(), who("b", "o2"));
        assert_eq!(w.check(), None);
        f.login("b", "o2");
        assert_eq!(w.check(), None, "rewritten, same account");
        f.login("b", "o3");
        assert_eq!(w.check(), who("b", "o3"));
    }

    #[test]
    fn a_change_while_hmux_was_closed_is_reported() {
        let mut f = Fx::new();
        f.login("a", "o1");
        f.watch().check();
        assert_eq!(f.watch().check(), None);
        f.login("b", "o2");
        assert_eq!(f.watch().check(), who("b", "o2"));
    }

    #[test]
    fn logged_out_or_unreadable_is_no_change() {
        let mut f = Fx::new();
        let mut w = f.watch();
        assert_eq!(w.check(), None, "no file");
        f.login("a", "o1");
        w.check();
        f.write("{}");
        assert_eq!(w.check(), None);
        f.write("{\"oauth");
        assert_eq!(w.check(), None);
        f.login("a", "o1");
        assert_eq!(w.check(), None, "the same account is back");
        f.write("{}");
        w.check();
        f.login("b", "o2");
        assert_eq!(w.check(), who("b", "o2"));
    }
}
