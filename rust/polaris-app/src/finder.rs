//! Looking through the files of the project in view, in the window of the command palette: for a
//! file by its name ("Go to file", `ProjectFilePicker.tsx`), and for text in all of them ("Search
//! project contents", `ProjectContentSearchDialog.tsx`).

use crate::app::*;
use crate::code::{self, Kind};
use crate::file_icons::file_icon;
use crate::fit::fit;
use crate::headed::headed;
use crate::icons;
use crate::palette::{INPUT_ID, Palette, PaletteMsg, View};
use crate::theme::Tokens;
use crate::ui::{self, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::*;
use iced::widget::{Column, Row, button, column, container, rich_text, row, sensor, space, span};
use iced::{Alignment, Background, Border, Color, Font, Length, Padding, Task};
use polaris_core::find_file::{self, Found};
use polaris_core::find_text::{self, Options, Search};
use std::borrow::Cow;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Text is looked for once nothing was typed for so long.
const PAUSE: Duration = Duration::from_millis(120);
/// What was found is shown so often while a search goes on.
const STRETCH: Duration = Duration::from_millis(250);
/// The most files that are named.
const NAMED: usize = 200;
/// So many rows are made at first, and more of them whenever the last one is near.
const ROWS: usize = 100;

#[derive(Debug, Clone)]
pub enum FinderMsg {
    /// The files that the finder with this number looks through.
    Listed(u64, Arc<Vec<PathBuf>>),
    /// Nothing was typed for a while after this question.
    Due(u64),
    /// The answer to a question.
    Names(u64, Arc<Vec<Found>>),
    /// A part of it: what is found comes bit by bit. For whoever takes it first.
    Lines(u64, Arc<Mutex<Option<Lines>>>),
    Switch(Switch),
    /// The end of the rows came into sight.
    More,
}

/// How the typed text is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Case,
    Word,
    Regex,
}

/// The questions, counted over all windows: a late answer is for none that is open now.
static NEXT: AtomicU64 = AtomicU64::new(1);

pub struct Finder {
    /// The folder, and the name of the project it is of.
    dir: PathBuf,
    name: String,
    /// What is in it, once that is known.
    files: Option<Arc<Vec<PathBuf>>>,
    options: Options,
    /// Its number: that of the first question.
    id: u64,
    /// The last question, the last one that is looked for, and the one that the rows answer.
    asked: u64,
    sought: u64,
    answered: u64,
    /// Ends the search for the last question.
    stop: Arc<AtomicBool>,
    names: Arc<Vec<Found>>,
    lines: Lines,
    /// How many rows are made at the most.
    rows: usize,
    /// Enter was pressed before the answer came.
    eager: bool,
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

/// The lines that were found, ready to be drawn.
#[derive(Debug, Default)]
pub struct Lines {
    files: Vec<InFile>,
    count: usize,
    /// More are to come.
    goes_on: bool,
    cut: bool,
    bad_pattern: bool,
}

#[derive(Debug)]
struct InFile {
    path: String,
    lines: Vec<Line>,
}

#[derive(Debug)]
struct Line {
    number: usize,
    runs: Vec<Run>,
}

/// Letters of one kind.
#[derive(Debug, PartialEq)]
struct Run {
    words: String,
    kind: Kind,
    /// They are part of what was looked for, which begins here, and ends here.
    hit: Option<(bool, bool)>,
}

impl Lines {
    fn of(found: Vec<find_text::File>) -> Lines {
        let count = found.iter().map(|file| file.lines.len()).sum();
        let line = |language: &str, line: find_text::Line| Line { number: line.number, runs: runs(&line.text, &line.hits, language) };
        let files = found.into_iter().map(|file| InFile { lines: file.lines.into_iter().map(|l| line(code::language_of(&file.path), l)).collect(), path: file.path }).collect();
        Lines { files, count, ..Default::default() }
    }

    fn add(&mut self, more: Lines) {
        self.files.extend(more.files);
        self.count += more.count;
        (self.goes_on, self.cut, self.bad_pattern) = (more.goes_on, more.cut, more.bad_pattern);
    }

    /// The file and the number of the line at `i`, counted over all files.
    fn nth(&self, mut i: usize) -> Option<(&str, usize)> {
        for file in &self.files {
            if let Some(line) = file.lines.get(i) {
                return Some((&file.path, line.number));
            }
            i -= file.lines.len();
        }
        None
    }

    /// What is said over them.
    fn summary(&self) -> String {
        let count = |n: usize, more: &str, what: &str| format!("{n}{more} {what}{}", if n == 1 && more.is_empty() { "" } else { "s" });
        format!("{} in {}", count(self.count, if self.cut { "+" } else { "" }, "result"), count(self.files.len(), "", "file"))
    }
}

/// Goes through the files and gives what is in them to `show`, as long as somebody listens.
fn look_for_text(search: Option<Search>, stop: &AtomicBool, show: impl Fn(Lines) -> bool) {
    let Some(mut search) = search else {
        show(Lines { bad_pattern: true, ..Default::default() });
        return;
    };
    loop {
        let found = search.go_on(STRETCH, stop);
        let goes_on = !search.ended() && !stop.load(Relaxed);
        let some = !found.is_empty();
        let lines = Lines { goes_on, cut: search.cut, bad_pattern: search.bad_pattern, ..Lines::of(found) };
        if (some || !goes_on) && !show(lines) || !goes_on {
            return;
        }
    }
}

/// A line in runs of one kind, cut where a hit begins and ends.
fn runs(line: &str, hits: &[Range<usize>], language: &str) -> Vec<Run> {
    let mut out = vec![];
    let mut at = 0;
    for (words, kind) in code::lines(language, line).into_iter().next().unwrap_or_default() {
        let end = at + words.len();
        while at < end {
            let hit = hits.iter().find(|hit| hit.contains(&at));
            let to = hit.map_or_else(|| hits.iter().map(|hit| hit.start).find(|begin| *begin > at).unwrap_or(end), |hit| hit.end).min(end);
            out.push(Run { words: line[at..to].to_owned(), kind, hit: hit.map(|hit| (hit.start == at, hit.end == to)) });
            at = to;
        }
    }
    out
}

impl Finder {
    fn new(view: View, dir: PathBuf, name: String) -> Finder {
        let id = NEXT.fetch_add(1, Relaxed);
        // The first files are named before anything is typed; text is not looked for until then.
        let answered = if view == View::Files { 0 } else { id };
        Finder { dir, name, files: None, options: Options::default(), id, asked: id, sought: 0, answered, stop: Arc::default(), names: Arc::default(), lines: Lines::default(), rows: ROWS, eager: false }
    }

    fn list(&self, view: View) -> Task<Msg> {
        let (id, dir) = (self.id, self.dir.clone());
        let list = if view == View::Files { find_file::files } else { find_text::files };
        let list = async move { tokio::task::spawn_blocking(move || Arc::new(list(&dir))).await.unwrap_or_default() };
        Task::perform(list, move |files| Msg::Palette(PaletteMsg::Finder(FinderMsg::Listed(id, files))))
    }

    /// The answer to the last question is still to come.
    pub fn waits(&self) -> bool {
        self.answered != self.asked
    }

    /// Something else was typed, or is meant now.
    pub fn ask(&mut self, view: View, query: &str, pause: bool) -> Task<Msg> {
        self.stop.store(true, Relaxed);
        self.stop = Arc::default();
        self.asked = NEXT.fetch_add(1, Relaxed);
        self.eager = false;
        let n = self.asked;
        if view == View::Text && query.trim().is_empty() {
            self.take_lines(n, Lines::default());
            return Task::none();
        }
        if !pause || view == View::Files {
            return self.look(view, query);
        }
        Task::perform(async move { tokio::time::sleep(PAUSE).await }, move |()| Msg::Palette(PaletteMsg::Finder(FinderMsg::Due(n))))
    }

    /// Looks for the answer to the last question, once the files are known.
    fn look(&mut self, view: View, query: &str) -> Task<Msg> {
        let Some(files) = self.files.clone().filter(|_| self.waits() && self.sought != self.asked) else { return Task::none() };
        let (n, query) = (self.asked, query.to_owned());
        self.sought = n;
        if view == View::Files {
            let look = async move { tokio::task::spawn_blocking(move || Arc::new(find_file::find(&files, &query, NAMED))).await.unwrap_or_default() };
            return Task::perform(look, move |names| Msg::Palette(PaletteMsg::Finder(FinderMsg::Names(n, names))));
        }
        let (dir, options, stop) = (self.dir.clone(), self.options, self.stop.clone());
        let stream = iced::stream::channel(1, async move |mut out: iced::futures::channel::mpsc::Sender<Msg>| {
            use iced::futures::SinkExt;
            let (found, mut parts) = tokio::sync::mpsc::channel(1);
            tokio::task::spawn_blocking(move || look_for_text(Search::new(dir, files, &query, options), &stop, |lines| found.blocking_send(lines).is_ok()));
            while let Some(lines) = parts.recv().await {
                let _ = out.send(Msg::Palette(PaletteMsg::Finder(FinderMsg::Lines(n, Arc::new(Mutex::new(Some(lines))))))).await;
            }
        });
        Task::run(stream, |m| m)
    }

    fn answer(&mut self, n: u64) -> bool {
        if n != self.asked {
            return false;
        }
        (self.answered, self.rows) = (n, ROWS);
        true
    }

    fn take_names(&mut self, n: u64, names: Arc<Vec<Found>>) -> bool {
        self.answer(n) && {
            self.names = names;
            true
        }
    }

    /// Whether these are the first lines for the last question. They take the place of those
    /// before; what comes later is put under them.
    fn take_lines(&mut self, n: u64, lines: Lines) -> bool {
        if self.waits() && self.answer(n) {
            self.lines = lines;
            return true;
        }
        if n == self.asked {
            self.lines.add(lines);
        }
        false
    }

    fn flip(&mut self, switch: Switch) {
        let on = match switch {
            Switch::Case => &mut self.options.case,
            Switch::Word => &mut self.options.word,
            Switch::Regex => &mut self.options.regex,
        };
        *on = !*on;
    }

    pub fn count(&self, view: View) -> usize {
        if view == View::Files { self.names.len() } else { self.lines.count }
    }

    /// The arrow keys came to this row: there are rows beyond it.
    pub fn reach(&mut self, at: usize) {
        if at >= self.rows {
            self.rows = at + ROWS;
        }
    }

    /// Enter: whether what is lit is to be opened now. A name is opened as soon as it is found;
    /// lines may be those of an earlier question.
    pub fn enter(&mut self, view: View) -> bool {
        self.eager = self.waits() && view == View::Files;
        !self.waits()
    }

    fn place(&self, view: View, i: usize) -> Option<(PathBuf, Option<usize>)> {
        let (path, line) = match view {
            View::Files => (self.names.get(i)?.path.as_str(), None),
            _ => self.lines.nth(i).map(|(path, line)| (path, Some(line)))?,
        };
        Some((self.dir.join(path).components().collect(), line))
    }
}

impl App {
    /// Opens the window that looks through the files of the thread in view, or closes it.
    pub(crate) fn find_in_project(&mut self, view: View) -> Task<Msg> {
        if self.palette.as_ref().is_some_and(|p| p.view == view) {
            self.palette = None;
            return Task::none();
        }
        let thread = self.active_thread.as_deref();
        let finder = thread.and_then(|id| Some(Finder::new(view, self.thread_dir(id)?, self.project(&self.thread(id)?.project_id)?.name.clone())));
        let list = finder.as_ref().map_or_else(Task::none, |finder| finder.list(view));
        self.palette = Some(Palette { view, finder, ..Default::default() });
        Task::batch([iced::widget::operation::focus(INPUT_ID), list])
    }

    pub(crate) fn finder_update(&mut self, msg: FinderMsg) -> Task<Msg> {
        let Some(p) = &mut self.palette else { return Task::none() };
        let Some(finder) = &mut p.finder else { return Task::none() };
        match msg {
            FinderMsg::Listed(id, files) if id == finder.id => {
                finder.files = Some(files);
                return finder.look(p.view, &p.query);
            }
            FinderMsg::Due(n) if n == finder.asked => return finder.look(p.view, &p.query),
            FinderMsg::Names(n, names) if finder.take_names(n, names.clone()) => {
                p.at = 0;
                if std::mem::take(&mut finder.eager) {
                    return self.finder_pick(0);
                }
            }
            FinderMsg::Lines(n, lines) => {
                let lines = lines.lock().unwrap_or_else(|e| e.into_inner()).take();
                if lines.is_some_and(|lines| finder.take_lines(n, lines)) {
                    p.at = 0;
                }
            }
            FinderMsg::Switch(switch) => {
                finder.flip(switch);
                // The click took the keyboard from the field.
                return Task::batch([iced::widget::operation::focus(INPUT_ID), finder.ask(p.view, &p.query, false)]);
            }
            FinderMsg::More => finder.rows += ROWS,
            _ => {}
        }
        Task::none()
    }

    /// Shows what a row is about, in the panel.
    pub(crate) fn finder_pick(&mut self, i: usize) -> Task<Msg> {
        let place = self.palette.as_ref().and_then(|p| p.finder.as_ref()?.place(p.view, i));
        let Some((path, line)) = place else { return Task::none() };
        self.palette = None;
        self.open_file(path, line, true)
    }

    /// What the field asks for.
    pub(crate) fn finder_hint(&self, p: &Palette) -> String {
        match (p.view, &p.finder) {
            (View::Files, _) => "Search files…".into(),
            (_, Some(finder)) => format!("Search in {}", finder.name),
            _ => "Search project contents…".into(),
        }
    }

    /// What is under the field, in a window that has `room` for it.
    pub(crate) fn finder_body<'a>(&'a self, t: Tokens, p: &'a Palette, room: f32) -> El<'a> {
        let say = |words: &'static str| text(words).size(t.s(14.0)).color(t.muted_foreground);
        let bar = fade(t.muted_foreground, 0.5);
        let Some(finder) = &p.finder else {
            let project = self.active_thread.as_deref().and_then(|id| self.project(&self.thread(id)?.project_id));
            let away = project.is_some_and(|project| project.remote.is_some());
            return container(say(if away { "The files of a project on another machine cannot be searched here." } else { "Open a project to search its files." })).center_x(Length::Fill).padding([40, 16]).into();
        };
        let blank = p.query.trim().is_empty();
        let key = key_of(&(finder.id, finder.answered));
        if p.view == View::Files {
            if finder.names.is_empty() {
                let words = match (finder.waits(), blank) {
                    (true, true) => "Indexing workspace files…",
                    (true, false) => "Searching workspace files…",
                    (false, true) => "No files found.",
                    (false, false) => "No matching files.",
                };
                return container(say(words)).center_x(Length::Fill).padding([40, 16]).into();
            }
            let head = text(&finder.name).size(t.s(12.0)).font(uifont::medium()).color(t.muted_foreground);
            let mut list = Column::new().width(Length::Fill).padding(8).push(container(head).padding(Padding { top: 6.0, right: 8.0, bottom: 6.0, left: 8.0 }));
            for (i, found) in finder.names.iter().take(finder.rows).enumerate() {
                list = list.push(name_row(t, found, i, i == p.at));
            }
            if finder.names.len() > finder.rows {
                list = list.push(more(t, finder.rows));
            }
            // Its heading comes along with the first row.
            let lit = if p.at == 0 { 0 } else { p.at + 1 };
            return container(crate::anim::smooth_scroll_fit_to(list, key, bar, (p.steps, lit))).max_height(room).into();
        }
        let body: El<'a> = if finder.lines.files.is_empty() {
            container(say(if blank || finder.waits() { "Type to search across your project." } else { "No results found." })).center(Length::Fill).padding([0, 24]).into()
        } else {
            let (list, at) = finder.list_of_lines(t, p.at);
            crate::anim::smooth_scroll_to(list, key, bar, (p.steps, at))
        };
        let mut all = Column::new().height(room);
        if !blank {
            all = all.push(finder.status(t));
        }
        all.push(body).into()
    }
}

/// How the typed text is meant, at the end of the field.
pub(crate) fn switches<'a>(t: Tokens, finder: &Finder) -> El<'a> {
    let on = finder.options;
    let one = |words: &'static str, line: bool, what: &'static str, on: bool, switch: Switch| {
        let ink = if on { t.foreground } else { t.muted_foreground };
        let words = rich_text(vec![span::<(), Font>(words).underline(line).color(ink)]).size(t.s(12.0)).font(uifont::code_font()).wrapping(Wrapping::None);
        let face = button(container(words).center_y(t.s(24.0)).padding([0, 10])).padding(0).on_press(Msg::Palette(PaletteMsg::Finder(FinderMsg::Switch(switch)))).style(|_, _| button::Style::default());
        ui::tip(t, crate::anim::hover(face, fade(t.foreground, 0.03), 6.0).selected(on, fade(t.foreground, 0.08), None), what, None, Position::Top)
    };
    let all = row![one("Aa", false, "Match case", on.case, Switch::Case), one("ab", true, "Match whole word", on.word, Switch::Word), one(".*", false, "Use regular expression", on.regex, Switch::Regex)];
    container(all.spacing(2)).padding(2).style(move |_| surface(fade(t.muted, 0.3), t.border, 8.0)).into()
}

impl Finder {
    /// How the search goes, or went.
    fn status<'a>(&self, t: Tokens) -> El<'a> {
        let (words, ink) = match self.waits() {
            true => ("Searching…".into(), t.muted_foreground),
            false if self.lines.bad_pattern => ("Invalid regular expression".into(), t.error_text),
            false => (self.lines.summary(), t.muted_foreground),
        };
        let turns = (self.waits() || self.lines.goes_on).then(|| icons::spinner("loader-circle", t.s(12.0), t.muted_foreground, true));
        let words = Row::new().push(turns).push(text(words).size(t.s(12.0)).color(ink)).spacing(8).align_y(Alignment::Center);
        let line = container(space()).width(Length::Fill).height(1).style(move |_| container::Style { background: Some(Background::Color(t.border)), ..Default::default() });
        column![container(words).center_y(t.s(35.0)).padding([0, 12]), line].into()
    }

    /// The found lines under the names of their files, and the place in there of the one that is
    /// lit.
    fn list_of_lines<'a>(&'a self, t: Tokens, lit: usize) -> (El<'a>, usize) {
        let (mut parts, mut i, mut at) = (vec![], 0, (0, 0));
        for file in &self.lines.files {
            if i == self.rows {
                break;
            }
            let mut rows = vec![];
            for line in file.lines.iter().take(self.rows - i) {
                if i == lit {
                    at = (parts.len(), rows.len());
                }
                rows.push(line_row(t, line, i, i == lit));
                i += 1;
            }
            if i == self.rows && i < self.lines.count {
                rows.push(more(t, self.rows));
            }
            parts.push((file_head(t, file), rows));
        }
        headed(parts, at, Color { a: 1.0, ..t.card }, 8.0)
    }
}

/// What stands where rows are still missing: seen, it asks for them.
fn more<'a>(t: Tokens, rows: usize) -> El<'a> {
    sensor(space().width(Length::Fill).height(t.s(32.0))).key(rows).anticipate(400).on_show(|_| Msg::Palette(PaletteMsg::Finder(FinderMsg::More))).into()
}

/// Some words of which those that were typed stand out.
pub(crate) fn marked<'a>(words: impl Into<Cow<'a, str>>, hits: &[Range<usize>], size: f32, quiet: Color, loud: Color) -> El<'a> {
    let words = words.into();
    let part = |range: Range<usize>| match &words {
        Cow::Borrowed(words) => Cow::Borrowed(&words[range]),
        Cow::Owned(words) => Cow::Owned(words[range].to_owned()),
    };
    let mut spans = vec![];
    let mut at = 0;
    for hit in hits {
        spans.push(span::<(), Font>(part(at..hit.start)).color(quiet));
        spans.push(span(part(hit.clone())).color(loud).font(uifont::semibold()));
        at = hit.end;
    }
    spans.push(span(part(at..words.len())).color(quiet));
    rich_text(spans).size(size).font(uifont::current()).wrapping(Wrapping::None).into()
}

fn name_row<'a>(t: Tokens, found: &'a Found, i: usize, lit: bool) -> El<'a> {
    let note = fade(t.muted_foreground, 0.7);
    let (name, path): (El<'a>, El<'a>) = if found.in_path.is_empty() && found.in_name.is_empty() {
        (fit(found.name(), t.s(14.0)).color(t.foreground).into(), fit(found.path.as_str(), t.s(12.0)).color(note).into())
    } else {
        (marked(found.name(), &found.in_name, t.s(14.0), t.muted_foreground, t.foreground), marked(&found.path, &found.in_path, t.s(12.0), note, t.foreground))
    };
    let words = column![container(name).center_y(t.s(20.0)), container(path).center_y(t.s(16.0))].width(Length::Fill).clip(true);
    let line = row![file_icon(t, &found.path, t.s(16.0)), words].spacing(8).align_y(Alignment::Center);
    button(line).on_press(Msg::Palette(PaletteMsg::Pick(i))).width(Length::Fill).padding([6, 8]).flat(lit.then_some(t.accent), fade(t.accent, 0.6), t.foreground, 6.0)
}

fn file_head<'a>(t: Tokens, file: &'a InFile) -> El<'a> {
    let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
    let count = container(text(file.lines.len().to_string()).size(t.s(10.0)).color(t.muted_foreground)).padding([2, 6]).style(move |_| surface(t.muted, Color::TRANSPARENT, 99.0));
    let words = crate::fit::pair(fit(name, t.s(12.0)).font(uifont::medium()).color(t.foreground), fit(folder, t.s(12.0)).color(t.muted_foreground), 8.0);
    container(row![file_icon(t, &file.path, t.s(14.0)), words, count].spacing(8).align_y(Alignment::Center)).center_y(t.s(32.0)).padding([0, 12]).into()
}

fn line_row<'a>(t: Tokens, line: &'a Line, i: usize, lit: bool) -> El<'a> {
    let number = text(line.number.to_string()).size(t.s(12.0)).font(uifont::code_font()).color(fade(t.muted_foreground, 0.7));
    let spans: Vec<_> = line
        .runs
        .iter()
        .map(|run| {
            let words = span::<(), Font>(run.words.as_str()).color(code::ink(run.kind, t.dark, t.foreground));
            let Some((begins, ends)) = run.hit else { return words };
            let (left, right) = (if begins { 2.0 } else { 0.0 }, if ends { 2.0 } else { 0.0 });
            let radius = iced::border::Radius { top_left: left, top_right: right, bottom_right: right, bottom_left: left };
            words.background(fade(t.primary, 0.25)).border(Border { radius, ..Default::default() })
        })
        .collect();
    let words = rich_text(spans).size(t.s(12.0)).font(uifont::code_font()).wrapping(Wrapping::None);
    let line = row![container(number).align_right(t.s(40.0)), container(words).width(Length::Fill).clip(true)].spacing(12).align_y(Alignment::Center);
    button(container(line).center_y(t.s(28.0))).on_press(Msg::Palette(PaletteMsg::Pick(i))).width(Length::Fill).padding([0, 12]).flat(lit.then_some(t.accent), fade(t.accent, 0.6), t.foreground, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finder(view: View) -> Finder {
        let mut finder = Finder::new(view, PathBuf::from("/w/p"), "p".into());
        finder.files = Some(Arc::default());
        finder
    }

    fn names(paths: &[&str]) -> Arc<Vec<Found>> {
        Arc::new(find_file::find(&paths.iter().map(PathBuf::from).collect::<Vec<_>>(), "", 50))
    }

    fn lines(files: &[(&str, &[usize])]) -> Lines {
        let line = |number: &usize| find_text::Line { number: *number, text: "a".into(), hits: vec![0..1] };
        Lines::of(files.iter().map(|(path, lines)| find_text::File { path: (*path).into(), lines: lines.iter().map(line).collect() }).collect())
    }

    #[test]
    fn only_the_answer_to_the_last_question_counts() {
        let mut f = finder(View::Files);
        assert!(f.waits(), "the first names are on their way");
        let first = f.asked;
        let _ = f.ask(View::Files, "qu", true);
        assert!(f.sought == f.asked, "names are looked for at once");
        assert!(!f.take_names(first, names(&["a.ts"])) && f.names.is_empty());
        // Enter opens a name as soon as it is there.
        assert!(!f.enter(View::Files) && f.eager);
        assert!(f.take_names(f.asked, names(&["queue.ts"])) && !f.waits());
        assert!(f.enter(View::Files) && !f.eager);

        let mut f = finder(View::Text);
        assert!(!f.waits(), "nothing was typed yet");
        let _ = f.ask(View::Text, "ab", true);
        assert!(f.waits() && f.sought != f.asked, "more may follow");
        let stop = f.stop.clone();
        let _ = f.look(View::Text, "ab");
        assert!(f.sought == f.asked && !stop.load(Relaxed));
        // The lines there are may be those of an earlier question.
        assert!(!f.enter(View::Text) && !f.eager);
        // Blanks are no question, and the search for the last one ends.
        let _ = f.ask(View::Text, " ", true);
        assert!(stop.load(Relaxed) && !f.waits());
        // With another switch nothing more is waited for.
        f.flip(Switch::Regex);
        let _ = f.ask(View::Text, "a.b", false);
        assert!(f.options.regex && f.sought == f.asked);
        let stop = f.stop.clone();
        drop(f);
        assert!(stop.load(Relaxed), "closed, it searches no longer");
    }

    #[test]
    fn rows_are_counted_over_all_files() {
        let mut f = finder(View::Text);
        f.lines = lines(&[("src/a.rs", &[3, 9]), ("b.rs", &[1])]);
        let at = |f: &Finder, i: usize| f.place(View::Text, i).map(|(path, line)| (path.file_name().unwrap().to_string_lossy().into_owned(), line.unwrap()));
        assert_eq!([at(&f, 0), at(&f, 1), at(&f, 2), at(&f, 3)], [Some(("a.rs".into(), 3)), Some(("a.rs".into(), 9)), Some(("b.rs".into(), 1)), None]);
        assert_eq!(f.lines.summary(), "3 results in 2 files");
        assert_eq!(lines(&[("b.rs", &[1])]).summary(), "1 result in 1 file");
        assert_eq!(Lines { cut: true, ..lines(&[("b.rs", &[1])]) }.summary(), "1+ results in 1 file");
        // What is found later is put under them; what an earlier question found is not.
        let n = f.asked;
        assert!(!f.take_lines(n, Lines { goes_on: true, ..lines(&[("c.rs", &[5])]) }) && f.lines.goes_on);
        assert!(!f.take_lines(n - 1, lines(&[("d.rs", &[7])])));
        assert_eq!((at(&f, 3), at(&f, 4), f.lines.count), (Some(("c.rs".into(), 5)), None, 4));
        // The first lines for the next question take their place.
        let _ = f.ask(View::Text, "b", true);
        assert!(f.take_lines(f.asked, lines(&[("e.rs", &[2])])) && f.lines.count == 1 && !f.lines.goes_on);
        // The arrows reach rows that were not made yet.
        f.reach(ROWS - 1);
        assert_eq!(f.rows, ROWS);
        f.reach(ROWS + 4);
        assert_eq!(f.rows, 2 * ROWS + 4);
    }

    #[test]
    fn a_line_is_cut_at_its_hits() {
        let line = "    let queue = \"a queue\"; // Queues";
        let hits = [6..13, 19..24, 30..36];
        let runs = runs(line, &hits, "rs");
        assert_eq!(runs.iter().map(|run| run.words.as_str()).collect::<String>(), line, "nothing is lost");
        let marked: Vec<_> = runs.iter().filter_map(|run| Some((run.words.as_str(), run.hit?))).collect();
        // The first goes over words of several colors, and only its ends are round.
        let (first, rest) = marked.split_at(marked.iter().position(|(_, (_, ends))| *ends).unwrap() + 1);
        assert_eq!(first.iter().map(|(words, _)| *words).collect::<String>(), &line[hits[0].clone()]);
        assert!(first.len() > 1 && first.iter().enumerate().all(|(i, (_, (begins, ends)))| *begins == (i == 0) && *ends == (i + 1 == first.len())));
        assert_eq!(rest, [("queue", (true, true)), ("Queues", (true, true))]);
        assert!(super::runs("", &[], "rs").is_empty());
    }
}
