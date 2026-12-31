//! The `board_schedule_*` MCP tools: the owner's own chat tab reading and
//! changing its board's schedules. Reads and turning one off run at once; the
//! rest waits for the owner's Allow where the board holds agent tickets, as the
//! asking `board_*` tools do. Called from `board_tools`, so the same callers are
//! let in. Names and task text are never logged.

use anyhow::Result;
use jiff::Timestamp;
use serde_json::Value;

use super::board_tools::Asked;
use super::commands::{self, TriggerDto, TriggerLastDto};
use super::confirm::ConfirmAction;
use super::engine::TicketEngine;
use super::trigger::{Schedule, TriggerInput};
use crate::eventlog;

const DAYS: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
const WHEN_HELP: &str =
    "say when it runs: at (\"08:00\", with days for only some days) or every_hours";

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

/// A text argument; None when it is left out. Any other type is refused, so a
/// change is never dropped without a word.
fn text(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim().to_string())),
        Some(_) => Err(format!("{key} must be text")),
    }
}

fn enabled(args: &Value) -> Result<Option<bool>, String> {
    match args.get("enabled") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err("enabled must be true or false".into()),
    }
}

/// `["mon", "fri"]` as ISO weekdays, sorted, each once.
fn days(args: &Value) -> Result<Option<Vec<u8>>, String> {
    let list = match args.get("days") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("days must be a list, e.g. [\"mon\", \"fri\"]".into()),
    };
    let mut out = Vec::new();
    for d in list {
        let n = d
            .as_str()
            .and_then(|s| DAYS.iter().position(|k| k.eq_ignore_ascii_case(s.trim())))
            .and_then(|i| u8::try_from(i + 1).ok())
            .ok_or_else(|| format!("days are {}", DAYS.join(", ")))?;
        out.push(n);
    }
    out.sort_unstable();
    out.dedup();
    Ok(Some(out))
}

/// When it runs, from the arguments; what is left out stays as in `old`. None
/// when the arguments say nothing about it.
fn schedule(args: &Value, old: Option<&Schedule>) -> Result<Option<Schedule>, String> {
    let hours = match args.get("every_hours") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("every_hours must be a whole number")?,
        ),
    };
    let (at, days) = (text(args, "at")?, days(args)?);
    let s = match (hours, at, days) {
        (None, None, None) => return Ok(None),
        (Some(n), None, None) => Schedule::Hours { n },
        (Some(_), ..) => return Err("give every_hours, or at and days, not both".into()),
        (None, at, days) => {
            let (old_days, old_at) = match old {
                Some(Schedule::Days { days, at }) => (Some(days.clone()), Some(at.clone())),
                _ => (None, None),
            };
            // "7:30" is as clear as "07:30".
            let at = at.map(|a| if a.len() == 4 { format!("0{a}") } else { a });
            Schedule::Days {
                days: days.or(old_days).unwrap_or_else(|| (1..=7).collect()),
                at: at.or(old_at).ok_or(WHEN_HELP)?,
            }
        }
    };
    s.validate().map_err(err)?;
    Ok(Some(s))
}

/// "Every day at 08:00", "Weekdays at 06:00", "Mon, Fri at 06:00", "Every 6 hours".
fn schedule_text(s: &Schedule) -> String {
    match s {
        Schedule::Hours { n: 1 } => "Every hour".into(),
        Schedule::Hours { n } => format!("Every {n} hours"),
        Schedule::Days { days, at } => {
            let mut d = days.clone();
            d.sort_unstable();
            let which = match d.as_slice() {
                [1, 2, 3, 4, 5, 6, 7] => "Every day".to_string(),
                [1, 2, 3, 4, 5] => "Weekdays".to_string(),
                _ => d
                    .iter()
                    .filter_map(|n| {
                        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                            .get(usize::from(*n).checked_sub(1)?)
                            .copied()
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
            };
            format!("{which} at {at}")
        }
    }
}

fn result_text(l: &TriggerLastDto) -> String {
    let label = &l.label;
    match l.result.as_str() {
        "nothing_to_do" => format!("{label} found nothing to do"),
        "merged" => format!("{label} merged"),
        "running" => format!("{label} is running"),
        "review" => format!("{label} is in review"),
        "waiting" => format!("{label} waits in Backlog"),
        "needs_you" => format!("{label} needs the user, so the next run waits"),
        "your_review" => format!("{label} waits for the user's review, so the next run waits"),
        "merge_failed" => format!("{label} did not merge, so the next run waits"),
        other => format!("{label} {other}"),
    }
}

impl TicketEngine {
    /// Run one `board_schedule_*` tool. May block on the owner's Allow.
    pub(super) fn schedule_call(
        &self,
        agent_id: &str,
        project: &str,
        tool: &str,
        args: &Value,
    ) -> Result<String, String> {
        match tool {
            "board_schedule_list" => self.schedule_list(project),
            "board_schedule_get" => {
                let t = self.schedule_of(project, args)?;
                Ok(self.schedule_full(&t))
            }
            "board_schedule_create" => self.schedule_create(agent_id, project, args),
            "board_schedule_update" => self.schedule_update(agent_id, project, args),
            "board_schedule_run_now" => {
                let t = self.schedule_of(project, args)?;
                self.schedule_ask(agent_id, project, &t.name, "run", self.schedule_brief(&t))?;
                let k = self.trigger_run_now(project, t.id).map_err(err)?;
                self.note_linked_chat(agent_id, project, k.id, tool);
                eventlog::log(format!("schedule {} run now by {agent_id}", t.id));
                Ok(format!(
                    "Created {} from schedule {}. Its next run is unchanged.",
                    k.label(),
                    t.id
                ))
            }
            "board_schedule_delete" => {
                let t = self.schedule_of(project, args)?;
                self.schedule_ask(
                    agent_id,
                    project,
                    &t.name,
                    "delete",
                    self.schedule_brief(&t),
                )?;
                self.trigger_delete(project, t.id).map_err(err)?;
                eventlog::log(format!("schedule {} deleted by {agent_id}", t.id));
                Ok(format!(
                    "Deleted schedule {} ({}). Tickets it created stay.",
                    t.id, t.name
                ))
            }
            other => Err(format!("unknown tool {other}")),
        }
    }

    /// The schedule named by `schedule`: its number or its name.
    fn schedule_of(&self, project: &str, args: &Value) -> Result<TriggerDto, String> {
        let all = commands::trigger_list(self, project).map_err(err)?.triggers;
        let (number, name) = match args.get("schedule") {
            Some(Value::Number(n)) => (n.as_u64(), n.to_string()),
            Some(Value::String(s)) if !s.trim().is_empty() => {
                (s.trim().parse().ok(), s.trim().to_string())
            }
            _ => return Err("schedule must be a schedule's number or name".into()),
        };
        if let Some(t) = all.iter().find(|t| Some(u64::from(t.id)) == number) {
            return Ok(t.clone());
        }
        let named: Vec<&TriggerDto> = all
            .iter()
            .filter(|t| t.name.to_lowercase() == name.to_lowercase())
            .collect();
        match named.as_slice() {
            [t] => Ok((*t).clone()),
            [] => Err(format!(
                "There is no schedule {name:?} on this board. board_schedule_list shows them."
            )),
            many => Err(format!(
                "{} schedules have that name; use the number: {}.",
                many.len(),
                many.iter()
                    .map(|t| t.id.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
    }

    /// A moment on the clock of the machine the schedules run on.
    fn clock(&self, ms: u64) -> String {
        i64::try_from(ms)
            .ok()
            .and_then(|ms| Timestamp::from_millisecond(ms).ok())
            .map_or_else(
                || "unknown".into(),
                |t| {
                    t.to_zoned_datetime(self.host().time_zone())
                        .strftime("%a %-d %b %H:%M")
                        .to_string()
                },
            )
    }

    /// "Every day at 08:00, next run Fri 1 Jan 08:00" or "..., off".
    fn schedule_brief(&self, t: &TriggerDto) -> String {
        let next = match t.next_run_ms {
            Some(ms) if t.enabled => format!("next run {}", self.clock(ms)),
            _ => "off".into(),
        };
        format!("{}, {next}", schedule_text(&t.schedule))
    }

    fn schedule_last(&self, t: &TriggerDto) -> String {
        let mut s = t.last.as_ref().map_or_else(
            || "no ticket yet".to_string(),
            |l| format!("{} ({})", result_text(l), self.clock(l.ms)),
        );
        if let Some(ms) = t.skipped_ms {
            s.push_str(&format!(
                "; last skipped {}, as its ticket was still open",
                self.clock(ms)
            ));
        }
        s
    }

    fn schedule_list(&self, project: &str) -> Result<String, String> {
        let l = commands::trigger_list(self, project).map_err(err)?;
        if l.triggers.is_empty() {
            return Ok("No schedules on this board.".into());
        }
        let mut out = format!(
            "Schedules (times are {}):\n",
            l.time_zone.as_deref().unwrap_or("this machine's own")
        );
        for t in &l.triggers {
            out.push_str(&format!(
                "  {}. {} [{}] {}. Last: {}.\n",
                t.id,
                t.name,
                if t.enabled { "on" } else { "off" },
                self.schedule_brief(t),
                self.schedule_last(t)
            ));
        }
        if !l.auto_start {
            out.push_str("This board does not start tickets by itself: a schedule's ticket waits in Backlog.\n");
        }
        Ok(out)
    }

    fn schedule_full(&self, t: &TriggerDto) -> String {
        let mut out = format!(
            "Schedule {}: {}\nState: {}\nWhen: {}\nLast: {}\n",
            t.id,
            t.name,
            if t.enabled { "on" } else { "off" },
            self.schedule_brief(t),
            self.schedule_last(t)
        );
        if let Some(r) = t.last.as_ref().and_then(|l| l.reason.as_deref()) {
            out.push_str(&format!("\nWhat the last run said:\n{}\n", r.trim()));
        }
        for (head, body) in [("Task", &t.description), ("Done when", &t.acceptance)] {
            if !body.trim().is_empty() {
                out.push_str(&format!("\n{head}:\n{}\n", body.trim()));
            }
        }
        out
    }

    fn schedule_create(
        &self,
        agent_id: &str,
        project: &str,
        args: &Value,
    ) -> Result<String, String> {
        // Its tickets could never start: the app offers no schedules there either.
        if !commands::board_state(self, project).map_err(err)?.is_git {
            return Err("Schedules need a git project.".into());
        }
        let need = |key: &str| {
            text(args, key)?
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("board_schedule_create needs a {key}"))
        };
        let input = TriggerInput {
            name: need("name")?,
            schedule: schedule(args, None)?.ok_or(WHEN_HELP)?,
            description: need("task")?,
            acceptance: text(args, "done_when")?.unwrap_or_default(),
            enabled: enabled(args)?.unwrap_or(true),
        };
        let detail = format!(
            "{}{}\n\n{}",
            schedule_text(&input.schedule),
            if input.enabled { "" } else { ", off" },
            input.description
        );
        self.schedule_ask(agent_id, project, &input.name, "create", detail)?;
        let t = commands::trigger_create(self, project, input).map_err(err)?;
        eventlog::log(format!("schedule {} created by {agent_id}", t.id));
        Ok(format!(
            "Created schedule {} ({}): {}.",
            t.id,
            t.name,
            self.schedule_brief(&t)
        ))
    }

    fn schedule_update(
        &self,
        agent_id: &str,
        project: &str,
        args: &Value,
    ) -> Result<String, String> {
        let old = self.schedule_of(project, args)?;
        let input = Self::schedule_edit(&old, args)?;
        let mut changes = Vec::new();
        if input.name != old.name {
            changes.push(format!("Name: {}", input.name));
        }
        if input.schedule != old.schedule {
            changes.push(format!("When: {}", schedule_text(&input.schedule)));
        }
        if input.description != old.description {
            changes.push(format!("Task: {}", input.description));
        }
        if input.acceptance != old.acceptance {
            changes.push(format!("Done when: {}", input.acceptance));
        }
        if input.enabled != old.enabled {
            changes.push(if input.enabled { "Turn on" } else { "Turn off" }.into());
        }
        if changes.is_empty() {
            return Err(format!("Schedule {} is already like that.", old.id));
        }
        // Turning one off only makes less happen.
        let only_off = changes.len() == 1 && old.enabled && !input.enabled;
        if !only_off {
            self.schedule_ask(agent_id, project, &old.name, "update", changes.join("\n"))?;
        }
        // The owner may have edited it while the card was open: change only
        // what was asked for, on what is there now.
        let now = self.schedule_of(project, &serde_json::json!({ "schedule": old.id }))?;
        let input = Self::schedule_edit(&now, args)?;
        let t = commands::trigger_update(self, project, old.id, input).map_err(err)?;
        eventlog::log(format!("schedule {} changed by {agent_id}", t.id));
        Ok(format!(
            "Updated schedule {} ({}): {}.",
            t.id,
            t.name,
            self.schedule_brief(&t)
        ))
    }

    /// `old` with what the arguments change.
    fn schedule_edit(old: &TriggerDto, args: &Value) -> Result<TriggerInput, String> {
        let filled = |key: &str| match text(args, key)? {
            Some(s) if s.is_empty() => Err(format!("{key} can't be empty")),
            s => Ok(s),
        };
        Ok(TriggerInput {
            name: filled("name")?.unwrap_or_else(|| old.name.clone()),
            schedule: schedule(args, Some(&old.schedule))?.unwrap_or_else(|| old.schedule.clone()),
            description: filled("task")?.unwrap_or_else(|| old.description.clone()),
            acceptance: text(args, "done_when")?.unwrap_or_else(|| old.acceptance.clone()),
            enabled: enabled(args)?.unwrap_or(old.enabled),
        })
    }

    fn schedule_ask(
        &self,
        agent_id: &str,
        project: &str,
        name: &str,
        kind: &'static str,
        detail: String,
    ) -> Result<(), String> {
        let label = format!("the schedule \u{201c}{name}\u{201d}");
        let action = ConfirmAction::Schedule { kind, detail };
        let ask = match kind {
            "create" => "Add",
            "update" => "Change",
            "run" => "Run",
            _ => "Delete",
        };
        self.owner_allows(
            agent_id,
            project,
            Asked {
                ticket_id: 0,
                title: String::new(),
                label: label.clone(),
            },
            &action,
            |_| format!("{ask} {label}?"),
        )
    }
}

#[cfg(test)]
#[path = "tests/schedule_tools_tests.rs"]
mod tests;
