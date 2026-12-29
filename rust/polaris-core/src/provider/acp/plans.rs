//! How a session of an agent that speaks ACP is put into plan mode, and out of it again. The
//! protocol has no one way: an agent has a mode for it, or an option of the session that is one,
//! or nothing at all, and is then told in words (`plan::in_words`). After the Electron app's
//! `AcpAdapterV2`, which looks for a mode or a value called `plan` or `architect`.

use super::options::option_values;
use super::steps::tool_output;
use serde_json::Value;

/// How the agent is told to plan first, where the app drives that.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Plans {
    /// It is not: the thread has no switch for it (`plan::offered`). Grok plans when it sees fit.
    #[default]
    Not,
    /// By an option of its sessions.
    Option(PlanMode),
    /// By a mode, which takes the place of the one for the access level.
    Mode(&'static str),
    /// By what its sessions offer, else in words: an agent that is not known here.
    Found,
}

/// A select option of a session with a value for planning (`TurnRequest::plan`) and one for
/// building.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanMode {
    pub option: &'static str,
    pub plan: &'static str,
    pub build: &'static str,
}

/// What the plan option is to be set to for a turn: nothing where it is right already, and so
/// too where it is on something else than planning, which the user's own settings chose.
/// `Err`: the turn is to plan and cannot.
pub(super) fn plan_value(options: &Value, mode: PlanMode, plan: bool) -> Result<Option<&'static str>, ()> {
    let option = options.as_array().into_iter().flatten().find(|o| o["id"] == mode.option);
    let now = option.and_then(|o| o["currentValue"].as_str());
    match (plan, now == Some(mode.plan)) {
        (true, true) | (false, false) => Ok(None),
        (false, true) => Ok(Some(mode.build)),
        (true, false) if option.is_some_and(|o| option_values(o).into_iter().any(|value| value == mode.plan)) => Ok(Some(mode.plan)),
        (true, false) => Err(()),
    }
}

/// The plan that a call to leave the plan mode hands in: as what it was given (Claude Code's
/// adapter), or as its text.
pub(super) fn handed_in(call: &Value) -> Option<String> {
    let plan = call["rawInput"]["plan"].as_str().map_or_else(|| tool_output(call), str::to_owned);
    Some(plan.trim().to_owned()).filter(|plan| !plan.is_empty())
}

/// A place of a session with a value: an option by its id, or (`None`) the session's mode.
pub(super) type Set = (Option<String>, String);

/// Where a session can be told to plan.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Place {
    /// The option's id. `None`: it is the session's mode.
    option: Option<String>,
    now: Option<String>,
    values: Vec<String>,
}

/// An agent's names for planning.
fn plans(value: &str) -> bool {
    matches!(value, "plan" | "architect")
}

/// What an agent works in when it does not plan, by the names that are common: for a session that
/// plans and nobody knows what it did before.
const USUAL: [&str; 6] = ["default", "agent", "build", "code", "act", "normal"];

/// The places of a session with a value for planning: its options that are a mode of working, or
/// where none of them has one, its modes (the older way, which many agents still tell besides).
pub(super) fn places(started: &Value) -> Vec<Place> {
    let options = started["configOptions"].as_array().into_iter().flatten().filter(|o| matches!(o["category"].as_str(), Some("mode" | "collaboration_mode")));
    let options = options.filter_map(|o| Some(Place { option: Some(o["id"].as_str()?.to_owned()), now: o["currentValue"].as_str().map(str::to_owned), values: option_values(o).into_iter().map(str::to_owned).collect() }));
    let has = |place: &Place| place.values.iter().any(|value| plans(value));
    let found: Vec<Place> = options.filter(has).collect();
    if !found.is_empty() {
        return found;
    }
    let modes = &started["modes"];
    let values = modes["availableModes"].as_array().into_iter().flatten().filter_map(|mode| mode["id"].as_str().map(str::to_owned)).collect();
    Some(Place { option: None, now: modes["currentModeId"].as_str().map(str::to_owned), values }).filter(has).into_iter().collect()
}

/// What to set so that the session plans, and what its places were on before.
pub(super) fn into_plan(places: &[Place]) -> (Vec<Set>, Vec<Set>) {
    let (mut set, mut before) = (vec![], vec![]);
    for place in places.iter().filter(|place| !place.now.as_deref().is_some_and(plans)) {
        set.extend(place.values.iter().find(|value| plans(value)).map(|value| (place.option.clone(), value.clone())));
        before.extend(place.now.clone().map(|now| (place.option.clone(), now)));
    }
    (set, before)
}

/// What to set so that a session that was told to plan builds again: what it was on `before`, or
/// what is usual. A place that is on something else by now is left alone.
pub(super) fn out_of_plan(places: &[Place], before: &[Set]) -> Vec<Set> {
    let mut set: Vec<Set> = places
        .iter()
        .filter(|place| place.now.as_deref().is_none_or(plans))
        .filter_map(|place| {
            let kept = before.iter().find(|(option, value)| *option == place.option && place.values.contains(value)).map(|(_, value)| value.as_str());
            let value = kept.or_else(|| USUAL.into_iter().find(|usual| place.values.iter().any(|value| value == usual)))?;
            Some((place.option.clone(), value.to_owned()))
        })
        .collect();
    // An agent that says nothing of its modes when it takes a session up again may still have them.
    set.extend(before.iter().filter(|(option, _)| !places.iter().any(|place| place.option == *option)).cloned());
    set
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mode(value: &str) -> Set {
        (None, value.to_owned())
    }

    fn option(id: &str, value: &str) -> Set {
        (Some(id.to_owned()), value.to_owned())
    }

    fn with_modes(now: &str, all: &[&str]) -> Vec<Place> {
        places(&json!({"modes": {"currentModeId": now, "availableModes": all.iter().map(|id| json!({"id": id, "name": id})).collect::<Vec<_>>()}}))
    }

    #[test]
    fn a_turn_that_plans_sets_the_option_and_one_that_builds_takes_it_back() {
        let mode = PlanMode { option: "mode", plan: "plan", build: "build" };
        let on = |now: &str| json!([{"id": "model", "currentValue": "plan"}, {"id": "mode", "type": "select", "currentValue": now, "options": [{"value": "build"}, {"value": "plan"}]}]);
        assert_eq!((plan_value(&on("build"), mode, true), plan_value(&on("plan"), mode, true)), (Ok(Some("plan")), Ok(None)));
        assert_eq!((plan_value(&on("plan"), mode, false), plan_value(&on("build"), mode, false)), (Ok(Some("build")), Ok(None)));
        // An agent of the user's own is left alone.
        assert_eq!(plan_value(&on("reviewer"), mode, false), Ok(None));
        // It does not build where it was to plan.
        let without = json!([{"id": "mode", "type": "select", "currentValue": "build", "options": [{"value": "build"}]}]);
        assert_eq!((plan_value(&without, mode, true), plan_value(&Value::Null, mode, true), plan_value(&Value::Null, mode, false)), (Err(()), Err(()), Ok(None)));
    }

    #[test]
    fn a_session_goes_into_plan_mode_and_back_to_what_it_was_on() {
        let all = ["default", "acceptEdits", "plan"];
        assert_eq!(into_plan(&with_modes("acceptEdits", &all)), (vec![mode("plan")], vec![mode("acceptEdits")]));
        assert_eq!(into_plan(&with_modes("plan", &all)), (vec![], vec![]), "it plans already");
        assert_eq!(out_of_plan(&with_modes("plan", &all), &[mode("acceptEdits")]), [mode("acceptEdits")]);
        assert_eq!(out_of_plan(&with_modes("plan", &all), &[mode("gone")]), [mode("default")], "what is usual where that is no longer offered");
        assert_eq!(out_of_plan(&with_modes("acceptEdits", &all), &[mode("default")]), [], "it was set to something else meanwhile");
        // Taken up again by an agent that says nothing of its modes.
        assert_eq!(out_of_plan(&[], &[mode("default")]), [mode("default")]);
        assert_eq!(out_of_plan(&with_modes("architect", &["architect", "yolo"]), &[]), [], "nothing that would let it do more than before");
        assert_eq!(into_plan(&with_modes("code", &["code", "architect"])).0, [mode("architect")]);
        assert!(with_modes("default", &["default", "yolo"]).is_empty() && places(&json!({})).is_empty());
    }

    #[test]
    fn an_option_that_is_a_mode_comes_before_the_modes() {
        let options = json!([
            {"id": "model", "category": "model", "type": "select", "currentValue": "plan", "options": [{"value": "plan"}]},
            {"id": "mode", "category": "mode", "type": "select", "currentValue": "auto", "options": [{"name": "Safe", "options": [{"value": "plan"}, {"value": "ask"}]}, {"value": "auto"}]},
            {"id": "speed", "category": "mode", "type": "select", "currentValue": "fast", "options": [{"value": "fast"}]}]);
        let started = json!({"configOptions": options, "modes": {"currentModeId": "auto", "availableModes": [{"id": "auto"}, {"id": "plan"}]}});
        let found = places(&started);
        assert_eq!(into_plan(&found), (vec![option("mode", "plan")], vec![option("mode", "auto")]));
        // Only an option that plans counts: else the modes do.
        let started = json!({"configOptions": [options[2]], "modes": started["modes"]});
        assert_eq!(into_plan(&places(&started)).0, [mode("plan")]);
    }
}
