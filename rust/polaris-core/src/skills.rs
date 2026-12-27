//! Lists Claude Code / Codex skills (`SKILL.md` with `name` and `description` frontmatter).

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

/// `prompt` with each `$skill` word in the form Claude Code runs, `/skill` (the web's
/// `ClaudeSkillDispatch`): Claude Code expands a message that opens with `/name`, and reads a
/// `/name` further on as a skill to start itself. Only the names in `known` change, so a `$HOME`
/// in prose stays as written.
pub fn for_claude(prompt: &str, known: &[String]) -> String {
    let mut out = String::with_capacity(prompt.len());
    let mut rest = prompt;
    while !rest.is_empty() {
        let gap = rest.find(|c: char| !c.is_whitespace()).unwrap_or(rest.len());
        out.push_str(&rest[..gap]);
        rest = &rest[gap..];
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, after) = rest.split_at(end);
        let mut letters = word.chars();
        match letters.next() {
            Some(c) if is_currency(c) && known.iter().any(|k| k == letters.as_str()) => {
                out.push('/');
                out.push_str(letters.as_str());
            }
            _ => out.push_str(word),
        }
        rest = after;
    }
    out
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
        let known = ["code-review".to_owned(), "release".to_owned()];
        assert_eq!(for_claude("$code-review the last commit", &known), "/code-review the last commit");
        assert_eq!(for_claude("first $release\nthen \u{20ac}code-review", &known), "first /release\nthen /code-review", "any currency sign, on any line");
        assert_eq!(for_claude("echo $HOME costs $5", &known), "echo $HOME costs $5", "only known skills change");
        assert_eq!(for_claude("a$release $release.", &known), "a$release $release.", "the whole word must be the name");
        assert_eq!(for_claude("  spaced\t$release  ", &known), "  spaced\t/release  ", "the gaps stay as typed");
        assert_eq!(for_claude("", &known), "");
        assert!(is_currency('$') && is_currency('\u{a3}') && is_currency('\u{20b9}') && !is_currency('#') && !is_currency('S'));
    }
}
