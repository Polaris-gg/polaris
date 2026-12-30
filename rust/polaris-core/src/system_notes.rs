//! Telling of threads outside of the window, while it is not in use: the system's own
//! notifications, which open their thread when they are pressed, and how many there are on the icon
//! in the taskbar or the dock (the Electron app's `ThreadNotificationCoordinator.tsx` and
//! `notificationBadge.ts`). The system is asked on a thread of its own, as it may take its time.
//! What it does not have or refuses is left out.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use tokio::sync::oneshot;

/// Whose notifications these are.
#[derive(Clone, Copy)]
pub struct Origin {
    /// By this the system knows the app: the name of its entry in the menu on Linux.
    pub id: &'static str,
    pub name: &'static str,
    /// A PNG picture.
    pub icon: &'static [u8],
    /// The picture of a number for the icon in Windows' taskbar, `BADGE` dots square: red, green,
    /// blue and opacity.
    pub badge: fn(usize) -> Option<Vec<u8>>,
}

/// So large the pictures of numbers are.
pub const BADGE: u32 = 32;

/// Somebody pressed a thread's notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pressed {
    pub thread: String,
    /// With it a window may come to the front on Wayland.
    pub token: Option<String>,
}

enum Order {
    Show { thread: String, title: String, body: String },
    Clear(oneshot::Sender<()>),
}

/// Takes what is to be told. Nothing is told by the one there is at first.
#[derive(Default)]
pub struct Desk(Option<Sender<Order>>);

impl Desk {
    /// `window` is Windows' handle of the app's window.
    pub fn open(origin: Origin, window: u64, pressed: impl Fn(Pressed) + Send + 'static) -> Self {
        let (orders, inbox) = channel();
        let work = move || work(inbox, system::System::open(origin, window, Box::new(pressed)));
        let runs = std::thread::Builder::new().name("notifications".into()).spawn(work);
        Desk(runs.is_ok().then_some(orders))
    }

    pub fn is_open(&self) -> bool {
        self.0.is_some()
    }

    /// A thread has one notification: its latest.
    pub fn show(&self, thread: &str, title: &str, body: &str) {
        if let Some(orders) = &self.0 {
            let _ = orders.send(Order::Show { thread: thread.to_owned(), title: title.to_owned(), body: body.to_owned() });
        }
    }

    /// Takes all of them back. What comes back is ready when they are gone.
    pub fn clear(&self) -> oneshot::Receiver<()> {
        let (done, gone) = oneshot::channel();
        if let Some(orders) = &self.0 {
            let _ = orders.send(Order::Clear(done));
        }
        gone
    }
}

/// What a system can do for it.
trait Outside {
    fn show(&mut self, thread: &str, title: &str, body: &str) -> anyhow::Result<()>;
    fn clear(&mut self);
    /// The number on the icon, or none.
    fn count(&mut self, n: usize);
}

fn work(inbox: Receiver<Order>, mut system: impl Outside) {
    let mut told = BTreeSet::new();
    let mut complained = false;
    for order in inbox {
        match order {
            Order::Show { thread, title, body } => {
                if let Err(e) = system.show(&thread, &title, &body)
                    && !std::mem::replace(&mut complained, true)
                {
                    eprintln!("The system shows no notifications: {e:#}");
                }
                told.insert(thread);
                system.count(told.len());
            }
            Order::Clear(done) => {
                if !told.is_empty() {
                    told.clear();
                    system.clear();
                    system.count(0);
                }
                let _ = done.send(());
            }
        }
    }
}

/// The words as they are where `<` begins a mark.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn unmarked(words: &str) -> String {
    let mut out = String::with_capacity(words.len());
    for c in words.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(windows)]
mod system {
    use super::{BADGE, Origin, Outside, Pressed, unmarked};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};
    use windows::Win32::UI::WindowsAndMessaging::{CreateIcon, DestroyIcon};
    use windows::core::{HSTRING, Result};

    pub struct System {
        origin: Origin,
        id: HSTRING,
        window: HWND,
        pressed: Arc<Mutex<Box<dyn Fn(Pressed) + Send>>>,
        up: HashMap<String, ToastNotification>,
        taskbar: Option<ITaskbarList3>,
    }

    impl System {
        pub fn open(origin: Origin, window: u64, pressed: Box<dyn Fn(Pressed) + Send>) -> Self {
            // SAFETY: this thread has not asked for another way of it before.
            let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if std::env::var_os("POLARIS_NO_DESKTOP_ENTRY").is_none() {
                let _ = introduce(origin);
            }
            // SAFETY: the object is let go of on this thread, before it ends.
            let taskbar = unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).and_then(|bar| bar.HrInit().map(|()| bar)) }.ok();
            let window = HWND(window as usize as *mut _);
            System { origin, id: origin.id.into(), window, pressed: Arc::new(Mutex::new(pressed)), up: HashMap::new(), taskbar }
        }

        fn toast(&self, thread: &str, title: &str, body: &str) -> Result<ToastNotification> {
            let words = XmlDocument::new()?;
            words.LoadXml(&HSTRING::from(content(title, body)))?;
            let toast = ToastNotification::CreateToastNotification(&words)?;
            toast.SetTag(&tag(thread))?;
            toast.SetGroup(&self.id)?;
            toast.SetExpiresOnReboot(true)?;
            let (pressed, thread) = (self.pressed.clone(), thread.to_owned());
            toast.Activated(&TypedEventHandler::new(move |_, _| {
                (pressed.lock().unwrap())(Pressed { thread: thread.clone(), token: None });
                Ok(())
            }))?;
            Ok(toast)
        }
    }

    impl Outside for System {
        fn show(&mut self, thread: &str, title: &str, body: &str) -> anyhow::Result<()> {
            let toast = self.toast(thread, title, body)?;
            // One with the tag of another takes its place.
            ToastNotificationManager::CreateToastNotifierWithId(&self.id)?.Show(&toast)?;
            self.up.insert(thread.to_owned(), toast);
            Ok(())
        }

        fn clear(&mut self) {
            let notifier = ToastNotificationManager::CreateToastNotifierWithId(&self.id);
            let list = ToastNotificationManager::History();
            for (thread, toast) in self.up.drain() {
                // The one on the screen, and the one in the notification center.
                let _ = notifier.as_ref().map(|n| n.Hide(&toast));
                let _ = list.as_ref().map(|l| l.RemoveGroupedTagWithId(&tag(&thread), &self.id, &self.id));
            }
        }

        fn count(&mut self, n: usize) {
            let Some(taskbar) = &self.taskbar else { return };
            let picture = if n > 0 { (self.origin.badge)(n) } else { None };
            let words = if n > 0 { HSTRING::from(format!("{n} threads with new notifications")) } else { HSTRING::new() };
            let icon = picture.and_then(|rgba| icon(&rgba));
            // SAFETY: the icon is there until the taskbar has made its copy.
            unsafe {
                let _ = taskbar.SetOverlayIcon(self.window, icon.unwrap_or_default(), &words);
                if let Some(icon) = icon {
                    let _ = DestroyIcon(icon);
                }
            }
        }
    }

    /// The name of a thread's notification: at most 64 signs.
    fn tag(thread: &str) -> HSTRING {
        thread.chars().take(64).collect::<String>().into()
    }

    fn content(title: &str, body: &str) -> String {
        let (title, body) = (unmarked(title), unmarked(body));
        // Polaris plays its own sounds.
        format!(r#"<toast><visual><binding template="ToastGeneric"><text>{title}</text><text>{body}</text></binding></visual><audio silent="true"/></toast>"#)
    }

    fn icon(rgba: &[u8]) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
        let side = BADGE as usize;
        if rgba.len() != side * side * 4 {
            return None;
        }
        let bgra: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
        // A bit for each dot; the opacity counts instead.
        let mask = vec![0u8; side * side / 8];
        // SAFETY: both hold as much as a picture of this size takes.
        unsafe { CreateIcon(None, BADGE as i32, BADGE as i32, 1, 32, mask.as_ptr(), bgra.as_ptr()) }.ok()
    }

    /// Tells Windows the app's name and icon, which it shows over its notifications. It takes none
    /// from an app that it does not know.
    fn introduce(origin: Origin) -> anyhow::Result<()> {
        let icon = crate::store::home_dir().join("notifications.png");
        if std::fs::read(&icon).ok().as_deref() != Some(origin.icon) {
            crate::store::write_private(&icon, origin.icon)?;
        }
        let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{}", origin.id));
        for (name, value) in [("DisplayName", HSTRING::from(origin.name)), ("IconUri", HSTRING::from(icon.as_path()))] {
            // With the zero at its end.
            let bytes = (value.len() as u32 + 1) * 2;
            // SAFETY: the text is that long, and stays until this returns.
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &HSTRING::from(name), REG_SZ.0, Some(value.as_ptr().cast()), bytes) }.ok()?;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::Win32::System::Registry::RegDeleteTreeW;

        const TEST: Origin = Origin { id: "polaris-rust-test", name: "Polaris Test", icon: b"", badge: |_| None };

        #[test]
        fn words_are_not_taken_for_marks() {
            let words = XmlDocument::new().unwrap();
            words.LoadXml(&HSTRING::from(content("Thread completed", "Fix <b> & \"c\"\u{7}"))).unwrap();
            assert_eq!(words.InnerText().unwrap().to_string(), "Thread completedFix <b> & \"c\" ");
        }

        #[test]
        fn a_picture_becomes_an_icon() {
            let made = icon(&[200; (BADGE * BADGE * 4) as usize]).unwrap();
            // SAFETY: nobody else has it.
            unsafe { DestroyIcon(made) }.unwrap();
            assert!(icon(&[1, 2, 3]).is_none());
        }

        #[test]
        #[ignore = "shows notifications on the desktop"]
        fn windows_shows_them_and_takes_them_back() {
            let home = std::env::temp_dir().join(crate::model::new_id("polaris-test-notes"));
            crate::store::private_dir(&home).unwrap();
            // SAFETY: this test runs alone.
            unsafe {
                std::env::set_var("POLARIS_HOME", &home);
                std::env::remove_var("POLARIS_NO_DESKTOP_ENTRY");
            }
            let mut system = System::open(TEST, 0, Box::new(|_| {}));
            // How many Windows has of it, once that is `n`.
            let there = |n: u32| {
                let start = std::time::Instant::now();
                loop {
                    let has = ToastNotificationManager::History().and_then(|l| l.GetHistoryWithId(&TEST.id.into())).and_then(|l| l.Size());
                    if has.as_ref().is_ok_and(|has| *has == n) || start.elapsed().as_secs() >= 20 {
                        return has;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            };
            let mut go = || -> anyhow::Result<(u32, u32)> {
                system.show("one", "Thread completed", "Fix the flaky checkout test")?;
                system.show("two", "Approval needed", "Cache search results")?;
                system.show("one", "Input needed", "Fix the flaky checkout test")?;
                let shown = there(2)?;
                system.clear();
                Ok((shown, there(0)?))
            };
            let seen = go();
            // SAFETY: the key is this test's own.
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"Software\Classes\AppUserModelId\{}", TEST.id))) };
            let _ = std::fs::remove_dir_all(&home);
            assert_eq!(seen.unwrap(), (2, 0));
        }
    }
}

/// The desktop's notification service (https://specifications.freedesktop.org/notification-spec),
/// and the number as the docks take it that go by Unity's `LauncherEntry`.
#[cfg(target_os = "linux")]
mod system {
    use super::{Origin, Outside, Pressed, unmarked};
    use anyhow::Context;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::Value;

    const NAME: &str = "org.freedesktop.Notifications";
    const PATH: &str = "/org/freedesktop/Notifications";

    pub struct System {
        origin: Origin,
        bus: Option<Bus>,
        /// Which thread a notification is of.
        up: Arc<Mutex<HashMap<u32, String>>>,
    }

    struct Bus {
        connection: Connection,
        service: Proxy<'static>,
        /// The service takes marks in the text.
        marks: bool,
    }

    impl System {
        pub fn open(origin: Origin, _window: u64, pressed: Box<dyn Fn(Pressed) + Send>) -> Self {
            Self::on(Connection::session(), origin, pressed)
        }

        pub(super) fn on(connection: zbus::Result<Connection>, origin: Origin, pressed: Box<dyn Fn(Pressed) + Send>) -> Self {
            let up = Arc::<Mutex<HashMap<u32, String>>>::default();
            let bus = connection.ok().and_then(|connection| {
                let service = Proxy::new(&connection, NAME, PATH, NAME).ok()?;
                listen(&service, up.clone(), pressed);
                let can: Vec<String> = service.call("GetCapabilities", &()).unwrap_or_default();
                Some(Bus { connection, service, marks: can.iter().any(|c| c == "body-markup") })
            });
            System { origin, bus, up }
        }
    }

    impl Outside for System {
        fn show(&mut self, thread: &str, title: &str, body: &str) -> anyhow::Result<()> {
            let bus = self.bus.as_ref().context("there is no session bus")?;
            let body = if bus.marks { unmarked(body) } else { body.to_owned() };
            // Polaris plays its own sounds.
            let hints = HashMap::from([("desktop-entry", Value::new(self.origin.id)), ("suppress-sound", Value::new(true))]);
            let mut up = self.up.lock().unwrap();
            let old = up.iter().find(|(_, of)| *of == thread).map_or(0, |(id, _)| *id);
            let id: u32 = bus.service.call("Notify", &(self.origin.name, old, self.origin.id, title, body, vec!["default", "Open thread"], hints, -1i32))?;
            up.remove(&old);
            up.insert(id, thread.to_owned());
            Ok(())
        }

        fn clear(&mut self) {
            let ids: Vec<u32> = self.up.lock().unwrap().drain().map(|(id, _)| id).collect();
            for id in ids {
                let _ = self.bus.as_ref().map(|bus| bus.service.call::<_, _, ()>("CloseNotification", &id));
            }
        }

        fn count(&mut self, n: usize) {
            let Some(bus) = &self.bus else { return };
            let entry = format!("application://{}.desktop", self.origin.id);
            let news = HashMap::from([("count", Value::new(n as i64)), ("count-visible", Value::new(n > 0))]);
            let _ = bus.connection.emit_signal(None::<&str>, "/com/canonical/unity/launcherentry/1", "com.canonical.Unity.LauncherEntry", "Update", &(entry, news));
        }
    }

    /// Hears of presses, for as long as the bus is there.
    fn listen(service: &Proxy<'static>, up: Arc<Mutex<HashMap<u32, String>>>, pressed: Box<dyn Fn(Pressed) + Send>) {
        let Ok(signals) = service.receive_all_signals() else { return };
        std::thread::spawn(move || {
            // It comes before the press it is for.
            let mut token = None;
            for signal in signals {
                let Ok((id, word)) = signal.body().deserialize::<(u32, String)>() else { continue };
                match signal.header().member().map(|m| m.as_str()) {
                    Some("ActivationToken") => token = Some((id, word)),
                    Some("ActionInvoked") => {
                        let thread = up.lock().unwrap().get(&id).cloned();
                        let token = token.take().filter(|(of, _)| *of == id).map(|(_, token)| token);
                        if let Some(thread) = thread {
                            pressed(Pressed { thread, token });
                        }
                    }
                    _ => {}
                }
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::BufRead;
        use std::sync::mpsc::{Receiver, Sender, channel};
        use std::time::Duration;
        use zbus::blocking::connection::Builder;
        use zbus::object_server::SignalEmitter;
        use zbus::zvariant::OwnedValue;

        const TEST: Origin = Origin { id: "polaris-rust-test", name: "Polaris Test", icon: b"", badge: |_| None };

        /// What a stand-in for the desktop's service was asked.
        #[derive(Debug, PartialEq)]
        enum Asked {
            Show { old: u32, title: String, body: String, actions: Vec<String> },
            Close(u32),
        }

        struct Service(Mutex<Sender<Asked>>, Mutex<u32>);

        #[zbus::interface(name = "org.freedesktop.Notifications")]
        impl Service {
            fn get_capabilities(&self) -> Vec<String> {
                vec!["actions".into(), "body-markup".into()]
            }

            #[allow(clippy::too_many_arguments)]
            fn notify(&self, _app: String, old: u32, _icon: String, title: String, body: String, actions: Vec<String>, hints: HashMap<String, OwnedValue>, _stays: i32) -> u32 {
                assert!(hints.contains_key("desktop-entry") && hints.contains_key("suppress-sound"));
                self.0.lock().unwrap().send(Asked::Show { old, title, body, actions }).unwrap();
                let mut last = self.1.lock().unwrap();
                *last += u32::from(old == 0);
                if old == 0 { *last } else { old }
            }

            fn close_notification(&self, id: u32) {
                self.0.lock().unwrap().send(Asked::Close(id)).unwrap();
            }

            #[zbus(signal)]
            async fn activation_token(emitter: &SignalEmitter<'_>, id: u32, token: String) -> zbus::Result<()>;

            #[zbus(signal)]
            async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action: String) -> zbus::Result<()>;
        }

        fn next<T>(from: &Receiver<T>) -> T {
            from.recv_timeout(Duration::from_secs(20)).expect("nothing came")
        }

        #[test]
        fn the_desktop_shows_them_and_a_press_comes_back() {
            // A bus of its own, where there is one to start.
            let start = std::process::Command::new("dbus-daemon").args(["--session", "--nofork", "--nopidfile", "--print-address=1"]).stdout(std::process::Stdio::piped()).spawn();
            let Ok(mut daemon) = start else { return };
            let mut address = String::new();
            std::io::BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
            let address = address.trim();

            let (tell, asked) = channel();
            let desktop = Builder::address(address).unwrap().name(NAME).unwrap().serve_at(PATH, Service(Mutex::new(tell), Mutex::new(6))).unwrap().build().unwrap();
            let (press, presses) = channel();
            let mut system = System::on(Builder::address(address).unwrap().build(), TEST, Box::new(move |p| press.send(p).unwrap()));

            let actions = || vec!["default".to_owned(), "Open thread".to_owned()];
            system.show("one", "Thread completed", "Fix <b> & more").unwrap();
            assert_eq!(next(&asked), Asked::Show { old: 0, title: "Thread completed".into(), body: "Fix &lt;b&gt; &amp; more".into(), actions: actions() });
            system.show("two", "Input needed", "Two").unwrap();
            assert!(matches!(next(&asked), Asked::Show { old: 0, .. }));
            // The news of a thread takes the place of what was told of it before.
            system.show("one", "Approval needed", "Fix").unwrap();
            assert!(matches!(next(&asked), Asked::Show { old: 7, .. }));
            system.count(2);

            let say = |name: &str, id: u32, word: &str| desktop.emit_signal(None::<&str>, PATH, NAME, name, &(id, word)).unwrap();
            say("ActivationToken", 8, "for the front");
            say("ActionInvoked", 8, "default");
            assert_eq!(next(&presses), Pressed { thread: "two".into(), token: Some("for the front".into()) });
            say("ActionInvoked", 99, "default");
            say("ActionInvoked", 7, "default");
            assert_eq!(next(&presses), Pressed { thread: "one".into(), token: None });

            system.clear();
            let mut closed = [next(&asked), next(&asked)].map(|a| if let Asked::Close(id) = a { id } else { 0 });
            closed.sort();
            assert_eq!(closed, [7, 8]);
            let _ = daemon.kill();
            let _ = daemon.wait();
        }
    }
}

/// A press on one opens the program that sent it, which is not Polaris here: a notification of its
/// own takes an app that is signed.
#[cfg(target_os = "macos")]
mod system {
    use super::{Origin, Outside, Pressed};
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{MainThreadMarker, NSString};
    use std::ffi::c_void;

    pub struct System;

    impl System {
        pub fn open(_origin: Origin, _window: u64, _pressed: Box<dyn Fn(Pressed) + Send>) -> Self {
            System
        }
    }

    impl Outside for System {
        fn show(&mut self, _thread: &str, title: &str, body: &str) -> anyhow::Result<()> {
            let script = ["-e", "on run words", "-e", "display notification (item 2 of words) with title (item 1 of words)", "-e", "end run"];
            let done = crate::platform::cmd("osascript").args(script).args([title, body]).stdin(std::process::Stdio::null()).output()?;
            anyhow::ensure!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr).trim());
            Ok(())
        }

        fn clear(&mut self) {}

        fn count(&mut self, n: usize) {
            unsafe extern "C" {
                static _dispatch_main_q: c_void;
                fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
            }
            // SAFETY: the queue is the one of the main thread, and `label` takes the number for what it is.
            unsafe { dispatch_async_f(&raw const _dispatch_main_q, n as *mut c_void, label) };
        }
    }

    /// Puts the number on the dock's icon.
    extern "C" fn label(n: *mut c_void) {
        let Some(main) = MainThreadMarker::new() else { return };
        let words = Some(n as usize).filter(|n| *n > 0).map(|n| NSString::from_str(&n.to_string()));
        // SAFETY: this is the main thread, and the label may be left out.
        unsafe { NSApplication::sharedApplication(main).dockTile().setBadgeLabel(words.as_deref()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// Writes down what it was asked.
    #[derive(Clone, Default)]
    struct Wall(Arc<Mutex<Vec<String>>>);

    impl Wall {
        fn write(&self, words: String) {
            self.0.lock().unwrap().push(words);
        }
    }

    impl Outside for Wall {
        fn show(&mut self, thread: &str, title: &str, _body: &str) -> anyhow::Result<()> {
            self.write(format!("{thread}: {title}"));
            anyhow::bail!("nobody looks")
        }

        fn clear(&mut self) {
            self.write("clear".into());
        }

        fn count(&mut self, n: usize) {
            self.write(n.to_string());
        }
    }

    #[test]
    fn a_thread_counts_once_and_all_go_together() {
        let (orders, inbox) = channel();
        let (desk, wall) = (Desk(Some(orders)), Wall::default());
        let seen = wall.clone();
        let at_work = std::thread::spawn(move || work(inbox, wall));
        // Nothing is up yet.
        desk.clear().blocking_recv().unwrap();
        desk.show("one", "Approval needed", "Fix");
        desk.show("two", "Thread completed", "Cache");
        desk.show("one", "Thread completed", "Fix");
        desk.clear().blocking_recv().unwrap();
        desk.show("two", "Thread failed", "Cache");
        drop(desk);
        at_work.join().unwrap();
        assert_eq!(*seen.0.lock().unwrap(), ["one: Approval needed", "1", "two: Thread completed", "2", "one: Thread completed", "2", "clear", "0", "two: Thread failed", "1"]);
    }

    #[test]
    fn words_stay_words() {
        assert_eq!(unmarked("a <b> & \"c\"\n"), "a &lt;b&gt; &amp; \"c\" ");
    }
}
