//! A tab's open cards (permissions and questions): each has an id of its own,
//! so an answer from far away reaches the card it was given to or none.

use super::*;

/// A card the adapter is waiting on.
pub(super) struct Card {
    /// The JSON-RPC id to answer.
    pub(super) rpc: Value,
    pub(super) card: AcpTabState,
    /// Made here and never used again: the adapter's ids start over with it.
    id: String,
    opened_ms: u64,
    /// See [`OpenCard::lasting_id`].
    lasting: String,
    /// How often its text has changed.
    changes: u32,
    /// The remote's call it is about, by id, and the tool the request named.
    pub(super) about: Option<(String, &'static str)>,
    /// Nothing contradicts that it is about that tool.
    pub(super) sure: bool,
}

impl Card {
    pub(super) fn new(rpc: Value, card: AcpTabState) -> Card {
        Card {
            lasting: lasting_id(&rpc, &card),
            rpc,
            card,
            id: subagents::random_token(),
            opened_ms: now_ms(),
            changes: 0,
            about: None,
            sure: false,
        }
    }

    /// Show `title` on a permission. An answer given to the old text must not
    /// count for the new one, so both ids it is answered by change; it stays the
    /// request alerts told of. False when it already says that.
    pub(super) fn retitle(&mut self, title: &str) -> bool {
        let AcpTabState::Permission {
            request_id,
            title: old,
            ..
        } = &mut self.card
        else {
            return false;
        };
        if old == title {
            return false;
        }
        *old = title.to_string();
        self.changes += 1;
        *request_id = format!("{}~{}", self.rpc, self.changes);
        self.id = subagents::random_token();
        true
    }
}

fn lasting_id(rpc: &Value, card: &AcpTabState) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    rpc.to_string().hash(&mut h);
    serde_json::to_string(card).unwrap_or_default().hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The card a tab shows, for a list of all of them.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenCard {
    pub agent_id: String,
    pub card_id: String,
    /// The same after a restart or a change of its text, when the card comes back
    /// with a new `card_id`.
    /// Not to answer by: the adapter's ids start over with it.
    pub lasting_id: String,
    pub opened_ms: u64,
    pub card: AcpTabState,
}

/// The owner's answer to an [`OpenCard`].
#[derive(Debug, Clone, PartialEq)]
pub enum CardReply {
    /// One of a permission's options, by id.
    Option(String),
    /// A question's filled fields.
    Fields(Value),
    /// The question is declined.
    Skip,
}

impl AcpRuntime {
    /// The card each tab shows now (its oldest).
    pub fn open_cards(&self) -> Vec<OpenCard> {
        self.tabs()
            .iter()
            .filter(|(_, t)| t.conn.is_some() && !t.quiet)
            .filter_map(|(agent, t)| {
                let c = t.permissions.front()?;
                Some(OpenCard {
                    agent_id: agent.clone(),
                    card_id: c.id.clone(),
                    lasting_id: c.lasting.clone(),
                    opened_ms: c.opened_ms,
                    card: c.card.clone(),
                })
            })
            .collect()
    }

    /// Answer the card `card_id`. `Ok(false)`: it is no longer the one the tab
    /// shows, and nothing was sent.
    pub fn answer_card(
        &self,
        agent_id: &str,
        card_id: &str,
        reply: CardReply,
    ) -> Result<bool, AcpError> {
        let mut tabs = self.tabs();
        let Some(tab) = tabs
            .get_mut(agent_id)
            .filter(|t| t.conn.is_some() && !t.quiet)
        else {
            return Ok(false);
        };
        let Some(open) = tab.permissions.front().filter(|c| c.id == card_id) else {
            return Ok(false);
        };
        let result = match (&open.card, reply) {
            (AcpTabState::Permission { options, .. }, CardReply::Option(id))
                if options.iter().any(|o| o.id == id) =>
            {
                self.answer_option(agent_id, tab, &id)?;
                return Ok(true);
            }
            (AcpTabState::Question { fields, .. }, CardReply::Fields(content)) => {
                question_result(fields, QuestionAnswer::Accept(content))?
            }
            (AcpTabState::Question { fields, .. }, CardReply::Skip) => {
                question_result(fields, QuestionAnswer::Decline)?
            }
            _ => return Err(AcpError::BadAnswer("wrong kind of answer".into())),
        };
        self.settle_card(agent_id, tab, result)?;
        Ok(true)
    }

    /// Answer the shown permission with the owner's pick, and remember a "don't ask
    /// again" that Claude Code can't (see [`remote_names::Allowed`]).
    pub(super) fn answer_option(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        option: &str,
    ) -> Result<(), AcpError> {
        let again = remote_names::not_again(tab, option);
        let sent = again.as_ref().map_or(option, |a| &a.once);
        self.settle_card(agent_id, tab, option_result(sent))?;
        if let Some(a) = again {
            tab.allowed.add(a.mode, a.tool);
        }
        Ok(())
    }

    /// Send `result` as the answer to the shown card, and show the next one.
    pub(super) fn settle_card(
        &self,
        agent_id: &str,
        tab: &mut Tab,
        result: Value,
    ) -> Result<(), AcpError> {
        if tab.reattaching {
            // The answer would be lost on the dropped connection; the card stays.
            return Err(AcpError::Busy);
        }
        if tab.conn.is_none() {
            return Err(AcpError::NoSuchPermission);
        }
        let Card { rpc, .. } = tab
            .permissions
            .pop_front()
            .ok_or(AcpError::NoSuchPermission)?;
        let next = tab.permissions.front().map(|c| c.card.clone());
        if next.is_none() {
            // Status first: the reply that follows the answer must land after it.
            self.hook(agent_id, HookEvent::ToolFinished);
        }
        let conn = tab.conn.as_mut().expect("checked above");
        Self::write(
            conn,
            &json!({"jsonrpc": "2.0", "id": rpc, "result": result}),
        );
        self.set_state(agent_id, tab, next.unwrap_or(AcpTabState::Running));
        self.end_if_nothing_out(agent_id, tab);
        Ok(())
    }
}

pub(super) fn option_result(option_id: &str) -> Value {
    json!({"outcome": {"outcome": "selected", "optionId": option_id}})
}

pub(super) fn question_result(
    fields: &[QuestionField],
    answer: QuestionAnswer,
) -> Result<Value, AcpError> {
    Ok(match answer {
        QuestionAnswer::Accept(content) => {
            json!({"action": "accept", "content": elicit::answer_content(fields, &content).map_err(AcpError::BadAnswer)?})
        }
        QuestionAnswer::Decline => json!({"action": "decline"}),
    })
}
