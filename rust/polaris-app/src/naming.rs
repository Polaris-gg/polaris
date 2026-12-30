//! What threads are called. A title is changed where it stands, in the sidebar or over the chat,
//! and a small model finds one for a new thread, whose first words seldom say what it is about.

use crate::app::*;
use crate::fields;
use crate::new_pull::writing_turn;
use crate::notes::Tone;
use crate::theme::Tokens;
use crate::uifont;
use crate::view::*;
use iced::widget::text::LineHeight;
use iced::widget::{operation, text_input};
use iced::{Border, Point, Task};
use polaris_core::catalog::{self, ModelInfo};
use polaris_core::model::{Message, NEW_THREAD, ProviderKind, Thread};
use polaris_core::provider::{Once, TurnRequest, once};
use polaris_core::{context, titles};
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

const FIELD: &str = "thread-title";
/// How long a model may take for a title.
const WRITING: Duration = Duration::from_secs(60);
/// So many agents are asked for titles at the same time, when that is wanted for several threads.
const AT_ONCE: usize = 2;

#[derive(Clone, Debug)]
pub enum NameMsg {
    /// A click on a thread's row opens the thread, and a second one right after it the field for
    /// its title.
    Row(String),
    /// Opens the field for a thread's title, over its chat or in the sidebar.
    Begin { thread: String, over_chat: bool },
    Typed(String),
    /// Enter, or the field was left.
    Keep,
    Drop,
    /// A model is to find a better title.
    Ask(String),
    /// It found one while the thread was called `was`. `asked`: the user is waiting for it.
    Found { thread: String, was: String, asked: bool, title: Result<String, String> },
}

#[derive(Default)]
pub struct Names {
    field: Option<Field>,
    /// The threads for which the user asked for another title, and those of them whose turn is
    /// still to come.
    wanted: HashSet<String>,
    line: VecDeque<String>,
    /// The row that was clicked last, when, and where.
    clicked: Option<(String, Instant, Point)>,
}

struct Field {
    thread: String,
    words: String,
    over_chat: bool,
}

impl Names {
    pub fn changing(&self) -> bool {
        self.field.is_some()
    }

    /// A model is finding another title for this thread.
    pub fn wanted(&self, thread: &str) -> bool {
        self.wanted.contains(thread)
    }
}

/// A click now, at `here`, is the second one of a double click.
pub(crate) fn twice(last: Instant, from: Point, here: Point) -> bool {
    last.elapsed() < Duration::from_millis(450) && from.distance(here) < 6.0
}

/// The title that typed words are: on one line, and without blanks around them.
fn tidy(words: &str) -> String {
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl App {
    pub(crate) fn name_update(&mut self, msg: NameMsg) -> Task<Msg> {
        match msg {
            NameMsg::Row(id) => {
                if self.pick(&id) {
                    return Task::none();
                }
                let click = (id.clone(), Instant::now(), self.cursor);
                if self.names.clicked.replace(click).is_some_and(|(last, at, from)| last == id && twice(at, from, self.cursor)) {
                    return self.name_update(NameMsg::Begin { thread: id, over_chat: false });
                }
                return self.update_inner(Msg::SelectThread(id));
            }
            NameMsg::Begin { thread, over_chat } => {
                (self.thread_menu, self.hover_thread) = (None, None);
                let lead = self.store.state.lead_of(&thread).to_owned();
                let Some(words) = self.thread(&lead).map(|th| th.title.clone()) else { return Task::none() };
                self.names.field = Some(Field { thread: lead, words, over_chat });
                return operation::focus(FIELD).chain(operation::select_all(FIELD));
            }
            NameMsg::Typed(words) => {
                if let Some(field) = &mut self.names.field {
                    field.words = words;
                }
            }
            NameMsg::Drop => self.names.field = None,
            NameMsg::Keep => {
                let Some(field) = self.names.field.take() else { return Task::none() };
                let title = tidy(&field.words);
                if title.is_empty() {
                    self.say(Tone::Warn, "Thread title cannot be empty", "");
                } else {
                    self.name(&field.thread, title);
                }
            }
            NameMsg::Ask(id) => {
                self.thread_menu = None;
                let lead = self.store.state.lead_of(&id).to_owned();
                if self.names.wanted.insert(lead.clone()) {
                    self.names.line.push_back(lead);
                    return self.next_title();
                }
            }
            NameMsg::Found { thread, was, asked, title } => {
                if asked {
                    self.names.wanted.remove(&thread);
                }
                let still = self.thread(&thread).is_some_and(|th| th.title == was);
                match title {
                    // The user was faster.
                    Ok(_) if !still => {}
                    Ok(title) if title == was && asked => self.say(Tone::Info, "The title stays as it is", "It still says what the thread is about."),
                    Ok(title) => self.name(&thread, title),
                    Err(why) if asked && still => self.failed("Could not find a title", why),
                    Err(_) => {}
                }
                if asked {
                    return self.next_title();
                }
            }
        }
        Task::none()
    }

    /// Asks for the title of the next thread in line, while not too many are asked for.
    fn next_title(&mut self) -> Task<Msg> {
        while self.names.wanted.len() - self.names.line.len() < AT_ONCE
            && let Some(lead) = self.names.line.pop_front()
        {
            let Some(th) = self.thread(&lead) else {
                self.names.wanted.remove(&lead);
                continue;
            };
            let Some(model) = self.title_writer(th).or_else(|| self.writer_for(Some(th)).and_then(|id| catalog::find_model(&id))) else {
                self.names.wanted.remove(&lead);
                self.say(Tone::Warn, "No agent can write a title", "Set one up in Settings → Providers.");
                continue;
            };
            let ask = titles::again(&th.title, &th.messages);
            return self.find_title(&lead, model, ask, true);
        }
        Task::none()
    }

    /// The field goes with the place it stands in, and what was typed until then stays. Runs
    /// after every message.
    pub(crate) fn names_sync(&mut self) {
        let Some(field) = &self.names.field else { return };
        let there = if field.over_chat { self.in_sight(&field.thread) } else { !self.sidebar_hidden() && !matches!(self.page, Page::Settings(_)) };
        if !there {
            drop(self.name_update(NameMsg::Keep));
        }
    }

    fn name(&mut self, id: &str, title: String) {
        if let Some(th) = self.store.thread_mut(id)
            && th.title != title
        {
            th.title = title;
            self.persist();
        }
    }

    /// The model that finds titles for a thread by itself: the one from the settings, else a small
    /// one of the thread's own agent. None else is asked without the user's word.
    fn title_writer(&self, th: &Thread) -> Option<ModelInfo> {
        let choices = self.writer_choices();
        let small = || catalog::small_model(th.provider).map(|m| m.id.to_owned());
        self.settings().text_model.clone().or_else(small).filter(|id| choices.iter().any(|c| c.0 == *id)).and_then(|id| catalog::find_model(&id))
    }

    /// A thread that was just begun is called by its first words. A model finds it a title from the
    /// whole prompt, unless those say it all or it got one of its own already.
    pub(crate) fn name_soon(&mut self, id: &str) -> Task<Msg> {
        let Some(th) = self.thread(id).filter(|th| th.lead.is_none() && self.settings().write_titles) else { return Task::none() };
        let [Message::User { text, attachments, .. }] = &th.messages[..] else { return Task::none() };
        let here = self.project(&th.project_id).is_some_and(|p| p.remote.is_none());
        if !here || th.title != begun_with(text, attachments) || attachments.is_empty() && titles::says_all(text) {
            return Task::none();
        }
        let Some(model) = self.title_writer(th) else { return Task::none() };
        let files: Vec<String> = attachments.iter().map(|a| a.name.clone()).collect();
        let ask = titles::first(&context::readable(text), &files);
        self.find_title(id, model, ask, false)
    }

    /// Asks `model` for a title. It has no project to look at: all there is to know is in `ask`.
    fn find_title(&self, id: &str, model: ModelInfo, ask: String, asked: bool) -> Task<Msg> {
        let Some(th) = self.thread(id) else { return Task::none() };
        let (was, isolated) = (th.title.clone(), self.project(&th.project_id).is_some_and(|p| p.isolated));
        // Always the same folder: agents list the folders they were in.
        let dir = polaris_core::store::home_dir().join("aside");
        // A name of so few words needs no long thoughts. What others call their levels is not known.
        let effort = matches!(model.provider, ProviderKind::Claude | ProviderKind::Codex).then(|| "low".to_owned());
        let turn = TurnRequest { prompt: ask, effort, once: Once::Words, ..writing_turn(model, dir.clone(), isolated) };
        let answer = async move {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let said = once::answer(turn, WRITING).await.ok_or("The agent took too long.")??;
            titles::read(&said).ok_or_else(|| "There is none in what the agent answered.".to_owned())
        };
        let thread = id.to_owned();
        Task::perform(answer, move |title| Msg::Name(NameMsg::Found { thread: thread.clone(), was: was.clone(), asked, title }))
    }

    /// The field in the place of a thread's title, while it is changed there.
    pub(crate) fn name_field<'a>(&'a self, t: Tokens, lead: &str, over_chat: bool) -> Option<El<'a>> {
        let field = self.names.field.as_ref().filter(|f| f.thread == lead && f.over_chat == over_chat)?;
        let look = move |_: &iced::Theme, status: text_input::Status| {
            let focused = matches!(status, text_input::Status::Focused { .. });
            let (paper, edge) = if over_chat { (t.background, if focused { t.primary } else { t.border }) } else { (t.card, if focused { t.foreground } else { t.input }) };
            text_input::Style { background: paper.into(), border: Border { color: edge, width: 1.0, radius: 4.0.into() }, ..input_style(t, status) }
        };
        let input = fields::input("Thread title", &field.words, |words| Msg::Name(NameMsg::Typed(words)), |i| {
            i.id(FIELD).font(uifont::medium()).size(t.s(14.0)).line_height(LineHeight::Absolute(t.s(20.0).into())).padding([0, 4]).on_submit(Msg::Name(NameMsg::Keep)).style(look)
        });
        Some(fields::naming(input, Msg::Name(NameMsg::Keep), Msg::Name(NameMsg::Drop)))
    }
}

/// What a thread is called right after this first prompt.
pub(crate) fn begun_with(prompt: &str, attachments: &[polaris_core::attachment::Attachment]) -> String {
    let words = titles::first_words(&context::headline(prompt));
    if !words.trim().is_empty() {
        return words;
    }
    attachments.first().map_or(NEW_THREAD.to_owned(), |a| a.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_title_is_one_line() {
        assert_eq!(tidy("  Fix  the\tharbor\n lights "), "Fix the harbor lights");
        assert_eq!(tidy(" \n"), "");
    }

    #[test]
    fn titles_are_changed_and_found() {
        crate::alone::run("naming::tests::in_the_app");
    }

    #[ignore = "titles_are_changed_and_found runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        app.store.state.settings.write_titles = false;
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let called = |app: &App| app.thread(&id).unwrap().title.clone();
        drop(app.start_turn(id.clone(), "Count the piers of the harbor\nand tell me their lengths".into(), vec![]));
        assert_eq!(called(&app), "Count the piers of the harbor");
        drop(app.update(Msg::SelectThread(id.clone())));

        // By hand: what is typed stays when the field is left, and Escape gives it up.
        let type_in = |app: &mut App, words: &str| {
            drop(app.update(Msg::Name(NameMsg::Begin { thread: id.clone(), over_chat: true })));
            assert!(app.name_field(app.tokens(), &id, true).is_some() && app.name_field(app.tokens(), &id, false).is_none());
            drop(app.update(Msg::Name(NameMsg::Typed(words.into()))));
        };
        type_in(&mut app, "Piers");
        drop(app.update(Msg::Name(NameMsg::Drop)));
        assert_eq!(called(&app), "Count the piers of the harbor");
        type_in(&mut app, "  Piers  and\n lengths ");
        drop(app.update(Msg::Name(NameMsg::Keep)));
        assert!(called(&app) == "Piers and lengths" && !app.names.changing());
        type_in(&mut app, "  ");
        drop(app.update(Msg::Name(NameMsg::Keep)));
        assert_eq!(called(&app), "Piers and lengths", "a thread is called something");

        // A second click on its row right after the first one is for the title, too.
        app.cursor = Point::new(100.0, 200.0);
        for (at, opens) in [(100.0, false), (140.0, false), (141.0, true)] {
            app.cursor.x = at;
            drop(app.update(Msg::Name(NameMsg::Row(id.clone()))));
            assert_eq!(app.names.changing(), opens, "{at}");
        }
        assert!(app.active_thread.as_deref() == Some(id.as_str()) && app.name_field(app.tokens(), &id, false).is_some());
        drop(app.update(Msg::Name(NameMsg::Drop)));

        // The field goes with its place, and keeps what was typed.
        type_in(&mut app, "Piers of the harbor");
        drop(app.update(Msg::GoHome));
        assert!(called(&app) == "Piers of the harbor" && !app.names.changing());
        drop(app.update(Msg::SelectThread(id.clone())));
        type_in(&mut app, "Piers and lengths");
        drop(app.update(Msg::Name(NameMsg::Keep)));

        // What a model found counts only while the thread is called what it was then.
        let found = |was: &str, title: &str| Msg::Name(NameMsg::Found { thread: id.clone(), was: was.into(), asked: false, title: Ok(title.into()) });
        drop(app.update(found("Count the piers of the harbor", "Harbor piers")));
        assert_eq!(called(&app), "Piers and lengths");
        drop(app.update(found("Piers and lengths", "Harbor piers")));
        assert_eq!(called(&app), "Harbor piers");

        // Asked for several threads they come in line, few at a time.
        app.providers = vec![];
        let more = [0, 1, 2].map(|n| {
            let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
            app.store.thread_mut(&id).unwrap().title = format!("Boat {n}");
            id
        });
        more.iter().for_each(|id| drop(app.update(Msg::Name(NameMsg::Ask(id.clone())))));
        let waits = |app: &App| (more.each_ref().map(|id| app.names.wanted(id)), app.names.line.len());
        assert_eq!(waits(&app), ([true; 3], 1));
        for (left, id) in [(0, &more[0]), (0, &more[1]), (0, &more[2])] {
            drop(app.update(Msg::Name(NameMsg::Found { thread: id.clone(), was: app.thread(id).unwrap().title.clone(), asked: true, title: Ok("Tugs".into()) })));
            assert_eq!(waits(&app).1, left);
        }
        assert_eq!((waits(&app).0, app.thread(&more[2]).unwrap().title.as_str()), ([false; 3], "Tugs"));

        // A thread that got a title of its own keeps it with its first prompt.
        let task = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        app.store.thread_mut(&task).unwrap().title = "Every morning".into();
        drop(app.start_turn(task.clone(), "Look for boats that came in over night".into(), vec![]));
        assert_eq!(app.thread(&task).unwrap().title, "Every morning");
    }
}
