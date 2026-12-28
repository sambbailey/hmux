//! `phones.json`: the phones this server alerts, and what each knows already.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// What a phone says of itself.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewPhone {
    pub phone_id: String,
    pub name: String,
    pub token: String,
    pub sandbox: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Phone {
    pub name: String,
    /// Its address at Apple. Never logged, never sent to a client.
    pub token: String,
    /// The token is one of Apple's development server.
    pub sandbox: bool,
    /// Keys of the open questions its owner was alerted about or has seen.
    #[serde(default)]
    pub told: BTreeSet<String>,
    #[serde(default)]
    pub last_alert_ms: Option<u64>,
    /// Why the last alert did not go out.
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Book {
    pub on: bool,
    /// By the id a phone gives itself.
    pub phones: BTreeMap<String, Phone>,
    /// Phones the owner removed: they register again at every start.
    pub removed: BTreeSet<String>,
}

impl Default for Book {
    fn default() -> Book {
        Book {
            on: true,
            phones: BTreeMap::new(),
            removed: BTreeSet::new(),
        }
    }
}

impl Book {
    /// A file that cannot be read as one is kept beside it, as `.bad`.
    pub fn load(file: &Path) -> Book {
        let Ok(text) = std::fs::read(file) else {
            return Book::default();
        };
        serde_json::from_slice(&text).unwrap_or_else(|_| {
            crate::eventlog::log("phones.json cannot be read: starting without phones");
            let _ = std::fs::rename(file, file.with_extension("json.bad"));
            Book::default()
        })
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        write_private(file, &serde_json::to_vec_pretty(self)?)
    }

    /// `false`: the owner removed this phone. It registers with the app open,
    /// so its owner sees what is `open` now.
    pub fn register(&mut self, p: NewPhone, open: &BTreeSet<String>) -> bool {
        if self.removed.contains(&p.phone_id) {
            return false;
        }
        self.phones
            .retain(|id, o| *id == p.phone_id || o.token != p.token);
        let old = self.phones.remove(&p.phone_id);
        let p_token = p.token.clone();
        let mut told = open.clone();
        if let Some(o) = &old {
            told.extend(o.told.iter().cloned());
        }
        let kept = Phone {
            name: p.name,
            token: p.token,
            sandbox: p.sandbox,
            told,
            last_alert_ms: old.as_ref().and_then(|o| o.last_alert_ms),
            // Whatever was wrong may have been the old token.
            error: old.filter(|o| o.token == p_token).and_then(|o| o.error),
        };
        self.phones.insert(p.phone_id, kept);
        true
    }

    pub fn sync(&mut self, on: bool, removed: impl IntoIterator<Item = String>) {
        self.on = on;
        for id in removed {
            self.phones.remove(&id);
            self.removed.insert(id);
        }
    }
}

/// Only this account can read it. Written beside and renamed over, so a
/// reader never sees half a file.
pub fn write_private(file: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let tmp = file.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(body)?;
    f.sync_all()?;
    std::fs::rename(&tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(k: &[&str]) -> BTreeSet<String> {
        k.iter().map(|k| k.to_string()).collect()
    }

    fn phone(id: &str, token: &str) -> NewPhone {
        NewPhone {
            phone_id: id.into(),
            name: "iPhone".into(),
            token: token.into(),
            sandbox: true,
        }
    }

    #[test]
    fn registering_marks_what_is_open_as_told() {
        let mut b = Book::default();
        assert!(b.register(phone("a", "0a"), &keys(&["k1", "k2"])));
        assert_eq!(b.phones["a"].told, keys(&["k1", "k2"]));
    }

    #[test]
    fn registering_again_updates_the_token_and_keeps_one_entry() {
        let mut b = Book::default();
        b.register(phone("a", "0a"), &keys(&["k1"]));
        b.phones.get_mut("a").unwrap().last_alert_ms = Some(7);
        b.register(phone("a", "0b"), &keys(&["k2"]));
        assert_eq!(b.phones.len(), 1);
        let p = &b.phones["a"];
        assert_eq!((p.token.as_str(), p.last_alert_ms), ("0b", Some(7)));
        // After a restart not every question is back yet.
        assert_eq!(p.told, keys(&["k1", "k2"]));
    }

    /// iOS gives an app installed anew the same token at times.
    #[test]
    fn a_token_belongs_to_one_phone() {
        let mut b = Book::default();
        b.register(phone("a", "0a"), &keys(&[]));
        b.register(phone("b", "0a"), &keys(&[]));
        assert_eq!(b.phones.keys().collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn a_removed_phone_stays_removed() {
        let mut b = Book::default();
        b.register(phone("a", "0a"), &keys(&[]));
        b.sync(true, ["a".to_string()]);
        assert!(b.phones.is_empty());
        assert!(!b.register(phone("a", "0a"), &keys(&[])));
        assert!(b.phones.is_empty());
        assert!(b.register(phone("b", "0b"), &keys(&[])));
    }

    #[test]
    fn sync_adds_to_the_removed_list_and_never_shortens_it() {
        let mut b = Book::default();
        b.sync(true, ["a".to_string()]);
        b.sync(false, ["b".to_string()]);
        b.sync(false, []);
        assert_eq!(b.removed, keys(&["a", "b"]));
        assert!(!b.on);
    }

    #[test]
    fn phones_survive_a_reload_and_the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("phones.json");
        assert!(Book::load(&f).on, "alerts are on until switched off");
        let mut b = Book::default();
        b.register(phone("a", "0a"), &keys(&["k1"]));
        b.sync(false, ["z".to_string()]);
        b.save(&f).unwrap();
        assert_eq!(Book::load(&f), b);
        let mode = std::fs::metadata(&f).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_broken_file_starts_empty_and_is_kept_aside() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("phones.json");
        std::fs::write(&f, "{ not json").unwrap();
        assert_eq!(Book::load(&f), Book::default());
        let bad = std::fs::read_to_string(d.path().join("phones.json.bad")).unwrap();
        assert_eq!(bad, "{ not json");
    }
}
