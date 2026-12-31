//! The commands that an agent has of its own (`/review`, `/init`), for the composer's list after
//! `/` (the Electron app's `ServerProviderSlashCommand`).
//!
//! An agent names them when it begins to work ([`AgentEvent::Commands`]). Claude Code, Grok and Pi
//! can also be asked ([`ask`]): their program is started for a moment and is given no prompt, so
//! nothing of a plan is used. What is known is kept in `commands.json` in Polaris's data folder.
//!
//! [`AgentEvent::Commands`]: crate::provider::AgentEvent::Commands

use crate::model::ProviderKind;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How many commands of one agent are taken, and how long their words may be, as in the Electron
/// app (`AcpRegistryProbe.ts`).
const MOST: usize = 128;
const NAME: usize = 128;
const WORDS: usize = 1024;
/// How many folders are remembered for one agent.
const PLACES: usize = 20;
/// What an agent said when it was asked is good for so many seconds.
const FRESH: u64 = 10 * 60;
/// How long an agent has to answer. Its program may have to be read from the disk first.
const LIMIT: Duration = Duration::from_secs(30);
const FILE: &str = "commands.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    /// Without the slash.
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// What goes behind its name: "[issue number]".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
}

/// A list of commands as the agents write it: names alone, or each with what it does and takes.
pub fn listed(list: &Value) -> Vec<Command> {
    let words = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let all = list.as_array().into_iter().flatten();
    all.filter_map(|c| match c.as_str() {
        Some(name) => Some(Command { name: name.to_owned(), ..Command::default() }),
        None => Some(Command { name: c["name"].as_str()?.to_owned(), about: words(&c["description"]), hint: words(if c["input"].is_object() { &c["input"]["hint"] } else { &c["argumentHint"] }) }),
    })
    .collect()
}

/// Each command once, whatever the case of its letters, with the first words that were said of
/// it. A name with a gap in it cannot be typed as one, and one after `$` is a skill's.
fn tidy(list: Vec<Command>) -> Vec<Command> {
    let cut = |words: &str, most: usize| words.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(most).collect::<String>();
    let mut out: Vec<Command> = vec![];
    for c in list {
        let name = c.name.trim().trim_start_matches('/');
        if name.is_empty() || name.starts_with('$') || name.contains(char::is_whitespace) || name.chars().count() > NAME {
            continue;
        }
        let (about, hint) = (cut(&c.about, WORDS), cut(&c.hint, WORDS));
        match out.iter().position(|known| known.name.eq_ignore_ascii_case(name)) {
            Some(k) => out[k].fill(&about, &hint),
            None if out.len() == MOST => {}
            None => out.push(Command { name: name.to_owned(), about, hint }),
        }
    }
    out
}

impl Command {
    /// Takes these words where it has none.
    fn fill(&mut self, about: &str, hint: &str) {
        for (mine, theirs) in [(&mut self.about, about), (&mut self.hint, hint)] {
            if mine.is_empty() {
                *mine = theirs.to_owned();
            }
        }
    }
}

/// The name of the command that a text opens with: `/review the last commit` has `review`.
pub fn opening(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('/')?;
    Some(&rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())]).filter(|name| !name.is_empty())
}

/// The agents that tell their commands when they are asked.
fn answers(agent: &str) -> bool {
    [ProviderKind::Claude, ProviderKind::Grok, ProviderKind::Pi].iter().any(|p| p.binary() == agent)
}

/// What the book calls an agent. `model`: the thread's, which names an agent that speaks ACP.
/// `remote`: the machine it runs on, if that is another one: what it has there is not what it
/// has here, and it is not asked.
pub fn agent(provider: ProviderKind, model: Option<&str>, remote: Option<&str>) -> String {
    let name = match provider {
        ProviderKind::Acp => model.unwrap_or("acp"),
        other => other.binary(),
    };
    remote.map_or_else(|| name.to_owned(), |machine| format!("{name} on {machine}"))
}

/// How a message has to reach its agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    /// As it is. What the agent has to know first may go ahead of it.
    Plain,
    /// In these words, behind what has to go ahead.
    Said(String),
    /// To Claude Code, which runs a command where the last text of a message begins with it: what
    /// stands before the command, and the command with what it is given.
    Last(String, String),
    /// This, and nothing ahead of it: at the very beginning, a command is one.
    First(String),
}

/// The form of `said` for an agent with these `commands`, and the `skills` it can be asked for by
/// name. `ahead`: there is something it has to know first.
pub fn form(said: &str, provider: ProviderKind, skills: &[String], commands: &[Command], ahead: bool) -> Form {
    let known = |name: &str| commands.iter().any(|c| c.name.eq_ignore_ascii_case(name)) || skills.iter().any(|s| s == name);
    let opens = opening(said).is_some_and(|name| match provider {
        // As long as nothing is known of its commands, it says itself what is none.
        ProviderKind::Claude if commands.is_empty() => name.chars().all(|c| c.is_alphanumeric() || matches!(c, ':' | '_' | '-')),
        _ => known(name),
    });
    match provider {
        ProviderKind::Claude => match crate::skills::for_claude(said, skills) {
            Some((before, command)) => Form::Last(before, command),
            None if opens => Form::Last(String::new(), said.to_owned()),
            None => Form::Plain,
        },
        _ if opens => Form::First(said.to_owned()),
        // The words `$skill` are enough for the model to find it, if something goes ahead.
        ProviderKind::Pi if !ahead => crate::skills::for_pi(said, skills).map_or(Form::Plain, Form::First),
        ProviderKind::Cursor => crate::skills::for_cursor(said, skills).map_or(Form::Plain, Form::Said),
        _ => Form::Plain,
    }
}

/// What is known of the agents' commands.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Book {
    /// By agent: what it said in each folder, the latest first.
    #[serde(default)]
    agents: BTreeMap<String, Vec<Place>>,
    /// When an agent was last asked, in this run of Polaris: one that does not answer is not
    /// asked at each `/`.
    #[serde(skip)]
    tried: BTreeMap<(String, String), u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    /// Empty: what the agent has everywhere.
    folder: String,
    /// When it was asked here (Unix seconds), or 0.
    #[serde(default)]
    asked: u64,
    commands: Vec<Command>,
}

impl Book {
    pub fn load() -> Book {
        Self::read(&crate::store::home_dir().join(FILE))
    }

    fn read(file: &Path) -> Book {
        std::fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        self.write(&crate::store::home_dir().join(FILE))
    }

    fn write(&self, file: &Path) -> Result<()> {
        if let Some(dir) = file.parent() {
            crate::store::private_dir(dir)?;
        }
        let tmp = file.with_extension("json.tmp");
        crate::store::write_private(&tmp, &serde_json::to_vec(self)?)?;
        Ok(std::fs::rename(&tmp, file)?)
    }

    /// The agent's commands for a thread that works in `folder`: what it said there, or what it
    /// has everywhere. Of an agent that cannot be asked it is what it said last, wherever.
    pub fn of(&self, agent: &str, folder: &str) -> &[Command] {
        let places = self.agents.get(agent).map(Vec::as_slice).unwrap_or_default();
        let here = |folder: &str| places.iter().find(|p| p.folder == folder);
        let known = here(folder).or_else(|| here("")).or_else(|| places.first().filter(|_| !answers(agent)));
        known.map(|p| p.commands.as_slice()).unwrap_or_default()
    }

    /// Whether the agent is to be asked for its commands in `folder` now, which this notes down.
    pub fn due(&mut self, agent: &str, folder: &str, now: u64) -> bool {
        let old = |at: u64| now.saturating_sub(at) >= FRESH;
        let asked = self.agents.get(agent).and_then(|places| places.iter().find(|p| p.folder == folder)).map_or(0, |p| p.asked);
        let place = (agent.to_owned(), folder.to_owned());
        let due = answers(agent) && old(asked) && self.tried.get(&place).is_none_or(|at| old(*at));
        if due {
            self.tried.insert(place, now);
        }
        due
    }

    /// Takes in what an agent said of itself in `folder`: when it was `asked`, or when it began to
    /// work. Whether that is news.
    pub fn learn(&mut self, agent: &str, folder: &str, commands: Vec<Command>, asked: bool, now: u64) -> bool {
        let mut commands = tidy(commands);
        if agent == ProviderKind::Grok.binary() {
            // Its access is ours to set, and of the context it says nothing when it is asked this
            // way (`grokSlashCommandsFromInitialize`).
            commands.retain(|c| !["always-approve", "context"].iter().any(|n| c.name.eq_ignore_ascii_case(n)));
        }
        if commands.is_empty() {
            return false;
        }
        let places = self.agents.entry(agent.to_owned()).or_default();
        let old = places.iter().position(|p| p.folder == folder).map(|k| places.remove(k));
        // Names alone say less than what it answered a moment ago.
        let names = commands.iter().all(|c| c.about.is_empty() && c.hint.is_empty());
        if let Some(old) = old.as_ref().filter(|old| names && now.saturating_sub(old.asked) < FRESH) {
            places.insert(0, old.clone());
            return false;
        }
        for known in old.iter().chain(places.iter()).flat_map(|p| &p.commands) {
            if let Some(c) = commands.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&known.name)) {
                c.fill(&known.about, &known.hint);
            }
        }
        let news = old.as_ref().is_none_or(|old| old.commands != commands);
        let asked_at = if asked { now } else { old.map_or(0, |old| old.asked) };
        places.insert(0, Place { folder: folder.to_owned(), asked: asked_at, commands });
        places.truncate(PLACES);
        news || asked
    }
}

/// Asks an agent for its commands: those it has in `folder`, or without one those it has
/// everywhere.
pub async fn ask(provider: ProviderKind, folder: Option<PathBuf>) -> Result<Vec<Command>> {
    let program = crate::provider::locate(provider).with_context(|| format!("`{}` was not found on PATH", provider.binary()))?;
    let answer = async {
        match provider {
            ProviderKind::Claude => crate::provider::claude::fetch_commands(&program, folder.as_deref()).await,
            ProviderKind::Grok => crate::provider::grok::fetch_commands(&program).await,
            ProviderKind::Pi => crate::provider::pi::fetch_commands(&program, folder.as_deref()).await,
            other => bail!("{other} cannot be asked"),
        }
    };
    tokio::time::timeout(LIMIT, answer).await.with_context(|| format!("{provider} gave no answer in {} s", LIMIT.as_secs()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn command(name: &str, about: &str) -> Command {
        Command { name: name.into(), about: about.into(), hint: String::new() }
    }

    fn names(list: &[Command]) -> Vec<&str> {
        list.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn commands_are_read_however_an_agent_writes_them() {
        assert_eq!(names(&listed(&json!(["compact", "review", 7]))), ["compact", "review"]);
        let claude = listed(&json!([{"name": "review", "description": "Review a pull request", "argumentHint": "[number]"}, {"description": "nameless"}]));
        assert_eq!(claude, [Command { name: "review".into(), about: "Review a pull request".into(), hint: "[number]".into() }]);
        let acp = listed(&json!([{"name": "plan", "description": "Plan first", "input": {"hint": "what to build"}}, {"name": "clear", "description": "", "input": null}]));
        assert_eq!((acp[0].hint.as_str(), acp[1].hint.as_str()), ("what to build", ""));
        assert!(listed(&json!({"commands": []})).is_empty());
    }

    #[test]
    fn a_list_names_each_command_once() {
        let list = tidy(vec![command(" /review ", ""), command("Review", "Reviews\n  a change"), command("", "none"), command("$deploy", "a skill"), command("two words", ""), command(&"x".repeat(200), "")]);
        assert_eq!(list, [command("review", "Reviews a change")], "the first name, the first words");
        assert_eq!(tidy((0..300).map(|k| command(&format!("c{k}"), &"w".repeat(2000))).collect()).len(), MOST);
        assert_eq!(tidy(vec![command("c", &"\u{e4}".repeat(2000))])[0].about.chars().count(), WORDS);
    }

    #[test]
    fn a_text_opens_with_a_command() {
        assert_eq!(opening("/review the last commit"), Some("review"));
        assert_eq!(opening("/init"), Some("init"));
        assert_eq!(opening("/code:fix\nall of it"), Some("code:fix"));
        assert_eq!((opening("review /it"), opening(" /review"), opening("/ review"), opening("")), (None, None, None, None));
    }

    #[test]
    fn a_folder_has_its_own_commands_or_the_agents_general_ones() {
        let mut book = Book::default();
        assert!(book.of("claude", "/a").is_empty());
        assert!(book.learn("claude", "", vec![command("review", "Reviews")], true, 1000));
        assert!(book.learn("claude", "/a", vec![command("deploy", "Deploys")], true, 1000));
        assert_eq!((names(book.of("claude", "/a")), names(book.of("claude", "/b"))), (vec!["deploy"], vec!["review"]), "never another folder's");
        // One that cannot be asked has said something somewhere, which is better than nothing.
        assert!(book.learn("opencode", "/a", vec![command("init", "")], false, 1000));
        assert_eq!((names(book.of("opencode", "/b")), names(book.of("cursor-agent", "/a"))), (vec!["init"], vec![]));
    }

    #[test]
    fn names_alone_replace_no_words() {
        let mut book = Book::default();
        assert!(book.learn("claude", "/a", vec![command("review", "Reviews"), command("old", "Gone since")], true, 1000));
        // The turn that begins right after knows the names only.
        assert!(!book.learn("claude", "/a", vec![command("review", "")], false, 1100));
        assert_eq!(names(book.of("claude", "/a")), ["review", "old"]);
        // Later they are the newer list; what is known of a command stays.
        assert!(book.learn("claude", "/a", vec![command("review", ""), command("new", "")], false, 1000 + FRESH));
        assert_eq!(book.of("claude", "/a"), [command("review", "Reviews"), command("new", "")]);
        assert!(!book.learn("claude", "/a", vec![command("review", ""), command("new", "")], false, 5000), "no news");
        assert!(!book.learn("claude", "/a", vec![], true, 9000));
        assert_eq!(names(book.of("claude", "/a")), ["review", "new"], "an empty list says nothing");
        // Also in a folder where nothing was known.
        assert!(book.learn("claude", "/b", vec![command("Review", "")], false, 9000));
        assert_eq!(book.of("claude", "/b"), [command("Review", "Reviews")]);
    }

    #[test]
    fn grok_keeps_two_commands_to_itself() {
        let mut book = Book::default();
        assert!(book.learn("grok", "", vec![command("always-approve", ""), command("Context", ""), command("flush", "")], true, 1));
        assert_eq!(names(book.of("grok", "")), ["flush"]);
        assert!(!book.learn("grok", "", vec![command("context", "")], true, 2));
    }

    #[test]
    fn an_agent_is_asked_again_after_a_while() {
        let mut book = Book::default();
        assert!(book.due("claude", "/a", 5000));
        assert!(!book.due("claude", "/a", 5001), "it is being asked, or did not answer");
        assert!(book.due("claude", "", 5001), "elsewhere it was not");
        assert!(book.due("claude", "/a", 5000 + FRESH));
        book.learn("pi", "/a", vec![command("fix", "")], true, 6000);
        assert!(!book.due("pi", "/a", 6001));
        assert!(book.due("pi", "/a", 6000 + FRESH));
        assert!(!book.due("codex", "/a", 5000) && !book.due("acp:mine", "/a", 5000), "these cannot be asked");
        // What a turn said does not count as an answer.
        book.learn("grok", "/a", vec![command("flush", "")], false, 7000);
        assert!(book.due("grok", "/a", 7001));
    }

    #[test]
    fn the_book_is_kept() {
        let dir = std::env::temp_dir().join(format!("polaris-commands-{}", std::process::id()));
        let file = dir.join(FILE);
        assert_eq!(Book::read(&file), Book::default(), "none yet");
        let mut book = Book::default();
        for k in 0..PLACES + 5 {
            book.learn("claude", &format!("/{k}"), vec![command("review", "Reviews")], true, k as u64);
        }
        assert_eq!(book.agents["claude"].len(), PLACES);
        book.write(&file).unwrap();
        assert_eq!(Book::read(&file), book);
        std::fs::write(&file, "{\"agents\": 7}").unwrap();
        assert_eq!(Book::read(&file), Book::default(), "one that cannot be read is begun anew");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_agent_goes_by_its_own_name() {
        assert_eq!(agent(ProviderKind::Claude, Some("opus"), None), "claude");
        assert_eq!(agent(ProviderKind::Acp, Some("acp:goose"), None), "acp:goose");
        // On another machine it has other commands, and is not asked for them.
        let there = agent(ProviderKind::Claude, None, Some("me@host"));
        let mut book = Book::default();
        assert!(book.learn("claude", "", vec![command("review", "")], true, 1) && !book.due(&there, "", 5000));
        assert!(book.of(&there, "/a").is_empty());
        book.learn(&there, "/b", vec![command("deploy", "")], false, 1);
        assert_eq!(names(book.of(&there, "/a")), ["deploy"]);
    }

    #[test]
    fn a_command_reaches_its_agent_as_one() {
        let (known, skills) = ([command("init", ""), command("review", "")], ["release".to_owned()]);
        let to = |provider, said: &str, ahead| form(said, provider, &skills, &known, ahead);
        let last = |before: &str, command: &str| Form::Last(before.into(), command.into());
        // Claude Code gets it behind what goes ahead.
        assert_eq!(to(ProviderKind::Claude, "/review the last commit", true), last("", "/review the last commit"));
        assert_eq!(to(ProviderKind::Claude, "now $release it", true), last("now", "/release it"));
        assert_eq!(to(ProviderKind::Claude, "/release it", false), last("", "/release it"), "a skill by its other name");
        assert_eq!(to(ProviderKind::Claude, "/nothing of it", true), Form::Plain);
        assert_eq!(to(ProviderKind::Claude, "fix it", true), Form::Plain);
        // Before anything is known of it, what looks like a command is one.
        let unknown = |said: &str| form(said, ProviderKind::Claude, &[], &[], true);
        assert_eq!((unknown("/init"), unknown("/etc/hosts is wrong"), unknown("/")), (last("", "/init"), Form::Plain, Form::Plain));
        // To the others it goes alone.
        assert_eq!(to(ProviderKind::OpenCode, "/Init now", true), Form::First("/Init now".into()));
        assert_eq!(to(ProviderKind::OpenCode, "/nothing of it", true), Form::Plain);
        assert_eq!(to(ProviderKind::OpenCode, "now $release it", false), Form::Plain);
        assert_eq!(form("/init", ProviderKind::OpenCode, &[], &[], true), Form::Plain);
        // Pi gets its skills first, unless it has to know something before.
        assert_eq!(to(ProviderKind::Pi, "now $release it", false), Form::First("/skill:release now  it".into()));
        assert_eq!(to(ProviderKind::Pi, "now $release it", true), Form::Plain);
        assert_eq!(to(ProviderKind::Pi, "/review it", true), Form::First("/review it".into()));
        // Cursor finds a skill wherever it is named, but only behind a slash.
        assert_eq!(to(ProviderKind::Cursor, "now $release it", true), Form::Said("now /release it".into()));
        assert_eq!(to(ProviderKind::Cursor, "it costs $5", true), Form::Plain);
    }
}
