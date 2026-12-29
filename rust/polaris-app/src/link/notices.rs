//! Notifications on phones, for when an agent is done or needs the user and nobody looks at
//! Polaris, here or there. What goes out, and to which devices, is up to `polaris-link`
//! (`Host::notify`).

use super::*;
use crate::notes::Tone;
use polaris_core::notify::News;
use polaris_link::push::{Reply, Service, What};

/// Somebody who has not touched the computer for so long is not there.
const AWAY: Duration = Duration::from_secs(120);

/// What came while the user was here is held back: they see it. If they had just left it goes out
/// after all.
#[derive(Default)]
pub struct Notices {
    /// When Polaris was last touched, for systems that do not tell when the computer was.
    touched: Option<Instant>,
    /// The latest news of a thread, and since when.
    held: Vec<(String, News, Instant)>,
    /// Why the last one did not go out.
    pub trouble: Option<String>,
}

impl Notices {
    /// The user does something in Polaris.
    pub fn touch(&mut self) {
        self.touched = Some(Instant::now());
    }

    fn last_touch(&self, now: Instant) -> Option<Instant> {
        polaris_core::platform::idle().and_then(|idle| now.checked_sub(idle)).or(self.touched)
    }

    /// Whether phones are told right away. `seen`: whoever is here sees it, as Polaris is in front
    /// or the system shows a notification.
    fn now(&mut self, thread: &str, news: News, seen: bool, last: Option<Instant>, now: Instant) -> bool {
        self.held.retain(|(held, ..)| held != thread);
        let here = seen && last.is_some_and(|at| now.duration_since(at) < AWAY);
        if here {
            self.held.push((thread.to_owned(), news, now));
        }
        !here
    }

    /// The news whose user had left when it came.
    fn missed(&mut self, last: Option<Instant>, now: Instant) -> Vec<(String, News)> {
        self.held.retain(|(.., since)| last.is_none_or(|at| at <= *since));
        if last.is_some_and(|at| now.duration_since(at) < AWAY) {
            return vec![];
        }
        self.held.drain(..).map(|(thread, news, _)| (thread, news)).collect()
    }
}

fn what(news: News) -> What {
    match news {
        News::Approval => What::Approval,
        News::Input => What::Question,
        News::Completed => What::Done,
        News::Failed | News::Limited => What::Failed,
    }
}

/// "Star's iPhone, iPad and Work phone".
fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// The devices that a notification went to, or why it did not get to one.
fn went(told: Result<Vec<(String, Reply)>, String>) -> Result<Vec<String>, String> {
    let (sent, not): (Vec<_>, Vec<_>) = told?.into_iter().partition(|(_, reply)| *reply == Reply::Sent);
    match not.first() {
        None => Ok(sent.into_iter().map(|(name, _)| name).collect()),
        Some((name, Reply::Gone)) => Err(format!("Apple does not know Polaris on {name} any more. Open it there once.")),
        Some(_) => Err("The push service could not send it. Its log says why.".into()),
    }
}

impl App {
    /// A thread has news. Phones that want to know are told, unless the user sees it here.
    pub fn link_notify(&mut self, thread_id: &str, news: News) -> Task<Msg> {
        if self.link.host.is_none() || self.link_thread(thread_id).is_none() {
            return Task::none();
        }
        let (now, seen) = (Instant::now(), self.focused || self.settings().notification_mode.alerts());
        let last = self.link.notices.last_touch(now);
        if self.link.notices.now(thread_id, news, seen, last, now) { self.link_send(what(news)) } else { Task::none() }
    }

    /// Tells phones what was held back, if nobody was here to see it.
    pub fn link_missed(&mut self) -> Task<Msg> {
        if self.link.notices.held.is_empty() {
            return Task::none();
        }
        let now = Instant::now();
        let last = self.link.notices.last_touch(now);
        let missed = self.link.notices.missed(last, now);
        // Who looks at a device sees it there.
        if !self.link.online.is_empty() {
            return Task::none();
        }
        // An agent that waits no more was answered.
        let still = |(thread, news): &(String, News)| !matches!(news, News::Approval | News::Input) || self.waits_for(thread).is_some();
        Task::batch(missed.into_iter().filter(still).map(|(_, news)| self.link_send(what(news))).collect::<Vec<_>>())
    }

    pub(super) fn link_send(&self, what: What) -> Task<Msg> {
        let Some(host) = &self.link.host else { return Task::none() };
        let test = what == What::Test;
        Task::perform(host.notify(what, test), move |told| Msg::Link(LinkMsg::Told(test, told.map_err(|e| format!("{e:#}")))))
    }

    /// What came of a notification. `test`: the user waits to hear it.
    pub(super) fn link_told(&mut self, test: bool, told: Result<Vec<(String, Reply)>, String>) {
        let went = went(told);
        self.link.notices.trouble = went.as_ref().err().cloned();
        if !test {
            return;
        }
        match went {
            Ok(names) if names.is_empty() => self.say(Tone::Info, "No device wants notifications yet", "Turn them on in Polaris on your phone, under Settings."),
            Ok(names) => self.say(Tone::Good, "Notification sent", format!("Apple brings it to {}.", list(&names))),
            Err(why) => self.failed("Could not send the notification", why),
        }
    }

    pub(super) fn link_push(&mut self, service: Option<Service>) {
        let Some(host) = &self.link.host else { return };
        match host.set_push(service) {
            Ok(()) => (self.link.form, self.link.notices.trouble) = (None, None),
            Err(e) => self.failed("Could not save the push service", e),
        }
    }

    /// The row about notifications in "Your devices".
    pub(super) fn s_push(&self, t: Tokens, host: &Host) -> El<'_> {
        if let Some(form) = self.link.form.as_ref().filter(|f| f.of == Server::Push) {
            let about = "Its address, and the public key its log starts with. The service has to know this computer's key, too.";
            let key = copy_button(t, "Copy this computer's key", host.place().id, self.copied.as_deref());
            return server_form(t, form, "Notifications", about, ["relay.example.com:47812", "Public key"], Some(key));
        }
        let edit = |label| small_button(t, label, Msg::Link(LinkMsg::Form(Some(Server::Push))), false);
        let Some(service) = host.push() else {
            let about = "On your phone, when an agent is done or needs you while you are not here. They go through a small service on a server of yours, which hears nothing of your code or threads.";
            return setting_row(t, "Notifications", about, edit("Set up"));
        };
        let names: Vec<String> = host.devices().into_iter().filter(|d| d.phone.is_some()).map(|d| d.name).collect();
        let about = push_line(&service, &names, self.link.notices.trouble.as_deref());
        let controls = row![small_button(t, "Test", Msg::Link(LinkMsg::Test), false), edit("Change"), small_button(t, "Remove", Msg::Link(LinkMsg::Drop(Server::Push)), true)].spacing(8);
        setting_row(t, "Notifications", &about, controls.into())
    }
}

/// How notifications stand, in a line or two.
fn push_line(service: &Service, names: &[String], trouble: Option<&str>) -> String {
    match (trouble, names) {
        (Some(why), _) => format!("The last one did not go out. {why}"),
        (None, []) => format!("Through {}. No device wants them yet: turn them on in Polaris on your phone, under Settings.", service.at),
        (None, names) => format!("On {} while you are not here, through {}.", list(names), service.at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEC: Duration = Duration::from_secs(1);

    #[test]
    fn phones_are_told_when_nobody_is_here() {
        let mut n = Notices::default();
        let start = Instant::now();
        let at = |secs: u32| start + SEC * secs;
        assert!(n.now("a", News::Completed, true, None, start), "nobody was here since the start");
        assert!(n.now("a", News::Completed, true, Some(start), at(120)), "they left");
        assert!(n.now("a", News::Completed, false, Some(start), at(1)), "they are at work with something else, and nothing tells them");
        assert!(n.missed(Some(start), at(500)).is_empty());

        // They are here, and stay: it is no news later.
        assert!(!n.now("a", News::Completed, true, Some(start), at(119)));
        assert!(n.missed(Some(start), at(119)).is_empty());
        assert!(n.missed(Some(at(121)), at(122)).is_empty());
        assert!(n.missed(Some(at(121)), at(900)).is_empty());

        // They started two agents and left.
        assert!(!n.now("a", News::Approval, true, Some(at(1000)), at(1010)));
        assert!(!n.now("b", News::Completed, true, Some(at(1000)), at(1020)));
        assert!(!n.now("a", News::Input, true, Some(at(1000)), at(1030)), "only the latest of a thread counts");
        assert!(n.missed(Some(at(1000)), at(1119)).is_empty());
        assert_eq!(n.missed(Some(at(1000)), at(1120)), [("b".to_owned(), News::Completed), ("a".to_owned(), News::Input)]);
        assert!(n.missed(Some(at(1000)), at(1125)).is_empty(), "once");
    }

    #[test]
    fn the_row_says_how_it_stands() {
        let service = Service { at: "relay.example.com:47812".into(), key: "k".into() };
        let names = ["Star's iPhone", "iPad", "Work phone"].map(String::from);
        assert!(push_line(&service, &[], None).contains("No device wants them yet"));
        assert_eq!(push_line(&service, &names[..1], None), "On Star's iPhone while you are not here, through relay.example.com:47812.");
        assert!(push_line(&service, &names, None).starts_with("On Star's iPhone, iPad and Work phone while"));
        assert_eq!(push_line(&service, &names, Some("Why.")), "The last one did not go out. Why.");
    }

    #[test]
    fn what_came_of_it_is_told_in_words() {
        let to = |replies: &[(&str, Reply)]| went(Ok(replies.iter().map(|(name, r)| ((*name).to_owned(), *r)).collect()));
        assert_eq!(to(&[]), Ok(vec![]));
        assert_eq!(to(&[("a", Reply::Sent), ("b", Reply::Sent)]), Ok(vec!["a".into(), "b".into()]));
        assert!(to(&[("a", Reply::Sent), ("b", Reply::Gone)]).unwrap_err().contains("Polaris on b"));
        assert!(to(&[("a", Reply::Failed)]).unwrap_err().contains("log"));
        assert_eq!(went(Err("Why.".into())), Err("Why.".into()));
    }
}
