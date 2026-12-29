//! Web addresses that stand in a text as they are, without being marked as links. GitHub's Markdown
//! makes links of them, and so does the Electron app's (`remark-gfm`), by these rules:
//! <https://github.github.com/gfm/#autolinks-extension->.

use std::ops::Range;

/// Where a text has them, and what each leads to. `before`: the character ahead of the text.
pub fn addresses(text: &str, before: Option<char>) -> Vec<(Range<usize>, String)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = next(text, at) {
        at = start + 1;
        let prev = text[..start].chars().next_back().or(before);
        let rest = &text[start..];
        let (scheme, free) = match rest.find("://") {
            Some(n @ (4 | 5)) if ["http", "https"].iter().any(|s| s.eq_ignore_ascii_case(&rest[..n])) => (n + 3, prev.is_none_or(|c| !c.is_ascii_alphabetic())),
            _ => (0, prev.is_none_or(|c| c.is_whitespace() || "(*_~[]".contains(c))),
        };
        // "www." alone is no server.
        let Some(domain) = domain(&rest[scheme..]).filter(|len| free && (scheme > 0 || *len > 4)) else { continue };
        let end = scheme + domain + path(&rest[scheme + domain..]);
        let lead = if scheme == 0 { "http://" } else { "" };
        found.push((start..start + end, format!("{lead}{}", &rest[..end])));
        at = start + end;
    }
    found
}

/// The next place from `at` on where one may begin.
fn next(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let is = |i: usize, word: &str| bytes.get(i..i + word.len()).is_some_and(|b| b.eq_ignore_ascii_case(word.as_bytes()));
    (at..bytes.len()).find(|&i| matches!(bytes[i], b'h' | b'H' | b'w' | b'W') && (is(i, "http://") || is(i, "https://") || is(i, "www.")))
}

/// How long the name of the server at its beginning is, if it is one.
fn domain(rest: &str) -> Option<usize> {
    // An underscore is allowed, but in neither of its last two parts.
    let (mut last, mut before_last) = (false, false);
    let mut end = rest.len();
    for (i, c) in rest.char_indices() {
        match c {
            '.' | '_' if ends(&rest[i..]) => {
                end = i;
                break;
            }
            '.' => (before_last, last) = (last, false),
            '_' => last = true,
            '-' => {}
            c if c.is_alphanumeric() => {}
            _ => {
                end = i;
                break;
            }
        }
    }
    (end > 0 && !last && !before_last).then_some(end)
}

/// How much of what follows the server belongs to the address.
fn path(rest: &str) -> usize {
    let (mut opened, mut closed) = (0, 0);
    for (i, c) in rest.char_indices() {
        match c {
            '(' => opened += 1,
            // One that closes what the address opened is part of it.
            ')' if closed < opened => closed += 1,
            c if c.is_whitespace() || c == '<' => return i,
            '!' | '"' | '&' | '\'' | ')' | '*' | ',' | '.' | ':' | ';' | '?' | ']' | '_' | '~' if ends(&rest[i..]) => return i,
            _ => {}
        }
    }
    rest.len()
}

/// Only marks that end a sentence, a quote or an emphasis are left before the next blank.
fn ends(rest: &str) -> bool {
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '!' | '"' | '\'' | ')' | '*' | ',' | '.' | ':' | ';' | '?' | '_' | '~' => {}
            // "&amp;" as a whole.
            '&' => {
                let name = chars.as_str().find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(0);
                if name == 0 || !chars.as_str()[name..].starts_with(';') {
                    return false;
                }
                chars = chars.as_str()[name + 1..].chars();
            }
            ']' if chars.as_str().starts_with(['(', '[']) => return true,
            ']' => {}
            c => return c == '<' || c.is_whitespace(),
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str) -> Vec<String> {
        addresses(text, None).into_iter().map(|(at, _)| text[at].to_owned()).collect()
    }

    #[test]
    fn addresses_are_found_in_running_text() {
        assert_eq!(all("The page is at http://localhost:4173/ while it runs."), ["http://localhost:4173/"]);
        assert_eq!(all("https://a.example/x, then HTTPS://b.example/y?q=1#top"), ["https://a.example/x", "HTTPS://b.example/y?q=1#top"]);
        let www = addresses("see www.commonmark.org/help for more", None);
        assert_eq!(www, [(4..27, "http://www.commonmark.org/help".to_owned())]);
        assert!(all("nothing.here is one, nor ftp://files.example, http:// or https:///x").is_empty());
        // Not in the middle of a word, but behind a mark.
        assert!(all("xhttp://a.example awww.b.example").is_empty());
        assert_eq!(all("(www.a.example) =http://b.example"), ["www.a.example", "http://b.example"]);
        assert!(addresses("www.a.example", Some('x')).is_empty());
        assert_eq!(addresses("www.a.example", Some(' ')).len(), 1);
    }

    #[test]
    fn what_ends_the_sentence_is_not_part_of_an_address() {
        // The examples of the specification.
        assert_eq!(all("Visit www.commonmark.org/a.b."), ["www.commonmark.org/a.b"]);
        assert_eq!(all("www.google.com/search?q=Markup+(business)"), ["www.google.com/search?q=Markup+(business)"]);
        assert_eq!(all("www.google.com/search?q=Markup+(business)))"), ["www.google.com/search?q=Markup+(business)"]);
        assert_eq!(all("(www.google.com/search?q=Markup+(business))"), ["www.google.com/search?q=Markup+(business)"]);
        assert_eq!(all("www.google.com/search?q=(business))+ok"), ["www.google.com/search?q=(business))+ok"]);
        assert_eq!(all("www.google.com/search?q=commonmark&hl=en"), ["www.google.com/search?q=commonmark&hl=en"]);
        assert_eq!(all("www.google.com/search?q=commonmark&hl;"), ["www.google.com/search?q=commonmark"]);
        assert_eq!(all("www.commonmark.org/he<lp"), ["www.commonmark.org/he"]);
        assert_eq!(all("\"https://a.example/b\"; 'https://c.example'! https://d.example/?"), ["https://a.example/b", "https://c.example", "https://d.example/"]);
        assert_eq!(all("https://a.example/b](c) https://a.example/[b]"), ["https://a.example/b", "https://a.example/[b"]);
    }

    #[test]
    fn a_server_has_a_proper_name() {
        assert!(all("http://a_b.example and http://a.b_c").is_empty());
        assert_eq!(all("http://a_b.sub.example/x_y"), ["http://a_b.sub.example/x_y"]);
        assert_eq!(all("https://b\u{fc}cher.example/\u{e4}"), ["https://b\u{fc}cher.example/\u{e4}"]);
        // The end of a name, and the end of the text in the middle of one.
        assert_eq!(all("http://localhost. www."), ["http://localhost"]);
    }
}
