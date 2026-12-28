//! Whom to alert now.

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

use super::store::Book;
use super::Target;

/// The owner is away once their Mac has not said "here" for this long: it sleeps,
/// is off, or cannot reach this server. A locked one says so itself.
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

/// A question that is not open for this long was answered. One can be away for
/// a moment: after a start, or while its tab connects again.
const FORGET: Duration = Duration::from_secs(120);

/// Answered questions are forgotten; `absent`: since when each is not open.
/// With alerts off the open ones count as told: switching them on is not to
/// bring them all at once.
pub fn settle(
    book: &mut Book,
    open: &BTreeSet<String>,
    absent: &mut HashMap<String, Instant>,
    now: Instant,
) {
    let told: BTreeSet<&String> = book.phones.values().flat_map(|p| &p.told).collect();
    absent.retain(|k, _| told.contains(k) && !open.contains(k));
    for k in told {
        if !open.contains(k) {
            absent.entry(k.clone()).or_insert(now);
        }
    }
    let on = book.on;
    for p in book.phones.values_mut() {
        p.told.retain(|k| {
            let gone = absent.get(k).map(|t| now.saturating_duration_since(*t));
            gone.is_none_or(|g| g < FORGET)
        });
        if !on {
            p.told.extend(open.iter().cloned());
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

/// `last_here`: `None` once they locked it.
pub fn is_away(last_here: Option<Instant>, now: Instant) -> bool {
    last_here.is_none_or(|t| now.saturating_duration_since(t) >= AWAY)
}

pub fn may_try(retries: &HashMap<String, Retry>, id: &str, now: Instant) -> bool {
    retries.get(id).is_none_or(|r| now >= r.at)
}
