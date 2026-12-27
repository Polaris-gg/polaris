//! Telling the user what happened in a thread they are not looking at (the Electron app's
//! `ThreadNotificationCoordinator.tsx`): what is worth telling, in what words, and where it
//! goes: a sound, a note inside the window, or the system's own notification.

use crate::queue::Ended;
use serde::{Deserialize, Serialize};

/// How threads tell of themselves (the Electron app's `notificationMode`): off until asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    Off,
    Notifications,
    Sound,
    NotificationsAndSound,
}

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Off, Mode::Notifications, Mode::Sound, Mode::NotificationsAndSound];

    pub fn is_off(&self) -> bool {
        *self == Mode::Off
    }

    /// The system shows a notification while the window is out of sight.
    pub fn alerts(self) -> bool {
        matches!(self, Mode::Notifications | Mode::NotificationsAndSound)
    }

    pub fn sounds(self) -> bool {
        matches!(self, Mode::Sound | Mode::NotificationsAndSound)
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Mode::Off => "Off",
            Mode::Notifications => "Notifications only",
            Mode::Sound => "Sound only",
            Mode::NotificationsAndSound => "Notifications with sound",
        })
    }
}

/// What happened in a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum News {
    /// Its turn ended well and nothing is queued behind it.
    Completed,
    /// Its agent waits for leave to go on.
    Approval,
    /// Its agent has questions.
    Input,
    Failed,
    /// The usage limit cut its turn short.
    Limited,
}

/// The two sounds of the Electron app: one for a turn that is done, one for everything that
/// needs the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Completion,
    Input,
}

impl News {
    /// The notification's title; the thread's own title is the line under it.
    pub fn title(self) -> &'static str {
        match self {
            News::Completed => "Thread completed",
            News::Approval => "Approval needed",
            News::Input => "Input needed",
            News::Failed => "Thread failed",
            News::Limited => "Usage limit reached",
        }
    }

    pub fn sound(self) -> Sound {
        if self == News::Completed { Sound::Completion } else { Sound::Input }
    }
}

/// Where a piece of news goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub sound: bool,
    /// A note inside the window, with a button that opens the thread.
    pub note: bool,
    /// The system's notification, and the taskbar's or the dock's call for attention.
    pub system: bool,
}

/// `focused`: the window has the keyboard. `open`: the thread is the one on screen. A sound
/// plays whenever sounds are on; a note shows for another thread while the window is in use;
/// the system tells only while the window is not.
pub fn route(mode: Mode, in_app: bool, focused: bool, open: bool) -> Route {
    let note = in_app && focused && !open;
    Route { sound: mode.sounds(), note, system: !note && mode.alerts() && !focused }
}

/// The news in what a thread's agent waits for, when that changed: it is told once, and again
/// only after it went away or became something else.
pub fn waits_news(prior: Option<News>, now: Option<News>) -> Option<News> {
    now.filter(|now| prior != Some(*now))
}

/// The news in a turn's end. `goes_on`: a queued message starts the next turn right away, so
/// the thread is not done yet. `limit`: the error that ended it tells of a usage limit. A turn
/// stopped by hand is no news to the one who stopped it.
pub fn ended_news(how: Ended, goes_on: bool, limit: bool) -> Option<News> {
    match how {
        Ended::Done if !goes_on => Some(News::Completed),
        Ended::Done | Ended::Stopped => None,
        Ended::Failed if limit => Some(News::Limited),
        Ended::Failed => Some(News::Failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_modes_are_the_electron_apps() {
        let words: Vec<String> = Mode::ALL.iter().map(Mode::to_string).collect();
        assert_eq!(words, ["Off", "Notifications only", "Sound only", "Notifications with sound"]);
        let kept: Vec<String> = Mode::ALL.iter().map(|m| serde_json::to_string(m).unwrap()).collect();
        assert_eq!(kept, ["\"off\"", "\"notifications\"", "\"sound\"", "\"notifications-and-sound\""]);
        assert_eq!(Mode::default(), Mode::Off);
        assert_eq!(Mode::ALL.map(Mode::alerts), [false, true, false, true]);
        assert_eq!(Mode::ALL.map(Mode::sounds), [false, false, true, true]);
    }

    #[test]
    fn news_has_its_words_and_its_sound() {
        let all = [News::Completed, News::Approval, News::Input, News::Failed, News::Limited];
        assert_eq!(all.map(News::title), ["Thread completed", "Approval needed", "Input needed", "Thread failed", "Usage limit reached"]);
        assert_eq!(all.map(News::sound), [Sound::Completion, Sound::Input, Sound::Input, Sound::Input, Sound::Input]);
    }

    #[test]
    fn news_goes_where_the_user_is() {
        let both = Mode::NotificationsAndSound;
        // Away from the window: the system tells, whatever thread is open in it.
        assert_eq!(route(both, true, false, true), Route { sound: true, note: false, system: true });
        assert_eq!(route(Mode::Notifications, false, false, false), Route { sound: false, note: false, system: true });
        // At the window, another thread: a note, when notes are on; never the system.
        assert_eq!(route(both, true, true, false), Route { sound: true, note: true, system: false });
        assert_eq!(route(both, false, true, false), Route { sound: true, note: false, system: false });
        // At the window, looking at the thread: nothing to show; the sound still plays.
        assert_eq!(route(both, true, true, true), Route { sound: true, note: false, system: false });
        // Notes work with the mode off, and nothing else does then.
        assert_eq!(route(Mode::Off, true, true, false), Route { sound: false, note: true, system: false });
        assert_eq!(route(Mode::Off, true, false, false), Route::default());
        assert_eq!(route(Mode::Sound, false, false, false), Route { sound: true, note: false, system: false });
    }

    #[test]
    fn a_wait_is_told_once() {
        use News::*;
        assert_eq!(waits_news(None, Some(Approval)), Some(Approval));
        assert_eq!(waits_news(Some(Approval), Some(Approval)), None, "a second request while one waits");
        assert_eq!(waits_news(Some(Approval), Some(Input)), Some(Input), "leave given, questions left");
        assert_eq!(waits_news(Some(Approval), None), None);
        assert_eq!(waits_news(None, None), None);
    }

    #[test]
    fn a_turns_end_is_news_when_the_thread_stands_still() {
        assert_eq!(ended_news(Ended::Done, false, false), Some(News::Completed));
        assert_eq!(ended_news(Ended::Done, true, false), None, "the queue goes on");
        assert_eq!(ended_news(Ended::Failed, false, false), Some(News::Failed));
        assert_eq!(ended_news(Ended::Failed, true, true), Some(News::Limited));
        assert_eq!(ended_news(Ended::Stopped, false, false), None);
    }
}
