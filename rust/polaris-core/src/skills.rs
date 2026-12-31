//! Skills: folders with a `SKILL.md`, which an agent reads when it has the work they are for. Here:
//! where they lie, what their files say of them, and which of them a prompt names.

use crate::model::ProviderKind::{self, Acp, Antigravity, Claude, Codex, Cursor, Grok, OpenCode, Pi};
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

mod file;
pub use crate::files::{Saved, save};
pub use file::{Head, NEW, body, create, document, head, is_inside, new_file, slug};

/// A folder of skills, and the agents that look for it: in the home folder, in the project, and
/// also in the folders above that, as far as its repository goes.
struct Place(&'static str, &'static [ProviderKind], &'static [ProviderKind], &'static [ProviderKind]);

/// What the agents' own documents say, and what the Electron app found out (`ClaudeSkills.ts`,
/// `CursorSkills.ts`, `AntigravitySkills.ts`).
const PLACES: &[Place] = &[
    Place(".claude/skills", &[Claude, Cursor, OpenCode], &[Claude, Cursor, OpenCode], &[OpenCode]),
    Place(".agents/skills", &[Codex, Cursor, OpenCode, Pi, Grok, Acp], &[Codex, Cursor, OpenCode, Pi, Grok, Acp, Antigravity], &[Codex, OpenCode, Pi]),
    Place(".codex/skills", &[Codex, Cursor], &[Cursor], &[]),
    Place(SYSTEM, &[Codex], &[], &[]),
    Place(".config/opencode/skills", &[OpenCode], &[], &[]),
    Place(".opencode/skills", &[], &[OpenCode], &[OpenCode]),
    Place(".cursor/skills", &[Cursor], &[Cursor], &[]),
    Place(".gemini/config/skills", &[Antigravity], &[], &[]),
    Place(".gemini/antigravity-cli/skills", &[Antigravity], &[], &[]),
    Place(".gemini/skills", &[], &[Antigravity], &[]),
    Place(".agent/skills", &[], &[Antigravity], &[]),
    Place(".grok/skills", &[Grok], &[Grok], &[]),
    Place(".pi/agent/skills", &[Pi], &[], &[]),
    Place(".pi/skills", &[], &[Pi], &[]),
];

/// What Codex brings along.
const SYSTEM: &str = ".codex/skills/.system";

/// No skill is as long as this.
const MOST: u64 = 1_000_000;

/// Where a skill lies, in the order they are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// In the project's folder.
    Project,
    /// In a folder above it, in the same repository.
    Repository,
    Personal,
    /// It came with the agent.
    System,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Project, Kind::Repository, Kind::Personal, Kind::System];
}

/// Who may start a skill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Starts {
    #[default]
    Anyone,
    /// The agent does not see it.
    User,
    /// Nobody can ask for it by name.
    Agent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    /// The name of its folder.
    pub folder: String,
    /// What its file says of it.
    pub head: Head,
    /// Its `SKILL.md`.
    pub path: PathBuf,
    pub kind: Kind,
    agents: &'static [ProviderKind],
    /// What Claude Code's settings say about it.
    said: Option<Said>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    Off,
    /// Only the user starts it.
    User,
    /// Nothing that matters here.
    Other,
}

impl Skill {
    /// What `agent` knows it by. Some go by the folder, whatever the file says.
    pub fn name(&self, agent: ProviderKind) -> &str {
        let own = self.head.name.as_deref().filter(|_| !matches!(agent, Claude | Cursor | OpenCode));
        own.unwrap_or(&self.folder)
    }

    /// Whether `agent` finds it. The others need a name in the file.
    pub fn is_found_by(&self, agent: ProviderKind) -> bool {
        self.agents.contains(&agent) && (self.head.name.is_some() || matches!(agent, Claude | Cursor | OpenCode | Pi))
    }

    /// Whether it is switched off for `agent`.
    pub fn is_off(&self, agent: ProviderKind) -> bool {
        agent == Claude && self.said == Some(Said::Off)
    }

    /// Who starts it. (Not every agent knows of both.)
    pub fn starts(&self, agent: ProviderKind) -> Starts {
        match self.head.starts {
            _ if agent == Claude && self.said == Some(Said::User) => Starts::User,
            Starts::Agent if !matches!(agent, Claude | Cursor) => Starts::Anyone,
            Starts::User if !matches!(agent, Claude | Cursor | OpenCode | Pi) => Starts::Anyone,
            starts => starts,
        }
    }
}

/// The skills that `agent` can be asked for by name, in the order of their names. Of two with the
/// same one there is that which it takes: for Claude Code the personal one, else the nearest.
pub fn known(all: &[Skill], agent: ProviderKind) -> Vec<&Skill> {
    let name = |skill: &Skill| skill.name(agent).to_lowercase();
    let mut found: Vec<&Skill> = all.iter().filter(|skill| skill.is_found_by(agent)).collect();
    found.sort_by_key(|skill| (name(skill), agent == Claude && skill.kind != Kind::Personal, skill.kind));
    found.dedup_by_key(|skill| name(skill));
    found.retain(|skill| !skill.is_off(agent) && skill.starts(agent) != Starts::Agent);
    found
}

/// Where the agents keep what is the user's own.
pub struct Homes {
    home: PathBuf,
    claude: PathBuf,
    codex: PathBuf,
}

impl Homes {
    pub fn here() -> Homes {
        let moved = |name: &str| std::env::var_os(name).filter(|dir| !dir.is_empty()).map(PathBuf::from);
        let homes = Homes::below(&crate::platform::home());
        Homes { claude: moved("CLAUDE_CONFIG_DIR").unwrap_or(homes.claude), codex: moved("CODEX_HOME").unwrap_or(homes.codex), ..homes }
    }

    pub fn below(home: &Path) -> Homes {
        Homes { home: home.to_owned(), claude: home.join(".claude"), codex: home.join(".codex") }
    }

    fn folder(&self, place: &str) -> PathBuf {
        let moved = [(".claude/", &self.claude), (".codex/", &self.codex)].into_iter().find_map(|(own, dir)| Some(dir.join(place.strip_prefix(own)?)));
        moved.unwrap_or_else(|| self.home.join(place))
    }
}

fn scan(dir: &Path, kind: Kind, agents: &'static [ProviderKind], out: &mut Vec<Skill>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path().join("SKILL.md");
        let folder = entry.file_name().to_string_lossy().trim().to_owned();
        if folder.is_empty() || !std::fs::metadata(&path).is_ok_and(|file| file.is_file() && file.len() <= MOST) {
            continue;
        }
        let Ok(text) = std::fs::read(&path) else { continue };
        let head = file::head(&String::from_utf8_lossy(&text)).unwrap_or_default();
        // A project in the home folder has the user's own for its own: each is there once.
        match out.iter_mut().find(|skill| skill.path == path) {
            Some(skill) => skill.agents = if skill.agents.len() < agents.len() { agents } else { skill.agents },
            None => out.push(Skill { folder, head, path, kind, agents, said: None }),
        }
    }
}

/// The skills that agents find while they work in `project`: the user's own, the project's, and
/// those of the folders above it in the same repository.
pub fn list(homes: &Homes, project: Option<&Path>) -> Vec<Skill> {
    let mut out = vec![];
    let folders = project.map(folders).unwrap_or_default();
    for Place(place, home, project, above) in PLACES {
        for (i, dir) in folders.iter().enumerate() {
            let (kind, agents) = if i == 0 { (Kind::Project, *project) } else { (Kind::Repository, *above) };
            if !agents.is_empty() {
                scan(&dir.join(place), kind, agents, &mut out);
            }
        }
        if !home.is_empty() {
            scan(&homes.folder(place), if *place == SYSTEM { Kind::System } else { Kind::Personal }, home, &mut out);
        }
    }
    // Everything on this computer can be a project, too: what lies in it is its own.
    for skill in out.iter_mut().filter(|skill| skill.kind == Kind::Personal && folders.first().is_some_and(|project| skill.path.starts_with(project))) {
        skill.kind = Kind::Project;
    }
    let settings = overrides(&homes.claude, &folders);
    for skill in out.iter_mut().filter(|skill| skill.agents.contains(&Claude)) {
        skill.said = settings.get(&skill.folder).copied();
    }
    out
}

/// The project's folder and those above it, as far as its repository goes.
fn folders(project: &Path) -> Vec<&Path> {
    let top = project.ancestors().position(|dir| dir.join(".git").symlink_metadata().is_ok());
    project.ancestors().take(top.map_or(1, |n| n + 1)).collect()
}

/// What Claude Code's settings say about single skills. Later files count more. One value that it
/// does not know makes it drop all that this file says.
fn overrides(config: &Path, folders: &[&Path]) -> BTreeMap<String, Said> {
    let mut files = vec![config.join("settings.json")];
    if let Some(project) = folders.first() {
        files.extend(["settings.json", "settings.local.json"].map(|file| project.join(".claude").join(file)));
    }
    files.extend(folders.last().filter(|_| folders.len() > 1).map(|top| top.join(".claude/settings.local.json")));
    let mut out = BTreeMap::new();
    for file in files {
        let read = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&crate::scripts::plain_json(&text)).ok());
        let Some(serde_json::Value::Object(said)) = read.and_then(|mut read| read.get_mut("skillOverrides").map(serde_json::Value::take)) else { continue };
        let word = |value: &serde_json::Value| match value.as_str()? {
            "off" => Some(Said::Off),
            "user-invocable-only" => Some(Said::User),
            "on" | "name-only" => Some(Said::Other),
            _ => None,
        };
        let said: Option<Vec<(String, Said)>> = said.iter().map(|(name, value)| Some((name.clone(), word(value)?))).collect();
        out.extend(said.unwrap_or_default());
    }
    out
}

/// A currency sign. `$` opens a skill's name in the composer, and so does whichever of its kin
/// a keyboard has in its place.
pub fn is_currency(c: char) -> bool {
    matches!(
        c,
        '$' | '\u{a2}'..='\u{a5}'
            | '\u{58f}'
            | '\u{60b}'
            | '\u{7fe}'
            | '\u{7ff}'
            | '\u{9f2}'
            | '\u{9f3}'
            | '\u{9fb}'
            | '\u{af1}'
            | '\u{bf9}'
            | '\u{e3f}'
            | '\u{17db}'
            | '\u{20a0}'..='\u{20c0}'
            | '\u{a838}'
            | '\u{fdfc}'
            | '\u{fe69}'
            | '\u{ff04}'
            | '\u{ffe0}'
            | '\u{ffe1}'
            | '\u{ffe5}'
            | '\u{ffe6}'
    )
}

/// The skills of `known` that a prompt names, and where: each a word of its own, a currency sign
/// and the name. A `$HOME` in prose is none, and neither is a sum (`$20`, `$5k`).
fn named<'a>(prompt: &'a str, known: &[String]) -> Vec<(&'a str, Range<usize>)> {
    let mut out = vec![];
    let mut end = 0;
    while let Some(start) = prompt[end..].find(|c: char| !c.is_whitespace()).map(|gap| end + gap) {
        end = prompt[start..].find(char::is_whitespace).map_or(prompt.len(), |len| start + len);
        let mut letters = prompt[start..end].chars();
        if letters.next().is_some_and(is_currency) && !is_sum(letters.as_str()) && known.iter().any(|k| k == letters.as_str()) {
            out.push((letters.as_str(), start..end));
        }
    }
    out
}

/// `20`, `1_000`, `20k` or `1e6`: after a currency sign that is money.
fn is_sum(word: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.starts_with(|c: char| c.is_ascii_digit()) && s.chars().all(|c| c.is_ascii_digit() || c == '_');
    let whole = |s: &str| digits(s) || s.split_once(['e', 'E']).is_some_and(|(a, b)| digits(a) && digits(b));
    whole(word) || word.strip_suffix(['k', 'K', 'm', 'M', 'b', 'B', 't', 'T']).is_some_and(digits)
}

/// A prompt that names skills, in the two parts Claude Code has to get it in: what stands before
/// the last skill it names, and `/skill` with all that follows (the web's
/// `planClaudeSkillDispatch`). `None`: it names none.
///
/// Claude Code runs a `/name` only where the last text of a message begins with it, and takes the
/// rest of that text as what the skill is given. The names further up are written `/name` too,
/// which the model reads as skills to start by itself.
pub fn for_claude(prompt: &str, known: &[String]) -> Option<(String, String)> {
    let named = named(prompt, known);
    let ((name, last), first) = named.split_last()?;
    let mut before = String::new();
    let mut done = 0;
    for (name, at) in first {
        before += &format!("{}/{name}", &prompt[done..at.start]);
        done = at.end;
    }
    before += &prompt[done..last.start];
    Some((before.trim_end().to_owned(), format!("/{name}{}", &prompt[last.end..]).trim_end().to_owned()))
}

/// The same for Pi, which takes its skills at the beginning of a prompt, as many as there are:
/// `/skill:name` (the web's `expandPiSkillReference`).
pub fn for_pi(prompt: &str, known: &[String]) -> Option<String> {
    let named = named(prompt, known);
    let mut skills: Vec<String> = vec![];
    let mut rest = String::new();
    let mut done = 0;
    for (name, at) in &named {
        let skill = format!("/skill:{name}");
        if !skills.contains(&skill) {
            skills.push(skill);
        }
        rest += &prompt[done..at.start];
        done = at.end;
    }
    rest += &prompt[done..];
    (!skills.is_empty()).then(|| format!("{} {}", skills.join(" "), rest.trim()).trim_end().to_owned())
}

/// The same for Cursor, which takes `/skill` anywhere in a prompt (the Electron app's
/// `rewriteCursorSkillMentions`).
pub fn for_cursor(prompt: &str, known: &[String]) -> Option<String> {
    let mut out = String::new();
    let mut done = 0;
    for (name, at) in named(prompt, known) {
        out += &format!("{}/{name}", &prompt[done..at.start]);
        done = at.end;
    }
    (done > 0).then(|| out + &prompt[done..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files in a folder of its own, which goes with it.
    struct Disk(PathBuf);

    impl Disk {
        fn new(name: &str) -> Disk {
            let dir = std::env::temp_dir().join(format!("polaris-skills-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Disk(dir)
        }

        fn put(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        /// Skills whose files call them by these names.
        fn skills(&self, all: &[(&str, &str)]) {
            for (folder, name) in all {
                self.put(&format!("{folder}/SKILL.md"), &format!("---\nname: {name}\ndescription: about {name}\n---\nbody"));
            }
        }

        fn list(&self, project: Option<&str>) -> Vec<Skill> {
            list(&Homes::below(&self.0.join("home")), project.map(|p| self.0.join(p)).as_deref())
        }
    }

    impl Drop for Disk {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The skills an agent finds, where they lie, and what it knows them by.
    fn found(all: &[Skill], agent: ProviderKind) -> Vec<(&str, Kind)> {
        let mut found: Vec<_> = all.iter().filter(|s| s.is_found_by(agent)).map(|s| (s.name(agent), s.kind)).collect();
        found.sort();
        found
    }

    #[test]
    fn each_agent_finds_its_skills() {
        use Kind::*;
        let disk = Disk::new("places");
        disk.skills(&[
            ("home/.claude/skills/release", "A name of its own"),
            ("home/.codex/skills/lint-folder", "lint"),
            ("home/.codex/skills/.system/imagegen", "imagegen"),
            ("home/.gemini/config/skills/orbit", "orbit"),
            ("home/.agents/skills/shared", "shared"),
            ("work/apps/harbor/.claude/skills/piers", "piers"),
            ("work/apps/harbor/.agents/skills/tide-table", "Tides"),
            ("work/apps/harbor/.opencode/skills/buoys", "buoys"),
            ("work/apps/.agents/skills/berths", "berths"),
            ("work/.claude/skills/audit", "audit"),
            (".agents/skills/not-ours", "not-ours"),
        ]);
        disk.put("home/.claude/skills/bare/SKILL.md", "no head");
        disk.put("home/.agents/skills/nameless/SKILL.md", "no head");
        disk.put("home/.agents/skills/no-skill/README.md", "nothing");
        let project = Some("work/apps/harbor");

        // Without a project there are the personal ones, by the folder's name or the file's own.
        let all = disk.list(None);
        assert_eq!(found(&all, Claude), [("bare", Personal), ("release", Personal)]);
        assert_eq!(found(&all, Codex), [("imagegen", System), ("lint", Personal), ("shared", Personal)]);
        assert_eq!(found(&all, Pi), [("nameless", Personal), ("shared", Personal)]);
        assert_eq!(found(&all, Antigravity), [("orbit", Personal)]);
        // Without a repository the folders above a project are nobody's.
        let all = disk.list(project);
        assert_eq!(found(&all, Codex), [("Tides", Project), ("imagegen", System), ("lint", Personal), ("shared", Personal)]);
        std::fs::create_dir_all(disk.0.join("work/.git")).unwrap();
        let all = disk.list(project);
        assert_eq!(found(&all, Codex), [("Tides", Project), ("berths", Repository), ("imagegen", System), ("lint", Personal), ("shared", Personal)]);
        assert_eq!(found(&all, Claude), [("bare", Personal), ("piers", Project), ("release", Personal)], "it does not look above the project");
        assert_eq!(
            found(&all, OpenCode),
            [("audit", Repository), ("bare", Personal), ("berths", Repository), ("buoys", Project), ("nameless", Personal), ("piers", Project), ("release", Personal), ("shared", Personal), ("tide-table", Project)]
        );
        assert_eq!(found(&all, Cursor).len(), 7);
        assert_eq!(found(&all, Antigravity), [("Tides", Project), ("orbit", Personal)]);
        assert_eq!((all[0].head.description.as_str(), all.len()), ("about piers", 12));
        // In the home folder itself they are the project's own, and there once.
        assert_eq!(found(&disk.list(Some("home")), Codex), [("imagegen", System), ("lint", Project), ("shared", Project)]);
    }

    #[test]
    fn one_of_each_name_can_be_asked_for() {
        let disk = Disk::new("known");
        disk.skills(&[("home/.claude/skills/release", "release"), ("work/.claude/skills/Release", "release"), ("work/.claude/skills/piers", "piers"), ("work/.claude/skills/tides", "tides"), ("work/.claude/skills/audit", "audit")]);
        disk.put("work/.claude/skills/silent/SKILL.md", "---\nuser-invocable: false\n---\n");
        let known = |agent| known(&disk.list(Some("work")), agent).iter().map(|s| (s.name(agent).to_owned(), s.kind)).collect::<Vec<_>>();
        let named = |all: &[(&str, Kind)]| all.iter().map(|(name, kind)| ((*name).to_owned(), *kind)).collect::<Vec<_>>();
        use Kind::*;
        assert_eq!(known(Claude), named(&[("audit", Project), ("piers", Project), ("release", Personal), ("tides", Project)]));
        assert_eq!(known(OpenCode), named(&[("audit", Project), ("piers", Project), ("Release", Project), ("silent", Project), ("tides", Project)]));
        assert_eq!(known(Codex), []);

        // Claude Code's settings, with a comment in them: the last file counts, but not one that
        // says something it does not know.
        disk.put("home/.claude/settings.json", "{ // mine\n \"skillOverrides\": { \"piers\": \"off\", \"audit\": \"off\", \"tides\": \"user-invocable-only\", }, }");
        disk.put("work/.claude/settings.json", "{\"skillOverrides\": {\"piers\": \"on\"}}");
        disk.put("work/.claude/settings.local.json", "{\"skillOverrides\": {\"release\": \"maybe\", \"tides\": \"on\"}}");
        assert_eq!(known(Claude), named(&[("piers", Project), ("release", Personal), ("tides", Project)]));
        assert_eq!(known(OpenCode).len(), 5, "that is nothing to the others");
        let all = disk.list(Some("work"));
        let of = |folder: &str| all.iter().find(|s| s.folder == folder).unwrap();
        assert!(of("audit").is_off(Claude) && !of("audit").is_off(Cursor));
        assert_eq!([of("tides").starts(Claude), of("tides").starts(Cursor), of("silent").starts(Claude), of("silent").starts(OpenCode)], [Starts::User, Starts::Anyone, Starts::Agent, Starts::Anyone]);
    }

    #[test]
    fn claude_gets_a_named_skill_as_a_command() {
        // The cases of the Electron app's `ClaudeSkillDispatch.test.ts`.
        let known = ["code-review", "release", "2spec", "20", "20k", "1e6"].map(str::to_owned);
        let split = |prompt: &str| for_claude(prompt, &known);
        let parts = |before: &str, command: &str| Some((before.to_owned(), command.to_owned()));
        assert_eq!(split("$code-review\nfocus on the last commit"), parts("", "/code-review\nfocus on the last commit"));
        assert_eq!(split("ok, now $release all of it "), parts("ok, now", "/release all of it"));
        assert_eq!(split("use $2spec for this"), parts("use", "/2spec for this"));
        assert_eq!(split("first $release it,\nthen \u{20ac}code-review the rest"), parts("first /release it,\nthen", "/code-review the rest"), "the last one runs; any currency sign, on any line");
        // Only known skills, and only as words of their own.
        assert_eq!(split("echo $HOME costs $5"), None);
        assert_eq!(split("a$release $release. 5$release"), None);
        assert_eq!(split("pay $20 or $20k or $1e6"), None, "money");
        assert_eq!(split(""), None);
        assert!(is_currency('$') && is_currency('\u{a3}') && is_currency('\u{20b9}') && !is_currency('#') && !is_currency('S'));
    }

    #[test]
    fn cursor_gets_them_where_they_stand() {
        let known = ["code-review", "release"].map(str::to_owned);
        assert_eq!(for_cursor("please $release this,\nthen $code-review it for $5", &known).as_deref(), Some("please /release this,\nthen /code-review it for $5"));
        assert_eq!(for_cursor("echo $HOME", &known), None);
    }

    #[test]
    fn pi_gets_its_skills_first() {
        let known = ["code-review", "release"].map(str::to_owned);
        assert_eq!(for_pi("please $release this, $code-review it and $release again", &known).as_deref(), Some("/skill:release /skill:code-review please  this,  it and  again"));
        assert_eq!(for_pi("$release", &known).as_deref(), Some("/skill:release"));
        assert_eq!(for_pi("echo $HOME", &known), None);
    }
}
