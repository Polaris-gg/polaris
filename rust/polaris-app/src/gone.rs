//! "While you were gone": a card on the composer's edge of a thread that is opened with news in it.
//! Three lines say what changed, what failed, and what the thread needs from the user.

use crate::app::{App, Msg, Page, is_limit_error};
use crate::changes::stats;
use crate::chat::quiet;
use crate::diff_tab::{DiffMsg, Scope};
use crate::fit::fit;
use crate::icons::icon;
use crate::theme::Tokens;
use crate::timeline::Action;
use crate::ui::{self, IconBtn, Position, fade};
use crate::uifont::{self, Wrapping, text};
use crate::view::El;
use iced::widget::{container, row, space};
use iced::{Alignment, Color, Length};
use polaris_core::background;
use polaris_core::gone::{self, Gone};
use polaris_core::model::{FileChange, Message, Thread};
use polaris_core::provider::AskKind;
use polaris_core::unseen;

/// Such a card, from when its thread was opened until the user goes on there.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// Where what is new began, and how far it went then.
    from: usize,
    upto: usize,
    /// What the thread needed from the user.
    need: Option<Need>,
}

/// What a thread needs from the user.
#[derive(Debug, Clone, PartialEq)]
enum Need {
    /// Leave: to do what, and how many more requests wait.
    Leave(AskKind, String, usize),
    /// An answer, and to how many more questions.
    Answer(String, usize),
    /// A word on its plan.
    Plan(String),
    /// Its queued messages wait to be sent.
    Resume(usize),
    /// Its turn was cut short. By the usage limit?
    Again(bool),
}

impl Need {
    fn words(&self) -> String {
        let more = |n: usize| if n == 0 { String::new() } else { format!(" (and {n} more)") };
        match self {
            Need::Leave(kind, what, others) => {
                let to = match kind {
                    AskKind::FileRead => "read",
                    AskKind::FileChange => "change",
                    AskKind::App => "use",
                    AskKind::Command | AskKind::Questions => "run",
                };
                if what.is_empty() { format!("Needs your approval{}", more(*others)) } else { format!("Needs your approval to {to}: {what}{}", more(*others)) }
            }
            Need::Answer(question, others) => format!("Asks: {question}{}", more(*others)),
            Need::Plan(title) if title.is_empty() => "Its plan waits for your word".to_owned(),
            Need::Plan(title) => format!("Its plan waits for your word: {title}"),
            Need::Resume(1) => "Your queued message waits until you resume it".to_owned(),
            Need::Resume(n) => format!("Your {n} queued messages wait until you resume them"),
            Need::Again(true) => "Waits for you to continue, once the limit has reset".to_owned(),
            Need::Again(false) => "Waits for you to try again".to_owned(),
        }
    }

    fn face(&self, t: Tokens) -> (&'static str, Color) {
        match self {
            Need::Leave(..) => ("shield-question-mark", t.warning_text),
            Need::Answer(..) => ("message-circle-question-mark", t.attention),
            Need::Plan(_) => ("pencil-ruler", t.plan),
            Need::Resume(_) => ("list-ordered", t.foreground),
            Need::Again(_) => ("rotate-ccw", t.foreground),
        }
    }
}

/// How the last turn ended, where that was not well: its icon and words.
fn trouble(thread: &Thread) -> Option<(&'static str, String)> {
    match thread.ended_on() {
        Some(Message::Error { text }) if is_limit_error(text) => Some(("gauge", "Stopped by the usage limit".to_owned())),
        Some(Message::Error { text }) => Some(("circle-alert", format!("Failed: {}", unseen::line(text, LINE)))),
        _ => None,
    }
}

/// So much of a command or a question is told: one line.
const LINE: usize = 200;

/// What a failed step was to do.
fn step_failed(m: &Message) -> String {
    let Message::Tool { name, summary, .. } = m else { return String::new() };
    let what = unseen::line(summary, LINE);
    match Action::of(name) {
        // That is a sentence of its own.
        _ if background::is(m) => what,
        _ if what.is_empty() => format!("{name} failed"),
        Action::Command => format!("“{what}” failed"),
        Action::Edit => format!("Could not change {what}"),
        _ => format!("{name} failed: {what}"),
    }
}

fn failed_words(messages: &[Message], failed: &[usize]) -> Option<String> {
    let last = step_failed(messages.get(*failed.last()?)?);
    Some(if failed.len() == 1 { last } else { format!("{} steps failed, the last one: {last}", failed.len()) })
}

/// The files by their names, those that share one with their folder.
fn names(files: &[FileChange]) -> String {
    let parts = |f: &FileChange| f.path.replace('\\', "/").rsplit('/').map(str::to_owned).collect::<Vec<_>>();
    let all: Vec<Vec<String>> = files.iter().map(parts).collect();
    let name = |own: &Vec<String>| match own.get(1) {
        Some(folder) if all.iter().filter(|other| other[0] == own[0]).count() > 1 => format!("{folder}/{}", own[0]),
        _ => own[0].clone(),
    };
    all.iter().take(20).map(name).collect::<Vec<_>>().join(", ")
}

/// What was done, where no turn tells of files: "Changed no files: ran 5 commands and read 1 file".
/// Those of a turn that still runs are told as it ends: until then its steps say so.
fn deeds(messages: &[Message]) -> String {
    let steps: Vec<Message> = messages.iter().filter(|m| matches!(m, Message::Tool { .. }) && !background::is(m)).cloned().collect();
    if steps.is_empty() {
        return "Changed no files".to_owned();
    }
    let did = crate::timeline::summary(&steps).1;
    if steps.iter().any(|m| matches!(m, Message::Tool { name, .. } if Action::of(name) == Action::Edit)) {
        return did;
    }
    let mut letters = did.chars();
    let first = letters.next().map(|c| c.to_lowercase().to_string()).unwrap_or_default();
    format!("Changed no files: {first}{}", letters.as_str())
}

impl App {
    /// What a thread needs from the user, that its strips and lists tell in their own ways.
    fn need_of(&self, thread: &Thread) -> Option<Need> {
        if let Some(ask) = self.approval_ask(&thread.id) {
            let others = self.asks.get(&thread.id).map_or(0, |asks| asks.iter().filter(|a| a.kind != AskKind::Questions).count() - 1);
            let what = if ask.kind == AskKind::App { &ask.tool } else { &ask.detail };
            return Some(Need::Leave(ask.kind, unseen::line(what, LINE), others));
        }
        if let Some((ask, _)) = self.question_of(&thread.id) {
            let first = ask.questions.first().map(|q| unseen::line(&q.question, LINE)).unwrap_or_default();
            return Some(Need::Answer(first, ask.questions.len().saturating_sub(1)));
        }
        if let Some(plan) = self.plan_waiting(thread) {
            return Some(Need::Plan(polaris_core::plan::title(&plan.markdown).unwrap_or_default()));
        }
        if self.running.contains_key(&thread.id) || self.awaits(&thread.id) {
            return None;
        }
        if thread.queue_held && !thread.queued.is_empty() {
            return Some(Need::Resume(thread.queued.len()));
        }
        match thread.ended_on() {
            // One that goes on by itself does not wait for the user.
            Some(Message::Error { .. }) if thread.resume_at.is_some() => None,
            Some(Message::Error { text }) => Some(Need::Again(is_limit_error(text))),
            Some(Message::Assistant { text, .. }) => gone::question(text).map(|asks| Need::Answer(unseen::line(asks, LINE), 0)),
            _ => None,
        }
    }

    /// The card of a thread that is opened, if there is something to tell: a turn ended in it out
    /// of sight, or it has come to need the user, and it is more than a reply to read.
    fn card_of(&self, thread: &Thread) -> Option<Card> {
        let (from, upto) = (gone::from(&thread.messages, thread.seen), thread.messages.len());
        let need = self.need_of(thread);
        if from == upto || !(thread.unread || need.is_some()) {
            return None;
        }
        let new = &thread.messages[from..];
        let told = need.is_some() || new.iter().any(|m| matches!(m, Message::Tool { .. } | Message::Error { .. }) || matches!(m, Message::Changes { files } if !files.is_empty()));
        told.then_some(Card { from, upto, need })
    }

    /// The thread is on screen now, with the agents that share it: what is new in each is told
    /// when it is shown.
    pub(crate) fn catch_up(&mut self, lead: &str) {
        let crew: Vec<String> = self.store.state.crew(lead).iter().map(|th| th.id.clone()).collect();
        // Another thread beside this one keeps its own.
        let (state, sight) = (&self.store.state, self.sight());
        self.gone.retain(|id, _| sight.iter().any(|shown| state.lead_of(shown) == state.lead_of(id)));
        for id in crew {
            if let Some(card) = self.thread(&id).and_then(|th| self.card_of(th)) {
                self.gone.insert(id, card);
            }
        }
    }

    /// The user leaves a thread: they have seen what is in it.
    pub(crate) fn seen_so_far(&mut self, id: &str) {
        if let Some(th) = self.store.thread_mut(id) {
            let all = Some(th.messages.len());
            if th.seen != all {
                (th.seen, self.save_soon) = (all, true);
            }
        }
    }

    /// A card goes when its thread is left, when something is said there, and when the user has
    /// done what the thread needed.
    pub(crate) fn gone_sync(&mut self) {
        if self.gone.is_empty() {
            return;
        }
        if self.page != Page::Chat {
            return self.gone.clear();
        }
        let over = |id: &String, card: &Card| {
            let Some(th) = self.thread(id) else { return true };
            let said = th.messages.get(card.upto..).is_none_or(|new| new.iter().any(|m| matches!(m, Message::User { .. })));
            said || (card.need.is_some() && self.need_of(th) != card.need)
        };
        let over: Vec<String> = self.gone.iter().filter(|(id, card)| over(id, card)).map(|(id, _)| id.clone()).collect();
        over.iter().for_each(|id| drop(self.gone.remove(id)));
    }

    /// The card, as the first of the strips on the composer's top edge.
    pub(crate) fn gone_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        let card = self.gone.get(&thread.id)?;
        let gone = gone::since(&thread.messages, card.from);
        let (muted, size) = (t.muted_foreground, t.s(12.0));
        let line = |name: &'static str, ink: Color, words: iced::widget::Row<'a, Msg>| {
            let row = row![container(icon(name, size, ink)).center_x(t.s(28.0)), words.spacing(6).align_y(Alignment::Center)].spacing(4).align_y(Alignment::Center);
            container(row).center_y(t.s(22.0)).width(Length::Fill)
        };
        let whole = |words: String, ink: Color| row![fit(words, size).color(ink).width(Length::Fill)];

        let mut head = row![container(icon("history", size, muted)).center_x(t.s(28.0)), text("While you were gone").size(size).font(uifont::medium()).color(t.foreground).wrapping(Wrapping::None)]
            .spacing(4)
            .align_y(Alignment::Center);
        if let Some(worked) = worked(&gone) {
            head = head.push(text("·").size(size).color(fade(muted, 0.4))).push(fit(worked, size).color(muted).width(Length::Fill));
        } else {
            head = head.push(space::horizontal());
        }
        head = head.push(IconBtn::new("x").small().on(Msg::GoneClose(thread.id.clone())).el(t, "Dismiss", None, Position::Top));
        // The pet stands on this edge, at its right end: the button keeps clear of its feet.
        head = head.push(space().width(if self.pet_perches() { t.s(58.0) } else { 0.0 }));

        let changed: El<'a> = if gone.files.is_empty() {
            line("file-diff", muted, whole(deeds(&thread.messages[card.from.min(thread.messages.len())..]), muted)).into()
        } else {
            let (added, removed) = gone.files.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
            let n = gone.files.len();
            let count = text(format!("Changed {n} {}", if n == 1 { "file" } else { "files" })).size(size).color(t.foreground).wrapping(Wrapping::None);
            let words = row![count, stats(t, added, removed), fit(names(&gone.files), size).color(muted).width(Length::Fill)];
            // All of several turns is what the branch has changed.
            let show = Msg::Diff(DiffMsg::Show(gone.turn.map_or(Scope::Changes, Scope::Turn), None));
            ui::tip(t, quiet(line("file-diff", muted, words), show, fade(t.accent, 0.6), 6.0), "Open the diff", None, Position::Top)
        };
        let failed = match (trouble(thread), failed_words(&thread.messages, &gone.failed)) {
            (Some((name, words)), _) => line(name, t.error_text, whole(words, t.error_text)),
            (None, Some(words)) => line("circle-alert", t.warning_text, whole(words, t.foreground)),
            (None, None) => line("circle-check", muted, whole("Nothing failed".to_owned(), muted)),
        };
        let needs = match self.need_of(thread) {
            Some(need) => {
                let (name, ink) = need.face(t);
                line(name, ink, whole(need.words(), t.foreground))
            }
            None if self.running.contains_key(&thread.id) => line("circle-dashed", muted, whole("Still at work, needs nothing from you".to_owned(), muted)),
            None if self.awaits(&thread.id) => line("circle-dashed", muted, whole("Goes on by itself, needs nothing from you".to_owned(), muted)),
            None => line("circle-check", muted, whole("Needs nothing from you".to_owned(), muted)),
        };
        Some(crate::chat::banner_sheet(t, iced::widget::column![container(head).center_y(t.s(28.0)), changed, failed, needs].into()))
    }
}

/// "3 turns, 12m of work"
fn worked(gone: &Gone) -> Option<String> {
    let took = crate::chat::duration(gone.secs);
    match gone.turns {
        0 => None,
        1 => Some(format!("worked for {took}")),
        n => Some(format!("{n} turns, worked for {took}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use polaris_core::model::{ProviderKind, Queued};
    use polaris_core::provider::{AgentEvent, Ask, Question};

    fn step(name: &str, summary: &str, output: Option<&str>, is_error: bool) -> Message {
        Message::Tool { id: "t".into(), name: name.into(), summary: summary.into(), output: output.map(str::to_owned), is_error }
    }

    #[test]
    fn files_go_by_their_names() {
        let named = |paths: &[&str]| names(&paths.iter().map(|path| FileChange { path: (*path).into(), added: 1, removed: 0 }).collect::<Vec<_>>());
        assert_eq!(named(&["src/queue.ts", "README.md"]), "queue.ts, README.md");
        assert_eq!(named(&["a/mod.rs", "src\\b\\mod.rs", "mod.rs", "a/other.rs"]), "a/mod.rs, b/mod.rs, mod.rs, other.rs");
    }

    #[test]
    fn what_failed_is_told_in_a_line() {
        let steps = [step("Bash", "npm test\n  -- sync", Some("2 failed"), true), step("Edit", "src/a.ts", Some("not found"), true), step("Task", "Look around", Some("gone"), true), step("Bash", "", Some("?"), true)];
        assert_eq!(failed_words(&steps, &[]), None);
        assert_eq!(failed_words(&steps, &[0]).unwrap(), "“npm test -- sync” failed");
        assert_eq!(failed_words(&steps, &[0, 1]).unwrap(), "2 steps failed, the last one: Could not change src/a.ts");
        assert_eq!(failed_words(&steps, &[2]).unwrap(), "Task failed: Look around");
        assert_eq!(failed_words(&steps, &[3]).unwrap(), "Bash failed");
        // What woke the agent is a sentence already.
        let report = background::Report { kind: background::Kind::Command, about: "Build".into(), outcome: background::Outcome::Failed, code: Some(2) };
        let woke = [background::notice(&[], &[report], 9)];
        assert_eq!(failed_words(&woke, &[0]).unwrap(), "Command “Build” failed (exit 2)".replace(['“', '”'], "\""));
    }

    #[test]
    fn work_without_changed_files_is_told_by_its_steps() {
        assert_eq!(deeds(&[]), "Changed no files");
        assert_eq!(deeds(&[step("Bash", "ls", Some(""), false), step("Read", "a.ts", Some(""), false)]), "Changed no files: ran 1 command and read 1 file");
        // The files of a turn are known when it is over: until then its steps tell of them.
        assert_eq!(deeds(&[step("Edit", "a.ts", Some(""), false), step("Edit", "b.ts", Some(""), false)]), "Changed 2 files");
    }

    #[test]
    fn what_it_needs_is_told_in_a_line() {
        let leave = |kind, what: &str, others| Need::Leave(kind, what.into(), others).words();
        assert_eq!(leave(AskKind::Command, "npm publish", 0), "Needs your approval to run: npm publish");
        assert_eq!(leave(AskKind::FileChange, "src/a.ts", 2), "Needs your approval to change: src/a.ts (and 2 more)");
        assert_eq!(leave(AskKind::App, "", 0), "Needs your approval");
        assert_eq!(Need::Answer("Which one?".into(), 1).words(), "Asks: Which one? (and 1 more)");
        assert_eq!(Need::Plan("Sync".into()).words(), "Its plan waits for your word: Sync");
        assert_eq!((Need::Resume(1).words(), Need::Resume(2).words()), ("Your queued message waits until you resume it".into(), "Your 2 queued messages wait until you resume them".into()));
    }

    #[test]
    fn a_card_comes_with_news_and_goes_with_the_user() {
        crate::alone::run("gone::tests::in_the_app");
    }

    #[ignore = "a_card_comes_with_news_and_goes_with_the_user runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let other = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        let events = |app: &mut App, prompt: Option<&str>, events: Vec<AgentEvent>| {
            if let Some(prompt) = prompt {
                drop(app.start_turn(id.clone(), prompt.into(), vec![]));
            }
            for event in events {
                let turn = (1..99).find(|turn| app.turns.current(&id, *turn)).expect("it runs");
                drop(app.update(Msg::Agent(id.clone(), turn, event)));
            }
        };
        let ran = |id: &str, command: &str, is_error: bool| {
            [AgentEvent::ToolUse { id: id.into(), name: "Bash".into(), summary: command.into() }, AgentEvent::ToolResult { id: id.into(), output: "said".into(), is_error }]
        };
        let said = |text: &str| AgentEvent::Text(text.into());
        let open = |app: &mut App, id: &String| drop(app.update(Msg::SelectThread(id.clone())));
        let need = |app: &App| app.gone.get(&id).map(|card| card.need.clone());

        // Work that is watched makes no card, and neither does coming back to it.
        open(&mut app, &id);
        events(&mut app, Some("test it"), ran("a", "npm test", true).into());
        events(&mut app, None, vec![said("It fails."), AgentEvent::Done]);
        open(&mut app, &other);
        open(&mut app, &id);
        assert!(app.gone.is_empty());

        // Out of sight a turn ends: its card tells what is new, not what was seen.
        events(&mut app, Some("mend it"), vec![]);
        open(&mut app, &other);
        let begun = app.thread(&id).unwrap().messages.len();
        events(&mut app, None, [ran("b", "make", true), ran("c", "make", false), ran("d", "make lint", true)].concat());
        events(&mut app, None, vec![said("Done. Shall I tidy up, too?"), AgentEvent::Done]);
        assert!(app.gone.is_empty(), "it is not on screen");
        open(&mut app, &id);
        assert_eq!(need(&app), Some(Some(Need::Answer("Shall I tidy up, too?".into(), 0))));
        let card = app.gone[&id].clone();
        assert_eq!(card.from, begun);
        let thread = app.thread(&id).unwrap();
        let gone = gone::since(&thread.messages, card.from);
        assert_eq!(failed_words(&thread.messages, &gone.failed).unwrap(), "“make lint” failed");
        // Away and back: that was told.
        drop(app.update(Msg::GoHome));
        assert!(app.gone.is_empty());
        open(&mut app, &id);
        assert!(app.gone.is_empty());

        // It goes when the user puts it away, and when they say something.
        for last in [|id: &String| Msg::GoneClose(id.clone()), |_: &String| Msg::Send] {
            open(&mut app, &other);
            events(&mut app, Some("again"), ran("e", "make", false).into());
            events(&mut app, None, vec![said("Done."), AgentEvent::Done]);
            open(&mut app, &id);
            assert_eq!(need(&app), Some(None), "it needs nothing");
            app.editor = iced::widget::text_editor::Content::with_text("thanks");
            drop(app.update(last(&id)));
            assert!(app.gone.is_empty());
        }

        // A reply alone is there to be read: that to the "thanks".
        open(&mut app, &other);
        events(&mut app, None, vec![said("Any time."), AgentEvent::Done]);
        assert!(app.thread(&id).unwrap().unread);
        open(&mut app, &id);
        assert!(app.gone.is_empty());

        // Questions that came meanwhile make one, also in the middle of a turn, until they are answered.
        open(&mut app, &other);
        let asks = || AgentEvent::ToolUse { id: "q".into(), name: "AskUserQuestion".into(), summary: "Which one?".into() };
        let ask = Ask { id: "q".into(), kind: AskKind::Questions, questions: vec![Question { question: "Which one?".into(), ..Default::default() }], ..Default::default() };
        events(&mut app, Some("pick one"), vec![asks(), AgentEvent::Ask(ask)]);
        open(&mut app, &id);
        assert_eq!(need(&app), Some(Some(Need::Answer("Which one?".into(), 0))));
        events(&mut app, None, vec![AgentEvent::AskGone("q".into())]);
        assert!(app.gone.is_empty());
        // It is at work, and needs nobody: nothing to tell yet.
        open(&mut app, &other);
        events(&mut app, None, ran("f", "make", false).into());
        open(&mut app, &id);
        assert!(app.gone.is_empty());
        events(&mut app, None, vec![AgentEvent::Done]);

        // What was queued waits after a turn that failed.
        let queued = Queued { text: "then this".into(), ..Default::default() };
        let thread = app.store.thread_mut(&id).unwrap();
        (thread.queued, thread.queue_held) = (vec![queued], true);
        assert_eq!(app.need_of(app.thread(&id).unwrap()), Some(Need::Resume(1)));
        app.store.thread_mut(&id).unwrap().queued.clear();
        app.store.thread_mut(&id).unwrap().messages.push(Message::Error { text: "Usage limit reached".into() });
        assert_eq!(app.need_of(app.thread(&id).unwrap()), Some(Need::Again(true)));
        app.store.thread_mut(&id).unwrap().resume_at = Some(polaris_core::model::now_secs() + 60);
        assert_eq!(app.need_of(app.thread(&id).unwrap()), None, "it goes on by itself");
        app.store.thread_mut(&id).unwrap().resume_at = None;
    }
}
