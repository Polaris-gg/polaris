//! A thread's title in the words of an agent: what a small model is asked for, and what of its
//! answer is the title. The first words of a prompt seldom say what a thread is about
//! (`buildThreadTitlePrompt` in the Electron app's `TextGenerationPrompts.ts`).

use crate::model::Message;

/// This many bytes of a talk are enough to name it.
const READ: usize = 8_000;
/// What a first message gets of them when the talk is longer than that.
const OPENING: usize = 2_000;
/// The longest title, in characters. An answer much longer than this is not one.
const LONGEST: usize = 60;
/// So many characters of a prompt stand in for its title.
const FIRST_WORDS: usize = 48;

const RULES: &str = "\
- Three to eight words, fewer than 40 characters: a short noun phrase, or an action and its object.
- Name the subject and what is to come of it. How the work is done (agents, tools, branches, plans, tests, reviews) does not belong there, unless the thread is about just that.
- When several things are asked for, name the goal they share.
- When only a link or a number says what it is about, take the action and that number.
- Do not copy the beginning of a message, and do not say that anything is finished.
- No quotes, no label before it, no full stop after it.

Answer with the title alone, on one line.";

/// The beginning of a prompt's first line, for a title until there is a better one.
pub fn first_words(prompt: &str) -> String {
    let line = prompt.lines().next().unwrap_or(crate::model::NEW_THREAD);
    let mut words: String = line.chars().take(FIRST_WORDS).collect();
    if line.chars().count() > FIRST_WORDS {
        words.push('…');
    }
    words
}

/// The prompt is a title as it is: nobody has to be asked for one. So is a command.
pub fn says_all(prompt: &str) -> bool {
    let prompt = prompt.trim();
    prompt.starts_with('/') || (prompt.lines().count() == 1 && prompt.chars().count() <= 32 && prompt.split_whitespace().count() <= 4)
}

/// Asks for the title of a thread that begins with this prompt. `files` came with it.
pub fn first(prompt: &str, files: &[String]) -> String {
    let mut ask = format!("Give this thread with a coding agent a title by which the user finds it again weeks later.\n\n{RULES}\n\nThe user's first message:\n{}", cut(prompt.trim(), READ));
    if !files.is_empty() {
        ask.push_str(&format!("\n\nFiles that came with it: {}", files.join(", ")));
    }
    ask
}

/// Asks for a better title of a thread that has one.
pub fn again(title: &str, messages: &[Message]) -> String {
    format!(
        "Give this thread with a coding agent a title by which the user finds it again weeks later. Now it is called \"{title}\". Keep that if it says what the thread is about.\n\n{RULES}\n- Go by what the user is after: the first goal stays the subject until the user clearly turns to another one. The agent's replies only explain what vague words and links mean.\n\nThe thread, as far as it fits:\n{}",
        talk(messages)
    )
}

/// The words of both sides: how it began, and as much of the end as fits.
fn talk(messages: &[Message]) -> String {
    let said: Vec<String> = messages
        .iter()
        .filter_map(|m| match m {
            Message::User { text, .. } => Some(("USER", text)),
            Message::Assistant { text, .. } => Some(("AGENT", text)),
            _ => None,
        })
        .filter(|(_, text)| !text.trim().is_empty())
        .map(|(who, text)| format!("{who}: {}", text.trim()))
        .collect();
    let all = said.join("\n\n");
    if all.len() <= READ {
        return all;
    }
    let opening = said.first().map_or("", |first| cut(first, OPENING));
    let mut from = all.len() - (READ - opening.len());
    while !all.is_char_boundary(from) {
        from += 1;
    }
    format!("{opening}\n\n[…]\n\n{}", &all[from..])
}

/// The beginning of `text`, up to `most` bytes.
fn cut(text: &str, most: usize) -> &str {
    let mut end = most.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The title in what the agent answered. `None`: there is none that could be used.
pub fn read(said: &str) -> Option<String> {
    let line = said.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with("```"))?;
    let line = line.trim_start_matches(['#', '*', '-', '>', ' ']);
    let line = line.strip_prefix("Title:").or_else(|| line.strip_prefix("title:")).unwrap_or(line);
    let marks = |c: char| c.is_whitespace() || matches!(c, '*' | '_' | '`' | '"' | '\'' | '“' | '”' | '‘' | '’' | '«' | '»' | '„');
    let line = line.trim_matches(marks).trim_end_matches(['.', ':', ',', ';']).trim_matches(marks);
    let words: Vec<&str> = line.split_whitespace().collect();
    let title = words.join(" ");
    // An excuse, or a whole reply.
    if title.is_empty() || title.chars().count() > 2 * LONGEST {
        return None;
    }
    if title.chars().count() <= LONGEST {
        return Some(title);
    }
    let mut short = String::new();
    for word in words {
        if short.chars().count() + word.chars().count() + 2 > LONGEST {
            break;
        }
        if !short.is_empty() {
            short.push(' ');
        }
        short.push_str(word);
    }
    if short.is_empty() {
        short = title.chars().take(LONGEST - 1).collect();
    }
    Some(format!("{short}…"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(text: &str) -> Message {
        Message::User { text: text.into(), attachments: vec![], at: None, steer: false }
    }

    fn agent(text: &str) -> Message {
        Message::Assistant { text: text.into(), at: None }
    }

    #[test]
    fn the_title_is_the_line_without_its_dressing() {
        for said in [
            "Fix the harbor lights",
            "\n  \"Fix the harbor lights.\"\n",
            "**Fix the harbor lights**",
            "# Fix the harbor lights",
            "Title: “Fix the harbor lights”",
            "```\nFix  the harbor lights\n```\nThat says what it is about.",
        ] {
            assert_eq!(read(said).as_deref(), Some("Fix the harbor lights"), "{said}");
        }
        assert_eq!(read("Don't Lose Drafts").as_deref(), Some("Don't Lose Drafts"));
        assert_eq!(read(""), None);
        assert_eq!(read("\"\""), None);
        assert_eq!(read(&"I cannot give a title because ".repeat(6)), None, "a whole reply is none");
    }

    #[test]
    fn the_first_words_stand_in_for_a_title() {
        assert_eq!(first_words("Fix the lights\nand the piers"), "Fix the lights");
        assert_eq!(first_words(&"é".repeat(60)), format!("{}…", "é".repeat(48)));
        assert!(says_all("Fix the harbor lights") && says_all("hi") && says_all("/review the lights of all the piers"));
        assert!(!says_all("Fix the lights of the harbor") && !says_all("Fix\nthis") && !says_all("https://github.com/harbor/lights/issues/12"));
    }

    #[test]
    fn a_long_title_ends_at_a_word() {
        let title = read("Count the piers of the harbor and write their lengths into the big table").unwrap();
        assert_eq!(title, "Count the piers of the harbor and write their lengths into…");
        assert!(title.chars().count() <= LONGEST);
        assert_eq!(read(&"é".repeat(70)).unwrap().chars().count(), LONGEST);
    }

    #[test]
    fn a_long_talk_is_told_by_its_beginning_and_its_end() {
        let short = [user("Look at the lights."), agent("They blink."), Message::Error { text: "late".into() }, user("  ")];
        assert_eq!(talk(&short), "USER: Look at the lights.\n\nAGENT: They blink.");
        let long = [user(&format!("Begin {}", "é".repeat(3000))), agent(&"a".repeat(9000)), user("The end.")];
        let told = talk(&long);
        assert!(told.starts_with("USER: Begin é") && told.ends_with("aaa\n\nUSER: The end.") && told.contains("[…]"));
        assert!(told.len() < READ + 20, "{}", told.len());
        let ask = again("Lights", &short);
        assert!(ask.contains("Now it is called \"Lights\"") && ask.ends_with("They blink."));
        let ask = first(" Look at this. ", &["shot.png".into()]);
        assert!(ask.ends_with("The user's first message:\nLook at this.\n\nFiles that came with it: shot.png"));
    }
}
