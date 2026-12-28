//! The engine's side of schedules: the tick that fires them, and the owner's
//! create, update, delete and run now. "Change" here always ends in
//! `board_changed`, directly or through `after`.

use std::collections::BTreeSet;

use anyhow::{anyhow, bail, Result};
use jiff::{tz::TimeZone, Timestamp};

use super::db::Db;
use super::engine::{lock, TicketEngine};
use super::trigger::{next_due, Fired, Schedule, Trigger, TriggerInput};
use super::Ticket;
use crate::eventlog;

/// Trim the name and refuse what the store would take unchecked.
fn checked(mut i: TriggerInput) -> Result<TriggerInput> {
    i.name = i.name.trim().to_string();
    if i.name.is_empty() {
        bail!("Give the schedule a name");
    }
    i.schedule.validate()?;
    Ok(i)
}

fn load(db: &Db, project: &str, id: u32) -> Result<Trigger> {
    db.trigger(project, id)?
        .ok_or_else(|| anyhow!("no such schedule"))
}

/// The schedule's name and today's date: "Nightly QA · 27 Dec".
fn title(name: &str, now_ms: u64, tz: &TimeZone) -> Result<String> {
    let today = Timestamp::from_millisecond(i64::try_from(now_ms)?)?.to_zoned_datetime(tz.clone());
    Ok(format!("{name} · {}", today.strftime("%-d %b")))
}

/// Move the day schedules that are not due yet to `tz`. Returns the projects
/// that changed. An overdue one is left to fire; `Hours` has no time of day.
/// Only the workspaces in `live` are touched.
fn rezone(db: &mut Db, now_ms: u64, tz: &TimeZone, live: &BTreeSet<String>) -> Result<Vec<String>> {
    let mut changed = Vec::new();
    for mut t in db.all_triggers()? {
        let waiting = t.enabled && t.next_run_ms.is_some_and(|n| n > now_ms);
        let days = matches!(t.schedule, Schedule::Days { .. });
        if !waiting || !days || !live.contains(&t.project_id) {
            continue;
        }
        let next = match next_due(&t.schedule, None, now_ms, tz) {
            Ok(n) => Some(n),
            Err(e) => {
                eventlog::log(format!("schedule {} has no next time: {e:#}", t.id));
                continue;
            }
        };
        if next != t.next_run_ms {
            t.next_run_ms = next;
            db.update_trigger(&t)?;
            changed.push(t.project_id);
        }
    }
    Ok(changed)
}

impl TicketEngine {
    /// Called every few seconds: creates the tickets of due schedules.
    pub fn trigger_tick(&self) {
        if self.host().quiet() {
            return;
        }
        let tz = self.host().time_zone();
        let now = self.host().now_ms();
        let mut changed = BTreeSet::new();
        if lock(&self.inner.trigger_zone).as_ref() != Some(&tz) {
            match self.rezone_live(now, &tz) {
                Ok(projects) => {
                    changed.extend(projects);
                    *lock(&self.inner.trigger_zone) = Some(tz.clone());
                }
                Err(e) => eventlog::log(format!("schedule time zone change failed: {e:#}")),
            }
        }
        let all = self.with_db(|db| db.all_triggers()).unwrap_or_else(|e| {
            eventlog::log(format!("reading schedules failed: {e:#}"));
            Vec::new()
        });
        for t in all {
            let due = t.enabled && t.next_run_ms.is_some_and(|n| n <= now);
            // A removed or untrusted workspace waits, untouched.
            if !due || self.host().project_dir(&t.project_id).is_none() {
                continue;
            }
            match self.fire(&t.project_id, t.id, now, &tz) {
                Ok(Fired::NotDue) => {}
                Ok(_) => {
                    changed.insert(t.project_id);
                }
                Err(e) => eventlog::log(format!("schedule {} failed: {e:#}", t.id)),
            }
        }
        for project in &changed {
            self.after(project);
        }
    }

    /// `rezone` for the workspaces that are there and trusted. The host is
    /// asked between the two database locks, never under one.
    fn rezone_live(&self, now_ms: u64, tz: &TimeZone) -> Result<Vec<String>> {
        let live: BTreeSet<String> = self
            .with_db(|db| db.all_triggers())?
            .into_iter()
            .map(|t| t.project_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|p| self.host().project_dir(p).is_some())
            .collect();
        self.with_db(|db| rezone(db, now_ms, tz, &live))
    }

    /// Read and fire under one lock, so an edit made since the tick listed the
    /// schedule is what counts.
    fn fire(&self, project: &str, id: u32, now_ms: u64, tz: &TimeZone) -> Result<Fired> {
        self.with_db(|db| {
            let Some(t) = db.trigger(project, id)? else {
                return Ok(Fired::NotDue);
            };
            let next = next_due(&t.schedule, t.next_run_ms, now_ms, tz)?;
            db.fire_trigger(id, &title(&t.name, now_ms, tz)?, now_ms, next)
        })
    }

    pub fn trigger_create(&self, project: &str, i: TriggerInput) -> Result<Trigger> {
        let i = checked(i)?;
        let tz = self.host().time_zone();
        let now = self.host().now_ms();
        let next = i
            .enabled
            .then(|| next_due(&i.schedule, None, now, &tz))
            .transpose()?;
        let t = self.with_db(|db| db.create_trigger(project, &i, next))?;
        self.host().board_changed(project);
        Ok(t)
    }

    /// The due time moves only for a new schedule or one switched on.
    pub fn trigger_update(&self, project: &str, id: u32, i: TriggerInput) -> Result<Trigger> {
        let i = checked(i)?;
        let tz = self.host().time_zone();
        let now = self.host().now_ms();
        // One lock: a fire in between must not have its writes rolled back.
        let t = self.with_db(|db| {
            let mut t = load(db, project, id)?;
            if !i.enabled {
                t.next_run_ms = None;
            } else if !t.enabled || t.schedule != i.schedule {
                t.next_run_ms = Some(next_due(&i.schedule, None, now, &tz)?);
            }
            t.name = i.name;
            t.schedule = i.schedule;
            t.description = i.description;
            t.acceptance = i.acceptance;
            t.enabled = i.enabled;
            db.update_trigger(&t)?;
            Ok::<_, anyhow::Error>(t)
        })?;
        self.host().board_changed(project);
        Ok(t)
    }

    pub fn trigger_delete(&self, project: &str, id: u32) -> Result<()> {
        self.with_db(|db| db.delete_trigger(project, id))?;
        self.host().board_changed(project);
        Ok(())
    }

    /// Create the schedule's ticket at once, on or off; its due time stays.
    pub fn trigger_run_now(&self, project: &str, id: u32) -> Result<Ticket> {
        let tz = self.host().time_zone();
        let now = self.host().now_ms();
        let ticket = self.with_db(|db| {
            let t = load(db, project, id)?;
            match db.run_trigger_now(id, &title(&t.name, now, &tz)?, now)? {
                Fired::Created(ticket) => Ok(ticket),
                Fired::Skipped | Fired::NotDue => {
                    let last = match t.last_ticket_id {
                        Some(n) => db.ticket(project, n)?,
                        None => None,
                    };
                    let label = last.map_or_else(|| "The last ticket".into(), |k| k.label());
                    Err(anyhow!("{label} is not done yet"))
                }
            }
        })?;
        self.after(project);
        Ok(ticket)
    }
}
