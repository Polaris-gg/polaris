//! Settings → Open-source licenses (`OpenSourceLicenses.tsx`): what Polaris is made of, each with
//! the texts that came with it. `build.rs` gathers them.

use crate::app::{App, Msg};
use crate::chat::{mini, quiet};
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::{self, fade};
use crate::uifont::{self, text};
use crate::view::El;
use iced::widget::{Column, column, container, row, space};
use iced::{Alignment, Length, Padding};
use std::sync::LazyLock;

#[derive(Clone, Debug)]
pub enum LicenseMsg {
    Search(String),
    /// Opens an entry's texts, or closes them.
    Press(usize),
}

#[derive(Default)]
pub struct Licenses {
    query: String,
    open: Option<usize>,
}

struct Entry {
    name: &'static str,
    version: &'static str,
    license: &'static str,
    source: &'static str,
    /// The numbers of its texts.
    texts: &'static str,
}

#[derive(Default)]
struct List {
    paragraphs: Vec<&'static str>,
    /// Each the numbers of its paragraphs.
    texts: Vec<&'static str>,
    entries: Vec<Entry>,
}

static ALL: LazyLock<List> = LazyLock::new(|| read(include_str!(concat!(env!("OUT_DIR"), "/licenses.txt"))).unwrap_or_default());

fn read(list: &'static str) -> Option<List> {
    let mut parts = list.split('\u{1d}');
    let (paragraphs, texts) = (parts.next()?.split('\u{1e}').collect(), parts.next()?.lines().collect());
    let entry = |line: &'static str| {
        let mut parts = line.split('\t');
        Some(Entry { name: parts.next()?, version: parts.next()?, license: parts.next()?, source: parts.next()?, texts: parts.next()? })
    };
    Some(List { paragraphs, texts, entries: parts.next()?.lines().filter_map(entry).collect() })
}

/// What `numbers`, written one after the other, stand for in `all`.
fn named(numbers: &str, all: &[&'static str]) -> Vec<&'static str> {
    numbers.split(' ').filter_map(|n| all.get(n.parse::<usize>().ok()?).copied()).collect()
}

impl List {
    fn words(&self, entry: &Entry) -> String {
        let text = |numbers| named(numbers, &self.paragraphs).join("\n\n");
        named(entry.texts, &self.texts).into_iter().map(text).collect::<Vec<_>>().join("\n\n\n")
    }

    /// The entries that have every word of `query` in their name or their license.
    fn found(&self, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let has = |entry: &Entry| {
            let hay = format!("{} {}", entry.name, entry.license).to_lowercase();
            words.iter().all(|word| hay.contains(word))
        };
        (0..self.entries.len()).filter(|&i| has(&self.entries[i])).collect()
    }
}

impl App {
    pub(crate) fn license_update(&mut self, msg: LicenseMsg) {
        let state = &mut self.licenses;
        match msg {
            LicenseMsg::Search(query) => *state = Licenses { query, open: None },
            LicenseMsg::Press(at) => state.open = Some(at).filter(|_| state.open != Some(at)),
        }
    }

    pub(crate) fn licenses_page(&self, t: Tokens) -> Column<'_, Msg> {
        let (state, all) = (&self.licenses, &*ALL);
        let found = all.found(&state.query);
        let count = if found.len() == all.entries.len() { format!("{} notices", found.len()) } else { format!("{} of {}", found.len(), all.entries.len()) };
        let field = crate::fields::input("Search licenses", &state.query, |q| Msg::License(LicenseMsg::Search(q)), |i| {
            i.size(t.s(12.0)).padding([4, 8]).width(t.s(176.0)).style(move |_, s| ui::field_style(t, s))
        });
        let side = row![text(count).size(t.s(12.0)).color(t.muted_foreground), field].spacing(8).align_y(Alignment::Center);
        let body = if found.is_empty() {
            ui::empty(t, "search", "No notices found", "Try another name or license.", None)
        } else {
            ui::rows(t, found.into_iter().map(|at| entry_row(t, all, at, state.open == Some(at))))
        };
        column![ui::group(t, "What Polaris is made of", Some(side.into()), body)]
    }
}

fn entry_row<'a>(t: Tokens, all: &'static List, at: usize, open: bool) -> El<'a> {
    let entry = &all.entries[at];
    let small = |words: &'static str| text(words).size(t.s(12.0)).color(t.muted_foreground);
    let line = row![
        icon(if open { "chevron-down" } else { "chevron-right" }, t.s(14.0), t.muted_foreground),
        text(entry.name).size(t.s(13.0)).font(uifont::medium()).color(t.foreground),
        small(entry.version),
        space::horizontal(),
        small(entry.license),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let face = quiet(container(line).padding([0, 16]).center_y(t.s(36.0)).width(Length::Fill), Msg::License(LicenseMsg::Press(at)), fade(t.muted, 0.35), 0.0);
    let page: El<'a> = if entry.source.is_empty() { space().into() } else { mini(t, "external-link", "Project page", t.muted_foreground, Msg::LinkClicked(entry.source.into())) };
    let head = row![container(face).width(Length::Fill), container(page).width(t.s(24.0) + 12.0)].align_y(Alignment::Center);
    let words = open.then(|| {
        let words = text(all.words(entry)).size(t.s(12.0)).font(uifont::code_font()).line_height(iced::Pixels(t.s(20.0))).color(fade(t.foreground, 0.8));
        container(words).padding(Padding { top: 4.0, right: 40.0, bottom: 16.0, left: 38.0 }).width(Length::Fill)
    });
    column![head].push(words).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_that_is_built_in_has_its_license() {
        let all = &*ALL;
        assert!(all.entries.len() > 300, "the crates are missing: cargo said why when it built this");
        for entry in &all.entries {
            assert!(!entry.license.is_empty() && all.words(entry).len() > 100, "{} says too little", entry.name);
        }
        let of = |name: &str| all.words(all.entries.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("{name} is not in the list")));
        assert!(of("T3 Code").contains("Copyright (c) 2026 T3 Tools Inc."));
        assert!(of("anyhow").contains("Apache License") && of("anyhow").contains("Permission is hereby granted"), "it has two files");
        assert!(of("iced_core").contains("Héctor Ramón"), "it has no file itself, `iced` has one");
        assert!(of("lyon_path").contains("without a license file") && of("lyon_path").contains("Nicolas Silva") && of("lyon_path").contains("Permission is hereby granted"));
        assert!(!all.entries.iter().any(|e| e.name.starts_with("polaris")));
    }

    #[test]
    fn the_search_goes_by_name_and_license() {
        let names = |query: &str| ALL.found(query).into_iter().map(|at| ALL.entries[at].name).collect::<Vec<_>>();
        assert_eq!(names("ofl"), ["Inter"]);
        assert!(names("ICED mit").contains(&"iced_core") && !names("iced mit").contains(&"anyhow"));
        assert!(names("no such thing").is_empty());
        assert_eq!(names(" ").len(), ALL.entries.len());
    }
}
