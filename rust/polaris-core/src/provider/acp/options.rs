//! The model and the reasoning level of an agent's session: what it offers, and how one is
//! picked.

use super::conn::Conn;
use super::turn::Turn;
use super::{AcpSpec, Effort};
use anyhow::{Result, bail};
use serde_json::{Value, json};

/// The config option that holds the reasoning level.
pub fn effort_config(options: &Value) -> Option<&Value> {
    let is = |o: &Value, exact: bool| {
        let id = o["id"].as_str().unwrap_or_default().to_ascii_lowercase();
        let name = o["name"].as_str().unwrap_or_default().to_ascii_lowercase();
        if exact { id == "effort" || id == "reasoning" } else { name.contains("effort") || name.contains("reasoning") }
    };
    let selects = || options.as_array().into_iter().flatten().filter(|o| o["options"].is_array());
    selects().find(|o| is(o, true)).or_else(|| selects().find(|o| is(o, false)))
}

/// The values a select option takes, grouped or not.
pub fn option_values(option: &Value) -> Vec<&str> {
    option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|e| match e["options"].as_array() {
            Some(group) => group.iter().filter_map(|g| g["value"].as_str()).collect(),
            None => e["value"].as_str().into_iter().collect::<Vec<_>>(),
        })
        .collect()
}

/// A level under the name Polaris uses for it: `extra-high` is `xhigh`.
pub fn level_name(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "extra-high" | "extra high" | "extra_high" => "xhigh".into(),
        v => v.to_owned(),
    }
}

/// `(config id, value)` that sets `level`, when the model has it.
fn effort_option(options: &Value, level: &str) -> Option<(String, String)> {
    let o = effort_config(options)?;
    let value = option_values(o).into_iter().find(|v| level_name(v) == level)?;
    Some((o["id"].as_str()?.to_owned(), value.to_owned()))
}

/// Has the session run a model and think at a level, where they are picked. `started` is what it
/// said of itself when it was opened, and hears of the options that come with another model.
pub(super) async fn pick(conn: &mut Conn, turn: &mut Turn<'_>, spec: &AcpSpec, started: &mut Value, model: Option<&str>, level: Option<&str>) -> Result<()> {
    let session = conn.session.clone().unwrap_or_default();
    // A level that goes with the model goes with the session's own, where none is picked.
    let own = started["models"]["currentModelId"].as_str().filter(|_| spec.effort == Effort::WithModel && level.is_some()).map(str::to_owned);
    if let Some(model) = model.filter(|m| !matches!(*m, "default" | "Default")).or(own.as_deref()) {
        let meta = match (spec.effort, level) {
            (Effort::WithModel, Some(level)) => json!({"reasoningEffort": level}),
            _ => Value::Null,
        };
        let answer = select_model(conn, turn, &session, started, model, meta).await?;
        if answer["configOptions"].is_array() {
            started["configOptions"] = answer["configOptions"].clone();
        }
    }
    if let (Effort::ConfigOption, Some(level)) = (spec.effort, level)
        && let Some((id, value)) = effort_option(&started["configOptions"], level)
    {
        conn.call_within("session/set_config_option", json!({"sessionId": session, "configId": id, "value": value}), turn).await?;
    }
    Ok(())
}

/// Picks the thread's model: through the agent's `model` config option when it has one, else
/// `session/set_model`. A model the account does not offer is an error, not a quiet fallback.
async fn select_model(conn: &mut Conn, turn: &mut Turn<'_>, session: &str, started: &Value, model: &str, meta: Value) -> Result<Value> {
    let options = model_values(started);
    if !options.is_empty() && !options.iter().any(|o| o == model) {
        bail!("The model `{model}` is not available for this account. Pick another one.");
    }
    if started["configOptions"].as_array().is_some_and(|o| o.iter().any(|x| x["id"] == "model")) {
        conn.call_within("session/set_config_option", json!({"sessionId": session, "configId": "model", "value": model}), turn).await
    } else {
        let mut params = json!({"sessionId": session, "modelId": model});
        if !meta.is_null() {
            params["_meta"] = meta;
        }
        conn.call_within("session/set_model", params, turn).await
    }
}

/// The model ids a new session offers, from its config option or its `models` list.
fn model_values(started: &Value) -> Vec<String> {
    let mut out = vec![];
    if let Some(opts) = started["configOptions"].as_array() {
        for o in opts.iter().filter(|o| o["id"] == "model") {
            out.extend(option_values(o).into_iter().map(str::to_owned));
        }
    }
    out.extend(started["models"]["availableModels"].as_array().into_iter().flatten().filter_map(|m| m["modelId"].as_str().map(str::to_owned)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::open::{needs_auth, session_resume_method};

    #[test]
    fn resume_beats_load_and_models_come_from_either_list() {
        let both = json!({"loadSession":true,"sessionCapabilities":{"resume":{}}});
        assert_eq!(session_resume_method(&both), Some("session/resume"));
        assert_eq!(session_resume_method(&json!({"loadSession":true})), Some("session/load"));
        assert_eq!(session_resume_method(&json!({})), None);
        let started = json!({
            "configOptions":[{"id":"model","type":"select","options":[{"value":"m1"},{"name":"G","options":[{"value":"m2"}]}]}],
            "models":{"availableModels":[{"modelId":"m3"}]}});
        assert_eq!(model_values(&started), vec!["m1", "m2", "m3"]);
    }

    #[test]
    fn the_effort_option_is_found_by_id_or_name() {
        let options = json!([
            {"id":"model","name":"Model","type":"select","options":[{"value":"m"}]},
            {"id":"p1","name":"Reasoning Effort","type":"select","options":[{"value":"low"},{"value":"extra-high"}]}]);
        assert_eq!(effort_option(&options, "xhigh"), Some(("p1".into(), "extra-high".into())));
        assert_eq!(effort_option(&options, "max"), None, "a level the model lacks is not sent");
        assert_eq!(effort_option(&json!([]), "low"), None);
        assert!(needs_auth("Grok would not open the session: Authentication required"));
    }
}
