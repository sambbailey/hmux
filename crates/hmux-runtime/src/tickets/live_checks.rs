//! The checks now waiting for their turn or running. Kept in memory only:
//! after a restart `reconcile` submits them again, or blocks the ticket.

use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChecksState {
    Waiting,
    Running,
}

/// Where a ticket's checks stand.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecksDto {
    pub state: ChecksState,
    /// Who has the turn a waiting check waits for, when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
    /// When the wait, or the run, began.
    pub since_ms: u64,
}

impl ChecksDto {
    /// The state as the board tools say it.
    pub fn words(&self, now_ms: u64) -> String {
        match (self.state, &self.holder) {
            (ChecksState::Waiting, Some(h)) => format!("waiting to run checks, after {h}"),
            (ChecksState::Waiting, None) => "waiting to run checks".into(),
            (ChecksState::Running, _) => {
                let secs = now_ms.saturating_sub(self.since_ms) / 1000;
                let took = match secs {
                    0..60 => format!("{secs}s"),
                    60..3600 => format!("{}m", secs / 60),
                    _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
                };
                format!("running checks for {took}")
            }
        }
    }
}

const TURN: &str = "hmux checks for ";

/// What a ticket's check writes in the full-run lock.
pub fn turn_name(label: &str, project: &str) -> String {
    format!("{TURN}{label} of {project}")
}

fn folder_name(path: &str) -> Option<String> {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

/// The lock's text as a short name for who has the turn, or `None` when that
/// cannot be said. `folder_of` is the folder name of a project this hmux has.
pub fn holder_name(
    what: &str,
    own_label: &str,
    project: &str,
    folder_of: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if let Some(rest) = what.strip_prefix(TURN) {
        let (label, other) = rest.split_once(" of ")?;
        if !label.starts_with("T-") || label.contains(' ') {
            return None;
        }
        if other == project {
            return (label != own_label).then(|| label.to_string());
        }
        return folder_of(other).map(|f| format!("{label} in {f}"));
    }
    // `hmux full-run` writes `<command> in <folder>`.
    let (_, dir) = what.rsplit_once(" in /")?;
    folder_name(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(what: &str) -> Option<String> {
        holder_name(what, "T-3", "p", |id| (id == "q").then(|| "reports".into()))
    }

    #[test]
    fn a_ticket_of_this_project_by_its_label() {
        assert_eq!(name(&turn_name("T-54", "p")).as_deref(), Some("T-54"));
        assert_eq!(name(&turn_name("T-9.1", "p")).as_deref(), Some("T-9.1"));
    }

    #[test]
    fn a_ticket_of_another_project_names_its_folder() {
        assert_eq!(
            name(&turn_name("T-12", "q")).as_deref(),
            Some("T-12 in reports")
        );
        assert_eq!(
            name(&turn_name("T-3", "q")).as_deref(),
            Some("T-3 in reports")
        );
        assert_eq!(name(&turn_name("T-12", "gone")), None);
    }

    #[test]
    fn a_full_run_by_its_folder() {
        assert_eq!(
            name("npm test in /Users/a/in /work/hmux").as_deref(),
            Some("hmux")
        );
    }

    #[test]
    fn unknown_holders_have_no_name() {
        assert_eq!(name(&turn_name("T-3", "p")), None, "itself");
        assert_eq!(name("hmux checks for a Bring in"), None);
        assert_eq!(name("hmux checks for a Bring in /tmp/x"), None);
        assert_eq!(name("a test"), None);
        assert_eq!(name(""), None);
    }

    #[test]
    fn words_for_the_board_tools() {
        let mut c = ChecksDto {
            state: ChecksState::Waiting,
            holder: Some("T-7".into()),
            since_ms: 1_000,
        };
        assert_eq!(c.words(9_000), "waiting to run checks, after T-7");
        c.holder = None;
        assert_eq!(c.words(9_000), "waiting to run checks");
        c.state = ChecksState::Running;
        assert_eq!(c.words(46_000), "running checks for 45s");
        assert_eq!(c.words(181_000), "running checks for 3m");
        assert_eq!(c.words(1_000 + 4_320_000), "running checks for 1h 12m");
    }
}
