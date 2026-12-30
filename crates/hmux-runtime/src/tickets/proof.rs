//! What a Proof run found, and what that means for the ticket.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionResult {
    Proved,
    Failed,
    NeedsMac,
    NeedsYou,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Criterion {
    pub text: String,
    /// Taken from the description, because the ticket has no criteria.
    #[serde(default)]
    pub own_reading: bool,
    pub result: CriterionResult,
    #[serde(default)]
    pub saw: String,
    #[serde(default)]
    pub expected: Option<String>,
    /// A script id.
    #[serde(default)]
    pub script: Option<String>,
    /// The criterion is that something stays the same.
    #[serde(default)]
    pub keeps: bool,
    /// File names inside the run's folder.
    #[serde(default)]
    pub shots: Vec<String>,
    #[serde(default)]
    pub output: String,
    /// When the owner said "Looks right".
    #[serde(default)]
    pub looked_ms: Option<u64>,
}

impl Criterion {
    /// Only a Mac or the owner can tell, and the owner hasn't looked yet.
    pub fn waits_for_a_look(&self) -> bool {
        matches!(
            self.result,
            CriterionResult::NeedsMac | CriterionResult::NeedsYou
        ) && self.looked_ms.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleGroup {
    Layout,
    Styles,
    Tests,
    Functions,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub rule: RuleGroup,
    pub what: String,
    #[serde(default)]
    pub screen: Option<String>,
    #[serde(default)]
    pub shot: Option<String>,
    /// The base version has it too.
    #[serde(default)]
    pub old: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProofOutcome {
    Proved,
    Partly,
    NothingToRun,
    Held,
    Failed,
}

impl ProofOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            ProofOutcome::Proved => "proved",
            ProofOutcome::Partly => "partly",
            ProofOutcome::NothingToRun => "nothing_to_run",
            ProofOutcome::Held => "held",
            ProofOutcome::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofReport {
    pub outcome: ProofOutcome,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub criteria: Vec<Criterion>,
    #[serde(default)]
    pub findings: Vec<Finding>,
    #[serde(default)]
    pub notes: Vec<String>,
}

pub fn settle(
    criteria: &[Criterion],
    findings: &[Finding],
    app_changed: bool,
    nothing_to_run: Option<&str>,
) -> ProofOutcome {
    let is = |r: CriterionResult| move |c: &Criterion| c.result == r;
    if criteria.iter().any(is(CriterionResult::Failed)) || findings.iter().any(|f| !f.old) {
        ProofOutcome::Failed
    } else if nothing_to_run.is_some() && !app_changed {
        ProofOutcome::NothingToRun
    } else if !criteria.iter().any(is(CriterionResult::Proved)) {
        ProofOutcome::Held
    } else if criteria.iter().all(is(CriterionResult::Proved)) {
        ProofOutcome::Proved
    } else {
        ProofOutcome::Partly
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CriterionResult::*;

    fn c(result: CriterionResult) -> Criterion {
        Criterion {
            text: "c".into(),
            own_reading: false,
            result,
            saw: String::new(),
            expected: None,
            script: None,
            keeps: false,
            shots: vec![],
            output: String::new(),
            looked_ms: None,
        }
    }

    fn f(old: bool) -> Finding {
        Finding {
            rule: RuleGroup::Layout,
            what: "w".into(),
            screen: None,
            shot: None,
            old,
        }
    }

    #[test]
    fn settle_a_failed_criterion_fails_even_with_nothing_to_run() {
        let got = settle(&[c(Proved), c(Failed)], &[], false, Some("docs"));
        assert_eq!(got, ProofOutcome::Failed);
    }

    #[test]
    fn settle_a_new_finding_fails_and_an_old_one_does_not() {
        assert_eq!(
            settle(&[c(Proved)], &[f(false)], true, None),
            ProofOutcome::Failed
        );
        assert_eq!(
            settle(&[c(Proved)], &[f(true)], true, None),
            ProofOutcome::Proved
        );
    }

    #[test]
    fn settle_nothing_to_run_only_when_the_app_is_unchanged() {
        assert_eq!(
            settle(&[], &[], false, Some("docs")),
            ProofOutcome::NothingToRun
        );
        assert_eq!(settle(&[], &[], true, Some("docs")), ProofOutcome::Held);
    }

    #[test]
    fn settle_with_nothing_proved_is_held() {
        let got = settle(&[c(NeedsMac), c(NeedsYou)], &[], true, None);
        assert_eq!(got, ProofOutcome::Held);
    }

    #[test]
    fn settle_all_proved_or_partly() {
        assert_eq!(
            settle(&[c(Proved), c(Proved)], &[], true, None),
            ProofOutcome::Proved
        );
        assert_eq!(
            settle(&[c(Proved), c(NeedsYou)], &[], true, None),
            ProofOutcome::Partly
        );
    }
}
