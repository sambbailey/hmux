//! Linking copies the Mac's git name and email to a remote that has none. Real
//! repos: the Mac's and the devbox's clones of one project.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use super::identity::{Filled, Has, Identity};
use super::tests::{commit, git, host_for, linked, twin, TestHost, Twin};
use crate::api;
use crate::tickets::config::MergeStyle;
use crate::tickets::git as tgit;

/// Environment for git that is the same on every machine: no system or global
/// config but the one a test writes, no identity from the environment, and no
/// guessing of one from the user and host name. Holds a lock, because the
/// environment is the process's: only tests that need it take it.
struct Gitenv {
    _lock: MutexGuard<'static, ()>,
    saved: Vec<(&'static str, Option<OsString>)>,
    _dir: tempfile::TempDir,
}

static ENV: Mutex<()> = Mutex::new(());

impl Gitenv {
    /// `global` is the text of the user's `~/.gitconfig`.
    fn new(global: &str) -> Self {
        let lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("gitconfig");
        std::fs::write(&file, global).unwrap();
        let set = [
            ("GIT_CONFIG_GLOBAL", Some(file.into_os_string())),
            ("GIT_CONFIG_NOSYSTEM", Some("1".into())),
            ("GIT_CONFIG_COUNT", Some("1".into())),
            ("GIT_CONFIG_KEY_0", Some("user.useConfigOnly".into())),
            ("GIT_CONFIG_VALUE_0", Some("true".into())),
            ("GIT_AUTHOR_NAME", None),
            ("GIT_AUTHOR_EMAIL", None),
            ("GIT_COMMITTER_NAME", None),
            ("GIT_COMMITTER_EMAIL", None),
            ("EMAIL", None),
        ];
        let mut saved = Vec::new();
        for (k, v) in set {
            saved.push((k, std::env::var_os(k)));
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        Self {
            _lock: lock,
            saved,
            _dir: dir,
        }
    }

    /// No global identity: the usual machine of a new devbox.
    fn bare() -> Self {
        Self::new("")
    }
}

impl Drop for Gitenv {
    fn drop(&mut self) {
        for (k, v) in self.saved.drain(..) {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
}

/// `twin` gives both clones an identity; these take it away or change it.
fn forget(dir: &Path) {
    for key in ["user.name", "user.email"] {
        let _ = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["config", "--local", "--unset-all", key])
            .output();
    }
}

fn own(dir: &Path, key: &str) -> Option<String> {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["config", "--local", "--get", key])
        .output()
        .unwrap();
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn config_file(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(".git/config")).unwrap()
}

/// The Mac's clone has `name` and `email`; the devbox's has none of its own.
fn mac_has(t: &Twin, name: Option<&str>, email: Option<&str>) {
    forget(&t.mac);
    forget(&t.boxed);
    if let Some(n) = name {
        git(&t.mac, &["config", "user.name", n]);
    }
    if let Some(e) = email {
        git(&t.mac, &["config", "user.email", e]);
    }
}

/// What the page does after linking: ask the Mac, tell the remote.
fn copy(t: &Twin) -> Filled {
    let (mac, box_) = (host_for(&t.mac, true), host_for(&t.boxed, true));
    let mine = api::link_identity(&mac, ids(&mac)).unwrap();
    api::link_identity_fill(
        &box_,
        api::LinkIdentityFillArgs {
            workspace_id: box_.ws.clone(),
            name: mine.name,
            email: mine.email,
        },
    )
    .unwrap()
}

fn ids(h: &TestHost) -> api::WorkspaceIdArgs {
    api::WorkspaceIdArgs {
        workspace_id: h.ws.clone(),
    }
}

fn filled(name: Has, email: Has) -> Filled {
    Filled { name, email }
}

#[test]
fn a_remote_with_neither_gets_both_from_the_mac() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    assert_eq!(copy(&t), filled(Has::Copied, Has::Copied));
    assert_eq!(own(&t.boxed, "user.name").as_deref(), Some("Mac Person"));
    assert_eq!(
        own(&t.boxed, "user.email").as_deref(),
        Some("mac@example.com")
    );
    // Only the repo's own config: the Mac's stays as it was.
    assert_eq!(own(&t.mac, "user.name").as_deref(), Some("Mac Person"));
}

#[test]
fn a_remote_with_only_a_name_gets_the_email() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    git(&t.boxed, &["config", "user.name", "Box Person"]);
    assert_eq!(copy(&t), filled(Has::Had, Has::Copied));
    assert_eq!(own(&t.boxed, "user.name").as_deref(), Some("Box Person"));
    assert_eq!(
        own(&t.boxed, "user.email").as_deref(),
        Some("mac@example.com")
    );
}

#[test]
fn a_remote_with_only_an_email_gets_the_name() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    git(&t.boxed, &["config", "user.email", "box@example.com"]);
    assert_eq!(copy(&t), filled(Has::Copied, Has::Had));
    assert_eq!(own(&t.boxed, "user.name").as_deref(), Some("Mac Person"));
    assert_eq!(
        own(&t.boxed, "user.email").as_deref(),
        Some("box@example.com")
    );
}

#[test]
fn values_already_set_are_left_alone() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    git(&t.boxed, &["config", "user.name", "Box Person"]);
    git(&t.boxed, &["config", "user.email", "box@example.com"]);
    let before = config_file(&t.boxed);
    assert_eq!(copy(&t), filled(Has::Had, Has::Had));
    assert_eq!(config_file(&t.boxed), before);
}

#[test]
fn a_value_from_the_global_config_counts_as_set() {
    let _env = Gitenv::new("[user]\n\tname = Global Person\n\temail = global@example.com\n");
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    let before = config_file(&t.boxed);
    assert_eq!(copy(&t), filled(Has::Had, Has::Had));
    assert_eq!(config_file(&t.boxed), before);
    assert_eq!(own(&t.boxed, "user.name"), None);
}

#[test]
fn only_what_the_global_config_lacks_is_copied_and_never_into_it() {
    let _env = Gitenv::new("[user]\n\tname = Global Person\n");
    let global = std::env::var_os("GIT_CONFIG_GLOBAL")
        .map(PathBuf::from)
        .unwrap();
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    assert_eq!(copy(&t), filled(Has::Had, Has::Copied));
    assert_eq!(own(&t.boxed, "user.name"), None);
    assert_eq!(
        own(&t.boxed, "user.email").as_deref(),
        Some("mac@example.com")
    );
    assert_eq!(
        std::fs::read_to_string(global).unwrap(),
        "[user]\n\tname = Global Person\n"
    );
}

#[test]
fn the_mac_global_identity_is_what_gets_copied() {
    // The Mac usually has its identity in `~/.gitconfig`, not in the repo.
    let _env = Gitenv::new("[user]\n\tname = Global Person\n\temail = global@example.com\n");
    let t = twin();
    mac_has(&t, None, None);
    let mac = host_for(&t.mac, true);
    let got = api::link_identity(&mac, ids(&mac)).unwrap();
    assert_eq!(got.name.as_deref(), Some("Global Person"));
    assert_eq!(got.email.as_deref(), Some("global@example.com"));
}

#[test]
fn a_blank_value_counts_as_not_set() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    git(&t.boxed, &["config", "user.name", ""]);
    assert_eq!(copy(&t), filled(Has::Copied, Has::Copied));
    assert_eq!(own(&t.boxed, "user.name").as_deref(), Some("Mac Person"));
}

#[test]
fn a_mac_with_one_value_copies_it_and_reports_the_other() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, Some("Mac Person"), None);
    assert_eq!(copy(&t), filled(Has::Copied, Has::Missing));
    assert_eq!(own(&t.boxed, "user.name").as_deref(), Some("Mac Person"));
    assert_eq!(own(&t.boxed, "user.email"), None);
}

#[test]
fn a_mac_with_none_still_links_and_the_remote_says_what_is_missing() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, None, None);
    // The link works as it always did.
    let (mac, _) = linked(&t);
    assert!(super::link_of(&mac, &mac.ws).is_some());
    let before = config_file(&t.boxed);
    assert_eq!(copy(&t), filled(Has::Missing, Has::Missing));
    assert_eq!(config_file(&t.boxed), before);
    // One the remote has is still left alone.
    git(&t.boxed, &["config", "user.email", "box@example.com"]);
    assert_eq!(copy(&t), filled(Has::Missing, Has::Had));
}

#[test]
fn a_value_that_cannot_be_written_is_not_copied() {
    let _env = Gitenv::bare();
    let t = twin();
    forget(&t.boxed);
    let box_ = host_for(&t.boxed, true);
    let fill = |name: &str| {
        api::link_identity_fill(
            &box_,
            api::LinkIdentityFillArgs {
                workspace_id: box_.ws.clone(),
                name: Some(name.into()),
                email: None,
            },
        )
        .unwrap()
    };
    assert_eq!(fill("two\nlines").name, Has::Missing);
    assert_eq!(fill("   ").name, Has::Missing);
    assert_eq!(fill(&"x".repeat(300)).name, Has::Missing);
    assert_eq!(own(&t.boxed, "user.name"), None);
    // A name that looks like an option is a name.
    assert_eq!(fill("-n").name, Has::Copied);
    assert_eq!(own(&t.boxed, "user.name").as_deref(), Some("-n"));
}

#[test]
fn nothing_is_read_or_written_before_the_folder_is_trusted() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    let box_ = host_for(&t.boxed, false);
    let err = api::link_identity_fill(
        &box_,
        api::LinkIdentityFillArgs {
            workspace_id: box_.ws.clone(),
            name: Some("Mac Person".into()),
            email: Some("mac@example.com".into()),
        },
    )
    .unwrap_err();
    assert!(err.contains("Trust"), "{err}");
    assert_eq!(own(&t.boxed, "user.name"), None);
    assert!(api::link_identity(&box_, ids(&box_)).is_err());
}

#[test]
fn the_request_of_an_older_page_has_no_values() {
    let a: api::LinkIdentityFillArgs =
        serde_json::from_value(serde_json::json!({ "workspaceId": "w" })).unwrap();
    assert_eq!((a.name, a.email), (None, None));
    let id: Identity = serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!(id, Identity::default());
}

/// A ticket's branch and `master` that moved on: merging it makes a commit.
fn diverged(dir: &Path) -> String {
    git(dir, &["checkout", "-q", "-b", "ticket-1"]);
    let tip = commit(dir, "ticket.txt", "work\n");
    git(dir, &["checkout", "-q", "master"]);
    commit(dir, "other.txt", "other\n");
    tip
}

#[test]
fn a_ticket_merge_works_in_a_newly_linked_repo_that_had_no_identity() {
    let _env = Gitenv::bare();
    let t = twin();
    mac_has(&t, Some("Mac Person"), Some("mac@example.com"));
    let tip = diverged(&t.boxed);
    let merge = || {
        tgit::merge(
            &t.boxed,
            "master",
            &tip,
            MergeStyle::NoFf,
            "Merge ticket T-1",
        )
    };

    // What the owner met: nothing to sign the merge commit with.
    assert!(merge().is_err(), "the repo had no identity to commit with");

    // Linking.
    let (mac, _) = linked(&t);
    assert!(super::link_of(&mac, &mac.ws).is_some());
    assert_eq!(copy(&t), filled(Has::Copied, Has::Copied));

    let sha = merge().unwrap();
    let who = git(
        &t.boxed,
        &["show", "-s", "--format=%an <%ae> / %cn <%ce>", &sha],
    );
    assert_eq!(
        who,
        "Mac Person <mac@example.com> / Mac Person <mac@example.com>"
    );
    assert_eq!(git(&t.boxed, &["status", "--porcelain"]), "");
}
