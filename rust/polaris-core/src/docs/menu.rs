//! What typing "/" offers.

use super::Kind;

/// A block that can be picked by name.
#[derive(Debug, PartialEq)]
pub struct Command {
    pub label: &'static str,
    pub hint: &'static str,
    /// Other words for it.
    also: &'static [&'static str],
    /// `None`: a quote, which goes round a block.
    pub kind: Option<Kind>,
}

const fn of(label: &'static str, hint: &'static str, also: &'static [&'static str], kind: Option<Kind>) -> Command {
    Command { label, hint, also, kind }
}

pub static COMMANDS: [Command; 10] = [
    of("Text", "Plain paragraph", &["paragraph", "plain", "p"], Some(Kind::Text)),
    of("Heading 1", "Big section title", &["h1", "title"], Some(Kind::Heading(1))),
    of("Heading 2", "Medium section title", &["h2"], Some(Kind::Heading(2))),
    of("Heading 3", "Small section title", &["h3"], Some(Kind::Heading(3))),
    of("Bulleted list", "A simple list", &["ul", "unordered", "bullet", "-"], Some(Kind::Bullet)),
    of("Numbered list", "A list with numbers", &["ol", "ordered", "1."], Some(Kind::Number(1))),
    of("To-do list", "Track tasks with checkboxes", &["todo", "task", "checkbox", "check", "[]"], Some(Kind::Todo(false))),
    of("Quote", "Set a passage apart", &["blockquote", ">"], None),
    of("Code", "A block of code", &["codeblock", "snippet", "```", "pre"], Some(Kind::Code(String::new()))),
    of("Divider", "A line between sections", &["hr", "rule", "---"], Some(Kind::Divider)),
];

/// The commands for what was typed behind the "/": those whose name begins with it, then a word
/// of the name, then one of their other words, then those that only have it in the name.
pub fn found(query: &str) -> Vec<&'static Command> {
    let query = query.trim().to_lowercase();
    let rank = |c: &Command| {
        let label = c.label.to_lowercase();
        if label.starts_with(&query) {
            Some(0)
        } else if label.split_whitespace().any(|w| w.starts_with(&query)) {
            Some(1)
        } else if c.also.iter().any(|w| w.starts_with(&query)) {
            Some(2)
        } else {
            label.contains(&query).then_some(3)
        }
    };
    let mut out: Vec<(i32, &Command)> = COMMANDS.iter().filter_map(|c| Some((rank(c)?, c))).collect();
    out.sort_by_key(|(rank, _)| *rank);
    out.into_iter().map(|(_, c)| c).collect()
}
