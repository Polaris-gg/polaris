//! A skill's file: what stands at its head, a new one, and writing one that was edited (the
//! Electron app's `skillStudio.ts`, and `ClaudeSkills.ts` for how the head is read).

use super::Starts;
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Where a new skill can go in a project, and what is said about each place.
pub const NEW: [(&str, &str); 2] = [(".claude/skills", ".claude/skills (Claude Code)"), (".agents/skills", ".agents/skills (Codex and others)")];

/// What the head of a skill's file says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub name: Option<String>,
    pub description: String,
    pub starts: Starts,
}

/// The part between the two lines `---` at the beginning of a file, and what comes after it.
fn split(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (first, rest) = text.split_once('\n')?;
    if first.trim_end() != "---" {
        return None;
    }
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((&rest[..at], &rest[at + line.len()..]));
        }
        at += line.len();
    }
    None
}

/// What a skill's file says at its head. `None`: it has none.
pub fn head(text: &str) -> Option<Head> {
    let mut head = Head::default();
    let (mut by_user, mut by_agent) = (true, true);
    for (key, value) in fields(split(text)?.0) {
        match key {
            "name" => head.name = Some(value).filter(|name| !name.is_empty()),
            "description" => head.description = value,
            "disable-model-invocation" => by_agent = said(&value) != Some(true),
            "user-invocable" => by_user = said(&value) != Some(false),
            _ => {}
        }
    }
    head.starts = match (by_user, by_agent) {
        (true, false) => Starts::User,
        (false, _) => Starts::Agent,
        (true, true) => Starts::Anyone,
    };
    Some(head)
}

/// A skill's file without its head: the part a person reads.
pub fn body(text: &str) -> &str {
    split(text).map_or(text, |(_, rest)| rest).trim()
}

/// Yes or no, in each of the spellings Claude Code takes.
fn said(value: &str) -> Option<bool> {
    match value.to_lowercase().as_str() {
        "true" | "yes" | "on" | "y" | "1" => Some(true),
        "false" | "no" | "off" | "n" | "0" => Some(false),
        _ => None,
    }
}

/// The fields at the left edge of a head, each with its value as text. That is the part of YAML
/// that skills are written in: words as they are, in quotes, or on the lines below.
fn fields(head: &str) -> Vec<(&str, String)> {
    let mut lines = head.lines().peekable();
    let mut out = vec![];
    while let Some(line) = lines.next() {
        let mut below = vec![];
        while let Some(line) = lines.next_if(|line| line.trim().is_empty() || line.starts_with([' ', '\t'])) {
            below.push(line);
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let is_key = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        if is_key && (value.is_empty() || value.starts_with([' ', '\t'])) {
            out.push((key, scalar(value.trim(), &below)));
        }
    }
    out
}

/// A value, from what stands behind its key and on the lines under it.
fn scalar(value: &str, below: &[&str]) -> String {
    // Words on several lines are one line of words, but for the empty ones among them.
    let folded = |lines: &mut dyn Iterator<Item = &str>| {
        let mut out = String::new();
        for line in lines.map(str::trim) {
            match (line.is_empty(), out.is_empty() || out.ends_with('\n')) {
                (true, _) => out.push('\n'),
                (false, true) => out.push_str(line),
                (false, false) => out.extend([" ", line]),
            }
        }
        out.trim().to_owned()
    };
    let whole = || folded(&mut std::iter::once(value).chain(below.iter().copied()));
    match value.chars().next() {
        Some('|') => {
            let edge = below.iter().filter(|line| !line.trim().is_empty()).map(|line| line.len() - line.trim_start().len()).min().unwrap_or(0);
            let lines: Vec<&str> = below.iter().map(|line| line.get(edge..).unwrap_or("").trim_end()).collect();
            lines.join("\n").trim().to_owned()
        }
        Some('>') => folded(&mut below.iter().copied()),
        Some('"') => {
            let text = whole();
            let mut ends = text.char_indices().skip(1).scan(false, |escaped, (i, c)| {
                let ends = c == '"' && !*escaped;
                *escaped = c == '\\' && !*escaped;
                Some((i, ends))
            });
            let end = ends.find(|(_, ends)| *ends).map(|(i, _)| i);
            // The same escapes as in JSON, all but a few rare ones.
            let read = end.and_then(|end| serde_json::from_str::<String>(&text[..=end].replace('\n', "\\n")).ok());
            read.unwrap_or_else(|| text[1..end.unwrap_or(text.len())].to_owned()).trim().to_owned()
        }
        Some('\'') => {
            let text = whole().replacen('\'', "", 1).replace("''", "\0");
            text.split('\'').next().unwrap_or_default().replace('\0', "'").trim().to_owned()
        }
        _ => {
            let bare = |line: &str| line.find(" #").map_or(line.len(), |i| i);
            let first = if value.starts_with('#') { "" } else { &value[..bare(value)] };
            folded(&mut std::iter::once(first).chain(below.iter().map(|line| &line[..bare(line)])))
        }
    }
}

/// A name for a skill's folder: words of small letters and digits with hyphens between them.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        match plain(c) {
            Some(letters) => out.push_str(letters),
            None if c.is_ascii_alphanumeric() => out.push(c),
            // What is set on the letter before it.
            None if ('\u{300}'..='\u{36f}').contains(&c) => {}
            None if out.is_empty() || out.ends_with('-') => {}
            None => out.push('-'),
        }
    }
    out.truncate(64);
    out.trim_end_matches('-').to_owned()
}

/// A letter with an accent without it.
fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' | 'ǎ' => "a",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' => "d",
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' => "h",
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ţ' | 'ť' | 'ț' => "t",
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        _ => return None,
    })
}

/// The file of a new skill, from the project's folder on. `place` is one of [`NEW`].
pub fn new_file(place: usize, slug: &str) -> PathBuf {
    Path::new(NEW[place].0).join(slug).join("SKILL.md")
}

/// What is written into a new skill's file, with the head that Claude Code and Codex read. A head
/// that `text` has is replaced, so that the name that was chosen counts.
pub fn document(slug: &str, description: &str, text: &str) -> String {
    let description = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = match body(text) {
        "" => format!("# {slug}\n\nDescribe when to use this skill and the steps to follow."),
        body => body.to_owned(),
    };
    format!("---\nname: {slug}\ndescription: {}\n---\n\n{body}\n", serde_json::Value::from(description))
}

/// Whether a file of a project lies in it: not where a link in the project leads out of it. It
/// need not be there yet.
pub fn is_inside(project: &Path, path: &Path) -> bool {
    let real = path.ancestors().find_map(|p| crate::platform::real_path(p).ok());
    real.zip(crate::platform::real_path(project).ok()).is_some_and(|(real, project)| real.starts_with(project))
}

/// Writes a new skill, which must not be there yet. `file` is as [`new_file`] gives it.
pub fn create(project: &Path, file: &Path, text: &str) -> Result<PathBuf> {
    let path = project.join(file);
    if !is_inside(project, &path) {
        bail!("{} leads out of the project", file.display());
    }
    std::fs::create_dir_all(path.parent().context("no folder")?)?;
    std::fs::File::create_new(&path)?.write_all(text.as_bytes())?;
    Ok(path)
}

/// What became of a file that was to be saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Saved {
    Done,
    /// Something else is in it by now than what was edited: nothing was written.
    Changed,
    Failed(String),
}

/// Writes what was edited into a file that held `before`. With `anyway`, also over something else
/// that is in it by now.
pub fn save(path: &Path, before: &str, text: &str, anyway: bool) -> Saved {
    if !anyway && std::fs::read_to_string(path).map_or(true, |now| now != before) {
        return Saved::Changed;
    }
    std::fs::write(path, text).map_or_else(|why| Saved::Failed(why.to_string()), |()| Saved::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_of_a_skill() {
        let of = |text: &str| head(text).map(|h| (h.name.unwrap_or_default(), h.description, h.starts));
        let said = |name: &str, about: &str, starts| Some((name.to_owned(), about.to_owned(), starts));
        assert_eq!(of("---\nname: demo\ndescription: \"Does a thing\"\n---\nbody"), said("demo", "Does a thing", Starts::Anyone));
        assert_eq!([of("no head"), of("---\nname: demo\nnever closed"), of("")], [None, None, None]);
        assert_eq!(of("---\n---\nbody"), said("", "", Starts::Anyone));
        // Written on Windows, with a mark at the beginning.
        assert_eq!(of("\u{feff}---\r\nname: demo\r\ndescription: Does it: well # so far\r\n---\r\nbody"), said("demo", "Does it: well", Starts::Anyone));
        // On the lines below: as one line, or line for line.
        assert_eq!(of("---\ndescription: >-\n  Counts\n  the piers.\n\n  Twice.\nname: piers\n---\n"), said("piers", "Counts the piers.\nTwice.", Starts::Anyone));
        assert_eq!(of("---\ndescription: |\n    Counts\n      the piers.\n---\n"), said("", "Counts\n  the piers.", Starts::Anyone));
        assert_eq!(of("---\ndescription: Counts\n  the piers\n  of a harbor\nname: piers\n---\n"), said("piers", "Counts the piers of a harbor", Starts::Anyone));
        // Quotes in quotes, over two lines.
        assert_eq!(of("---\ndescription: \"Say \\\"ship it\\\"\n  and go\" # a comment\n---\n"), said("", "Say \"ship it\" and go", Starts::Anyone));
        assert_eq!(of("---\ndescription: 'It''s done' # a comment\n---\n"), said("", "It's done", Starts::Anyone));
        assert_eq!(of("---\ndescription: \"never closed\n---\n"), said("", "never closed", Starts::Anyone));
        // What belongs to another field is none of its own.
        assert_eq!(of("---\nname: demo\nmetadata:\n  name: other\nallowed-tools:\n- name: Read\n---\n"), said("demo", "", Starts::Anyone));
        // Who may start it.
        assert_eq!(of("---\nname: a\ndisable-model-invocation: true\n---\n"), said("a", "", Starts::User));
        assert_eq!(of("---\nname: a\nuser-invocable: No\n---\n"), said("a", "", Starts::Agent));
        assert_eq!(of("---\nname: a\nuser-invocable: yes\ndisable-model-invocation: off\n---\n"), said("a", "", Starts::Anyone));
    }

    #[test]
    fn a_new_skill() {
        assert_eq!(slug("  Harbor  Review! "), "harbor-review");
        assert_eq!(slug("Größe & Café №2"), "grosse-cafe-2");
        assert_eq!(slug("Cafe\u{301}"), "cafe");
        assert_eq!([slug("---"), slug("日本")], ["", ""]);
        assert_eq!(slug(&"a ".repeat(50)), format!("{}a", "a-".repeat(31)), "64 letters at most, and no hyphen at the end");
        assert_eq!(new_file(0, "harbor"), Path::new(".claude/skills/harbor/SKILL.md"));

        let text = document("harbor", "Counts \"all\"\n the piers", "---\nname: other\ndescription: x\n---\n\n# Steps\n\n1. Go.\n");
        assert_eq!(text, "---\nname: harbor\ndescription: \"Counts \\\"all\\\" the piers\"\n---\n\n# Steps\n\n1. Go.\n");
        let read = head(&text).unwrap();
        assert_eq!((read.name.as_deref(), read.description.as_str(), body(&text)), (Some("harbor"), "Counts \"all\" the piers", "# Steps\n\n1. Go."));
        assert!(document("harbor", "x", "").ends_with("---\n\n# harbor\n\nDescribe when to use this skill and the steps to follow.\n"));
    }

    #[test]
    fn it_is_written_into_the_project_and_nowhere_else() {
        let dir = std::env::temp_dir().join(format!("polaris-skill-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let project = dir.join("harbor");
        std::fs::create_dir_all(&project).unwrap();
        let file = new_file(1, "piers");
        let path = create(&project, &file, "one").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one");
        assert!(create(&project, &file, "two").is_err(), "it is there already");
        assert!(create(&project, Path::new("../elsewhere/SKILL.md"), "two").is_err());

        // What an agent wrote into it meanwhile is not lost unasked.
        assert_eq!(save(&path, "one", "one, two", false), Saved::Done);
        std::fs::write(&path, "the agent's").unwrap();
        assert_eq!(save(&path, "one, two", "mine", false), Saved::Changed);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "the agent's");
        assert_eq!(save(&path, "one, two", "mine", true), Saved::Done);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
        std::fs::remove_dir_all(project.join(".agents")).unwrap();
        assert_eq!(save(&path, "mine", "more", false), Saved::Changed, "it is gone");
        assert!(matches!(save(&path, "mine", "more", true), Saved::Failed(_)));

        // A folder that is a link to somewhere else is not the project's.
        #[cfg(unix)]
        {
            std::fs::create_dir_all(dir.join("elsewhere")).unwrap();
            std::os::unix::fs::symlink(dir.join("elsewhere"), project.join(".claude")).unwrap();
            assert!(create(&project, &new_file(0, "piers"), "one").is_err());
            assert!(!is_inside(&project, &project.join(".claude/skills/piers/SKILL.md")));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
