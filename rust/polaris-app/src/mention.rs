//! What the composer offers while a word is typed (the web's `composer-logic.ts`,
//! `ComposerCommandMenu.tsx` and `searchRanking.ts`): files and folders after `@`, commands and
//! skills after a `/` that opens a line, skills after `$`. The list stands on the composer's top edge. The
//! arrows move through it, Enter or Tab takes the lit row, Escape puts it away until the caret
//! leaves the word.
//!
//! A picked file goes into the text as `@path`, which the agents read as a file. The web's `#`
//! list of pull requests and the threads it offers after `@` are not here: both put a context
//! card into the draft, which this app does not have.

use crate::app::*;
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::ui::fade;
use crate::uifont::{self, text};
use crate::view::*;
use iced::widget::{Column, Row, container, mouse_area, space, stack, text_editor};
use iced::{Alignment, Background, Border, Color, Length, Padding, Shadow, Task, Vector};
use polaris_core::commands::Command;
use polaris_core::files::Hit;
use polaris_core::model::ProviderKind;
use polaris_core::skills::Skill;
use std::path::Path;

/// A row's height, the room around the rows, and how many rows show at once (the web's
/// `max-h-72`).
const ROW: f32 = 28.0;
const PAD: f32 = 8.0;
const ROWS: usize = 10;
/// How far the list stands in from the composer's sides.
const INSET: f32 = 22.0;
/// The files and folders one search brings back, and the entries it may walk for them.
const FOUND: usize = 80;
const BUDGET: usize = 60_000;

// ------------------------------------------------------------------ the word

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `@`: a file or folder of the project.
    Path,
    /// `#`: a pull request. Found, never listed (see the top of this file).
    Pull,
    /// `/` opening a line: a command.
    Command,
    /// `$` (or another currency sign): a skill.
    Skill,
}

/// A word that asks for a list: its kind, what was typed after its mark, and where it starts and
/// ends in the text it was found in (in bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trigger {
    pub kind: Kind,
    pub query: String,
    pub start: usize,
    pub end: usize,
}

/// The word that ends at `cursor`, if it asks for a list (the web's `detectComposerTrigger`).
pub fn detect(text: &str, cursor: usize) -> Option<Trigger> {
    let mut cursor = cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    let before = &text[..cursor];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    // A line that opens with `/` and has no gap yet is a command, whatever else is in it.
    if let Some(rest) = before[line_start..].strip_prefix('/')
        && !rest.contains(char::is_whitespace)
    {
        return Some(Trigger { kind: Kind::Command, query: rest.to_owned(), start: line_start, end: cursor });
    }
    let start = before.rfind([' ', '\n', '\t', '\r']).map_or(0, |i| i + 1);
    let mut rest = before[start..].chars();
    let kind = match rest.next()? {
        // `#` alone, or with a name that starts with a letter or digit.
        '#' => {
            let name = rest.as_str();
            let named = name.chars().next().is_none_or(char::is_alphanumeric) && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-');
            if !named {
                return None;
            }
            Kind::Pull
        }
        c if polaris_core::skills::is_currency(c) => Kind::Skill,
        '@' => Kind::Path,
        _ => return None,
    };
    Some(Trigger { kind, query: rest.as_str().to_owned(), start, end: cursor })
}

// --------------------------------------------------------------- the ranking

/// What each way of answering a query costs, lower being closer. A way left out is not tried.
#[derive(Clone, Copy)]
struct Cost {
    exact: u32,
    prefix: Option<u32>,
    boundary: Option<u32>,
    includes: Option<u32>,
    fuzzy: Option<u32>,
}

fn len(s: &str) -> u32 {
    s.chars().count() as u32
}

/// The letters of `query` in order somewhere in `value`: the later, wider and more broken up the
/// match, the more it costs (`scoreSubsequenceMatch`).
fn subsequence(value: &str, query: &str) -> Option<u32> {
    let (value, query): (Vec<char>, Vec<char>) = (value.chars().collect(), query.chars().collect());
    let (mut next, mut first, mut last, mut gaps) = (0usize, None::<usize>, None::<usize>, 0usize);
    for (i, c) in value.iter().enumerate() {
        if query.get(next) != Some(c) {
            continue;
        }
        let first = *first.get_or_insert(i);
        if let Some(last) = last {
            gaps += i - last - 1;
        }
        last = Some(i);
        next += 1;
        if next == query.len() {
            let span = i - first + 1 - query.len();
            return Some((first * 2 + gaps * 3 + span + (value.len() - query.len()).min(64)) as u32);
        }
    }
    None
}

/// How well `value` answers `query`, both in lower case (`scoreQueryMatch`): the same text, then
/// a start, then a start after one of `marks`, then anywhere, then its letters in order.
fn score(value: &str, query: &str, cost: Cost, marks: &[char]) -> Option<u32> {
    if value.is_empty() || query.is_empty() {
        return None;
    }
    let longer = len(value).saturating_sub(len(query)).min(64);
    if value == query {
        return Some(cost.exact);
    }
    if let Some(base) = cost.prefix
        && value.starts_with(query)
    {
        return Some(base + longer);
    }
    if let Some(base) = cost.boundary
        && let Some(at) = marks.iter().filter_map(|m| value.find(&format!("{m}{query}")).map(|i| len(&value[..i]) + 1)).min()
    {
        return Some(base + at * 2 + longer);
    }
    if let Some(base) = cost.includes
        && let Some(i) = value.find(query)
    {
        return Some(base + len(&value[..i]) * 2 + longer);
    }
    cost.fuzzy.and_then(|base| subsequence(value, query).map(|s| base + s))
}

// ----------------------------------------------------------------- the rows

/// What taking a row does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A file or folder, by its path in the project.
    Entry { path: String, is_dir: bool },
    /// `/model`: the list of models.
    Model,
    /// `/plan` and `/default`: whether the thread is to plan first.
    Mode(bool),
    /// `/compact`: a prompt that has the agent sum the talk up.
    Compact,
    /// A command of the agent's own, by its name.
    Agent(String),
    /// A skill, by its name.
    Skill(String),
}

/// Where a skill lives (the web's skill source badge).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Project,
    Personal,
    System,
}

impl Source {
    fn word(self) -> &'static str {
        match self {
            Source::Project => "Project Skill",
            Source::Personal => "Personal Skill",
            Source::System => "System Skill",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Source::Project => "folder",
            Source::Personal => "user-round",
            Source::System => "settings",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub pick: Pick,
    pub label: String,
    pub note: String,
    pub source: Option<Source>,
}

/// The commands the app itself answers.
const COMMANDS: &[(&str, &str, Pick)] = &[
    ("model", "Switch response model for this thread", Pick::Model),
    ("plan", "Switch this thread into plan mode", Pick::Mode(true)),
    ("default", "Switch this thread back to normal build mode", Pick::Mode(false)),
    ("compact", "Summarize the conversation and reduce context usage", Pick::Compact),
];

/// What there is after `/` besides `/model`.
#[derive(Default)]
pub struct Shelf<'a> {
    /// Plan mode is offered for the thread, so `/plan` and `/default` are.
    pub plans: bool,
    /// Its agent sums the talk up when it is asked to.
    pub compacts: bool,
    /// Nothing else is in the composer. A `/compact` with more to it would be none.
    pub alone: bool,
    /// The commands of the agent's own. It runs one only if the message opens with it: further
    /// down there are none.
    pub own: &'a [Command],
    /// The rows of its skills.
    pub skills: Vec<Item>,
}

/// The commands that answer what was typed after `/`, closest first (`searchSlashCommandItems`):
/// ours, then the agent's, then its skills where two are as close.
pub fn commands(query: &str, shelf: Shelf<'_>) -> Vec<Item> {
    let q = query.trim().trim_start_matches('/').to_lowercase();
    let compact = |name: &str| name.eq_ignore_ascii_case("compact");
    let ours: Vec<Item> = COMMANDS
        .iter()
        .filter(|(_, _, pick)| match pick {
            Pick::Mode(_) => shelf.plans,
            Pick::Compact => shelf.compacts && shelf.alone,
            _ => true,
        })
        .map(|(name, note, pick)| Item { pick: pick.clone(), label: format!("/{name}"), note: (*note).to_owned(), source: None })
        .collect();
    // What has a row already gets no second one.
    let free = |name: &str| {
        !(ours.iter().any(|i| i.label[1..].eq_ignore_ascii_case(name)) || shelf.skills.iter().any(|s| matches!(&s.pick, Pick::Skill(skill) if skill.eq_ignore_ascii_case(name))))
    };
    let own = shelf.own.iter().filter(|c| free(&c.name) && (shelf.alone || !compact(&c.name))).map(|c| {
        let note = [c.about.as_str(), c.hint.as_str(), "Run provider command"].into_iter().find(|words| !words.is_empty());
        Item { pick: Pick::Agent(c.name.clone()), label: format!("/{}", c.name), note: note.unwrap_or_default().to_owned(), source: None }
    });
    let own: Vec<Item> = own.collect();
    let mut found: Vec<(u32, u8, String, Item)> = vec![];
    for (kind, item) in ours.into_iter().map(|i| (0, i)).chain(own.into_iter().map(|i| (1, i))).chain(shelf.skills.into_iter().map(|i| (2, i))) {
        let name = if let Pick::Skill(name) = &item.pick { name.clone() } else { item.label[1..].to_owned() };
        let rank = if q.is_empty() {
            Some(0)
        } else if kind == 2 {
            // "skill" lists them all, "skill:re" looks among them.
            match q.strip_prefix("skill").map(|rest| rest.strip_prefix(':').unwrap_or(rest)) {
                Some("") => Some(0),
                _ => skill_rank(&name, &item.label, &item.note, q.strip_prefix("skill:").unwrap_or(&q)).or("skill".starts_with(&q).then_some(u32::MAX)),
            }
        } else {
            let by_name = score(&name.to_lowercase(), &q, Cost { exact: 0, prefix: Some(2), boundary: Some(4), includes: Some(6), fuzzy: Some(100) }, &['-', '_', '/']);
            let by_note = score(&item.note.to_lowercase(), &q, Cost { exact: 20, prefix: Some(22), boundary: Some(24), includes: Some(26), fuzzy: None }, &[' ', '-', '_', '/']);
            by_name.into_iter().chain(by_note).min()
        };
        if let Some(rank) = rank {
            found.push((rank, kind, name, item));
        }
    }
    // An empty query keeps them as they are listed.
    if !q.is_empty() {
        found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    }
    found.into_iter().map(|(_, _, _, item)| item).collect()
}

/// How close a skill is to `q`: by its name, by the name as words, then by what it says it does.
fn skill_rank(name: &str, label: &str, note: &str, q: &str) -> Option<u32> {
    let by_name = score(&name.trim().to_lowercase(), q, Cost { exact: 0, prefix: Some(2), boundary: Some(4), includes: Some(6), fuzzy: Some(100) }, &['-', '_', '/']);
    let by_label = score(&label.to_lowercase(), q, Cost { exact: 1, prefix: Some(3), boundary: Some(5), includes: Some(7), fuzzy: Some(110) }, &[' ', '-', '_', '/']);
    let by_note = score(&note.to_lowercase(), q, Cost { exact: 30, prefix: Some(32), boundary: Some(34), includes: Some(36), fuzzy: None }, &[' ', '-', '_', '/']);
    by_name.into_iter().chain(by_label).chain(by_note).min()
}

/// A skill's name as words: `code-review` reads "Code Review".
pub fn title(name: &str) -> String {
    let mut out = String::new();
    for word in name.split(|c: char| c.is_whitespace() || matches!(c, ':' | '_' | '-')).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        let mut chars = word.chars();
        out.extend(chars.next().into_iter().flat_map(char::to_uppercase));
        out.push_str(chars.as_str());
    }
    out
}

/// Whether `provider` reads the skills folder `path` lies in. Claude Code keeps to its own;
/// Codex and OpenCode have theirs and the shared `.agents` one (OpenCode reads Claude's too);
/// every other agent gets the shared one.
fn reads(provider: ProviderKind, path: &Path) -> bool {
    let p = path.to_string_lossy().replace('\\', "/");
    let lies_in = |folder: &str| p.contains(&format!("/{folder}/skills/"));
    match provider {
        ProviderKind::Claude => lies_in(".claude"),
        ProviderKind::Codex => lies_in(".codex") || lies_in(".agents"),
        ProviderKind::OpenCode => lies_in(".config/opencode") || lies_in(".claude") || lies_in(".agents"),
        _ => lies_in(".agents"),
    }
}

/// The names of the skills `provider` can be asked for by name, each once.
pub fn skill_names(pool: &[Skill], provider: ProviderKind) -> Vec<String> {
    let mut names: Vec<String> = vec![];
    for s in pool.iter().filter(|s| reads(provider, &s.path)) {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&s.name)) {
            names.push(s.name.clone());
        }
    }
    names
}

/// The skills that answer what was typed after `$`, closest first (`searchProviderSkills`): by
/// name, then by the name as words, then by what the skill says it does. `project` is the folder
/// the thread works in: a skill under it is the project's own.
pub fn skills(pool: &[Skill], provider: ProviderKind, project: &Path, query: &str) -> Vec<Item> {
    let q = query.trim().trim_start_matches(polaris_core::skills::is_currency).to_lowercase();
    let mut seen: Vec<String> = vec![];
    let mut found: Vec<(u32, String, Item)> = vec![];
    for s in pool.iter().filter(|s| reads(provider, &s.path)) {
        let name = s.name.trim().to_lowercase();
        if seen.contains(&name) {
            continue;
        }
        seen.push(name.clone());
        let label = title(&s.name);
        let rank = if q.is_empty() { 0 } else { skill_rank(&name, &label, &s.description, &q).unwrap_or(u32::MAX) };
        if rank == u32::MAX {
            continue;
        }
        let source = if s.path.starts_with(project) {
            Source::Project
        } else if s.path.components().any(|c| c.as_os_str() == ".system") {
            Source::System
        } else {
            Source::Personal
        };
        let note = if s.description.is_empty() { "Run provider skill".to_owned() } else { s.description.clone() };
        found.push((rank, format!("{}\0{}", label.to_lowercase(), s.name), Item { pick: Pick::Skill(s.name.clone()), label, note, source: Some(source) }));
    }
    // An empty query keeps the skills as they are listed.
    if !q.is_empty() {
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    }
    found.into_iter().map(|(_, _, item)| item).collect()
}

/// The rows for what a file search found: the name, and the folder it is in beside it.
pub fn entries(hits: Vec<Hit>) -> Vec<Item> {
    hits.into_iter()
        .map(|h| {
            let (folder, name) = h.path.rsplit_once('/').unwrap_or(("", &h.path));
            Item { label: name.to_owned(), note: folder.to_owned(), source: None, pick: Pick::Entry { path: h.path.clone(), is_dir: h.is_dir } }
        })
        .collect()
}

/// How a file is named to an agent. A path with a gap in it is quoted, so it stays one word.
pub fn at_file(path: &str) -> String {
    if path.contains(char::is_whitespace) { format!("@\"{path}\"") } else { format!("@{path}") }
}

/// What goes into the text for a picked row.
pub fn words_for(pick: &Pick) -> String {
    match pick {
        Pick::Entry { path, .. } => format!("{} ", at_file(path)),
        Pick::Model | Pick::Mode(_) => String::new(),
        Pick::Compact => format!("{} ", polaris_core::compaction::COMMAND),
        Pick::Agent(name) => format!("/{name} "),
        Pick::Skill(name) => format!("${name} "),
    }
}

/// Where the replaced piece ends: after `end`, and after the gap that follows it when the new
/// words bring their own, so two gaps never meet (`extendReplacementRangeForTrailingSpace`).
pub fn end_with_gap(line: &str, end: usize, words: &str) -> usize {
    if words.ends_with(' ') && line[end.min(line.len())..].starts_with(' ') { end + 1 } else { end }
}

// ---------------------------------------------------------------- the state

/// The list that is open.
#[derive(Clone, Debug)]
pub struct Mention {
    pub trigger: Trigger,
    /// The composer's line the word is on.
    pub line: usize,
    pub items: Vec<Item>,
    /// The lit row, and the first row in sight.
    pub active: usize,
    pub first: usize,
    /// A file search is still out.
    pub loading: bool,
    /// The skills read when the word began.
    pool: Vec<Skill>,
}

impl Mention {
    /// What the list says when it has no rows.
    fn empty_words(&self) -> &'static str {
        match (self.trigger.kind, self.loading) {
            (Kind::Skill, _) => "No skills found. Try / to browse provider commands.",
            (Kind::Path, true) => "Searching workspace files...",
            (Kind::Path, false) => "No matching files or folders.",
            _ => "No matching command.",
        }
    }

    /// Lights row `i` and brings it into sight. Going down, one more row stays in sight under it
    /// while there is one: the list's foot fades the last row (the web's `scroll-pb-6`).
    fn light(&mut self, i: usize) {
        self.active = i.min(self.items.len().saturating_sub(1));
        let under = usize::from(self.active + 1 < self.items.len());
        if self.active < self.first {
            self.first = self.active;
        } else if self.active + under >= self.first + ROWS {
            self.first = self.active + under + 1 - ROWS;
        }
    }

    /// Moves the rows in sight by `by` without touching the lit one.
    fn scroll(&mut self, by: i32) {
        let last = self.items.len().saturating_sub(ROWS) as i32;
        self.first = (self.first as i32 + by).clamp(0, last.max(0)) as usize;
    }
}

#[derive(Clone, Debug)]
pub enum MentionMsg {
    /// A file search came back, with the query it was for.
    Found(String, Vec<Hit>),
    /// An agent told its commands: its name in the book, the folder it was asked in, and the list.
    Told(String, String, Vec<Command>),
    /// The arrows: one row down or up, around the ends.
    Nudge(i32),
    /// The pointer moved over a row.
    Hover(usize),
    /// The wheel: rows down (or up) to bring into sight.
    Scroll(i32),
    /// Enter or Tab (the lit row) or a click (that row).
    Take(Option<usize>),
    /// Escape.
    Dismiss,
}

impl App {
    /// The word at the composer's caret that asks for a list, and the line it is on.
    pub fn mention_word(&self) -> Option<(usize, Trigger)> {
        if self.page != Page::Chat || self.modal_open() || self.popup_held() {
            return None;
        }
        self.active_thread.as_deref().and_then(|id| self.thread(id))?;
        let cursor = self.editor.cursor();
        if cursor.selection.is_some_and(|s| s != cursor.position) {
            return None;
        }
        let line = self.editor.line(cursor.position.line)?;
        let found = detect(&line.text, cursor.position.column)?;
        (found.kind != Kind::Pull).then_some((cursor.position.line, found))
    }

    /// Opens, refills or closes the list after anything that may have moved the caret.
    pub fn refresh_mention(&mut self) -> Task<Msg> {
        let word = self.mention_word();
        // A word put away with Escape stays away until the caret leaves it.
        if let (Some((line, tr)), Some(shut)) = (&word, &self.mention_shut)
            && *shut == (tr.kind, *line, tr.start)
        {
            self.mention = None;
            return Task::none();
        }
        self.mention_shut = None;
        let Some((line, trigger)) = word else {
            self.mention = None;
            return Task::none();
        };
        if self.mention.as_ref().is_some_and(|m| m.line == line && m.trigger == trigger) {
            return Task::none();
        }
        let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return Task::none() };
        let (id, provider) = (thread.id.clone(), thread.provider);
        // Agents on another machine keep their files and skills there: nothing to list from here.
        let dir = self.project(&thread.project_id).filter(|p| p.remote.is_none()).map(|p| self.checkout_path(p).clone());
        let old = self.mention.take().filter(|m| m.trigger.kind == trigger.kind && m.line == line && m.trigger.start == trigger.start);
        let same_search = old.as_ref().is_some_and(|m| m.trigger.query.trim().eq_ignore_ascii_case(trigger.query.trim()));
        let mut next = Mention { trigger, line, items: vec![], active: 0, first: 0, loading: false, pool: vec![] };
        let mut task = Task::none();
        // The skills' folders are read once per word, not per letter.
        let pool = |wanted: bool| match (old.as_ref(), &dir) {
            (Some(m), _) => m.pool.clone(),
            (None, Some(dir)) if wanted => polaris_core::skills::list(&polaris_core::platform::home(), std::slice::from_ref(dir)),
            _ => vec![],
        };
        match next.trigger.kind {
            Kind::Command => {
                next.pool = pool(self.settings().slash_skills);
                next.items = self.command_rows(&next);
                task = self.ask_commands(&id);
            }
            Kind::Skill => {
                next.pool = pool(true);
                next.items = skills(&next.pool, provider, dir.as_deref().unwrap_or(Path::new("")), &next.trigger.query);
            }
            Kind::Path => {
                let query = next.trigger.query.clone();
                if let Some(dir) = dir.filter(|_| !query.trim().is_empty()) {
                    // The rows in sight stay until the new ones are in.
                    next.items = old.as_ref().map(|m| m.items.clone()).unwrap_or_default();
                    next.loading = true;
                    let asked = query.clone();
                    task = Task::perform(
                        async move { tokio::task::spawn_blocking(move || polaris_core::files::find(&dir, &asked, FOUND, BUDGET)).await.unwrap_or_default() },
                        move |hits| Msg::Mention(MentionMsg::Found(query.clone(), hits)),
                    );
                }
            }
            Kind::Pull => return Task::none(),
        }
        if let Some(old) = old.filter(|_| same_search) {
            next.first = old.first;
            next.light(old.active);
        }
        self.mention = Some(next);
        task
    }

    /// The rows of the list after `/` for the thread in sight.
    fn command_rows(&mut self, m: &Mention) -> Vec<Item> {
        let Some(thread) = self.active_thread.as_deref().and_then(|id| self.thread(id)) else { return vec![] };
        let (id, provider, plans) = (thread.id.clone(), thread.provider, self.plan_offered(thread));
        let dir = self.project(&thread.project_id).map(|p| self.checkout_path(p).clone()).unwrap_or_default();
        let own = if m.line == 0 && m.trigger.start == 0 { self.own_commands(&id) } else { vec![] };
        let alone = self.editor.text().trim().strip_prefix('/') == Some(m.trigger.query.as_str()) && self.attachments.is_empty() && self.quotes.is_empty() && self.remarks.is_empty();
        commands(&m.trigger.query, Shelf { plans, compacts: polaris_core::compaction::offered(provider), alone, own: &own, skills: skills(&m.pool, provider, &dir, "") })
    }

    /// Makes the rows of the open list after `/` anew: its agent told its commands. A row that was
    /// moved to stays the lit one.
    pub(crate) fn refill_commands(&mut self) {
        let Some(mut m) = self.mention.take_if(|m| m.trigger.kind == Kind::Command) else { return };
        let lit = m.items.get(m.active).filter(|_| m.active > 0).map(|i| i.pick.clone());
        m.items = self.command_rows(&m);
        m.first = 0;
        m.light(lit.and_then(|pick| m.items.iter().position(|i| i.pick == pick)).unwrap_or(0));
        self.mention = Some(m);
    }

    pub fn mention_update(&mut self, msg: MentionMsg) -> Task<Msg> {
        match msg {
            MentionMsg::Told(agent, folder, list) => self.learn_commands(&agent, &folder, list, true),
            // A search typed past keeps only the newest answer.
            MentionMsg::Found(query, hits) => {
                if let Some(m) = self.mention.as_mut().filter(|m| m.trigger.kind == Kind::Path && m.trigger.query == query) {
                    m.items = entries(hits);
                    m.loading = false;
                    m.first = 0;
                    m.light(0);
                }
            }
            MentionMsg::Nudge(by) => {
                if let Some(m) = self.mention.as_mut().filter(|m| !m.items.is_empty()) {
                    let n = m.items.len() as i32;
                    m.light((m.active as i32 + by).rem_euclid(n) as usize);
                }
            }
            MentionMsg::Hover(i) => {
                if let Some(m) = self.mention.as_mut().filter(|m| i < m.items.len()) {
                    m.active = i;
                }
            }
            MentionMsg::Scroll(by) => {
                if let Some(m) = self.mention.as_mut() {
                    m.scroll(by);
                }
            }
            MentionMsg::Dismiss => {
                if let Some(m) = self.mention.take() {
                    self.mention_shut = Some((m.trigger.kind, m.line, m.trigger.start));
                }
            }
            MentionMsg::Take(row) => return self.take_mention(row),
        }
        Task::none()
    }

    /// Puts the picked row's words where the typed word was.
    fn take_mention(&mut self, row: Option<usize>) -> Task<Msg> {
        use text_editor::{Action, Cursor, Edit, Position};
        let Some(m) = self.mention.take() else { return Task::none() };
        let Some(item) = m.items.get(row.unwrap_or(m.active)) else { return Task::none() };
        let words = words_for(&item.pick);
        let line = self.editor.line(m.line).map(|l| l.text.into_owned()).unwrap_or_default();
        // The text moved on since the list was filled: leave it alone.
        if line.get(m.trigger.start..m.trigger.end).is_none() {
            return Task::none();
        }
        let end = end_with_gap(&line, m.trigger.end, &words);
        self.editor.move_to(Cursor { position: Position { line: m.line, column: end }, selection: Some(Position { line: m.line, column: m.trigger.start }) });
        self.editor.perform(Action::Edit(if words.is_empty() { Edit::Delete } else { Edit::Paste(std::sync::Arc::new(words)) }));
        match item.pick {
            Pick::Model => Task::done(Msg::OpenPopup(PopupKind::Model)),
            // The mode switches, and the keys stay with the composer.
            Pick::Mode(plan) => match self.active_thread.clone() {
                Some(id) => Task::done(Msg::Plan(PlanMsg::Mode(id, plan))),
                None => Task::none(),
            },
            // A click took the keys away from the composer: give them back.
            _ => iced::widget::operation::focus(COMPOSER_ID),
        }
    }

    /// The open list, standing on the composer's top edge over whatever is behind it.
    pub fn mention_layer<'a>(&'a self, t: Tokens) -> Option<El<'a>> {
        let m = self.mention.as_ref()?;
        let at = self.composer_at?;
        let width = (at.width - 2.0 * INSET).max(120.0);
        let body: El<'a> = if m.items.is_empty() {
            container(text(m.empty_words()).size(t.s(12.0)).color(t.muted_foreground)).padding(Padding { top: 14.0, right: 20.0, bottom: 28.0, left: 20.0 }).width(Length::Fill).into()
        } else {
            let more = m.items.len() > m.first + ROWS;
            let slash = m.trigger.kind == Kind::Command;
            let rows = m.items.iter().enumerate().skip(m.first).take(ROWS).map(|(i, item)| mention_row(t, item, slash, i, i == m.active, width - 2.0 * PAD - 16.0));
            // With more rows under the last one in sight, the list ends on a row, not on its padding.
            let list = container(Column::with_children(rows)).padding(Padding { top: PAD, right: PAD, bottom: if more { 0.0 } else { PAD }, left: PAD }).width(Length::Fill);
            let list = mouse_area(list).on_scroll(|delta| {
                let lines = match delta {
                    iced::mouse::ScrollDelta::Lines { y, .. } => y,
                    iced::mouse::ScrollDelta::Pixels { y, .. } => y / ROW,
                };
                Msg::Mention(MentionMsg::Scroll(if lines < 0.0 { 1 } else if lines > 0.0 { -1 } else { 0 }))
            });
            if more {
                // The rows fade out at the foot, where the list goes on.
                let veil = iced::gradient::Linear::new(std::f32::consts::PI).add_stop(0.0, Color { a: 0.0, ..t.card }).add_stop(1.0, fade(t.card, 0.85));
                let foot = container(space()).width(Length::Fill).height(t.s(24.0)).style(move |_| container::Style { background: Some(Background::Gradient(veil.into())), ..Default::default() });
                stack![list, container(foot).width(Length::Fill).height(Length::Fill).align_bottom(Length::Fill)].into()
            } else {
                list.into()
            }
        };
        self.composer_drawer(t, body)
    }

    /// `body` in a drawer that stands on the composer's top edge, over whatever is behind it.
    pub(crate) fn composer_drawer<'a>(&self, t: Tokens, body: El<'a>) -> Option<El<'a>> {
        let at = self.composer_at?;
        let width = (at.width - 2.0 * INSET).max(120.0);
        // `ComposerBanner.Surface`: the card's color, a faint edge, and a shadow under it.
        let (bg, edge) = (Color { a: t.popover.a, ..crate::theme::mix_pub(t.background, t.card, 0.8) }, if t.dark { Color { a: 0.05, ..Color::WHITE } } else { t.border });
        let drawer = container(body).width(width).style(move |_| container::Style {
            background: Some(Background::Color(bg)),
            border: Border { color: crate::theme::edge(bg, edge), width: 1.0, radius: iced::border::top(16.0) },
            shadow: Shadow { color: Color::from_rgba(0.0, 0.0, 0.0, if t.dark { 0.5 } else { 0.12 }), offset: Vector::new(0.0, 8.0), blur_radius: 20.0 },
            ..Default::default()
        });
        let foot = (self.window.height - at.y).max(0.0);
        Some(container(solid(drawer)).width(Length::Fill).height(Length::Fill).align_bottom(Length::Fill).padding(Padding { left: at.x + INSET, bottom: foot, ..Padding::ZERO }).into())
    }
}

/// A row of the list (`ComposerCommandMenuItem`): what it is, its name, and a quieter word about
/// it. `slash`: the list is the one after `/`, where a skill is told from the commands. `room` is
/// the width the words have.
fn mention_row<'a>(t: Tokens, item: &'a Item, slash: bool, i: usize, lit: bool, room: f32) -> El<'a> {
    let mut line = Row::new().spacing(8).align_y(Alignment::Center);
    let mut room = room;
    if let Pick::Entry { is_dir, .. } = &item.pick {
        line = line.push(if *is_dir { icon("folder", t.s(16.0), t.muted_foreground) } else { crate::file_icons::file_icon(t, &item.label, t.s(16.0)) });
        room -= t.s(16.0) + 8.0;
    }
    let label = fit(item.label.as_str(), t.s(12.0)).font(uifont::medium()).color(t.foreground).line(t.s(16.0));
    let of_skill = (slash && item.source.is_some()).then(|| text("/skill:").size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground).line_height(iced::Pixels(t.s(16.0))));
    line = line.push(container(Row::new().push(of_skill).push(label)).max_width(room * 0.45));
    line = line.push(fit(item.note.as_str(), t.s(12.0)).color(t.muted_foreground).line(t.s(16.0)).width(Length::Fill));
    if let Some(source) = item.source {
        let ink = fade(t.foreground, 0.8);
        let word = if slash { source.word().trim_end_matches(" Skill") } else { source.word() };
        let badge = iced::widget::row![icon(source.icon(), t.s(12.0), ink), text(word).size(t.s(12.0)).font(uifont::medium()).color(t.foreground)].spacing(4).align_y(Alignment::Center);
        line = line.push(container(badge).center_y(t.s(18.0)).padding([0, 3]).style(move |_| container::Style { background: Some(Background::Color(t.muted)), border: Border { radius: 4.0.into(), ..Default::default() }, ..Default::default() }));
    }
    let bg = if lit { t.accent } else { Color::TRANSPARENT };
    let face = container(line).center_y(t.s(ROW)).padding([0, 8]).width(Length::Fill).style(move |_| container::Style { background: Some(Background::Color(bg)), border: Border { radius: 6.0.into(), ..Default::default() }, ..Default::default() });
    // Only a pointer that moves lights a row: a list that opens under a resting pointer keeps its own.
    mouse_area(face).on_move(move |_| if lit { Msg::Nothing } else { Msg::Mention(MentionMsg::Hover(i)) }).on_press(Msg::Mention(MentionMsg::Take(Some(i)))).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn found(text: &str) -> Option<(Kind, String, usize)> {
        detect(text, text.len()).map(|t| (t.kind, t.query, t.start))
    }

    #[test]
    fn a_word_asks_for_its_list() {
        assert_eq!(found("@"), Some((Kind::Path, String::new(), 0)));
        assert_eq!(found("look at @src/ma"), Some((Kind::Path, "src/ma".into(), 8)));
        assert_eq!(found("/"), Some((Kind::Command, String::new(), 0)));
        assert_eq!(found("/mod"), Some((Kind::Command, "mod".into(), 0)));
        assert_eq!(found("first line\n/pl"), Some((Kind::Command, "pl".into(), 11)), "any line may open with a command");
        assert_eq!(found("use $rev"), Some((Kind::Skill, "rev".into(), 4)));
        assert_eq!(found("use €rev"), Some((Kind::Skill, "rev".into(), 4)), "any currency sign will do");
        assert_eq!(found("see #14"), Some((Kind::Pull, "14".into(), 4)));
        assert_eq!(found("see #"), Some((Kind::Pull, String::new(), 4)));
    }

    #[test]
    fn other_words_ask_for_nothing() {
        assert_eq!(found(""), None);
        assert_eq!(found("plain words"), None);
        assert_eq!(found("mail me@example.com"), None, "the mark must open the word");
        assert_eq!(found("a/b"), None);
        assert_eq!(found("say /model"), None, "a command opens its line");
        assert_eq!(found("/model x"), None, "a gap ends the command");
        assert_eq!(found("@src "), None, "a gap ends the word");
        assert_eq!(found("see #-1"), None);
        assert_eq!(found("see #a.b"), None);
        // The caret decides: a word further on does not count.
        assert_eq!(detect("@src and more", 4).map(|t| (t.query, t.start, t.end)), Some(("src".into(), 0, 4)));
        assert_eq!(detect("@src and more", 8), None);
        // A caret inside a letter of several bytes steps back to its start.
        assert_eq!(detect("@é", 2).map(|t| t.query), Some(String::new()));
    }

    #[test]
    fn closer_answers_cost_less() {
        let cost = Cost { exact: 0, prefix: Some(2), boundary: Some(4), includes: Some(6), fuzzy: Some(100) };
        let s = |value: &str, query: &str| score(value, query, cost, &['-', '_', '/']);
        assert_eq!(s("model", "model"), Some(0));
        assert_eq!(s("model", "mod"), Some(2 + 2), "a start, and two letters longer");
        assert_eq!(s("code-review", "review"), Some(4 + 5 * 2 + 5), "a start after a mark");
        assert_eq!(s("unreviewed", "review"), Some(6 + 2 * 2 + 4), "anywhere");
        assert_eq!(s("code-review", "crv"), Some(100 + 5 * 3 + 5 + 8), "letters in order: gaps, span and length");
        assert_eq!(s("model", "x"), None);
        assert_eq!(s("", "x"), None);
        assert!(s("review", "rev") < s("unreviewed", "rev") && s("review", "rev") < s("code-review", "rev"), "a start beats the rest");
    }

    #[test]
    fn commands_answer_by_name_or_by_what_they_do() {
        let names = |q: &str| commands(q, Shelf::default()).into_iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(names(""), ["/model"]);
        assert_eq!(names("mo"), ["/model"]);
        assert_eq!(names("/mdl"), ["/model"], "letters in order");
        assert_eq!(names("switch"), ["/model"], "what it does");
        assert_eq!(names("zzz"), Vec::<String>::new());
        assert_eq!(commands("", Shelf::default())[0].pick, Pick::Model);
        assert_eq!(names("plan"), Vec::<String>::new(), "no plan mode, no command for it");
        assert_eq!(names("compact"), Vec::<String>::new(), "nor for what the agent does not do");
        let compact = &commands("comp", Shelf { compacts: true, alone: true, ..Default::default() })[0];
        assert_eq!((compact.label.as_str(), words_for(&compact.pick).as_str()), ("/compact", "/compact "));
        assert!(commands("comp", Shelf { compacts: true, ..Default::default() }).is_empty(), "with more in the message it would be a prompt like any other");
    }

    #[test]
    fn the_agents_own_commands_and_skills_come_after_ours() {
        let own = |name: &str, about: &str, hint: &str| Command { name: name.into(), about: about.into(), hint: hint.into() };
        let own = [own("init", "Write CLAUDE.md", ""), own("Plan", "Its own plan", ""), own("compact", "", ""), own("release", "", ""), own("review", "", "[number]"), own("cost", "", "")];
        let row = |name: &str, note: &str| Item { pick: Pick::Skill(name.into()), label: title(name), note: note.into(), source: Some(Source::Personal) };
        let rows = |q: &str, alone: bool, plans: bool| commands(q, Shelf { plans, compacts: true, alone, own: &own, skills: vec![row("release", "Cut a version"), row("code-review", "Look at a change")] });
        let labels = |q: &str| rows(q, true, true).into_iter().map(|i| i.label).collect::<Vec<_>>();
        // What has a row already gets no second one.
        assert_eq!(labels(""), ["/model", "/plan", "/default", "/compact", "/init", "/review", "/cost", "Release", "Code Review"]);
        let bare = rows("", false, false).into_iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(bare, ["/model", "/init", "/Plan", "/review", "/cost", "Release", "Code Review"], "its own plan where there is none of ours, and no compaction beside other words");
        // What it does, else what it takes, else that it is one.
        let notes = rows("", true, true).into_iter().filter(|i| matches!(i.pick, Pick::Agent(_))).map(|i| i.note).collect::<Vec<_>>();
        assert_eq!(notes, ["Write CLAUDE.md", "[number]", "Run provider command"]);
        assert_eq!(labels("re"), ["/review", "Release", "Code Review", "/model", "/plan", "/default", "/compact"], "a start, a word inside, then what they do: response, thread, reduce");
        assert_eq!(labels("review"), ["/review", "Code Review"]);
        assert_eq!((labels("skill"), labels("skill:"), labels("skill:rel")), (vec!["Code Review".to_owned(), "Release".into()], vec!["Code Review".into(), "Release".into()], vec!["Release".to_owned()]));
        assert_eq!(labels("ski"), ["Code Review", "Release"], "the word itself is on its way");
        assert_eq!((words_for(&rows("init", true, true)[0].pick), words_for(&rows("skill:rel", true, true)[0].pick)), ("/init ".into(), "$release ".into()));
    }

    #[test]
    fn plan_mode_brings_its_two_commands() {
        let planning = || Shelf { plans: true, ..Default::default() };
        let names = |q: &str| commands(q, planning()).into_iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(names(""), ["/model", "/plan", "/default"], "as they are listed");
        assert_eq!(names("pl"), ["/plan"]);
        assert_eq!(names("def"), ["/default"]);
        assert_eq!(names("build"), ["/default"], "what it does");
        assert_eq!(names("switch"), ["/plan", "/model", "/default"], "all three do, the one that says least first");
        let picks: Vec<Pick> = commands("", planning()).into_iter().map(|i| i.pick).collect();
        assert_eq!(picks, [Pick::Model, Pick::Mode(true), Pick::Mode(false)]);
        // Taking one leaves no words behind: the mode switches instead.
        assert_eq!(words_for(&Pick::Mode(true)), "");
    }

    fn skill(name: &str, about: &str, path: &str) -> Skill {
        Skill { name: name.into(), description: about.into(), path: PathBuf::from(path) }
    }

    #[test]
    fn skills_are_listed_for_the_agent_that_reads_them() {
        let pool = [
            skill("code-review", "Review the diff", "/home/me/.claude/skills/code-review/SKILL.md"),
            skill("release", "", "/work/app/.claude/skills/release/SKILL.md"),
            skill("release", "A second one of the same name", "/home/me/.claude/skills/release/SKILL.md"),
            skill("lint", "Tidy the code", "/home/me/.codex/skills/lint/SKILL.md"),
            skill("imagegen", "", "/home/me/.codex/skills/.system/imagegen/SKILL.md"),
            skill("shared", "For everyone but Claude", "/home/me/.agents/skills/shared/SKILL.md"),
            skill("ui-states", "A template", "polaris-template:ui-states.md"),
        ];
        let project = Path::new("/work/app");
        let list = |provider, q: &str| skills(&pool, provider, project, q).into_iter().map(|i| i.label).collect::<Vec<_>>();
        assert_eq!(list(ProviderKind::Claude, ""), ["Code Review", "Release"], "its own folders, each name once");
        assert_eq!(list(ProviderKind::Codex, ""), ["Lint", "Imagegen", "Shared"]);
        assert_eq!(list(ProviderKind::Grok, ""), ["Shared"]);
        assert_eq!(list(ProviderKind::Claude, "rev"), ["Code Review"]);
        assert_eq!(list(ProviderKind::Claude, "$re"), ["Release", "Code Review"], "a name that starts with it leads");
        assert_eq!(list(ProviderKind::Codex, "tidy"), ["Lint"], "by what it does");
        let claude = skills(&pool, ProviderKind::Claude, project, "");
        assert_eq!((claude[0].source, claude[1].source), (Some(Source::Personal), Some(Source::Project)));
        assert_eq!(claude[1].note, "Run provider skill");
        assert_eq!(skills(&pool, ProviderKind::Codex, project, "image")[0].source, Some(Source::System));
        assert_eq!(skill_names(&pool, ProviderKind::Claude), ["code-review", "release"]);
        assert_eq!(title("frontend_design:review"), "Frontend Design Review");
    }

    #[test]
    fn a_picked_row_becomes_words() {
        let rows = entries(vec![Hit { path: "src/sync/queue.ts".into(), is_dir: false }, Hit { path: "docs".into(), is_dir: true }]);
        assert_eq!((rows[0].label.as_str(), rows[0].note.as_str()), ("queue.ts", "src/sync"));
        assert_eq!((rows[1].label.as_str(), rows[1].note.as_str()), ("docs", ""));
        assert_eq!(words_for(&rows[0].pick), "@src/sync/queue.ts ");
        assert_eq!(words_for(&Pick::Entry { path: "my notes/to do.md".into(), is_dir: false }), "@\"my notes/to do.md\" ");
        assert_eq!(words_for(&Pick::Skill("code-review".into())), "$code-review ");
        assert_eq!(words_for(&Pick::Model), "");
        // A gap already after the word is taken along, so the new words' own does not double it.
        assert_eq!(end_with_gap("see @que now", 8, "@src/queue.ts "), 9);
        assert_eq!(end_with_gap("see @que", 8, "@src/queue.ts "), 8);
        assert_eq!(end_with_gap("/mod now", 4, ""), 4);
    }

    #[test]
    fn the_lit_row_stays_in_sight() {
        let rows = entries((0..25).map(|i| Hit { path: format!("f{i}"), is_dir: false }).collect());
        let mut m = Mention { trigger: detect("@f", 2).unwrap(), line: 0, items: rows, active: 0, first: 0, loading: false, pool: vec![] };
        m.light(8);
        assert_eq!((m.active, m.first), (8, 0));
        m.light(9);
        assert_eq!((m.active, m.first), (9, 1), "the row under the lit one stays in sight");
        m.light(10);
        assert_eq!((m.active, m.first), (10, 2), "the list moves one row");
        m.light(24);
        assert_eq!((m.active, m.first), (24, 15), "the last row has nothing under it");
        m.light(0);
        assert_eq!((m.active, m.first), (0, 0), "around the end, back to the top");
        m.scroll(40);
        assert_eq!((m.active, m.first), (0, 15), "the wheel moves the rows, not the lit one");
        m.scroll(-40);
        assert_eq!(m.first, 0);
        assert_eq!(m.empty_words(), "No matching files or folders.");
    }
}
