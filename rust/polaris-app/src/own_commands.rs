//! The commands that the agents have of their own (`polaris_core::commands`) in the app: what is
//! known of them, when an agent is asked for them, and how a message that names one is sent.

use crate::app::*;
use crate::mention::MentionMsg;
use iced::Task;
use polaris_core::attachment::Attachment;
use polaris_core::commands::{self, Book, Command, Form};
use polaris_core::model::{Project, ProviderKind, Thread, now_secs};
use polaris_core::provider::Prompt;
use polaris_core::skills;

/// What is known of them. It is read from the disk when it is first needed.
#[derive(Default)]
pub struct Known(Option<Book>);

impl Known {
    fn book(&mut self) -> &mut Book {
        self.0.get_or_insert_with(Book::load)
    }
}

impl App {
    /// Where the commands of a thread's agent are in the book: under which name, and for which
    /// folder.
    fn command_place(&self, thread: &Thread) -> Option<(String, String)> {
        let project = self.project(&thread.project_id)?;
        let folder = match (&project.remote, &thread.worktree) {
            (Some(at), _) => at.dir.clone(),
            (None, Some(w)) => w.path.to_string_lossy().into_owned(),
            (None, None) => project.path.to_string_lossy().into_owned(),
        };
        Some((commands::agent(thread.provider, thread.model.as_deref(), project.remote.as_ref().map(|at| at.host_id.as_str())), folder))
    }

    /// The commands that a thread's agent has, as far as is known.
    pub(crate) fn own_commands(&mut self, thread_id: &str) -> Vec<Command> {
        let Some((agent, folder)) = self.thread(thread_id).and_then(|t| self.command_place(t)) else { return vec![] };
        self.known_commands.book().of(&agent, &folder).to_vec()
    }

    /// Asks a thread's agent for its commands, unless it was asked a while ago.
    pub(crate) fn ask_commands(&mut self, thread_id: &str) -> Task<Msg> {
        let Some(thread) = self.thread(thread_id) else { return Task::none() };
        let (Some((agent, folder)), Some(project)) = (self.command_place(thread), self.project(&thread.project_id)) else { return Task::none() };
        let provider = thread.provider;
        // An agent reads the settings of the folder it is started in, and these can name programs
        // that it runs. So it is started in a project's folder only if it worked in the project
        // before; otherwise it tells what it has everywhere, as Grok always does.
        let had = |t: &Thread| (t.provider == provider && t.session_id.is_some()) || t.parts.iter().any(|p| p.who.provider == provider) || t.marks.iter().any(|m| m.provider == provider);
        let worked = |t: &Thread| t.project_id == project.id && had(t);
        let there = provider != ProviderKind::Grok && project.remote.is_none() && !project.isolated && self.store.state.threads.iter().any(worked);
        let folder = if there { folder } else { String::new() };
        if !self.known_commands.book().due(&agent, &folder, now_secs()) {
            return Task::none();
        }
        let place = Some(&folder).filter(|f| !f.is_empty()).map(Into::into);
        Task::perform(commands::ask(provider, place), move |told| match told {
            Ok(list) => Msg::Mention(MentionMsg::Told(agent.clone(), folder.clone(), list)),
            // It is not there, or too old to know the question: the list does without.
            Err(_) => Msg::Nothing,
        })
    }

    /// Takes in what an agent told: when it was asked, or when it began to work for a thread.
    pub(crate) fn learn_commands(&mut self, agent: &str, folder: &str, list: Vec<Command>, asked: bool) {
        let book = self.known_commands.book();
        if book.learn(agent, folder, list, asked, now_secs()) {
            // Without the file they are asked for again the next time.
            let _ = book.save();
            self.refill_commands();
        }
    }

    pub(crate) fn thread_told_commands(&mut self, thread_id: &str, list: Vec<Command>) {
        if let Some((agent, folder)) = self.thread(thread_id).and_then(|t| self.command_place(t)) {
            self.learn_commands(&agent, &folder, list, false);
        }
    }
}

impl App {
    /// How `said` has to reach the agent of `thread`: a command of the agent's own is one only in
    /// its place, and so is a skill (the composer writes `$skill` for every agent). `ahead`: the
    /// agent has to know something first.
    pub(crate) fn form_of(&mut self, said: &str, thread: &Thread, project: &Project, ahead: bool) -> Form {
        let names_one = commands::opening(said).is_some() || said.split_whitespace().any(|w| w.starts_with(skills::is_currency));
        if !names_one {
            return Form::Plain;
        }
        // The skills of another machine are not here to be read.
        let known = if project.remote.is_none() && matches!(thread.provider, ProviderKind::Claude | ProviderKind::Pi | ProviderKind::Cursor) {
            crate::mention::skill_names(&skills::list(&skills::Homes::here(), Some(&project.path)), thread.provider)
        } else {
            vec![]
        };
        commands::form(said, thread.provider, &known, &self.own_commands(&thread.id), ahead)
    }

    /// What the user says to a thread's agent while it works.
    pub(crate) fn as_said(&mut self, thread_id: &str, text: &str, attachments: &[Attachment]) -> Option<Prompt> {
        let thread = self.thread(thread_id)?.clone();
        let project = self.project(&thread.project_id)?.clone();
        let form = self.form_of(text, &thread, &project, false);
        let sent = put_together(text.to_owned(), form, "");
        Some(Prompt { text: sent.prompt, command: sent.command, attachments: attachments.to_vec(), ..Default::default() })
    }
}

/// What a turn is started with.
#[derive(Debug, PartialEq, Eq)]
pub struct Sent {
    pub prompt: String,
    /// The command that Claude Code runs behind it.
    pub command: Option<String>,
    /// What was to go ahead of the message was left out.
    pub alone: bool,
}

/// Puts a message together with what its agent has to know `ahead` of it: pieces that each end
/// with a line of their own.
pub fn put_together(said: String, form: Form, ahead: &str) -> Sent {
    match form {
        Form::Plain => Sent { prompt: format!("{ahead}{said}"), command: None, alone: false },
        Form::Said(words) => Sent { prompt: format!("{ahead}{words}"), command: None, alone: false },
        Form::Last(before, command) if before.is_empty() => Sent { prompt: ahead.trim_end_matches("---\n").trim_end().to_owned(), command: Some(command), alone: false },
        Form::Last(before, command) => Sent { prompt: format!("{ahead}{before}"), command: Some(command), alone: false },
        Form::First(message) => Sent { prompt: message, command: None, alone: true },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_goes_ahead_keeps_no_command_from_being_one() {
        let sent = |form: Form, ahead: &str| put_together("fix it".into(), form, ahead);
        let is = |prompt: &str, command: Option<&str>, alone: bool| Sent { prompt: prompt.into(), command: command.map(str::to_owned), alone };
        assert_eq!(sent(Form::Plain, ""), is("fix it", None, false));
        assert_eq!(sent(Form::Plain, "The talk so far.\n---\n"), is("The talk so far.\n---\nfix it", None, false));
        // Behind it, for the agent that runs a command there.
        let review = |before: &str| Form::Last(before.into(), "/review it".into());
        assert_eq!(sent(review(""), "The talk so far.\n---\n"), is("The talk so far.", Some("/review it"), false));
        assert_eq!(sent(review("First this,"), "The talk so far.\n---\n"), is("The talk so far.\n---\nFirst this,", Some("/review it"), false));
        assert_eq!(sent(review(""), ""), is("", Some("/review it"), false));
        // Without it, for the others: they are told with the next message.
        assert_eq!(sent(Form::First("/init".into()), "The talk so far.\n---\n"), is("/init", None, true));
    }
}
