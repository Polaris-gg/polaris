//! The forms that an ACP agent puts to the user (`elicitation/create`).

use crate::provider::{Ask, AskKind, Choice, Question, short};
use serde_json::{Value, json};

/// The fields of a form that are questions, in the order they were asked. OpenCode names them
/// `q0`, `q1`, …, and a field named `<key>_custom` beside one of them takes an answer in the
/// user's own words to it: that one is no question of its own.
fn form_keys(properties: &serde_json::Map<String, Value>) -> Vec<&str> {
    let mut keys: Vec<&str> = properties.keys().map(String::as_str).filter(|key| key.strip_suffix("_custom").is_none_or(|of| !properties.contains_key(of))).collect();
    // The fields come sorted by name: `q10` is to follow `q9`.
    keys.sort_by_key(|key| (key.len(), *key));
    keys
}

/// What a form's field offers to pick from: each option's value and what it is called.
fn form_options(field: &Value) -> Vec<(&Value, Choice)> {
    let listed = field["oneOf"].as_array().or(field["items"]["anyOf"].as_array()).or(field["items"]["oneOf"].as_array());
    let named = |o: &Value| o["title"].as_str().map(str::to_owned).or_else(|| o["const"].as_str().map(str::to_owned)).unwrap_or_else(|| o["const"].to_string());
    let mut options: Vec<(&Value, Choice)> = listed.into_iter().flatten().map(|o| (&o["const"], Choice { label: short(named(o).trim(), 512), description: o["description"].as_str().unwrap_or_default().trim().to_owned() })).collect();
    if options.is_empty() && field["type"] == "boolean" {
        static YES_NO: [(Value, &str); 2] = [(Value::Bool(true), "Yes"), (Value::Bool(false), "No")];
        options = YES_NO.iter().map(|(value, label)| (value, Choice { label: (*label).into(), description: String::new() })).collect();
    }
    options
}

/// A form the agent puts to the user (`elicitation/create` in form mode, which is how OpenCode's
/// question tool asks): a question for each of its fields. `None`: nothing in it can be asked.
pub(super) fn form_of(params: &Value, rpc: &Value) -> Option<Ask> {
    let properties = params["requestedSchema"]["properties"].as_object().filter(|_| params["mode"].as_str().is_none_or(|mode| mode == "form"))?;
    let words = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let questions: Vec<Question> = form_keys(properties)
        .into_iter()
        .map(|key| {
            let field = &properties[key];
            let options: Vec<Choice> = form_options(field).into_iter().map(|(_, choice)| choice).collect();
            let title = words(&field["title"]);
            Question {
                header: title.clone().unwrap_or_else(|| "Question".into()),
                question: words(&field["description"]).or(title).or_else(|| words(&params["message"])).unwrap_or_else(|| key.to_owned()).chars().take(8000).collect(),
                multi: field["type"] == "array",
                // Words of the user's own are an answer where the form has a field for them,
                // or where there is nothing to pick from.
                choices_only: !options.is_empty() && !properties.contains_key(&format!("{key}_custom")),
                options,
            }
        })
        .collect();
    if questions.is_empty() {
        return None;
    }
    let id = words(&params["toolCallId"]).unwrap_or_else(|| format!("form#{rpc}"));
    Some(Ask { id, kind: AskKind::Questions, tool: "question".into(), questions, ..Default::default() })
}

/// A form that nobody answers, or that the user turned down.
pub(super) fn form_refused() -> Value {
    json!({"action": "cancel"})
}

/// The options that `said` names, where it is nothing but options: one of them, or several
/// with ", " between them, as the app joins what was picked.
pub(super) fn picked_of<'a>(said: &str, options: &[(&'a Value, Choice)]) -> Option<Vec<&'a Value>> {
    if let Some((value, _)) = options.iter().find(|(_, choice)| choice.label == said) {
        return Some(vec![*value]);
    }
    options.iter().find_map(|(value, choice)| {
        let rest = said.strip_prefix(choice.label.as_str())?.strip_prefix(", ")?;
        let mut picked = vec![*value];
        picked.extend(picked_of(rest, options)?);
        Some(picked)
    })
}

/// The content a form is answered with: under each field's name what was said to its question.
/// `None`: an answer the form cannot take (words where only its options count, or no number
/// where one is asked for).
pub(super) fn form_content(params: &Value, answers: &[(String, String)]) -> Option<Value> {
    let properties = params["requestedSchema"]["properties"].as_object()?;
    let mut content = serde_json::Map::new();
    for (key, (_, said)) in form_keys(properties).into_iter().zip(answers) {
        let (field, said) = (&properties[key], said.trim());
        let options = form_options(field);
        let custom = format!("{key}_custom");
        // One answer has one option: several are words of the user's own there.
        let picked = picked_of(said, &options).filter(|picked| field["type"] == "array" || picked.len() == 1);
        match (picked, field["type"].as_str()) {
            (Some(picked), Some("array")) => content.insert(key.to_owned(), json!(picked)),
            (Some(picked), _) => content.insert(key.to_owned(), picked[0].clone()),
            (None, _) if properties.contains_key(&custom) => content.insert(custom, json!(said)),
            (None, _) if !options.is_empty() => return None,
            (None, Some("number")) => content.insert(key.to_owned(), json!(said.parse::<f64>().ok()?)),
            (None, Some("integer")) => content.insert(key.to_owned(), json!(said.parse::<i64>().ok()?)),
            (None, _) => content.insert(key.to_owned(), json!(said)),
        };
    }
    Some(Value::Object(content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::Asks;
    use super::super::played::{form_request, turn_request};
    use super::super::turn::Turn;
    use crate::catalog::Access;
    use crate::provider::{AgentEvent, Answer, Decision};

    #[test]
    fn a_form_is_put_as_questions_and_answered_under_its_fields() {
        use crate::model::ProviderKind::OpenCode;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let req = turn_request(OpenCode, Access::Full, true);
        let mut turn = Turn::of(&tx, &req, Asks::Plain);
        assert_eq!(turn.form(&form_request(), &json!(0)), None);
        let ask = match rx.try_recv() {
            Ok(AgentEvent::Ask(ask)) => ask,
            other => panic!("{other:?}"),
        };
        assert_eq!((ask.id.as_str(), ask.kind, ask.questions.len()), ("call_5a", AskKind::Questions, 2));
        let (colour, sizes) = (&ask.questions[0], &ask.questions[1]);
        assert_eq!((colour.header.as_str(), colour.question.as_str(), colour.multi, colour.choices_only), ("Button colour", "Which colour should the button be?", false, false));
        assert_eq!(colour.options, [Choice { label: "Red".into(), description: "Make the button red.".into() }, Choice { label: "Blue".into(), description: "Make the button blue.".into() }]);
        assert_eq!((sizes.header.as_str(), sizes.multi, sizes.choices_only), ("Sizes", true, false));
        assert_eq!(sizes.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Small", "Medium", "Large, tall"]);
        // What was picked goes back as the options' values; several come joined, and a name
        // with a comma of its own is still one option.
        let say = |colour: &str, sizes: &str| Answer { id: "call_5a".into(), decision: Decision::Approve, answers: vec![("Which colour should the button be?".into(), colour.into()), ("Which sizes should be shipped?".into(), sizes.into())] };
        let sent = turn.answered(say("Blue", "Small, Large, tall"));
        assert_eq!(sent, Some(json!({"jsonrpc":"2.0","id":0,"result":{"action":"accept","content":{"q0":"blue","q1":["S","L"]}}})));
        assert_eq!(rx.try_recv(), Ok(AgentEvent::AskGone("call_5a".into())));
        // Words of the user's own go in the field the form has for them.
        let content = |colour: &str, sizes: &str| form_content(&form_request(), &say(colour, sizes).answers);
        assert_eq!(content("Teal, like the logo", "Medium"), Some(json!({"q0_custom":"Teal, like the logo","q1":["M"]})));
        assert_eq!(content("Red", "whatever fits"), Some(json!({"q0":"red","q1_custom":"whatever fits"})));
    }

    #[test]
    fn a_form_takes_only_what_its_fields_can_hold() {
        let params = json!({"mode":"form","message":"Before I go on","requestedSchema":{"type":"object","properties":{
            "sure":{"type":"boolean","title":"Go on?"},
            "name":{"type":"string","description":"What should the script be called?"},
            "runs":{"type":"integer","title":"Runs"},
            "runner":{"type":"string","title":"Runner","oneOf":[{"const":"vitest"},{"const":"jest"}]}}}});
        // By name: the fields come sorted, and one without a name for itself is told by its key.
        let ask = form_of(&params, &json!(7)).unwrap();
        assert_eq!(ask.id, "form#7");
        assert_eq!(ask.questions.iter().map(|q| (q.header.as_str(), q.question.as_str(), q.options.len(), q.choices_only)).collect::<Vec<_>>(), [
            ("Question", "What should the script be called?", 0, false),
            ("Runs", "Runs", 0, false),
            ("Go on?", "Go on?", 2, true),
            ("Runner", "Runner", 2, true),
        ]);
        let said = |answers: [&str; 4]| form_content(&params, &answers.map(|a| (String::new(), a.to_owned())));
        assert_eq!(said(["check", "10", "Yes", "jest"]), Some(json!({"name":"check","runs":10,"sure":true,"runner":"jest"})));
        // No number, or none of the options where the form has no field for other words.
        assert_eq!(said(["check", "ten", "Yes", "jest"]), None);
        assert_eq!(said(["check", "10", "Yes", "mocha"]), None);
        // Another mode (a page to open) is no form, and neither is one without fields.
        assert!(form_of(&json!({"mode":"url","url":"https://example.com","requestedSchema":{"properties":{"a":{"type":"string"}}}}), &json!(1)).is_none());
        assert!(form_of(&json!({"mode":"form","requestedSchema":{"type":"object","properties":{}}}), &json!(1)).is_none());
    }
}
