//! The job of a teammate, shown as its character.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Job {
    Frontend,
    Backend,
    Tests,
    Docs,
    Security,
    Devops,
    Design,
    Data,
    /// No headgear: only the owner picks it.
    Plain,
}

impl Job {
    /// The `job` of a `spawn_agent` call: one of the eight, else none.
    pub fn parse_spawn(s: &str) -> Option<Job> {
        match s.trim().to_ascii_lowercase().as_str() {
            "frontend" => Some(Job::Frontend),
            "backend" => Some(Job::Backend),
            "tests" => Some(Job::Tests),
            "docs" => Some(Job::Docs),
            "security" => Some(Job::Security),
            "devops" => Some(Job::Devops),
            "design" => Some(Job::Design),
            "data" => Some(Job::Data),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Job;

    #[test]
    fn parse_spawn_takes_the_eight_in_any_case() {
        assert_eq!(Job::parse_spawn(" DevOps "), Some(Job::Devops));
        for bad in ["plain", "wizard", ""] {
            assert_eq!(Job::parse_spawn(bad), None, "{bad:?}");
        }
    }
}
