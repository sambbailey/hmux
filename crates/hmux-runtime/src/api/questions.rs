//! Everything that waits on the owner, in one list: ticket questions and
//! agents' cards. For answering from somewhere else than the tab itself.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::NoArgs;
use crate::acp_runtime::{
    AcpRuntime, AcpTabState, CardReply, OpenCard, PermissionOption, QuestionField,
};
use crate::app_state::{lock, CoreState};
use crate::host::Host;
use crate::tickets::commands::{answer_owner_ask, owner_asks, AskOption, AskReply, OwnerAsk};
use crate::tickets::engine::TicketEngine;
use hmux_core::ids::AgentId;
use hmux_core::store::Store;

/// One question. `key` names it and no other, ever.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenQuestion {
    pub key: String,
    /// The same question after the server restarted, unlike `key`. To know it
    /// again, not to answer it.
    #[serde(skip)]
    pub lasting: String,
    pub asked_ms: u64,
    pub workspace_id: String,
    pub workspace_name: String,
    /// `T-87`, a tab's name, or `<subagent> · <lead>`.
    pub from: String,
    /// The tab that asks: a subagent's own, or the ticket's last one. None once
    /// that tab is gone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(flatten)]
    pub ask: Ask,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Ask {
    Ticket {
        question: String,
        detail: Option<String>,
        file: Option<String>,
        approval: bool,
        /// `detail` is what approving changes in the plan.
        plan_change: bool,
        ticket_id: u32,
        ticket_title: String,
        /// Designs to pick from; an answer is one's name.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        options: Vec<AskOption>,
        /// The label of why it must reach the owner.
        #[serde(skip_serializing_if = "Option::is_none")]
        must_ask: Option<String>,
    },
    Question {
        message: String,
        fields: Vec<QuestionField>,
    },
    Permission {
        title: String,
        options: Vec<PermissionOption>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Reply {
    Text { text: String },
    Changes { text: String },
    Approve,
    Skip,
    Fields { content: Value },
    Option { option_id: String },
}

#[derive(Debug, Deserialize)]
pub struct AnswerOpenQuestionArgs {
    pub key: String,
    pub reply: Reply,
}

/// `answered: false`: the question is no longer open, and nothing was sent.
#[derive(Debug, PartialEq, Serialize)]
pub struct Answered {
    pub answered: bool,
}

/// The longest-waiting first.
pub fn open_questions<H: Host>(host: &H, _: NoArgs) -> Result<Vec<OpenQuestion>, String> {
    let state = host.state();
    list(&state.core, host.ticket_engine(), state.acp.get())
}

pub fn answer_open_question<H: Host>(
    host: &H,
    a: AnswerOpenQuestionArgs,
) -> Result<Answered, String> {
    let answered = answer(
        host.ticket_engine(),
        host.state().acp.get(),
        &a.key,
        a.reply,
    )?;
    Ok(Answered { answered })
}

/// What a key names.
#[derive(Debug, PartialEq)]
enum Key<'a> {
    Ticket {
        project: &'a str,
        ticket: u32,
        ask_id: i64,
    },
    Card {
        agent: &'a str,
        card: &'a str,
    },
}

fn ticket_key(a: &OwnerAsk) -> String {
    format!("ticket:{}:{}:{}", a.project, a.ticket, a.ask_id)
}

fn card_key(c: &OpenCard) -> String {
    format!("card:{}:{}", c.agent_id, c.card_id)
}

fn parse(key: &str) -> Option<Key<'_>> {
    let (kind, rest) = key.split_once(':')?;
    let (rest, last) = rest.rsplit_once(':')?;
    match kind {
        "ticket" => {
            let (project, ticket) = rest.rsplit_once(':')?;
            Some(Key::Ticket {
                project,
                ticket: ticket.parse().ok()?,
                ask_id: last.parse().ok()?,
            })
        }
        "card" => Some(Key::Card {
            agent: rest,
            card: last,
        }),
        _ => None,
    }
}

/// Each source is read on its own: no two of their locks are held together.
pub(crate) fn list(
    core: &CoreState,
    eng: Option<&TicketEngine>,
    acp: Option<&AcpRuntime>,
) -> Result<Vec<OpenQuestion>, String> {
    let workspaces: Vec<(String, String)> = lock(&core.store)
        .workspaces
        .iter()
        .map(|w| (w.id.0.clone(), w.name.clone()))
        .collect();
    let mut out = vec![];
    if let Some(eng) = eng {
        for (id, name) in &workspaces {
            for a in owner_asks(eng, id).map_err(|e| e.to_string())? {
                let (ticket, run) = eng
                    .with_db(|db| -> anyhow::Result<_> {
                        Ok((db.ticket(id, a.ticket)?, db.last_run(id, a.ticket)?))
                    })
                    .map_err(|e| e.to_string())?;
                let agent_id = run
                    .map(|r| r.agent_id)
                    .filter(|a| lock(&core.store).agent(&AgentId(a.clone())).is_some());
                out.push(OpenQuestion {
                    key: ticket_key(&a),
                    lasting: ticket_key(&a),
                    asked_ms: a.asked_ms,
                    workspace_id: id.clone(),
                    workspace_name: name.clone(),
                    from: eng.label_of(id, a.ticket),
                    agent_id,
                    ask: Ask::Ticket {
                        question: a.question,
                        detail: a.detail,
                        file: a.file,
                        approval: a.approval,
                        plan_change: a.plan_change,
                        ticket_id: a.ticket,
                        ticket_title: ticket.map(|t| t.title).unwrap_or_default(),
                        options: a.options,
                        must_ask: a.must_ask,
                    },
                });
            }
        }
    }
    for c in acp.map(AcpRuntime::open_cards).unwrap_or_default() {
        let key = card_key(&c);
        let lasting = format!("card:{}:{}", c.agent_id, c.lasting_id);
        let ask = match c.card {
            AcpTabState::Permission { title, options, .. } => Ask::Permission { title, options },
            AcpTabState::Question {
                message, fields, ..
            } => Ask::Question { message, fields },
            _ => continue,
        };
        let Some((workspace_id, tab)) = tab_name(&lock(&core.store), &c.agent_id) else {
            continue;
        };
        let ticket = eng.and_then(|e| {
            let run = e.with_db(|db| db.run_by_agent(&c.agent_id)).ok()??;
            Some(e.label_of(&run.project_id, run.ticket_id))
        });
        let workspace_name = workspaces
            .iter()
            .find(|(id, _)| *id == workspace_id)
            .map(|(_, n)| n.clone())
            .unwrap_or_default();
        out.push(OpenQuestion {
            key,
            lasting,
            asked_ms: c.opened_ms,
            workspace_id,
            workspace_name,
            from: ticket.unwrap_or(tab),
            agent_id: Some(c.agent_id),
            ask,
        });
    }
    out.sort_by(|a, b| (a.asked_ms, &a.key).cmp(&(b.asked_ms, &b.key)));
    Ok(out)
}

/// The agent's workspace, and its name with its lead's.
fn tab_name(store: &Store, agent: &str) -> Option<(String, String)> {
    let a = store.agent(&AgentId(agent.to_string()))?;
    let lead = a
        .acp
        .as_ref()
        .and_then(|i| i.parent_id.clone())
        .and_then(|p| store.agent(&AgentId(p)));
    let name = match lead {
        Some(lead) => format!("{} · {}", a.name, lead.name),
        None => a.name.clone(),
    };
    Some((a.workspace_id.0.clone(), name))
}

pub(crate) fn answer(
    eng: Option<&TicketEngine>,
    acp: Option<&AcpRuntime>,
    key: &str,
    reply: Reply,
) -> Result<bool, String> {
    const WRONG: &str = "that is not an answer to this question";
    match parse(key).ok_or("not a question's key")? {
        Key::Ticket {
            project,
            ticket,
            ask_id,
        } => {
            let reply = match reply {
                Reply::Text { text } => AskReply::Text(text),
                Reply::Changes { text } => AskReply::Changes(text),
                Reply::Approve => AskReply::Approve,
                _ => return Err(WRONG.into()),
            };
            let eng = eng.ok_or("the board is not ready")?;
            answer_owner_ask(eng, project, ticket, ask_id, reply).map_err(|e| e.to_string())
        }
        Key::Card { agent, card } => {
            let reply = match reply {
                Reply::Option { option_id } => CardReply::Option(option_id),
                Reply::Fields { content } => CardReply::Fields(content),
                Reply::Skip => CardReply::Skip,
                _ => return Err(WRONG.into()),
            };
            let acp = acp.ok_or("Claude tabs are not ready")?;
            acp.answer_card(agent, card, reply)
                .map_err(|e| e.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_back_and_nothing_else_does() {
        assert_eq!(
            parse("ticket:w:1:87:12"),
            Some(Key::Ticket {
                project: "w:1",
                ticket: 87,
                ask_id: 12
            })
        );
        assert_eq!(
            parse("card:a-1:tok"),
            Some(Key::Card {
                agent: "a-1",
                card: "tok"
            })
        );
        for bad in ["", "ticket", "ticket:w:x:1", "ticket:w:1", "other:a:b"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
