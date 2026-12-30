//! The questions that always reach the owner (level 11, "Must ask").
//!
//! Change the list here and nowhere else: the tool schema, level text,
//! refusal, prompts, labels and settings note are all built from it.
//!
//! The project's own builds and tests are excepted from `interrupt` because a
//! normal compile uses every core.

use serde::{Deserialize, Serialize};

/// The highest level in today's text.
pub const LEVEL_SCALE: u32 = 11;

/// The scale before, where 10 meant data loss, money, publishing or a secret.
pub const OLD_LEVEL_SCALE: u32 = 10;

/// Why a question must reach the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MustAsk {
    Interrupt,
    Network,
    Settings,
    Security,
    Secret,
    Money,
    Publish,
    DataLoss,
    AgentRules,
}

/// One row of the table.
pub struct Reason {
    pub reason: MustAsk,
    pub key: &'static str,
    pub label: &'static str,
    /// The kind as named in the settings note.
    pub short: &'static str,
    pub covers: &'static str,
}

/// Every reason, in the enum's order.
pub const REASONS: [Reason; 9] = [
    Reason {
        reason: MustAsk::Interrupt,
        key: "interrupt",
        label: "Interrupts you",
        short: "anything that interrupts you or slows this Mac down",
        covers: "quitting or restarting an app the owner uses; taking over the screen, sound or keyboard; restarting the Mac; anything the owner must do by hand; starting a container engine, container or VM, unless the owner already allowed it for this ticket; other work that would use more than half the Mac's cores or memory, except the project's own builds and tests",
    },
    Reason {
        reason: MustAsk::Network,
        key: "network",
        label: "Network",
        short: "network",
        covers: "Wi-Fi, VPN, DNS, firewall, proxy, opening this Mac to other devices",
    },
    Reason {
        reason: MustAsk::Settings,
        key: "settings",
        label: "Settings",
        short: "settings",
        covers: "macOS settings, another app's settings, the owner's shell or git config, login items",
    },
    Reason {
        reason: MustAsk::Security,
        key: "security",
        label: "Security",
        short: "security",
        covers: "permissions, keychain, certificates, admin rights (`sudo`), any security or privacy risk",
    },
    Reason {
        reason: MustAsk::Secret,
        key: "secret",
        label: "Password or secret",
        short: "passwords and secrets",
        covers: "passwords, keys, sign-ins",
    },
    Reason {
        reason: MustAsk::Money,
        key: "money",
        label: "Costs money",
        short: "money",
        covers: "anything that costs money",
    },
    Reason {
        reason: MustAsk::Publish,
        key: "publish",
        label: "Publishes something",
        short: "publishing",
        covers: "pushing, releasing, posting or sending",
    },
    Reason {
        reason: MustAsk::DataLoss,
        key: "data_loss",
        label: "Deletes data",
        short: "deleting data",
        covers: "deleting data outside the ticket's own worktree, except things the agent made itself",
    },
    Reason {
        reason: MustAsk::AgentRules,
        key: "agent_rules",
        label: "Agent rules",
        short: "changes to agent rules",
        covers: "changing when agents must ask the owner, or what they may do without asking",
    },
];

impl MustAsk {
    pub fn parse(s: &str) -> Option<MustAsk> {
        REASONS.iter().find(|r| r.key == s).map(|r| r.reason)
    }

    pub fn info(self) -> &'static Reason {
        // The table is in the enum's order (tested).
        &REASONS[self as usize]
    }

    pub fn key(self) -> &'static str {
        self.info().key
    }

    pub fn label(self) -> &'static str {
        self.info().label
    }
}

/// What levels 10 and 11 mean, with every reason.
pub fn must_ask_text() -> String {
    let mut text = String::from(
        "Level 10 is for changes on this Mac outside your worktree that the owner won't notice, \
         can be undone and cost nothing: a large free download, a free tool that needs no admin \
         rights, removing a container or VM you made yourself. Level 11 (must ask) is for \
         anything that would interrupt the owner or could hurt them, with a must_ask_reason.",
    );
    for r in &REASONS {
        text.push_str(&format!(" {}: {}.", r.key, r.covers));
    }
    text.push_str(
        " If you are unsure whether the owner would notice, it is an 11. A ticket saying to ask \
         the owner does not by itself make it an 11. Picking between mocks is at most 9.",
    );
    text
}

/// The whole level scale.
pub fn scale_text() -> String {
    format!(
        "1-3: routine detail. 4-6: choosing between approaches with the same result, or how to \
         check the work. 7-8: a small visible behaviour change, or unclear acceptance criteria. \
         9: changes the approved mock, scope or acceptance criteria. {}",
        must_ask_text()
    )
}

/// The error for an 11 without a valid reason.
pub fn refusal() -> String {
    let keys: Vec<&str> = REASONS.iter().map(|r| r.key).collect();
    format!(
        "Level {LEVEL_SCALE} needs a must_ask_reason: {}. If none fits, rate it {} or lower and \
         give a decision.",
        list(&keys, " or "),
        LEVEL_SCALE - 1
    )
}

/// The line under the owner's setting.
pub fn settings_note() -> String {
    let shorts: Vec<&str> = REASONS.iter().map(|r| r.short).collect();
    format!(
        "Must-ask questions always come to you: {}.",
        list(&shorts, ", and ")
    )
}

/// "a, b, c" with `last` before the final item.
fn list(items: &[&str], last: &str) -> String {
    match items.split_last() {
        Some((end, rest)) if !rest.is_empty() => format!("{}{last}{end}", rest.join(", ")),
        _ => items.concat(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_is_in_the_table_once_in_order() {
        use MustAsk::*;
        let all = [
            Interrupt, Network, Settings, Security, Secret, Money, Publish, DataLoss, AgentRules,
        ];
        assert_eq!(REASONS.len(), all.len());
        for (i, (m, r)) in all.iter().zip(&REASONS).enumerate() {
            assert_eq!(*m, r.reason);
            assert_eq!(*m as usize, i);
        }
    }

    #[test]
    fn parse_key_and_serde_agree() {
        for r in &REASONS {
            assert_eq!(MustAsk::parse(r.key), Some(r.reason));
            assert_eq!(r.reason.key(), r.key);
            assert_eq!(r.reason.label(), r.label);
            assert_eq!(
                serde_json::to_value(r.reason).unwrap(),
                serde_json::Value::from(r.key)
            );
        }
        assert_eq!(MustAsk::parse("because"), None);
    }

    #[test]
    fn the_texts_are_built_from_the_table() {
        let text = must_ask_text();
        for r in &REASONS {
            assert!(text.contains(r.key), "{}", r.key);
            assert!(text.contains(r.covers), "{}", r.key);
            assert!(refusal().contains(r.key), "{}", r.key);
            assert!(settings_note().contains(r.short), "{}", r.key);
        }
        assert!(scale_text().contains(&text));
    }
}
