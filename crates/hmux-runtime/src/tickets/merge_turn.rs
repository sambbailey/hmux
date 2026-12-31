//! Right of way for a merge that keeps losing to a moving base: a queue per
//! repository and base branch, in memory. While one is first, other merges the
//! owner did not approve by hand hold back their last step.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::engine::lock;

type Key = (PathBuf, String);
type Queues = HashMap<Key, VecDeque<(u64, String, u32)>>;

fn queues() -> &'static Mutex<Queues> {
    static QUEUES: OnceLock<Mutex<Queues>> = OnceLock::new();
    QUEUES.get_or_init(Mutex::default)
}

fn key(repo: &Path, base: &str) -> Key {
    (repo.to_path_buf(), base.to_string())
}

/// A place in a queue, given up when dropped.
pub(super) struct Turn {
    key: Key,
    entry: u64,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut all = lock(queues());
        if let Some(q) = all.get_mut(&self.key) {
            q.retain(|(entry, ..)| *entry != self.entry);
            if q.is_empty() {
                all.remove(&self.key);
            }
        }
    }
}

/// Join the end of the queue.
pub(super) fn take(repo: &Path, base: &str, project: &str, id: u32) -> Turn {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let entry = NEXT.fetch_add(1, Ordering::Relaxed);
    let key = key(repo, base);
    lock(queues())
        .entry(key.clone())
        .or_default()
        .push_back((entry, project.to_string(), id));
    Turn { key, entry }
}

/// Another ticket is first in the queue.
pub(super) fn others_first(repo: &Path, base: &str, project: &str, id: u32) -> bool {
    lock(queues())
        .get(&key(repo, base))
        .and_then(|q| q.front())
        .is_some_and(|(_, p, i)| p != project || *i != id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_come_first_served_and_dropping_passes_it_on() {
        let repo = Path::new("/merge-turn/one");
        let first = take(repo, "trunk", "p", 1);
        let second = take(repo, "trunk", "p", 2);
        assert!(!others_first(repo, "trunk", "p", 1));
        assert!(others_first(repo, "trunk", "p", 2));
        assert!(others_first(repo, "trunk", "q", 1));
        drop(first);
        assert!(!others_first(repo, "trunk", "p", 2));
        drop(second);
        assert!(!others_first(repo, "trunk", "p", 3));
    }

    #[test]
    fn other_bases_and_repositories_are_separate() {
        let repo = Path::new("/merge-turn/two");
        let _held = take(repo, "trunk", "p", 1);
        assert!(!others_first(repo, "next", "p", 2));
        assert!(!others_first(
            Path::new("/merge-turn/three"),
            "trunk",
            "p",
            2
        ));
    }
}
