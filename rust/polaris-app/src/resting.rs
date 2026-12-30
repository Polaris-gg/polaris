//! Agents at rest: their turn is over, and their program stays, because something they started
//! goes on (`polaris_core::background`). The thread reads as after any turn, with a strip over
//! the composer that names what goes on and stops it (`ChatView.tsx` in the Electron app). The
//! next prompt goes to the program that is there. When some of that work ends, the agent goes on
//! by itself, in a turn that begins with a line about it.

use crate::app::*;
use crate::fit::fit;
use crate::notes::Tone;
use crate::theme::Tokens;
use crate::turn_files::last_sent;
use crate::view::El;
use crate::{ui, uifont};
use iced::widget::{container, row, space, text};
use iced::{Alignment, Color, Length, Task};
use polaris_core::background::{self, Kind, Report, Work};
use polaris_core::lineage::Who;
use polaris_core::model::*;
use polaris_core::notify::News;
use polaris_core::provider::{self, AgentEvent, GateKey, Prompt, Setting};
use std::path::PathBuf;
use std::time::Instant;
use tokio::sync::mpsc::UnboundedSender;

/// An agent whose program stays after its turn.
pub(crate) struct Resting {
    /// Its program, and what that says.
    pub handle: iced::task::Handle,
    /// What its last turn ran with.
    pub live: Live,
    /// The agent is not done yet, as it waits for some of its work: that its turn is over was
    /// not told.
    pub untold: bool,
}

/// Where an agent's program works, which cannot change while it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    dir: PathBuf,
    remote: Option<RemoteDir>,
    isolated: bool,
    /// It has Roblox Studio at hand.
    roblox: bool,
}

impl Place {
    /// `project`: as the thread sees it, with the thread's own worktree as its folder.
    pub fn of(project: &Project) -> Place {
        Place { dir: project.path.clone(), remote: project.remote.clone(), isolated: project.isolated, roblox: project.roblox }
    }
}

/// The prompt cannot go: it would end what the agent has going. The user was told.
pub(crate) struct Refused;

/// What was said to steer a turn, and came just after its end, gets a turn of its own: it moves
/// behind the end of that turn, and is the prompt of the next. `false`: there is no such thing.
fn said_late(messages: &mut [Message], now: u64) -> bool {
    let over = messages.iter().rev().take_while(|m| matches!(m, Message::Worked { .. } | Message::Changes { .. })).count();
    let turn = &messages[..messages.len() - over];
    let said = turn.iter().rev().take_while(|m| matches!(m, Message::User { steer: true, .. })).count();
    let began = turn.iter().rev().find_map(Message::began);
    let first = turn.len() - said;
    messages[first..].rotate_left(said);
    match messages.get_mut(first + over) {
        // No two turns of a thread begin at the same time (`background::notice`).
        Some(Message::User { at, steer, .. }) if said > 0 => (*at, *steer) = (Some(began.map_or(now, |began| now.max(began + 1))), false),
        _ => return false,
    }
    true
}

impl App {
    /// What a thread's agent has going beside its turn.
    pub(crate) fn works(&self, thread_id: &str) -> &[Work] {
        self.work.get(thread_id).map_or(&[], Vec::as_slice)
    }

    /// The thread's agent is at rest, and goes on by itself when some of its work ends.
    pub(crate) fn awaits(&self, thread_id: &str) -> bool {
        self.resting.contains_key(thread_id) && background::awaited(self.works(thread_id))
    }

    /// The threads whose agents may be changing files: in their turn, or at rest through a
    /// subagent that goes on.
    pub(crate) fn at_work(&self) -> impl Iterator<Item = &String> {
        let through_another = |id: &&String| self.works(id).iter().any(|w| w.kind == Kind::Subagent);
        self.running.keys().chain(self.resting.keys().filter(through_another))
    }

    /// What an agent has going is not as it was. It is kept with the thread, so that the agent can
    /// be told should it get lost.
    pub(crate) fn note_work(&mut self, thread_id: &str, work: Vec<Work>) {
        // The list replaces the one of what was lost, which is told once.
        if let Some(live) = self.live.get_mut(thread_id) {
            live.lost = false;
        }
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.background = background::kept(&work);
            self.save_soon = true;
        }
        if work.is_empty() {
            self.work.remove(thread_id);
        } else {
            self.work.insert(thread_id.to_owned(), work);
        }
    }

    /// The turn is over, and the program stays.
    pub(crate) fn rest(&mut self, thread_id: &str) {
        if let (Some(handle), Some(live)) = (self.running.remove(thread_id), self.live.get(thread_id).cloned()) {
            self.resting.insert(thread_id.to_owned(), Resting { handle, live, untold: false });
        }
        self.finish_turn(thread_id, false);
    }

    /// The agent waits for something it started: that it is done is told when it is.
    pub(crate) fn tells_later(&mut self, thread_id: &str, news: News) -> bool {
        let later = news == News::Completed && self.awaits(thread_id);
        if later && let Some(rest) = self.resting.get_mut(thread_id) {
            rest.untold = true;
        }
        later
    }

    /// Takes in what only an agent at rest says. `Err`: what any agent says, to be taken in as
    /// ever.
    pub(crate) fn at_rest(&mut self, thread_id: &str, ev: AgentEvent) -> Result<Task<Msg>, AgentEvent> {
        if !self.resting.contains_key(thread_id) {
            // Its next prompt went off just as it went on by itself: that is one turn.
            return if matches!(ev, AgentEvent::Wakes(_)) { Ok(Task::none()) } else { Err(ev) };
        }
        match ev {
            AgentEvent::Wakes(reports) => Ok(self.wake(thread_id, &reports)),
            // It has left: there was nothing more to stay for.
            AgentEvent::Done => {
                let untold = self.resting.remove(thread_id).is_some_and(|r| r.untold);
                self.rest_over(thread_id);
                Ok(if untold { self.tell(thread_id, News::Completed) } else { Task::none() })
            }
            AgentEvent::Error(why) => {
                let (name, title) = self.thread(thread_id).map(|t| (t.provider.label(), t.title.clone())).unwrap_or_default();
                self.say(Tone::Error, format!("{name} stopped, and what it had running with it"), format!("{title}: {why}"));
                Ok(Task::none())
            }
            AgentEvent::Rests => Ok(Task::none()),
            ev => Err(ev),
        }
    }

    /// The agent goes on by itself, for what it heard of its work: a turn without a prompt.
    fn wake(&mut self, thread_id: &str, reports: &[Report]) -> Task<Msg> {
        let Some(rest) = self.resting.remove(thread_id) else { return Task::none() };
        self.keep_files_place(thread_id);
        self.markdown_for(thread_id);
        let now = now_secs();
        let Some(t) = self.store.thread_mut(thread_id) else { return Task::none() };
        if !(reports.is_empty() && said_late(&mut t.messages, now)) {
            let line = background::notice(&t.messages, reports, now);
            t.messages.push(line);
        }
        t.updated_at = now;
        let (all, began) = (t.messages.len(), last_sent(&t.messages).unwrap_or(now));
        self.md.entry(thread_id.to_owned()).or_default().resize_with(all, || None);
        self.touch_lead(thread_id, false);
        self.share_folder(thread_id);
        self.note_panel(thread_id);
        self.save_soon = true;
        self.goes_on(thread_id, rest, began, None)
    }

    /// A turn begins in a program that was at rest. `key`: its prompt waits until the folder is
    /// recorded.
    pub(crate) fn goes_on(&mut self, thread_id: &str, rest: Resting, began: u64, key: Option<GateKey>) -> Task<Msg> {
        self.new_steps(thread_id);
        self.live.insert(thread_id.to_owned(), Live { thinking: true, tool: None, since: now_secs(), thought: None, lost: false, ..rest.live });
        self.started.insert(thread_id.to_owned(), Instant::now());
        self.snapshots.remove(thread_id);
        self.companion.start(thread_id);
        self.under_way(thread_id);
        self.running.insert(thread_id.to_owned(), rest.handle);
        self.record(thread_id, began, key)
    }

    /// Ends what a thread's agent has going after its turn, with its program. `false`: nothing
    /// does.
    pub(crate) fn end_rest(&mut self, thread_id: &str) -> bool {
        let Some(rest) = self.resting.remove(thread_id) else { return false };
        rest.handle.abort();
        self.rest_over(thread_id);
        true
    }

    /// The program is gone. What it still had going is lost, and `Thread::background` tells its
    /// agent with the next prompt.
    fn rest_over(&mut self, thread_id: &str) {
        self.work.remove(thread_id);
        self.turns.end(thread_id);
        self.forget_asks(thread_id);
        if let Some(t) = self.store.thread_mut(thread_id) {
            t.subs_stop(now_secs(), &[]);
            self.save_soon = true;
        }
    }

    /// The program that stayed takes the thread's next prompt, if it would run that as a new one
    /// does: the way to it. Any other is ended, but not for a setting while something goes on
    /// (`CommandPolicy.ts` in the Electron app).
    pub(crate) fn stayed(&mut self, thread: &Thread, setup: &Setting, place: &Place) -> Result<Option<UnboundedSender<Prompt>>, Refused> {
        let Some(rest) = self.resting.get(&thread.id) else { return Ok(None) };
        // After "Edit from here" its session is to go on from an earlier point.
        let same = rest.live.who.same(&Who::of(thread)) && thread.back.is_none();
        let set = provider::resets(thread.provider, &rest.live.setup, setup) && rest.live.place == *place;
        if let Some(next) = rest.live.next.as_ref().filter(|next| same && set && !next.is_closed()) {
            return Ok(Some(next.clone()));
        }
        if same && !set && !self.works(&thread.id).is_empty() {
            let what = format!("{} is still running background agents or commands", thread.provider.label());
            self.say(Tone::Warn, what, "This model or setting change would end them. Wait for them to finish, or press Stop, then send the message again.");
            return Err(Refused);
        }
        self.end_rest(&thread.id);
        Ok(None)
    }

    /// Over the composer of a thread whose agent is at rest: what goes on, and how to stop it.
    pub(crate) fn work_banner<'a>(&'a self, t: Tokens, thread: &'a Thread) -> Option<El<'a>> {
        if !self.resting.contains_key(&thread.id) {
            return None;
        }
        let work = self.works(&thread.id);
        let background::Strip { title, items } = background::strip(work)?;
        let size = t.s(12.0);
        // A dev server can run for hours after the agent is done: only what the agent waits for
        // has the dot beat.
        let dot = crate::anim::pulse(t.s(6.0), t.foreground, background::awaited(work) && !self.settings().calm);
        let title = fit(title, size).font(uifont::medium()).color(t.foreground);
        let mut words = row![container(dot).center_x(t.s(28.0))].spacing(4).align_y(Alignment::Center);
        let pages: Vec<Option<String>> = items.iter().map(|(_, name)| Some(thread.sub_named(name.as_ref()?)?.id.clone())).collect();
        if let [None] = pages[..] {
            // It is in the title already.
            words = words.push(title.width(Length::Fill));
        } else {
            words = words.push(title);
            let last = items.len() - 1;
            let mut list = row![].align_y(Alignment::Center);
            for (i, ((about, _), page)) in items.into_iter().zip(pages).enumerate() {
                let line = |ink: Color| fit(about.clone(), size).color(ink);
                list = list.push(match page {
                    Some(id) => {
                        let face = iced::widget::hover(line(t.muted_foreground), line(t.foreground));
                        crate::chat::quiet(face, Msg::OpenSubagent(thread.id.clone(), id), Color::TRANSPARENT, 4.0).into()
                    }
                    None => El::from(line(t.muted_foreground)),
                });
                if i < last {
                    list = list.push(text(", ").size(size).color(t.muted_foreground));
                }
            }
            words = words.push(container(list).width(Length::Fill));
        }
        let stop = ui::btn("Stop").ghost().small().on(Msg::EndWork(thread.id.clone())).el(t);
        // The pet stands on this edge, at its right end: the button keeps clear of its feet.
        let feet = space().width(if self.pet_perches() { t.s(58.0) } else { 0.0 });
        Some(crate::chat::banner_strip(t, words.push(stop).push(feet).into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::Status;
    use polaris_core::background::Outcome;
    use polaris_core::catalog::Access;
    use polaris_core::provider::Prompts;
    use polaris_core::queue::Mode;

    fn says(text: &str, at: u64, steer: bool) -> Message {
        Message::User { text: text.into(), attachments: vec![], at: Some(at), steer }
    }

    /// A talk in short: what was said and done, one word each.
    fn read(messages: &[Message]) -> Vec<String> {
        let word = |m: &Message| match m {
            Message::User { text, steer, .. } => format!("{}{text}", if *steer { "+" } else { "" }),
            Message::Assistant { text, .. } => format!("\"{text}\""),
            Message::Tool { summary, .. } => format!("[{summary}]"),
            Message::Worked { .. } => "worked".into(),
            Message::Changes { .. } => "files".into(),
            other => format!("{other:?}"),
        };
        messages.iter().map(word).collect()
    }

    #[test]
    fn what_was_said_too_late_to_steer_begins_a_turn_of_its_own() {
        let turn = || vec![says("fix it", 10, false), Message::Assistant { text: "Done.".into(), at: None }];
        let over = [Message::Worked { secs: 3, stopped: false }, Message::Changes { files: vec![] }];
        let mut all = turn();
        all.extend([says("the door too", 12, true), says("in red", 13, true)]);
        all.extend(over.clone());
        assert!(said_late(&mut all, 14));
        assert_eq!(read(&all), ["fix it", "\"Done.\"", "worked", "files", "the door too", "+in red"]);
        assert_eq!(last_sent(&all), Some(14));
        // In the very second its turn began: what is kept of a turn goes by when that was.
        let mut quick = turn();
        quick.push(says("the door too", 10, true));
        assert!(said_late(&mut quick, 10));
        assert_eq!(last_sent(&quick), Some(11));
        // Nothing was said after the reply, or nothing was said at all.
        let mut heard = turn();
        heard.insert(1, says("the door too", 12, true));
        heard.extend(over);
        let before = read(&heard);
        assert!(!said_late(&mut heard, 14) && !said_late(&mut [], 14));
        assert_eq!(read(&heard), before);
    }

    #[test]
    fn an_agent_stays_for_what_it_started() {
        crate::alone::run("resting::tests::in_the_app");
    }

    /// The app with one thread of Claude Code's. The test is its program.
    struct Desk {
        app: App,
        id: String,
        /// How many programs were started: events come under that number.
        programs: u64,
    }

    impl Desk {
        fn tell(&mut self, msg: Msg) {
            // What it starts would run in the window's own loop: agents, too.
            drop(self.app.update(msg));
        }

        fn agent(&mut self, event: AgentEvent) {
            self.tell(Msg::Agent(self.id.clone(), self.programs, event));
        }

        /// Sends a prompt, and takes the ends at which the program hears what is said.
        fn start(&mut self, prompt: &str) -> (Prompts, Prompts) {
            drop(self.app.start_turn(self.id.clone(), prompt.into(), vec![]));
            self.programs += 1;
            assert!(self.runs(), "it runs");
            let ((next, prompts), (steer, steers)) = (Prompts::channel(), Prompts::channel());
            self.app.live.get_mut(&self.id).unwrap().next = Some(next);
            self.app.steer_tx.insert(self.id.clone(), steer);
            (prompts, steers)
        }

        /// Sends a message as the composer does.
        fn send(&mut self, text: &str, mode: Mode) -> Sent {
            let id = self.id.clone();
            let (task, sent) = self.app.send_in(&id, &Queued { text: text.into(), ..Default::default() }, mode);
            drop(task);
            sent
        }

        fn runs(&self) -> bool {
            self.app.running.contains_key(&self.id)
        }

        fn rests(&self) -> bool {
            self.app.resting.contains_key(&self.id)
        }

        fn thread(&self) -> &Thread {
            self.app.thread(&self.id).unwrap()
        }

        fn status(&self) -> Option<Status> {
            self.app.status_told(self.thread())
        }
    }

    fn going(kind: Kind, about: &str) -> Work {
        Work { id: "b1".into(), kind, about: about.into(), call: None }
    }

    #[ignore = "an_agent_stays_for_what_it_started runs it, as a process of its own"]
    #[tokio::test(flavor = "multi_thread")]
    async fn in_the_app() {
        let Some(dir) = crate::alone::folder() else { return };
        let work = dir.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let (mut app, _) = App::new();
        let project = app.store.add_project(&work).unwrap();
        let id = app.store.add_thread(&project, ProviderKind::Claude).unwrap();
        // News of a thread are told in the window.
        app.store.state.settings.in_app_notifications = true;
        app.focused = true;
        let mut desk = Desk { app, id, programs: 0 };
        let said = |text: &str| AgentEvent::Text(text.into());
        let server = || AgentEvent::Work(vec![going(Kind::Command, "Dev server")]);
        let build = || AgentEvent::Work(vec![going(Kind::Monitor, "Build")]);

        // Its turn is over, and a dev server goes on. Nobody waits for that: the thread is done.
        let (prompts, _steers) = desk.start("start the server");
        let quiet = desk.app.notes.latest();
        for event in [said("It runs."), server(), AgentEvent::Rests] {
            desk.agent(event);
        }
        assert!(!desk.runs() && desk.rests() && !desk.app.awaits(&desk.id));
        assert_eq!((desk.status(), desk.thread().background.len()), (Some(Status::Done), 1));
        assert!(desk.app.notes.latest() > quiet, "that it is done is told");

        // The next prompt goes to the same program, which waits for the folder to be recorded.
        assert_eq!(desk.send("now build it", Mode::Queue), Sent::Went);
        assert!(desk.runs() && !desk.rests());
        let next = prompts.next().await.unwrap();
        assert_eq!((next.text.as_str(), next.hold.is_some()), ("now build it", true));
        let quiet = desk.app.notes.latest();
        for event in [said("I started the build."), build(), AgentEvent::Rests] {
            desk.agent(event);
        }
        // It will go on by itself: it is not done.
        assert!(desk.rests() && desk.app.awaits(&desk.id));
        assert_eq!((desk.status(), desk.app.notes.latest()), (Some(Status::Waiting), quiet));

        // So it does, in a turn that begins with why.
        let report = Report { kind: Kind::Monitor, about: "Build".into(), outcome: Outcome::Updated, code: None };
        desk.agent(AgentEvent::Wakes(vec![report]));
        assert!(desk.runs() && !desk.rests());
        assert_eq!(desk.status(), Some(Status::Working));
        desk.agent(said("Half of it is built."));
        // What is said now steers that turn, unless it has just come to its end.
        let (tx, steers) = Prompts::channel();
        desk.app.steer_tx.insert(desk.id.clone(), tx);
        assert_eq!(desk.send("only the door", Mode::Steer), Sent::Went);
        assert_eq!(steers.next().await.unwrap().text, "only the door");
        desk.agent(AgentEvent::Rests);
        desk.agent(AgentEvent::Wakes(vec![]));
        desk.agent(said("Only the door, then."));
        let talk = read(&desk.thread().messages).into_iter().filter(|m| m != "files" && m != "worked").collect::<Vec<_>>();
        assert_eq!(
            talk,
            ["start the server", "\"It runs.\"", "now build it", "\"I started the build.\"", "[Monitor \"Build\" reported new output]", "\"Half of it is built.\"", "only the door", "\"Only the door, then.\""]
        );
        assert_eq!(desk.app.md[&desk.id].len(), desk.thread().messages.len(), "each has its place in what is drawn");

        // Another setting would need another program, and end what goes on: the message stays.
        desk.agent(AgentEvent::Rests);
        let (all, effort) = (desk.thread().messages.len(), desk.thread().effort.clone());
        desk.app.store.thread_mut(&desk.id).unwrap().effort = Some("max".into());
        assert_eq!(desk.send("go on", Mode::Queue), Sent::Not);
        assert!(desk.rests() && desk.thread().messages.len() == all);
        assert_eq!(desk.app.notes.title_after(0), Some("Claude Code is still running background agents or commands"));
        desk.app.store.thread_mut(&desk.id).unwrap().effort = effort;

        // The agent is done when what it waited for is, and it says no more.
        let quiet = desk.app.notes.latest();
        desk.agent(AgentEvent::Work(vec![]));
        assert!(desk.app.notes.latest() == quiet && desk.thread().background.is_empty());
        desk.agent(AgentEvent::Done);
        assert!(!desk.rests() && desk.app.notes.latest() > quiet, "told now");
        assert_eq!(desk.status(), Some(Status::Done));

        // "Stop" over the composer ends the program. The next one is told what is lost with it,
        // until it has taken that in.
        for end in [|desk: &mut Desk| desk.tell(Msg::EndWork(desk.id.clone())), |desk: &mut Desk| desk.tell(Msg::Settle(desk.id.clone(), true))] {
            drop(desk.start("start the server"));
            for event in [said("It runs."), server(), AgentEvent::Rests] {
                desk.agent(event);
            }
            end(&mut desk);
            assert!(!desk.rests() && desk.app.works(&desk.id).is_empty() && desk.thread().background.len() == 1);
            desk.agent(said("Too late."));
            assert_eq!(read(&desk.thread().messages).last().unwrap(), "\"It runs.\"");
            drop(desk.start("is it up?"));
            assert!(desk.app.live[&desk.id].lost && desk.thread().background.len() == 1);
            desk.agent(said("No."));
            assert!(!desk.app.live[&desk.id].lost && desk.thread().background.is_empty());
            desk.agent(AgentEvent::Done);
            assert!(!desk.rests() && !desk.runs());
        }

        // A program that has left is not there for the next prompt.
        let (prompts, _steers) = desk.start("start the server");
        for event in [server(), AgentEvent::Rests] {
            desk.agent(event);
        }
        drop(prompts);
        drop(desk.start("is it up?"));
        assert!(desk.app.live[&desk.id].lost && !desk.rests());

        // Nor does one stay for a thread that is gone.
        for event in [said("No."), server(), AgentEvent::Rests] {
            desk.agent(event);
        }
        assert!(desk.rests());
        desk.tell(Msg::DeleteThread(desk.id.clone()));
        assert!(!desk.rests() && desk.app.thread(&desk.id).is_none());

        // Codex takes another setting along: with what steers its turn, and with the next prompt.
        desk.id = desk.app.store.add_thread(&project, ProviderKind::Codex).unwrap();
        let (prompts, steers) = desk.start("start the server");
        let runs_with = |desk: &mut Desk, model: &str| desk.app.store.thread_mut(&desk.id).unwrap().model = Some(model.into());
        let other = |said: &Prompt| said.setting.as_ref().and_then(|s| s.model.clone());
        runs_with(&mut desk, "gpt-small");
        for (text, model) in [("in red", Some("gpt-small")), ("quickly", None)] {
            assert_eq!(desk.send(text, Mode::Steer), Sent::Went);
            let heard = steers.next().await.unwrap();
            assert_eq!((heard.text.as_str(), other(&heard).as_deref()), (text, model));
        }
        for event in [said("It runs."), server(), AgentEvent::Rests] {
            desk.agent(event);
        }
        runs_with(&mut desk, "gpt-large");
        assert_eq!(desk.send("is it up?", Mode::Queue), Sent::Went);
        assert!(desk.runs() && other(&prompts.next().await.unwrap()).as_deref() == Some("gpt-large"));
        assert_eq!(desk.app.live[&desk.id].model.as_deref(), Some("gpt-large"));

        // Not every agent's program can: a turn is stopped, and started again, for what it cannot
        // take along. What is said alone goes into the turn that runs.
        type Change = fn(&mut Thread);
        let none: Change = |_| ();
        let model: Change = |t| t.model = Some("small".into());
        let access: Change = |t| t.access = Access::Supervised;
        desk.app.store.state.settings.plan_mode = true;
        for (agent, change, hears) in [
            (ProviderKind::Grok, none, true),
            (ProviderKind::Grok, model, true),
            (ProviderKind::Grok, access, false),
            (ProviderKind::OpenCode, none, true),
            (ProviderKind::OpenCode, model, true),
            (ProviderKind::OpenCode, access, false),
            (ProviderKind::OpenCode, |t| t.plan_mode = true, false),
            (ProviderKind::Cursor, none, true),
            (ProviderKind::Cursor, model, false),
        ] {
            desk.id = desk.app.store.add_thread(&project, agent).unwrap();
            let (_prompts, steers) = desk.start("build it");
            change(desk.app.store.thread_mut(&desk.id).unwrap());
            assert_eq!(desk.send("in red", Mode::Steer), Sent::Went);
            desk.programs += u64::from(!hears);
            assert_eq!(steers.next().await.is_some(), hears, "{agent:?}");
        }

        // While something goes on, such a change is refused.
        desk.id = desk.app.store.add_thread(&project, ProviderKind::Grok).unwrap();
        let (prompts, _steers) = desk.start("start the server");
        for event in [said("It runs."), server(), AgentEvent::Rests] {
            desk.agent(event);
        }
        for (change, sent) in [(access, Sent::Not), (|t| t.access = Access::Full, Sent::Went)] {
            model(desk.app.store.thread_mut(&desk.id).unwrap());
            change(desk.app.store.thread_mut(&desk.id).unwrap());
            assert_eq!((desk.send("is it up?", Mode::Queue), desk.rests()), (sent, sent == Sent::Not));
        }
        assert_eq!(other(&prompts.next().await.unwrap()).as_deref(), Some("small"));
    }
}
