//! Everything that waits on the owner, in one list: ticket questions, agents'
//! cards, and planners' questions and plans. For answering from somewhere else
//! than the tab itself.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::NoArgs;
use crate::acp_runtime::{
    AcpRuntime, AcpTabState, CardReply, FieldKind, OpenCard, PermissionOption, QuestionField,
    QuestionOption,
};
use crate::app_state::{lock, CoreState};
use crate::host::Host;
use crate::tickets::autoplan::PlanQuestion;
use crate::tickets::commands::{
    answer_owner_ask, owner_asks, ticket_park, AskOption, AskReply, OwnerAsk,
};
use crate::tickets::engine::TicketEngine;
use crate::tickets::plan::ticket_plan_approve;
use crate::tickets::waiting::{plan_waits, tell_planner, PlanWait, Wait};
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
        /// Approving approves the ticket's whole plan. An app that does not
        /// know the field shows it as any approval.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        plan_approval: bool,
    },
    Question {
        message: String,
        fields: Vec<QuestionField>,
        /// Of a planner's question.
        #[serde(skip_serializing_if = "Option::is_none")]
        ticket_id: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        ticket_title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        must_ask: Option<String>,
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
    /// A planner's question.
    Plan {
        project: &'a str,
        ticket: u32,
        ask_id: i64,
    },
    /// A plan to approve.
    Ready {
        project: &'a str,
        ticket: u32,
        revision: &'a str,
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
        "plan" | "ready" => {
            let (project, ticket) = rest.rsplit_once(':')?;
            let ticket = ticket.parse().ok()?;
            Some(if kind == "plan" {
                Key::Plan {
                    project,
                    ticket,
                    ask_id: last.parse().ok()?,
                }
            } else {
                Key::Ready {
                    project,
                    ticket,
                    revision: last,
                }
            })
        }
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
                        plan_approval: false,
                    },
                });
            }
            for w in plan_waits(eng, id).map_err(|e| e.to_string())? {
                let agent_id = w
                    .planner
                    .clone()
                    .filter(|a| lock(&core.store).agent(&AgentId(a.clone())).is_some());
                let from = eng.label_of(id, w.ticket);
                let asked_ms = w.asked_ms;
                let (key, ask) = plan_entry(id, w);
                out.push(OpenQuestion {
                    lasting: key.clone(),
                    key,
                    asked_ms,
                    workspace_id: id.clone(),
                    workspace_name: name.clone(),
                    from,
                    agent_id,
                    ask,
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
            } => Ask::Question {
                message,
                fields,
                ticket_id: None,
                ticket_title: None,
                must_ask: None,
            },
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

/// A planning wait's key and what it asks.
fn plan_entry(project: &str, w: PlanWait) -> (String, Ask) {
    let ticket = w.ticket;
    match w.what {
        Wait::Asking {
            ask_id,
            questions,
            must_ask,
        } => (
            format!("plan:{project}:{ticket}:{ask_id}"),
            Ask::Question {
                message: questions[0].question.clone(),
                fields: plan_fields(&questions),
                ticket_id: Some(ticket),
                ticket_title: Some(w.title),
                must_ask,
            },
        ),
        Wait::Ready {
            revision,
            why,
            detail,
        } => (
            format!("ready:{project}:{ticket}:{revision}"),
            Ask::Ticket {
                question: why,
                detail: Some(detail),
                file: None,
                approval: true,
                // Never approved from one line: older apps open the plan first.
                plan_change: true,
                ticket_id: ticket,
                ticket_title: w.title,
                options: Vec::new(),
                must_ask: None,
                plan_approval: true,
            },
        ),
    }
}

/// The card a planner's questions are on (the UI's `planCard`).
fn plan_fields(questions: &[PlanQuestion]) -> Vec<QuestionField> {
    let one = questions.len() == 1;
    let given = |s: &str| (!s.is_empty()).then(|| s.to_string());
    let mut out = vec![];
    for (i, q) in questions.iter().enumerate() {
        let lead = if one { "" } else { q.question.as_str() };
        let description = [lead, q.detail.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let description = given(&description);
        let own = |title: Option<&str>, description| QuestionField {
            key: format!("own{i}"),
            title: title.map(str::to_string),
            description,
            kind: FieldKind::Text,
        };
        if q.choices.is_empty() {
            out.push(own(None, description));
            continue;
        }
        let options = q
            .choices
            .iter()
            .enumerate()
            .map(|(n, c)| QuestionOption {
                value: n.to_string(),
                title: c.name.clone(),
                description: given(&c.line),
                preview: None,
            })
            .collect();
        out.push(QuestionField {
            key: format!("q{i}"),
            title: None,
            description,
            kind: FieldKind::Single { options },
        });
        out.push(own(Some("Other"), None));
    }
    out
}

/// What the planner reads when the owner skips its question (the UI's
/// `YOUR_PICK`).
const YOUR_PICK: &str = "Go with your own pick.";

/// The card's answers as the planner's message (the UI's `planAnswer`). None
/// when nothing was answered.
fn plan_answer(questions: &[PlanQuestion], content: &Value) -> Option<String> {
    let mut any = false;
    let answers: Vec<String> = questions
        .iter()
        .enumerate()
        .map(|(i, q)| {
            let text = |k: String| content.get(k).and_then(Value::as_str);
            let pick = text(format!("q{i}"))
                .and_then(|v| v.parse::<usize>().ok())
                .and_then(|n| q.choices.get(n))
                .map(|c| unmarked(&c.name));
            let own = text(format!("own{i}")).map(str::trim);
            let said: Vec<&str> = [pick, own]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect();
            any |= !said.is_empty();
            match said.is_empty() {
                true => "Not answered.".to_string(),
                false => said.join("\n"),
            }
        })
        .collect();
    any.then(|| match answers.as_slice() {
        [only] => only.clone(),
        _ => questions
            .iter()
            .zip(&answers)
            .map(|(q, a)| format!("{}\n{a}", q.question))
            .collect::<Vec<_>>()
            .join("\n\n"),
    })
}

/// A choice's name without its "(recommended)".
fn unmarked(name: &str) -> &str {
    const MARK: &str = "(recommended)";
    let t = name.trim_end();
    match t.len().checked_sub(MARK.len()) {
        Some(at) if t.is_char_boundary(at) && t[at..].eq_ignore_ascii_case(MARK) => {
            t[..at].trim_end()
        }
        _ => name,
    }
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
        Key::Plan {
            project,
            ticket,
            ask_id,
        } => {
            let eng = eng.ok_or("the board is not ready")?;
            let waits = plan_waits(eng, project).map_err(|e| e.to_string())?;
            let open = waits.into_iter().find(|w| w.ticket == ticket);
            let Some(PlanWait {
                planner,
                what:
                    Wait::Asking {
                        ask_id: open_id,
                        questions,
                        ..
                    },
                ..
            }) = open
            else {
                return Ok(false);
            };
            if open_id != ask_id {
                return Ok(false);
            }
            let text = match reply {
                Reply::Fields { content } => {
                    plan_answer(&questions, &content).ok_or("nothing was answered")?
                }
                Reply::Text { text } if !text.trim().is_empty() => text.trim().to_string(),
                Reply::Skip => YOUR_PICK.to_string(),
                _ => return Err(WRONG.into()),
            };
            to_planner(eng, acp, ticket, planner.as_deref(), &text)?;
            Ok(true)
        }
        Key::Ready {
            project,
            ticket,
            revision,
        } => {
            let eng = eng.ok_or("the board is not ready")?;
            let waits = plan_waits(eng, project).map_err(|e| e.to_string())?;
            let open = waits.into_iter().find(|w| {
                w.ticket == ticket
                    && matches!(&w.what, Wait::Ready { revision: r, .. } if r == revision)
            });
            let Some(open) = open else {
                return Ok(false);
            };
            match reply {
                Reply::Approve => {
                    ticket_plan_approve(eng, project, ticket).map_err(|e| format!("{e:#}"))?;
                }
                Reply::Changes { text } if !text.trim().is_empty() => {
                    // As the ticket page: a message to the planner holds the
                    // ticket. Refused when there is nothing to hold.
                    let _ = ticket_park(eng, project, ticket);
                    to_planner(eng, acp, ticket, open.planner.as_deref(), text.trim())?;
                }
                _ => return Err(WRONG.into()),
            }
            Ok(true)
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

fn to_planner(
    eng: &TicketEngine,
    acp: Option<&AcpRuntime>,
    ticket: u32,
    planner: Option<&str>,
    text: &str,
) -> Result<(), String> {
    if let (Some(acp), Some(agent)) = (acp, planner) {
        acp.owner_wrote(agent);
    }
    tell_planner(eng, ticket, planner, text).map_err(|e| format!("{e:#}"))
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
        assert_eq!(
            parse("plan:w:1:87:12"),
            Some(Key::Plan {
                project: "w:1",
                ticket: 87,
                ask_id: 12
            })
        );
        assert_eq!(
            parse("ready:w:87:0af3"),
            Some(Key::Ready {
                project: "w",
                ticket: 87,
                revision: "0af3"
            })
        );
        for bad in [
            "",
            "plan:w:1",
            "ready:w:x:1",
            "ticket",
            "ticket:w:x:1",
            "ticket:w:1",
            "other:a:b",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
    #[test]
    fn several_questions_are_answered_each_under_its_own() {
        let ask = |question: &str| PlanQuestion {
            question: question.into(),
            detail: String::new(),
            choices: vec![],
        };
        let two = [ask("Where?"), ask("When?")];
        assert_eq!(
            plan_answer(&two, &serde_json::json!({"own0": "here"})).unwrap(),
            "Where?\nhere\n\nWhen?\nNot answered."
        );
        assert_eq!(plan_answer(&two, &serde_json::json!({})), None);
        assert_eq!(unmarked("SQLite (Recommended) "), "SQLite");
        assert_eq!(unmarked("é"), "é");
    }
}
