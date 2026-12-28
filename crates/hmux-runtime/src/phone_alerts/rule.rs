//! Whom to alert now.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use super::store::Book;
use super::Target;

/// The owner is away once they have not used their Mac for this long.
pub const AWAY: Duration = Duration::from_secs(120);
const FIRST_RETRY: Duration = Duration::from_secs(30);
const MAX_RETRY: Duration = Duration::from_secs(300);

/// After a send that failed for now.
#[derive(Debug, Clone, Copy)]
pub struct Retry {
    at: Instant,
    wait: Duration,
}

impl Retry {
    pub fn after(last: Option<&Retry>, now: Instant) -> Retry {
        let wait = last.map_or(FIRST_RETRY, |r| (r.wait * 2).min(MAX_RETRY));
        Retry {
            at: now + wait,
            wait,
        }
    }
}

/// Answered questions are forgotten. With alerts off the open ones count as
/// told: switching them on is not to bring them all at once.
pub fn settle(book: &mut Book, open: &BTreeSet<String>) {
    let on = book.on;
    for p in book.phones.values_mut() {
        if on {
            p.told.retain(|k| open.contains(k));
        } else {
            p.told.clone_from(open);
        }
    }
}

/// The phones that do not know of everything open.
pub fn behind(book: &Book, open: &BTreeSet<String>) -> Vec<(String, Target)> {
    if !book.on {
        return vec![];
    }
    book.phones
        .iter()
        .filter(|(_, p)| !open.is_subset(&p.told))
        .map(|(id, p)| (id.clone(), Target::of(p)))
        .collect()
}

pub fn is_away(last_here: Instant, now: Instant) -> bool {
    now.saturating_duration_since(last_here) >= AWAY
}

pub fn may_try(retries: &HashMap<String, Retry>, id: &str, now: Instant) -> bool {
    retries.get(id).is_none_or(|r| now >= r.at)
}
