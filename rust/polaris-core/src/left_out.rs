//! What a state file holds that this version cannot read, such as a thread with an agent that only a
//! newer one knows. All else is read, and what was left out stays in the file as it is.

use crate::model::State;
use serde::Deserialize;
use serde_json::{Value, json};

/// One thing that was left out.
#[derive(Clone)]
struct Piece {
    /// Where it stood: a list, or a group like `settings` with the name in it.
    at: Vec<String>,
    value: Value,
    /// Of what is no part of a list: what this version has in its place. Once that is changed, it is
    /// what counts.
    instead: Option<Value>,
}

#[derive(Clone, Default)]
pub struct LeftOut(Vec<Piece>);

/// Reads a state, piece by piece where it cannot be read as a whole. A text that is no JSON, or no
/// state at all, stays an error.
pub(crate) fn read(text: &str) -> serde_json::Result<(State, LeftOut)> {
    let why = match serde_json::from_str(text) {
        Ok(state) => return Ok((state, LeftOut::default())),
        Err(why) => why,
    };
    let Ok(Value::Object(mut all)) = serde_json::from_str(text) else { return Err(why) };
    let reads = |key: &str, value: Value| State::deserialize(json!({ key: value })).is_ok();
    let mut out: Vec<Piece> = vec![];
    for (key, value) in all.iter_mut().filter(|(key, value)| !reads(key, (*value).clone())) {
        let mut stays = |fine: bool, name: Option<&String>, value: &Value| {
            if !fine {
                out.push(Piece { at: [Some(key), name].into_iter().flatten().cloned().collect(), value: value.clone(), instead: None });
            }
            fine
        };
        match value {
            Value::Array(list) => list.retain(|one| stays(reads(key, json!([one])), None, one)),
            Value::Object(group) => group.retain(|name, one| stays(reads(key, json!({ name: one })), Some(name), one)),
            _ => {}
        }
    }
    let Ok(state) = State::deserialize(Value::Object(all)) else { return Err(why) };
    let now = serde_json::to_value(&state)?;
    for piece in out.iter_mut().filter(|p| p.at.len() > 1) {
        piece.instead = now[&piece.at[0]].get(&piece.at[1]).cloned();
    }
    Ok((state, LeftOut(out)))
}

impl LeftOut {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Forgets all but what stood in these lists.
    pub(crate) fn keep_only(&mut self, lists: &[&str]) {
        self.0.retain(|p| lists.contains(&p.at[0].as_str()));
    }

    /// The state as it goes to the file, with what was left out of it.
    pub(crate) fn with(&self, state: &State) -> serde_json::Result<Value> {
        let mut all = serde_json::to_value(state)?;
        for piece in &self.0 {
            let place = &mut all[&piece.at[0]];
            match piece.at.get(1) {
                None => match place {
                    Value::Array(list) => list.push(piece.value.clone()),
                    // An empty list is not always written.
                    _ => *place = json!([piece.value]),
                },
                Some(name) if place.get(name) == piece.instead.as_ref() => place[name] = piece.value.clone(),
                Some(_) => {}
            }
        }
        Ok(all)
    }

    /// What it is: "1 project, settings (default_provider), 2 threads".
    pub fn in_words(&self) -> Option<String> {
        let mut places: Vec<&str> = self.0.iter().map(|p| p.at[0].as_str()).collect();
        // They stand together already.
        places.dedup();
        let words = places.into_iter().map(|place| {
            let of: Vec<&Piece> = self.0.iter().filter(|p| p.at[0] == place).collect();
            let names: Vec<&str> = of.iter().filter_map(|p| p.at.get(1).map(String::as_str)).collect();
            if !names.is_empty() {
                return format!("{place} ({})", names.join(", "));
            }
            let many = match place {
                "acp_agents" => "added agents",
                "docs" => "documents",
                "hosts" => "SSH hosts",
                "stash" => "stashed prompts",
                "tasks" => "scheduled tasks",
                "usage_log" => "usage records",
                other => other,
            };
            format!("{} {}", of.len(), if of.len() == 1 { many.trim_end_matches('s') } else { many })
        });
        Some(words.collect::<Vec<_>>().join(", ")).filter(|words| !words.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn what_a_newer_version_wrote_is_left_out_and_stays_in_the_file() {
        let dir = std::env::temp_dir().join(format!("polaris-left-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("harbor")).unwrap();
        let file = dir.join("s.json");
        let mut s = Store::open(file.clone()).unwrap();
        let project = s.add_project(&dir.join("harbor")).unwrap();
        let known = s.add_thread(&project, crate::model::ProviderKind::Claude).unwrap();
        s.state.settings.diff.split = true;
        s.save_now().unwrap();
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();

        // A newer version was here, with an agent that is not known yet.
        let mut newer = read();
        let mut strange = newer["threads"][0].clone();
        (strange["id"], strange["provider"]) = (json!("strange"), json!("hal"));
        newer["threads"].as_array_mut().unwrap().insert(0, strange.clone());
        newer["settings"]["default_provider"] = json!("hal");
        newer["stash"] = json!([17]);
        std::fs::write(&file, newer.to_string()).unwrap();

        let mut s = Store::open(file.clone()).unwrap();
        assert_eq!(s.left_out().as_deref(), Some("settings (default_provider), 1 stashed prompt, 1 thread"));
        assert_eq!(s.state.threads.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), [known.as_str()]);
        assert!(s.state.settings.diff.split && s.state.stash.is_empty(), "the rest is there");
        // Saving loses nothing of it.
        s.thread_mut(&known).unwrap().title = "Count the piers".into();
        s.save_now().unwrap();
        let after = read();
        assert_eq!((&after["threads"][0]["title"], &after["threads"][1]), (&json!("Count the piers"), &strange));
        assert_eq!((&after["settings"]["default_provider"], &after["stash"]), (&json!("hal"), &newer["stash"]));
        // What is set here since then counts.
        let mut s = Store::open(file.clone()).unwrap();
        s.state.settings.default_provider = crate::model::ProviderKind::Codex;
        s.save_now().unwrap();
        assert_eq!(read()["settings"]["default_provider"], json!("codex"));
        assert_eq!(Store::open(file.clone()).unwrap().left_out().as_deref(), Some("1 stashed prompt, 1 thread"));
        // "Wipe data" takes it along, but for the threads where these are kept.
        s.wipe(true).unwrap();
        assert_eq!((read()["threads"].as_array().unwrap().len(), read().get("stash")), (2, None));
        s.wipe(false).unwrap();
        assert_eq!((read()["threads"].as_array().unwrap().len(), s.left_out()), (0, None));

        // Neither what is no JSON nor what is something else is taken for a state.
        for text in ["", "{\"threads\": [", "[1, 2]", "{\"settings\": 7}"] {
            std::fs::write(&file, text).unwrap();
            assert!(Store::open(file.clone()).is_err(), "{text}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Reading a part of the settings by itself needs a value for all others.
    #[test]
    fn nothing_in_the_state_has_to_be_there() {
        for part in ["{}", "{\"settings\": {}, \"layout\": {}}"] {
            assert!(serde_json::from_str::<State>(part).is_ok(), "{part}");
        }
    }
}
