//! Keywords: words and sentences the user keeps at hand over the composer, put where they are
//! typing with a click or with a shortcut of their own.
//!
//! A feature of this app alone (the Electron app has none), built as it was asked for: a
//! setting turns it on, the list is added to from the composer itself, words the user types
//! often are offered ("not simple words ... things that take more time to spell, e.g. the
//! project name"), and a keyword can be given a shortcut that no other key of the app has.
//!
//! This file holds the rules; the app draws the strip (`polaris-app/src/keywords.rs`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// How many keywords the list holds.
pub const MAX: usize = 40;
/// The longest keyword, in characters.
pub const MAX_LEN: usize = 200;
/// How many often-used words are offered at a time.
pub const SUGGESTED: usize = 4;

/// The prompts a word must be in before it is offered.
const MIN_USES: usize = 3;
/// ...and when it is a name of the user's own, such as a project's.
const NAMED_USES: usize = 2;
/// The letters a plain word needs to count as long to spell.
const MIN_PLAIN: usize = 9;
/// ...and a word with the marks of a name in it: a capital inside, a digit, `-`, `_`, `.`, `/`.
const MIN_MARKED: usize = 5;
/// A name of the user's own may be this short.
const MIN_NAMED: usize = 4;
/// Longer than this is a path or a pasted token, not a word.
const MAX_WORD: usize = 48;

/// A word or a sentence kept at hand.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keyword {
    pub text: String,
    /// The keys that put it into the composer, when the user gave it some.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shortcut: Option<Combo>,
}

/// A key pressed with modifiers held.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Combo {
    /// One character in lower case, or the name of a key without one: "enter", "pageup", "f5".
    pub key: String,
    /// Ctrl, or ⌘ on a Mac.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub command: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alt: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shift: bool,
}

/// The keys without a character that a shortcut can be on, as they are kept and as they are shown.
/// The function keys are the others.
const NAMED: [(&str, &str); 14] = [
    ("enter", "Enter"),
    ("tab", "Tab"),
    ("space", "Space"),
    ("up", "Up"),
    ("down", "Down"),
    ("left", "Left"),
    ("right", "Right"),
    ("home", "Home"),
    ("end", "End"),
    ("pageup", "Page Up"),
    ("pagedown", "Page Down"),
    ("insert", "Insert"),
    ("delete", "Delete"),
    ("backspace", "Backspace"),
];

/// The command key of a Mac, by its sign. Where that is the command key, Alt and Shift have their
/// signs as well.
pub const MAC_COMMAND: &str = "⌘";

/// A key as it is written where the command key is called `command`.
pub fn cap<'a>(name: &'a str, command: &str) -> &'a str {
    match name {
        "Alt" if command == MAC_COMMAND => "⌥",
        "Shift" if command == MAC_COMMAND => "⇧",
        name => name,
    }
}

/// Whether a key is called F1 to F24. Those are shortcuts without a modifier, too.
pub fn is_function(key: &str) -> bool {
    key.strip_prefix('f').and_then(|number| number.parse().ok()).is_some_and(|number: u8| (1..=24).contains(&number))
}

impl Combo {
    /// The keys of a press: the character as the keyboard gives it without its modifiers, in
    /// lower case, or the key's name.
    pub fn of(key: &str, command: bool, alt: bool, shift: bool) -> Combo {
        Combo { key: key.to_lowercase(), command, alt, shift }
    }

    /// Its keys one by one, for key caps: `["Ctrl", "Alt", "K"]`. `command` is what this
    /// system calls its command key ("Ctrl", or [`MAC_COMMAND`], which comes last there).
    pub fn caps(&self, command: &str) -> Vec<String> {
        let first = command != MAC_COMMAND;
        let held = [(self.command && first, command), (self.alt, "Alt"), (self.shift, "Shift"), (self.command && !first, command)];
        let mut caps: Vec<String> = held.into_iter().filter(|(on, _)| *on).map(|(_, name)| cap(name, command).to_owned()).collect();
        caps.push(NAMED.iter().find(|(key, _)| *key == self.key).map_or_else(|| self.key.to_uppercase(), |(_, shown)| (*shown).to_owned()));
        caps
    }

    /// "Ctrl+Alt+K", and "⌥⌘K" on a Mac.
    pub fn label(&self, command: &str) -> String {
        self.caps(command).join(if command == MAC_COMMAND { "" } else { "+" })
    }

    /// What is wrong with it as a shortcut by itself, whatever else is bound: it must be a key
    /// that is known, held with the command key or Alt. Shift alone would only type the capital.
    pub fn fault(&self, command: &str) -> Option<String> {
        let mut chars = self.key.chars();
        let one = matches!((chars.next(), chars.next()), (Some(c), None) if !c.is_whitespace() && !c.is_control());
        let function = is_function(&self.key);
        if !one && !function && !NAMED.iter().any(|(key, _)| *key == self.key) {
            return Some("A shortcut is one key, with its modifiers.".to_owned());
        }
        (!self.command && !self.alt && !function).then(|| format!("A shortcut needs {command} or {} held with the key.", cap("Alt", command)))
    }
}

/// The keyword that has a shortcut already, other than the one at `except`.
pub fn holder<'a>(list: &'a [Keyword], combo: &Combo, except: Option<usize>) -> Option<&'a Keyword> {
    list.iter().enumerate().find(|(i, k)| Some(*i) != except && k.shortcut.as_ref() == Some(combo)).map(|(_, k)| k)
}

/// Why a keyword was not taken into the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No words in it.
    Empty,
    /// The list is full ([`MAX`]).
    Full,
    /// It is in the list already.
    Known,
}

impl Refused {
    pub fn words(self) -> &'static str {
        match self {
            Refused::Empty => "A keyword needs at least one word.",
            Refused::Full => "The list is full: remove a keyword first.",
            Refused::Known => "That keyword is in the list already.",
        }
    }
}

/// A keyword as it is kept: one line with single spaces, no longer than [`MAX_LEN`]. `None`:
/// nothing is left of it.
pub fn clean(text: &str) -> Option<String> {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_LEN).collect();
    let line = line.trim_end();
    (!line.is_empty()).then(|| line.to_owned())
}

/// Whether two keywords are one and the same to the user.
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Adds a keyword to the end of the list and says where it is.
pub fn add(list: &mut Vec<Keyword>, text: &str) -> Result<usize, Refused> {
    let text = clean(text).ok_or(Refused::Empty)?;
    if list.iter().any(|k| same(&k.text, &text)) {
        return Err(Refused::Known);
    }
    if list.len() >= MAX {
        return Err(Refused::Full);
    }
    list.push(Keyword { text, shortcut: None });
    Ok(list.len() - 1)
}

/// What goes into the text for a keyword, given the characters on both sides of the caret: the
/// keyword with a space before it where it would otherwise run into a word, and a space after
/// it unless one is there, so that typing goes on at once.
pub fn insertion(before: Option<char>, after: Option<char>, text: &str) -> String {
    let lead = before.is_some_and(|c| !c.is_whitespace() && !matches!(c, '(' | '[' | '{' | '"' | '\'' | '`' | '/'));
    let trail = !after.is_some_and(char::is_whitespace);
    format!("{}{text}{}", if lead { " " } else { "" }, if trail { " " } else { "" })
}

/// Words everybody types often: long, but not worth a keyword. Lower case.
const COMMON: &[&str] = &[
    "something", "everything", "everywhere", "somewhere", "different", "sometimes", "important", "following", "currently", "otherwise", "therefore", "basically", "certainly", "obviously",
    "generally", "especially", "available", "necessary", "including", "carefully", "completely", "correctly", "definitely", "immediately", "meanwhile", "naturally", "perfectly", "previously",
    "precisely", "presumably", "regarding", "seriously", "similarly", "specifically", "throughout", "typically", "unfortunately", "yesterday", "according", "beginning", "sometime", "somewhat",
    "understand", "understanding", "additional", "additionally", "apparently", "appreciate", "eventually", "everybody", "hopefully", "important", "interesting", "meanwhile", "necessarily",
    "obviously", "originally", "particular", "particularly", "potentially", "preferably", "reasonable", "reasonably", "relatively", "themselves", "yourselves", "ourselves", "whichever",
    "regardless", "altogether", "afterwards", "beforehand", "nevertheless", "nonetheless", "wonderful", "excellent", "beautiful", "difficult", "impossible", "certainly", "sincerely",
];

/// The word in a piece of a prompt between spaces: without the punctuation around it. `None`:
/// it is no word of the user's (a mention, a command, a link, a number, a pasted token).
fn word(piece: &str) -> Option<&str> {
    if piece.starts_with(['@', '$', '/', '#', '<']) || piece.contains("://") {
        return None;
    }
    let word = piece.trim_matches(|c: char| !c.is_alphanumeric());
    let letters = word.chars().filter(|c| c.is_alphabetic()).count();
    let count = word.chars().count();
    // A commit's hash or another run of hexadecimal digits is nothing one types by hand.
    let hex = count >= 7 && word.chars().all(|c| c.is_ascii_hexdigit()) && word.chars().any(|c| c.is_ascii_digit());
    (letters >= 3 && count <= MAX_WORD && !hex && !word.contains(['(', ')', '=', '<', '>', '"', '\\', '|', '&', ';', ','])).then_some(word)
}

/// Whether a word carries the marks of a name: a capital after its first letter, a digit, or
/// one of `-`, `_`, `.`, `/` inside it.
fn marked(word: &str) -> bool {
    word.chars().skip(1).any(|c| c.is_uppercase()) || word.chars().any(|c| c.is_ascii_digit() || matches!(c, '-' | '_' | '.' | '/'))
}

/// The words the user types often and that take time to spell, best first: those worth
/// offering as keywords.
///
/// `prompts` is what the user sent, `names` what they named themselves (their projects): a
/// name counts sooner and may be shorter. A plain word must be long ([`MIN_PLAIN`] letters)
/// and not one of the [`COMMON`] ones; a word with the marks of a name in it (`polaris-core`,
/// `ThreadMenu`, `rust-state.json`) may be shorter. Each prompt counts a word once. What is a
/// keyword already, or was turned down, is not offered again.
pub fn suggest<'a>(prompts: impl IntoIterator<Item = &'a str>, names: &[&str], keywords: &[Keyword], dismissed: &[String]) -> Vec<String> {
    // By the word in lower case: how many prompts it is in, and how it was last written.
    let mut found: HashMap<String, (usize, &str)> = HashMap::new();
    for prompt in prompts {
        let mut seen: Vec<String> = Vec::new();
        for piece in prompt.split_whitespace() {
            let Some(word) = word(piece) else { continue };
            let key = word.to_lowercase();
            if seen.contains(&key) {
                continue;
            }
            let entry = found.entry(key.clone()).or_insert((0, word));
            *entry = (entry.0 + 1, word);
            seen.push(key);
        }
    }
    let mut worth: Vec<(usize, &str)> = found
        .iter()
        .filter(|(key, (uses, word))| {
            let count = word.chars().count();
            let named = names.iter().any(|n| same(n, key));
            let long = if named { count >= MIN_NAMED } else if marked(word) { count >= MIN_MARKED } else { count >= MIN_PLAIN && !COMMON.contains(&key.as_str()) };
            long && *uses >= if named { NAMED_USES } else { MIN_USES } && !keywords.iter().any(|k| same(&k.text, key)) && !dismissed.iter().any(|d| same(d, key))
        })
        .map(|(_, (uses, word))| (uses * word.chars().count(), *word))
        .collect();
    // The most typing saved first; the same saving in the order of the alphabet, so the
    // offer does not shuffle from one look to the next.
    worth.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    worth.into_iter().take(SUGGESTED).map(|(_, word)| word.to_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyword_is_kept_as_one_tidy_line() {
        assert_eq!(clean("  cargo test \n --workspace  ").as_deref(), Some("cargo test --workspace"));
        assert_eq!(clean(" \n\t "), None);
        assert_eq!(clean(&"é".repeat(MAX_LEN + 20)).unwrap().chars().count(), MAX_LEN);
    }

    #[test]
    fn the_list_takes_each_keyword_once() {
        let mut list = vec![];
        assert_eq!(add(&mut list, "polaris-core"), Ok(0));
        assert_eq!(add(&mut list, "  Run the  tests "), Ok(1));
        assert_eq!(list[1].text, "Run the tests");
        assert_eq!(add(&mut list, "Polaris-Core"), Err(Refused::Known), "the same word in other letters is the same keyword");
        assert_eq!(add(&mut list, "   "), Err(Refused::Empty));
        for i in list.len()..MAX {
            assert_eq!(add(&mut list, &format!("keyword {i}")), Ok(i));
        }
        assert_eq!(add(&mut list, "one too many"), Err(Refused::Full));
        assert_eq!(list.len(), MAX);
    }

    #[test]
    fn a_keyword_goes_in_with_the_spaces_it_needs() {
        // In an empty composer, and at the start of a line: no space before it.
        assert_eq!(insertion(None, None, "polaris-core"), "polaris-core ");
        assert_eq!(insertion(Some('\n'), None, "polaris-core"), "polaris-core ");
        // After a word: a space between them.
        assert_eq!(insertion(Some('n'), None, "polaris-core"), " polaris-core ");
        assert_eq!(insertion(Some(' '), None, "polaris-core"), "polaris-core ");
        // Inside brackets or quotes, and after a slash, it joins on.
        assert_eq!(insertion(Some('('), Some(')'), "polaris-core"), "polaris-core ");
        assert_eq!(insertion(Some('/'), None, "src"), "src ");
        // Before a space that is there already: none added.
        assert_eq!(insertion(Some(' '), Some(' '), "polaris-core"), "polaris-core");
        assert_eq!(insertion(Some('x'), Some('\n'), "polaris-core"), " polaris-core");
    }

    #[test]
    fn a_shortcut_is_kept_with_its_keyword() {
        let k = Keyword { text: "polaris-core".into(), shortcut: Some(Combo { key: "1".into(), command: false, alt: true, shift: false }) };
        let json = serde_json::to_string(&k).unwrap();
        assert_eq!(json, r#"{"text":"polaris-core","shortcut":{"key":"1","alt":true}}"#);
        assert_eq!(serde_json::from_str::<Keyword>(&json).unwrap(), k);
        // Without one, only the text is written.
        assert_eq!(serde_json::to_string(&Keyword { text: "x".into(), shortcut: None }).unwrap(), r#"{"text":"x"}"#);
        assert_eq!(serde_json::from_str::<Keyword>(r#"{"text":"x"}"#).unwrap().shortcut, None);
    }

    #[test]
    fn a_shortcut_says_its_keys() {
        let combo = Combo::of("K", true, true, false);
        assert_eq!(combo.key, "k", "the key is kept in lower case, however it was pressed");
        assert_eq!(combo.caps("Ctrl"), ["Ctrl", "Alt", "K"]);
        // As the Electron app writes them on a Mac (`formatShortcutLabel`).
        assert_eq!((combo.label(MAC_COMMAND), combo.caps(MAC_COMMAND).len()), ("⌥⌘K".to_owned(), 3));
        assert_eq!(Combo::of("enter", true, true, true).label(MAC_COMMAND), "⌥⇧⌘Enter");
        assert_eq!(Combo::of("1", false, true, true).label("Ctrl"), "Alt+Shift+1");
    }

    #[test]
    fn a_shortcut_needs_a_modifier_that_types_nothing() {
        assert_eq!(Combo::of("1", false, true, false).fault("Ctrl"), None);
        assert_eq!(Combo::of("k", true, false, true).fault("Ctrl"), None);
        // Shift alone types the capital; no modifier at all types the letter.
        assert_eq!(Combo::of("k", false, false, true).fault("Ctrl").as_deref(), Some("A shortcut needs Ctrl or Alt held with the key."));
        assert_eq!(Combo::of("k", false, false, false).fault(MAC_COMMAND).as_deref(), Some("A shortcut needs ⌘ or ⌥ held with the key."));
        // One key, and one that shows.
        assert!(Combo::of("", true, false, false).fault("Ctrl").is_some());
        assert!(Combo::of("ab", true, false, false).fault("Ctrl").is_some());
        assert!(Combo::of(" ", true, false, false).fault("Ctrl").is_some());
        // Keys without a character have names, and the function keys need nothing with them.
        assert_eq!(Combo::of("pageup", true, false, true).label("Ctrl"), "Ctrl+Shift+Page Up");
        assert_eq!(Combo::of("Enter", false, true, false).label("Ctrl"), "Alt+Enter");
        let f5 = Combo::of("F5", false, false, false);
        assert_eq!((f5.label("Ctrl").as_str(), f5.fault("Ctrl")), ("F5", None));
        assert!(Combo::of("enter", false, false, true).fault("Ctrl").is_some() && Combo::of("f25", true, false, false).fault("Ctrl").is_some());
    }

    #[test]
    fn a_shortcut_belongs_to_one_keyword() {
        let alt1 = Combo::of("1", false, true, false);
        let list = [Keyword { text: "one".into(), shortcut: Some(alt1.clone()) }, Keyword { text: "two".into(), shortcut: None }];
        assert_eq!(holder(&list, &alt1, None).map(|k| k.text.as_str()), Some("one"));
        assert_eq!(holder(&list, &alt1, Some(1)).map(|k| k.text.as_str()), Some("one"), "taken, seen from another keyword");
        assert_eq!(holder(&list, &alt1, Some(0)), None, "a keyword does not clash with itself");
        assert_eq!(holder(&list, &Combo::of("2", false, true, false), None), None);
    }

    #[test]
    fn words_typed_often_and_long_to_spell_are_offered() {
        let prompts = [
            "The polaris-core tests fail in ThreadMenu again",
            "Check polaris-core, then the implementation of ThreadMenu.",
            "Is the implementation in `polaris-core` right? See (ThreadMenu)",
            "the implementation again, something is off, something else too",
            "something is different here, something",
        ];
        let got = suggest(prompts, &[], &[], &[]);
        // "implementation" (3 prompts, 14 letters) saves the most, then the two names; "something"
        // is everybody's word, and short words are nobody's trouble.
        assert_eq!(got, ["implementation", "polaris-core", "ThreadMenu"]);
    }

    #[test]
    fn a_word_counts_once_a_prompt_and_needs_three() {
        // Said three times in one prompt, and in one more: two prompts are not enough.
        assert!(suggest(["refactoring refactoring refactoring", "refactoring"], &[], &[], &[]).is_empty());
        assert_eq!(suggest(["refactoring", "Refactoring now", "more refactoring."], &[], &[], &[]), ["refactoring"]);
    }

    #[test]
    fn a_name_of_the_users_own_is_offered_sooner() {
        let prompts = ["open harbor please", "harbor again", "nothing here"];
        assert!(suggest(prompts, &[], &[], &[]).is_empty(), "six plain letters are no trouble to type");
        assert_eq!(suggest(prompts, &["Harbor"], &[], &[]), ["harbor"], "a project's name is, by the second time");
    }

    #[test]
    fn what_is_kept_or_turned_down_is_not_offered_again() {
        let prompts = ["polaris-core one", "polaris-core two", "polaris-core three"];
        assert_eq!(suggest(prompts, &[], &[], &[]), ["polaris-core"]);
        let kept = [Keyword { text: "Polaris-Core".into(), shortcut: None }];
        assert!(suggest(prompts, &[], &kept, &[]).is_empty());
        assert!(suggest(prompts, &[], &[], &["POLARIS-CORE".to_owned()]).is_empty());
    }

    #[test]
    fn mentions_commands_links_and_hashes_are_no_words() {
        let prompts = [
            "@src/checkout.spec.ts /compact $review-code https://example.com/some/page 3f9c2ab71d #1234",
            "@src/checkout.spec.ts /compact $review-code https://example.com/some/page 3f9c2ab71d #1234",
            "@src/checkout.spec.ts /compact $review-code https://example.com/some/page 3f9c2ab71d #1234",
        ];
        assert!(suggest(prompts, &[], &[], &[]).is_empty());
        // The same file's name typed by hand is a word like any other.
        assert_eq!(suggest(["fix checkout.spec.ts", "run checkout.spec.ts", "checkout.spec.ts fails"], &[], &[], &[]), ["checkout.spec.ts"]);
    }

    #[test]
    fn no_more_than_a_handful_is_offered() {
        let words = ["alpha-one", "beta-two", "gamma-three", "delta-four", "epsilon-five", "zeta-six"];
        let prompt = words.join(" ");
        let got = suggest([prompt.as_str(), prompt.as_str(), prompt.as_str()], &[], &[], &[]);
        assert_eq!(got.len(), SUGGESTED);
        // The longest save the most; and the offer is the same each time it is made.
        assert_eq!(got, ["epsilon-five", "gamma-three", "delta-four", "alpha-one"]);
        assert_eq!(got, suggest([prompt.as_str(), prompt.as_str(), prompt.as_str()], &[], &[], &[]));
    }
}
