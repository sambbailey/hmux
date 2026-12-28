//! About you: the rules about the owner, and the cards waiting for an answer.

use serde::Deserialize;

use crate::about_you::{AboutYou, AboutYouDto};
use crate::host::Host;

use super::{AgentIdArgs, NoArgs};

fn about<H: Host>(host: &H) -> Result<&AboutYou, String> {
    host.state()
        .about_you
        .get()
        .ok_or_else(|| "About you is not available here.".to_string())
}

/// The rules and waiting suggestions; the default (`available: false`) on a
/// machine without the feature.
pub fn about_you_get<H: Host>(host: &H, _: NoArgs) -> Result<AboutYouDto, String> {
    Ok(about(host).map(AboutYou::dto).unwrap_or_default())
}

#[derive(Debug, Deserialize)]
pub struct AboutYouEnabledArgs {
    pub on: bool,
}

pub fn about_you_set_enabled<H: Host>(host: &H, a: AboutYouEnabledArgs) -> Result<(), String> {
    about(host)?.set_enabled(a.on)
}

#[derive(Debug, Deserialize)]
pub struct AboutYouAnswerArgs {
    pub id: u64,
    pub everywhere: bool,
    pub text: String,
}

/// Use a suggestion everywhere (with the card's edits) or just here.
pub fn about_you_answer<H: Host>(host: &H, a: AboutYouAnswerArgs) -> Result<(), String> {
    about(host)?.answer(a.id, a.everywhere, &a.text)
}

#[derive(Debug, Deserialize)]
pub struct AboutYouRuleArgs {
    pub old: String,
    pub new: Option<String>,
}

/// Edit a saved rule, or remove it (`new: null`).
pub fn about_you_update_rule<H: Host>(host: &H, a: AboutYouRuleArgs) -> Result<(), String> {
    about(host)?.update_rule(&a.old, a.new.as_deref())
}

/// The first message of a "Find rules" tab.
pub fn about_you_find<H: Host>(host: &H, a: AgentIdArgs) -> Result<String, String> {
    about(host)?.find_prompt(&a.agent_id)
}
