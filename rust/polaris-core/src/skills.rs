//! Lists Claude Code / Codex skills (`SKILL.md` with `name` and `description` frontmatter).

use std::ops::Range;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
}

/// Reads `name:` and `description:` from the frontmatter block.
pub fn parse_frontmatter(text: &str) -> Option<(String, String)> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let (mut name, mut desc) = (None, String::new());
    for l in lines {
        if l.trim() == "---" {
            break;
        }
        if let Some(v) = l.strip_prefix("name:") {
            name = Some(v.trim().trim_matches('"').to_owned());
        } else if let Some(v) = l.strip_prefix("description:") {
            desc = v.trim().trim_matches('"').to_owned();
        }
    }
    Some((name?, desc))
}

fn scan(dir: &Path, out: &mut Vec<Skill>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let file = e.path().join("SKILL.md");
        if let Ok(text) = std::fs::read_to_string(&file) {
            if let Some((name, description)) = parse_frontmatter(&text) {
                out.push(Skill { name, description, path: file });
            }
        }
    }
}

/// Personal skills plus each project's own.
pub fn list(home: &Path, projects: &[PathBuf]) -> Vec<Skill> {
    let mut out = vec![];
    scan(&home.join(".claude/skills"), &mut out);
    scan(&home.join(".codex/skills"), &mut out);
    scan(&home.join(".config/opencode/skills"), &mut out);
    scan(&home.join(".agents/skills"), &mut out);
    scan(&home.join(".codex/skills/.system"), &mut out);
    for p in projects {
        scan(&p.join(".claude/skills"), &mut out);
        scan(&p.join(".agents/skills"), &mut out);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.path == b.path);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter() {
        let t = "---\nname: demo\ndescription: \"Does a thing\"\n---\nbody";
        assert_eq!(parse_frontmatter(t), Some(("demo".into(), "Does a thing".into())));
        assert_eq!(parse_frontmatter("no frontmatter"), None);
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
    fn pi_gets_its_skills_first() {
        let known = ["code-review", "release"].map(str::to_owned);
        assert_eq!(for_pi("please $release this, $code-review it and $release again", &known).as_deref(), Some("/skill:release /skill:code-review please  this,  it and  again"));
        assert_eq!(for_pi("$release", &known).as_deref(), Some("/skill:release"));
        assert_eq!(for_pi("echo $HOME", &known), None);
    }
}
