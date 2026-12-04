//! Claude's questions as ACP form elicitations (`elicitation/create`,
//! `mode: "form"`): the adapter turns AskUserQuestion into one, and MCP
//! servers may send simple ones. hmux shows the fields it understands as a
//! question card and refuses (declines) any form it can't show whole.

use serde::Serialize;
use serde_json::{Map, Value};

/// The adapter's option `_meta` key that carries an option's preview.
const PREVIEW_META_KEY: &str = "_claude/askUserQuestionOption";

/// One choice of a single- or multi-select field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuestionOption {
    /// What the answer carries (the schema's `const`).
    pub value: String,
    pub title: String,
    pub description: Option<String>,
    /// Shown in a monospace block when the option is focused or picked.
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FieldKind {
    Single { options: Vec<QuestionOption> },
    Multi { options: Vec<QuestionOption> },
    Text,
}

/// One field of a question card, keyed as in the adapter's schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuestionField {
    pub key: String,
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(flatten)]
    pub kind: FieldKind,
}

/// The card's message and fields, or `None` when hmux can't show the form
/// (url mode, or any field of a shape it doesn't know).
pub fn parse_form(params: &Value) -> Option<(String, Vec<QuestionField>)> {
    if params.get("mode").and_then(Value::as_str).unwrap_or("form") != "form" {
        return None;
    }
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let props = params.pointer("/requestedSchema/properties")?.as_object()?;
    let fields = props
        .iter()
        .map(|(key, p)| parse_field(key, p))
        .collect::<Option<Vec<_>>>()?;
    Some((message, fields))
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

fn parse_field(key: &str, p: &Value) -> Option<QuestionField> {
    let kind = match p.get("type").and_then(Value::as_str)? {
        "string" => match options(p) {
            Some(options) => FieldKind::Single { options: options? },
            None => FieldKind::Text,
        },
        "array" => FieldKind::Multi {
            options: options(p.get("items")?)??,
        },
        _ => return None,
    };
    Some(QuestionField {
        key: key.to_string(),
        title: text(p, "title"),
        description: text(p, "description"),
        kind,
    })
}

/// `None`: the schema lists no options. `Some(None)`: it lists them in a shape hmux can't read.
fn options(p: &Value) -> Option<Option<Vec<QuestionOption>>> {
    if let Some(list) = p.get("oneOf").or_else(|| p.get("anyOf")) {
        let parsed = list.as_array().map(|a| {
            a.iter()
                .map(|o| {
                    let value = o.get("const")?.as_str()?.to_string();
                    Some(QuestionOption {
                        title: text(o, "title").unwrap_or_else(|| value.clone()),
                        description: text(o, "description"),
                        preview: o
                            .pointer(&format!(
                                "/_meta/{}/preview",
                                PREVIEW_META_KEY.replace('/', "~1")
                            ))
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        value,
                    })
                })
                .collect::<Option<Vec<_>>>()
        });
        return Some(parsed.flatten());
    }
    let list = p.get("enum")?;
    Some(list.as_array().and_then(|a| {
        a.iter()
            .map(|v| {
                v.as_str().map(|s| QuestionOption {
                    value: s.to_string(),
                    title: s.to_string(),
                    description: None,
                    preview: None,
                })
            })
            .collect()
    }))
}

/// The answer content checked against the card's fields. An `Err` names the
/// field key, never the value (answers are conversation text).
pub fn answer_content(fields: &[QuestionField], content: &Value) -> Result<Value, String> {
    let given = match content {
        Value::Null => return Ok(Value::Object(Map::new())),
        Value::Object(m) => m,
        _ => return Err("content".to_string()),
    };
    let mut out = Map::new();
    for (key, v) in given {
        let field = fields
            .iter()
            .find(|f| &f.key == key)
            .ok_or_else(|| key.clone())?;
        let is_option = |s: &str, options: &[QuestionOption]| options.iter().any(|o| o.value == s);
        let ok = match (&field.kind, v) {
            (FieldKind::Text, Value::String(_)) => true,
            (FieldKind::Single { options }, Value::String(s)) => is_option(s, options),
            (FieldKind::Multi { options }, Value::Array(a)) => a
                .iter()
                .all(|x| x.as_str().is_some_and(|s| is_option(s, options))),
            _ => false,
        };
        if !ok {
            return Err(key.clone());
        }
        out.insert(key.clone(), v.clone());
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn opt(label: &str) -> Value {
        json!({"const": label, "title": label})
    }

    fn other() -> Value {
        json!({"type": "string", "title": "Other", "description": "Type your own answer, or add a note to the option you chose above (optional)."})
    }

    /// One single-select question, as the adapter sends it.
    fn single() -> Value {
        json!({"mode": "form", "sessionId": "s", "toolCallId": "t1", "message": "Which colour?", "requestedSchema": {"type": "object", "properties": {
            "question_0": {"type": "string", "title": "Colour", "oneOf": [opt("Red"), {"const": "Blue", "title": "Blue", "description": "calm"}]},
            "question_0_custom": other(),
        }}})
    }

    /// The `elicitation/create` params and the client's answer in a recorded fixture.
    fn recorded(name: &str) -> (Value, Value) {
        let path = format!(
            "{}/tests/fixtures/acp/{name}.jsonl",
            env!("CARGO_MANIFEST_DIR")
        );
        let lines: Vec<Value> = std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(&l[3..]).unwrap())
            .collect();
        let ask = lines
            .iter()
            .find(|m| m["method"] == "elicitation/create")
            .expect("an elicitation");
        let answer = lines
            .iter()
            .find(|m| {
                m.get("method").is_none() && m["id"] == ask["id"] && m.get("result").is_some()
            })
            .expect("its answer");
        (ask["params"].clone(), answer["result"]["content"].clone())
    }

    #[test]
    fn recorded_adapter_questions_parse_and_their_answers_fit() {
        let (params, content) = recorded("elicitation");
        let (message, fields) = parse_form(&params).unwrap();
        assert_eq!(message, "Which colour?");
        assert!(matches!(&fields[0].kind, FieldKind::Single { options } if options.len() == 2));
        assert_eq!(fields[1].kind, FieldKind::Text);
        assert_eq!(answer_content(&fields, &content), Ok(content));

        let (params, content) = recorded("elicitation_multi");
        let (message, fields) = parse_form(&params).unwrap();
        assert_eq!(message, "Please answer the following questions.");
        assert_eq!(
            fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(),
            [
                "question_0",
                "question_0_custom",
                "question_1",
                "question_1_custom"
            ]
        );
        assert!(matches!(&fields[2].kind, FieldKind::Multi { options } if options.len() == 2));
        assert_eq!(answer_content(&fields, &content), Ok(content));
    }

    #[test]
    fn parses_single_select_with_other() {
        let (message, fields) = parse_form(&single()).unwrap();
        assert_eq!(message, "Which colour?");
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].key, "question_0");
        assert_eq!(fields[0].title.as_deref(), Some("Colour"));
        assert_eq!(fields[0].description, None);
        let FieldKind::Single { options } = &fields[0].kind else {
            panic!("{:?}", fields[0].kind)
        };
        assert_eq!(
            options[1],
            QuestionOption {
                value: "Blue".into(),
                title: "Blue".into(),
                description: Some("calm".into()),
                preview: None
            }
        );
        assert_eq!(fields[1].key, "question_0_custom");
        assert_eq!(fields[1].title.as_deref(), Some("Other"));
        assert_eq!(fields[1].kind, FieldKind::Text);
    }

    #[test]
    fn parses_multi_select_and_previews() {
        let p = json!({"mode": "form", "message": "Pick", "requestedSchema": {"type": "object", "properties": {
            "question_0": {"type": "array", "title": "Layers", "items": {"anyOf": [
                {"const": "A", "title": "A", "_meta": {"_claude/askUserQuestionOption": {"preview": "fn a() {}"}}}, opt("B")]}},
        }}});
        let (_, fields) = parse_form(&p).unwrap();
        let FieldKind::Multi { options } = &fields[0].kind else {
            panic!("{:?}", fields[0].kind)
        };
        assert_eq!(options[0].preview.as_deref(), Some("fn a() {}"));
        assert_eq!(options[1].preview, None);
    }

    #[test]
    fn several_questions_keep_message_and_descriptions() {
        let p = json!({"mode": "form", "message": "Please answer the following questions.", "requestedSchema": {"type": "object", "properties": {
            "question_0": {"type": "string", "title": "One", "description": "First?", "oneOf": [opt("x")]},
            "question_0_custom": other(),
            "question_1": {"type": "string", "title": "Two", "description": "Second?", "oneOf": [opt("y")]},
            "question_1_custom": other(),
        }}});
        let (message, fields) = parse_form(&p).unwrap();
        assert_eq!(message, "Please answer the following questions.");
        assert_eq!(
            fields.iter().map(|f| f.key.as_str()).collect::<Vec<_>>(),
            [
                "question_0",
                "question_0_custom",
                "question_1",
                "question_1_custom"
            ]
        );
        assert_eq!(fields[2].description.as_deref(), Some("Second?"));
    }

    #[test]
    fn url_mode_is_unsupported() {
        assert_eq!(
            parse_form(
                &json!({"mode": "url", "message": "Log in", "url": "https://x", "elicitationId": "e"})
            ),
            None
        );
    }

    #[test]
    fn boolean_field_is_unsupported() {
        let p = json!({"mode": "form", "message": "m", "requestedSchema": {"type": "object", "properties": {
            "question_0": {"type": "string", "oneOf": [opt("x")]}, "ok": {"type": "boolean"}}}});
        assert_eq!(parse_form(&p), None);
    }

    #[test]
    fn plain_string_is_text() {
        let p = json!({"mode": "form", "message": "Name?", "requestedSchema": {"type": "object", "properties": {"name": {"type": "string"}}}});
        assert_eq!(parse_form(&p).unwrap().1[0].kind, FieldKind::Text);
    }

    #[test]
    fn answer_accepts_valid_and_empty() {
        let (_, fields) = parse_form(&single()).unwrap();
        let c = json!({"question_0": "Blue", "question_0_custom": "but darker"});
        assert_eq!(answer_content(&fields, &c), Ok(c.clone()));
        assert_eq!(answer_content(&fields, &json!({})), Ok(json!({})));
    }

    #[test]
    fn answer_rejects_unknown_key_and_non_option() {
        let (_, fields) = parse_form(&single()).unwrap();
        assert_eq!(
            answer_content(&fields, &json!({"question_9": "x"})),
            Err("question_9".into())
        );
        assert_eq!(
            answer_content(&fields, &json!({"question_0": "Green secret"})),
            Err("question_0".into())
        );
        assert_eq!(
            answer_content(&fields, &json!({"question_0": ["Blue"]})),
            Err("question_0".into())
        );
    }
}
