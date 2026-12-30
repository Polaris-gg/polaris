//! An icon that somebody picked for a thread: one of Lucide's or one or two letters, both in a
//! color, or an emoji (`ProjectIconOverride` in the Electron app, which has it for projects, too).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum OwnIcon {
    Lucide { name: String, color: Hue },
    Emoji { emoji: String },
    Monogram { text: String, color: Hue },
}

/// The colors to pick from. How they look depends on the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hue {
    Gray,
    Red,
    Orange,
    Amber,
    Yellow,
    Lime,
    Green,
    Emerald,
    Teal,
    Cyan,
    Sky,
    Blue,
    Indigo,
    Violet,
    Purple,
    Fuchsia,
    Pink,
    Rose,
}

impl Hue {
    pub const ALL: [Hue; 18] = {
        use Hue::*;
        [Gray, Red, Orange, Amber, Yellow, Lime, Green, Emerald, Teal, Cyan, Sky, Blue, Indigo, Violet, Purple, Fuchsia, Pink, Rose]
    };
}

/// The color and the letters that a name comes with (`projectIdentity.ts`).
pub fn suggested(name: &str) -> (Hue, String) {
    let index = name.trim().to_lowercase().chars().fold(0, |index, c| (index * 31 + c as usize) % Hue::ALL.len());
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).collect();
    let letters = words.first().map_or_else(|| "T".to_owned(), |word| {
        let first = word.chars().next();
        let number = word.chars().skip(1).find(|c| c.is_numeric());
        let second = number.or_else(|| if words.len() > 1 { words.last()?.chars().next() } else { word.chars().last() });
        first.into_iter().chain(second).collect()
    });
    (Hue::ALL[index], letters.to_uppercase().chars().take(2).collect())
}

/// The one or two letters or numbers in what was typed. `None`: it is something else.
pub fn letters(typed: &str) -> Option<String> {
    let typed = typed.trim().to_uppercase();
    (1..=2).contains(&typed.chars().count()).then_some(typed).filter(|typed| typed.chars().all(char::is_alphanumeric))
}

/// The emoji that something typed or pasted begins with, with all the parts it is made of.
pub fn first_emoji(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let mut chars = typed.char_indices().peekable();
    let (_, first) = chars.next()?;
    let flag = |c: char| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c);
    let mut end = first.len_utf8();
    let mut joined = false;
    let mut cap = false;
    while let Some(&(at, c)) = chars.peek() {
        let part = match c {
            // Another picture after a joiner, or what changes the one before.
            _ if joined => true,
            '\u{200d}' | '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}' => true,
            '\u{20e3}' => {
                cap = true;
                true
            }
            c => flag(c) && flag(first) && at == first.len_utf8(),
        };
        if !part {
            break;
        }
        joined = c == '\u{200d}';
        end = at + c.len_utf8();
        chars.next();
    }
    let pair = !flag(first) || end > first.len_utf8();
    let picture = matches!(first, '\u{a9}' | '\u{ae}' | '\u{203c}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{2194}'..='\u{21aa}' | '\u{231a}'..='\u{23ff}' | '\u{24c2}' | '\u{25aa}'..='\u{27bf}' | '\u{2934}' | '\u{2935}' | '\u{2b05}'..='\u{2b55}' | '\u{3030}' | '\u{303d}' | '\u{3297}' | '\u{3299}' | '\u{1f000}'..='\u{1faff}');
    ((picture && pair) || (cap && matches!(first, '0'..='9' | '#' | '*'))).then(|| typed[..end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_comes_with_letters_and_a_color() {
        assert_eq!(suggested("Sync offline edits").1, "SE");
        assert_eq!(suggested("harbor").1, "HR");
        assert_eq!(suggested("web3 store").1, "W3");
        assert_eq!(suggested("ß").1, "SS");
        assert_eq!(suggested(" … ").1, "T");
        assert_eq!(suggested("Harbor").0, suggested(" harbor ").0);
        assert_ne!(suggested("harbor").0, suggested("harbour").0);
    }

    #[test]
    fn letters_and_emoji_are_taken_from_what_is_typed() {
        assert_eq!(letters(" ab "), Some("AB".into()));
        assert_eq!(letters("7"), Some("7".into()));
        for none in ["", "abc", "a!", "🚀"] {
            assert_eq!(letters(none), None, "{none:?}");
        }

        let is = |typed: &str, emoji: &str| assert_eq!(first_emoji(typed).as_deref(), Some(emoji), "{typed:?}");
        is(" 🚀 go", "🚀");
        is("⚙️🔥", "⚙️");
        is("👩‍💻👩", "👩‍💻");
        is("👍🏽x", "👍🏽");
        is("🇧🇷🇩🇪", "🇧🇷");
        is("5️⃣", "5️⃣");
        for none in ["", "a🚀", "5", "#", "🇧", "—"] {
            assert_eq!(first_emoji(none), None, "{none:?}");
        }
    }

    #[test]
    fn it_is_kept_as_the_electron_app_keeps_it() {
        let icon = OwnIcon::Lucide { name: "anchor".into(), color: Hue::Teal };
        let kept = r#"{"kind":"lucide","name":"anchor","color":"teal"}"#;
        assert_eq!(serde_json::to_string(&icon).unwrap(), kept);
        assert_eq!(serde_json::from_str::<OwnIcon>(kept).unwrap(), icon);
        assert_eq!(serde_json::to_string(&OwnIcon::Emoji { emoji: "🚀".into() }).unwrap(), r#"{"kind":"emoji","emoji":"🚀"}"#);
    }
}
