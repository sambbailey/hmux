//! What the owner answered on other tickets of the same workspace, for a new
//! ticket's planner and checker. Picked here rather than by an agent: the
//! list stays short and another workspace's never gets in.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use serde_json::Value;

use super::autoplan::{ANSWER_EVENT, QUESTION_EVENT};
use super::db::Db;
use super::EventRow;

const MUST_ASK_MOST: usize = 6;
const MOST: usize = 12;
const MOST_CHARS: usize = 4_000;
const QUESTION_CHARS: usize = 200;
const ANSWER_CHARS: usize = 300;
/// Distinct words a question must share with the ticket to bear on it.
const SHARED_WORDS: usize = 3;
const PLAIN_YES: [&str; 14] = [
    "yes", "y", "yep", "yeah", "ok", "okay", "sure", "fine", "approve", "approved", "allow",
    "allowed", "go", "proceed",
];

/// One question of the owner's and what they said.
struct Pair {
    ticket: u32,
    ms: u64,
    event: i64,
    question: String,
    detail: String,
    level: Option<u64>,
    reason: Option<String>,
    answer: String,
}

/// The lines for a prompt, about `about`; `None.` when nothing fits.
pub(super) fn earlier_answers(db: &Db, project: &str, id: u32, about: &str) -> Result<String> {
    let mut newest: HashMap<String, Pair> = HashMap::new();
    let mut all = pairs(db.question_events(project)?, id);
    all.retain(|p| {
        !matches!(
            p.answer.as_str(),
            "" | "Not answered." | "Go with your own pick."
        )
    });
    all.sort_by_key(|p| (p.ms, p.event));
    for p in all {
        newest.insert(p.question.trim().to_lowercase(), p);
    }
    let mut left: Vec<Pair> = newest
        .into_values()
        // A yes to a must-ask action was for that ticket only; with no level
        // recorded it may have been one.
        .filter(|p| {
            !plain_yes(&p.answer) || (p.reason.is_none() && p.level.is_some_and(|l| l < 11))
        })
        .collect();
    left.sort_by_key(|p| Reverse((p.ms, p.event)));

    let (mut picked, rest): (Vec<Pair>, Vec<Pair>) = {
        let mut taken = 0;
        left.into_iter().partition(|p| {
            let take = p.reason.is_some() && taken < MUST_ASK_MOST;
            taken += usize::from(take);
            take
        })
    };
    let about = words(about);
    let mut matching: Vec<(usize, Pair)> = rest
        .into_iter()
        .map(|p| {
            let said = words(&format!("{} {}", p.question, p.detail));
            (said.intersection(&about).count(), p)
        })
        .filter(|(n, _)| *n >= SHARED_WORDS)
        .collect();
    // Stable: ties stay newest first.
    matching.sort_by_key(|(n, _)| Reverse(*n));
    picked.extend(matching.into_iter().map(|(_, p)| p));
    picked.truncate(MOST);

    let mut out = String::new();
    for p in picked {
        let line = line(db, project, &p)?;
        if out.chars().count() + line.chars().count() > MOST_CHARS {
            break;
        }
        out.push_str(&line);
    }
    Ok(if out.is_empty() {
        "None.".to_string()
    } else {
        out
    })
}

fn line(db: &Db, project: &str, p: &Pair) -> Result<String> {
    let label = db
        .ticket(project, p.ticket)?
        .map_or_else(|| format!("T-{}", p.ticket), |t| t.label());
    let day = i64::try_from(p.ms)
        .ok()
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map(|t| t.to_string().chars().take(10).collect::<String>())
        .unwrap_or_default();
    let must = p
        .reason
        .as_ref()
        .map(|r| format!(", must ask ({r})"))
        .unwrap_or_default();
    Ok(format!(
        "- {label}, {day}{must}: {} -> {}\n",
        cut(&p.question, QUESTION_CHARS),
        cut(&p.answer, ANSWER_CHARS)
    ))
}

/// On one line, at most `most` characters.
pub(super) fn cut(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(most).collect()
}

fn plain_yes(answer: &str) -> bool {
    let lower = answer.trim().to_lowercase();
    let said = lower
        .strip_prefix("a ")
        .or_else(|| lower.strip_prefix("i "))
        .unwrap_or(&lower);
    let first = said
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())
        .unwrap_or_default();
    PLAIN_YES.contains(&first)
}

fn words(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() >= 5)
        .map(str::to_string)
        .collect()
}

/// The owner's question and answer pairs of every ticket but `skip`.
fn pairs(events: Vec<EventRow>, skip: u32) -> Vec<Pair> {
    let mut tickets: BTreeMap<u32, Vec<EventRow>> = BTreeMap::new();
    for e in events {
        if e.ticket_id != skip {
            tickets.entry(e.ticket_id).or_default().push(e);
        }
    }
    let mut out = Vec::new();
    for events in tickets.into_values() {
        // The planner's questions since its last answer, and a ticket agent's.
        let mut planned: Vec<&EventRow> = Vec::new();
        let mut asked: Option<&EventRow> = None;
        for e in &events {
            match e.kind.as_str() {
                QUESTION_EVENT => planned.push(e),
                "ask" => asked = Some(e),
                "answer" => {
                    // An epic's lead is not the owner.
                    if let Some(q) = asked.take().filter(|q| q.payload["lead"] != true) {
                        out.push(pair(e, &q.payload, text(&e.payload, "answer")));
                    }
                }
                ANSWER_EVENT => {
                    let answer = text(&e.payload, "answer");
                    let asked_lines = text(&e.payload, "question");
                    for question in asked_lines.lines().filter(|l| !l.trim().is_empty()) {
                        let question = question.trim();
                        let stored = planned
                            .iter()
                            .rev()
                            .find(|q| text(&q.payload, "question").trim() == question);
                        let mut p = match stored {
                            Some(q) => pair(e, &q.payload, block(answer, question)),
                            None => pair(e, &Value::Null, block(answer, question)),
                        };
                        p.question = question.to_string();
                        out.push(p);
                    }
                    planned.clear();
                }
                _ => {}
            }
        }
    }
    out
}

/// The answer to `question` in a card's reply: blocks of the question and its
/// answer, apart by blank lines. The whole reply when there is no such block.
fn block<'a>(answer: &'a str, question: &str) -> &'a str {
    answer
        .split("\n\n")
        .find_map(|b| {
            let (first, rest) = b.trim().split_once('\n')?;
            (first.trim() == question).then_some(rest)
        })
        .unwrap_or(answer)
}

fn text<'a>(payload: &'a Value, key: &str) -> &'a str {
    payload[key].as_str().unwrap_or_default()
}

fn pair(answered: &EventRow, asked: &Value, answer: &str) -> Pair {
    Pair {
        ticket: answered.ticket_id,
        ms: answered.ms,
        event: answered.id,
        question: text(asked, "question").to_string(),
        detail: text(asked, "detail").to_string(),
        level: asked["level"].as_u64(),
        reason: asked["must_ask_reason"].as_str().map(str::to_string),
        answer: answer.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DAY: u64 = 1_798_588_800_000; // 2026-12-30

    fn add(db: &Db, project: &str, id: u32, kind: &str, payload: Value) {
        db.add_event(project, id, kind, &payload, DAY + u64::from(id))
            .unwrap();
    }

    /// A planner's question and the owner's answer on ticket `id`.
    fn said(db: &Db, project: &str, id: u32, q: &str, reason: Option<&str>, answer: &str) {
        let level = if reason.is_some() { 11 } else { 8 };
        let asked = json!({"question": q, "level": level, "must_ask_reason": reason});
        add(db, project, id, QUESTION_EVENT, asked);
        let reply = json!({"question": q, "answer": answer});
        add(db, project, id, ANSWER_EVENT, reply);
    }

    fn given(db: &Db, about: &str) -> String {
        earlier_answers(db, "p", 99, about).unwrap()
    }

    #[test]
    fn the_never_quit_answer_reaches_another_ticket() {
        let db = Db::open_in_memory().unwrap();
        let (one, two) = ("Which place shows it?", "May the check quit your hmux?");
        for (q, reason) in [(one, None), (two, Some("interrupt"))] {
            let level = if reason.is_some() { 11 } else { 8 };
            let asked = json!({"question": q, "level": level, "must_ask_reason": reason});
            add(&db, "p", 42, QUESTION_EVENT, asked);
        }
        let answer =
            format!("{one}\nIt just shows on the card?\n\n{two}\nno never end current hmux!!");
        let reply = json!({"question": format!("{one}\n{two}"), "answer": answer});
        add(&db, "p", 42, ANSWER_EVENT, reply);
        assert_eq!(
            given(&db, "nothing alike"),
            format!(
                "- T-42, 2026-12-30, must ask (interrupt): {two} -> no never end current hmux!!\n"
            )
        );
    }

    #[test]
    fn another_workspaces_answers_are_never_given() {
        let db = Db::open_in_memory().unwrap();
        said(&db, "q", 1, "Quit it?", Some("interrupt"), "no");
        assert_eq!(given(&db, ""), "None.");
    }

    #[test]
    fn an_earlier_yes_to_a_must_ask_is_left_out() {
        let db = Db::open_in_memory().unwrap();
        for (id, answer) in [(1, "yes"), (2, "Allow it"), (3, "i approve")] {
            said(
                &db,
                "p",
                id,
                &format!("Quit {id}?"),
                Some("interrupt"),
                answer,
            );
        }
        // With no level recorded, a yes may have been to one.
        add(&db, "p", 4, "ask", json!({"question": "Old?"}));
        add(&db, "p", 4, "answer", json!({"answer": "yes"}));
        assert_eq!(given(&db, ""), "None.");
    }

    #[test]
    fn the_newer_answer_to_the_same_question_wins() {
        let db = Db::open_in_memory().unwrap();
        said(&db, "p", 1, "Quit it?", Some("interrupt"), "no");
        said(
            &db,
            "p",
            2,
            "quit it? ",
            Some("interrupt"),
            "use a separate build",
        );
        let out = given(&db, "");
        assert!(
            out.contains("separate build") && !out.contains("-> no"),
            "{out}"
        );
    }

    #[test]
    fn unrelated_answers_are_left_out() {
        let db = Db::open_in_memory().unwrap();
        said(
            &db,
            "p",
            1,
            "Should the sidebar group tickets?",
            None,
            "yes",
        );
        said(&db, "p", 2, "Which colour for buttons?", None, "green");
        let out = given(&db, "Group the tickets in the sidebar; it should scroll.");
        assert!(out.contains("sidebar") && !out.contains("colour"), "{out}");
    }

    #[test]
    fn the_list_stays_short() {
        let db = Db::open_in_memory().unwrap();
        let long = "answer ".repeat(100);
        for id in 1..=30 {
            said(
                &db,
                "p",
                id,
                &format!("Quit {id}?"),
                Some("interrupt"),
                &long,
            );
            said(
                &db,
                "p",
                id,
                &format!("sidebar tickets group {id}"),
                None,
                &long,
            );
        }
        let out = given(&db, "sidebar tickets group");
        assert!(out.lines().count() <= 12, "{}", out.lines().count());
        assert!(out.chars().count() <= 4_000);
    }

    #[test]
    fn a_leads_answer_is_not_the_owners() {
        let db = Db::open_in_memory().unwrap();
        let asked = json!({"question": "Quit it?", "must_ask_reason": "interrupt", "lead": true});
        add(&db, "p", 1, "ask", asked);
        add(&db, "p", 1, "answer", json!({"answer": "no"}));
        assert_eq!(given(&db, ""), "None.");
    }
}
