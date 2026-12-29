//! What an MCP server wants from the user before it goes on, asked through Codex: to use an app,
//! say (`CodexMcpElicitation.ts` in the Electron app). It comes as a form. Only leave can be
//! given here and nothing typed, so a form that wants more is declined, and so is a link that is
//! to be opened.

use super::{Decision, Offer};
use serde_json::{Map, Value, json};

/// The app it is about, by the first name there is.
pub(super) fn app(p: &Value) -> String {
    let word = |v: &Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
    let about = &p["_meta"];
    let named = [&about["app_name"], &about["appName"], &about["app"], &about["target"]["app"], &about["target"]["name"], &about["tool_params"]["app_name"], &about["tool_params"]["app"]];
    named.into_iter().find_map(word).or_else(|| in_the_words(p["message"].as_str()?)).or_else(|| [&about["connector_name"], &about["connectorName"], &p["serverName"]].into_iter().find_map(word)).unwrap_or_default()
}

/// "Allow ChatGPT to use Safari?" is about Safari.
fn in_the_words(message: &str) -> Option<String> {
    const ASKS: &str = "allow chatgpt to use ";
    let start = message.get(..ASKS.len())?;
    let name = message[ASKS.len()..].strip_suffix('?')?;
    (start.eq_ignore_ascii_case(ASKS) && !name.is_empty() && !name.contains('\n')).then(|| name.to_owned())
}

/// The answers it takes. Leave that lasts is among them only where the server offers it.
pub(super) fn offers(p: &Value) -> Vec<Offer> {
    // The names the server has for leave that lasts; an empty one is not much of a name.
    let mut lasting: Vec<(Decision, String)> = vec![];
    let mut offer = |decision: Decision, name: &str| {
        lasting.retain(|(known, _)| *known != decision);
        lasting.push((decision, name.trim().to_owned()));
    };
    let persist = &p["_meta"]["persist"];
    for word in persist.as_str().into_iter().chain(persist.as_array().into_iter().flatten().filter_map(Value::as_str)) {
        if let Some(decision) = lasts(word) {
            offer(decision, "");
        }
    }
    if p["_meta"]["allowPersistentApproval"] == true {
        offer(Decision::AlwaysAllow, "");
    }
    for (key, field) in fields(p).into_iter().flatten() {
        for (value, name) in options(field) {
            if let Some(decision) = lasts(value) {
                offer(decision, name);
            }
        }
        if is_lasting(key, field) {
            offer(Decision::AlwaysAllow, field["title"].as_str().unwrap_or_default());
        }
    }
    let named = |decision: Decision| {
        let (_, name) = lasting.iter().find(|(offered, _)| *offered == decision && takes(p, decision))?;
        Some(if name.is_empty() { Offer::of(decision) } else { Offer { label: name.clone(), ..Offer::of(decision) } })
    };
    [Some(Offer::of(Decision::Cancel)), Some(Offer::of(Decision::Decline)), named(Decision::ApproveForSession), named(Decision::AlwaysAllow), Some(Offer::of(Decision::Approve))].into_iter().flatten().collect()
}

/// Whether the server would take `decision` for the leave it is.
pub(super) fn takes(p: &Value, decision: Decision) -> bool {
    answer(p, decision)["action"] == "accept"
}

/// The answer as the server gets it.
pub(super) fn answer(p: &Value, decision: Decision) -> Value {
    let lasting = match decision {
        Decision::Approve => None,
        Decision::ApproveForSession => Some("session"),
        Decision::AlwaysAllow => Some("always"),
        Decision::Decline => return json!({"action": "decline"}),
        Decision::Cancel => return json!({"action": "cancel"}),
    };
    if p["mode"] == "url" {
        return json!({"action": "decline"});
    }
    let mut out = json!({"action": "accept"});
    if let Some(lasting) = lasting {
        out["_meta"] = json!({"persist": lasting});
    }
    if let Some(fields) = fields(p) {
        let mut content = Map::new();
        for (key, field) in fields {
            let once = |value: &str| {
                let value = value.to_lowercase();
                lasts(&value).is_none() && ["once", "accept", "approve", "allow"].iter().any(|word| value.contains(word))
            };
            let fits = |value: &str| if lasting.is_some() { lasts(value) == Some(decision) } else { once(value) };
            if let Some((value, _)) = options(field).into_iter().find(|(value, _)| fits(value)) {
                content.insert(key.clone(), json!(value));
            } else if is_lasting(key, field) {
                content.insert(key.clone(), json!(decision == Decision::AlwaysAllow));
            } else if !field["default"].is_null() {
                content.insert(key.clone(), field["default"].clone());
            }
        }
        // Something is missing that only the user could type.
        if p["requestedSchema"]["required"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|key| !content.contains_key(key)) {
            return json!({"action": "decline"});
        }
        out["content"] = Value::Object(content);
    }
    out
}

/// The fields of the form. `None`: it has no form.
fn fields(p: &Value) -> Option<impl Iterator<Item = (&String, &Value)>> {
    let form = p["requestedSchema"].as_object().filter(|_| p["mode"] != "url")?;
    Some(form.get("properties").and_then(Value::as_object).into_iter().flatten())
}

/// What a field can be, with the names for it.
fn options(field: &Value) -> Vec<(&str, &str)> {
    if let Some(options) = field["oneOf"].as_array() {
        return options.iter().filter_map(|o| Some((o["const"].as_str()?, o["title"].as_str().unwrap_or_default()))).collect();
    }
    let values = field["enum"].as_array().into_iter().flatten().enumerate();
    values.filter_map(|(at, value)| Some((value.as_str()?, field["enumNames"][at].as_str().unwrap_or_default()))).collect()
}

/// Leave that a word says is to last, and how long.
fn lasts(word: &str) -> Option<Decision> {
    let word = word.to_lowercase();
    if word.contains("session") {
        return Some(Decision::ApproveForSession);
    }
    ["always", "permanent", "forever", "persistent"].iter().any(|w| word.contains(w)).then_some(Decision::AlwaysAllow)
}

/// A yes or no to whether the leave is to last.
fn is_lasting(key: &str, field: &Value) -> bool {
    let words = [Some(key), field["title"].as_str(), field["description"].as_str()];
    field["type"] == "boolean" && (key.eq_ignore_ascii_case("persist") || words.into_iter().flatten().any(|word| lasts(word).is_some()))
}

/// The Electron app's cases (`CodexMcpElicitation.test.ts`).
#[cfg(test)]
mod tests {
    use super::*;
    use Decision::{AlwaysAllow, Approve, ApproveForSession, Cancel, Decline};

    fn safari() -> Value {
        json!({
            "mode": "form", "message": "Allow ChatGPT to use Safari?", "serverName": "computer-use", "threadId": "t", "turnId": "u",
            "_meta": {"app_name": "Safari", "persist": ["session", "always"]},
            "requestedSchema": {"type": "object", "required": ["approval"], "properties": {"approval": {"type": "string", "oneOf": [
                {"const": "once", "title": "Allow once"}, {"const": "session", "title": "Allow for this session"}, {"const": "always", "title": "Always allow Safari"},
            ]}}},
        })
    }

    fn with(mut p: Value, key: &str, value: Value) -> Value {
        p[key] = value;
        p
    }

    fn offered(p: &Value) -> Vec<(Decision, String)> {
        offers(p).into_iter().map(|o| (o.decision, o.label)).collect()
    }

    #[test]
    fn the_app_and_the_answers_the_server_offers() {
        let named = |decision: Decision, name: &str| (decision, name.to_owned());
        assert_eq!(app(&safari()), "Safari");
        assert_eq!(offered(&safari()), [named(Cancel, "Cancel"), named(Decline, "Decline"), named(ApproveForSession, "Allow for this session"), named(AlwaysAllow, "Always allow Safari"), named(Approve, "Approve")]);
        // Without names of the server's own they have the usual ones.
        let plain = with(safari(), "requestedSchema", Value::Null);
        assert_eq!(offered(&plain)[2..4], [named(ApproveForSession, "Always allow this session"), named(AlwaysAllow, "Always allow")]);
        assert_eq!(answer(&plain, Approve), json!({"action": "accept"}));
        // Nothing says that leave could last.
        let once = with(with(safari(), "_meta", Value::Null), "requestedSchema", json!({"type": "object", "properties": {}}));
        assert_eq!(offered(&once), [named(Cancel, "Cancel"), named(Decline, "Decline"), named(Approve, "Approve")]);
        assert_eq!(app(&once), "Safari", "its question names it");
        assert_eq!(app(&with(once.clone(), "message", json!("May I?"))), "computer-use");
        assert_eq!(app(&with(once, "message", json!("Allow ChatGPT to use é"))), "computer-use");
    }

    #[test]
    fn each_answer_fills_the_form() {
        let p = safari();
        assert_eq!(answer(&p, Approve), json!({"action": "accept", "content": {"approval": "once"}}));
        assert_eq!(answer(&p, ApproveForSession), json!({"action": "accept", "_meta": {"persist": "session"}, "content": {"approval": "session"}}));
        assert_eq!(answer(&p, AlwaysAllow), json!({"action": "accept", "_meta": {"persist": "always"}, "content": {"approval": "always"}}));
        assert_eq!((answer(&p, Decline), answer(&p, Cancel)), (json!({"action": "decline"}), json!({"action": "cancel"})));
    }

    #[test]
    fn a_box_to_tick_for_leave_that_lasts() {
        let form = json!({"type": "object", "properties": {"always": {"type": "boolean", "title": "Always allow Safari"}, "why": {"type": "string", "default": "asked"}}});
        let p = with(with(safari(), "_meta", json!({"app_name": "Safari"})), "requestedSchema", form);
        assert_eq!(offered(&p)[2], (AlwaysAllow, "Always allow Safari".to_owned()));
        assert_eq!(answer(&p, AlwaysAllow), json!({"action": "accept", "_meta": {"persist": "always"}, "content": {"always": true, "why": "asked"}}));
        assert_eq!(answer(&p, Approve)["content"], json!({"always": false, "why": "asked"}));
    }

    #[test]
    fn parts_that_are_null_are_not_there() {
        let about = json!({"app_name": null, "appName": "Safari", "connector_name": null, "persist": null, "target": null, "tool_params": null});
        let form = json!({"type": "object", "required": ["approval"], "properties": {"approval": {"type": "string", "title": null, "description": null, "default": null, "enum": ["once", "always"], "enumNames": null}}});
        let p = with(with(safari(), "_meta", about), "requestedSchema", form);
        assert_eq!((app(&p).as_str(), offered(&p)[2].0), ("Safari", AlwaysAllow));
        assert_eq!(answer(&p, AlwaysAllow), json!({"action": "accept", "_meta": {"persist": "always"}, "content": {"approval": "always"}}));
    }

    #[test]
    fn what_leave_alone_cannot_answer_is_declined() {
        let form = |field: Value| json!({"type": "object", "required": ["it"], "properties": {"it": field}});
        let typed = with(safari(), "requestedSchema", form(json!({"type": "string", "format": "email"})));
        assert_eq!(answer(&typed, Approve), json!({"action": "decline"}));
        assert!(!takes(&typed, Approve) && takes(&safari(), Approve));
        let link = json!({"mode": "url", "message": "Finish signing in to continue.", "serverName": "computer-use", "turnId": "u", "elicitationId": "e", "url": "https://example.com/authorize"});
        assert_eq!(answer(&link, Approve), json!({"action": "decline"}));
        // Leave that lasts is offered, but the form has no place for it.
        let once = with(safari(), "requestedSchema", form(json!({"type": "string", "enum": ["once"]})));
        assert_eq!(offered(&once).into_iter().map(|(decision, _)| decision).collect::<Vec<_>>(), [Cancel, Decline, Approve]);
    }
}
