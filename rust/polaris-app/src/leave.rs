//! The end of the program.

use std::time::Duration;

/// How long the program may go on without its window.
const LIMIT: Duration = Duration::from_secs(5);
/// The same for a Mac that waits for the end: iced's loop cannot be left then, so there is nothing
/// to wait for either.
const SOON: Duration = Duration::from_millis(500);

/// Ends the program soon after `wait`, whatever still runs in it. Once the window is gone, iced
/// waits for all that runs on the side, and a question to the system that gets no answer would
/// keep a program nobody sees alive: with its network port, and with its file, which an update
/// replaces. Everything there is to save has to be saved before.
pub fn for_certain(wait: Duration) {
    // A test that closes the window goes on.
    if !cfg!(test) {
        after(wait + if awaited() { SOON } else { LIMIT });
    }
}

/// Whether the system asked the program to quit and waits for its end: ⌘Q on a Mac, "Quit" in the
/// menu or the Dock, the end of the session. Other systems only close the window.
fn awaited() -> bool {
    #[cfg(target_os = "macos")]
    return winit::platform::macos::asked_to_quit();
    #[cfg(not(target_os = "macos"))]
    false
}

/// The window stays open, for something in it is not saved: whoever asked for the end of the
/// program is told so.
pub fn stays() {
    #[cfg(test)]
    STAYED.set(STAYED.get() + 1);
    #[cfg(target_os = "macos")]
    winit::platform::macos::stay();
}

#[cfg(test)]
thread_local! {
    /// How often the window stayed.
    pub static STAYED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn after(wait: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        polaris_core::saving::all_written();
        polaris_core::platform::end_now(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const ALONE: &str = "POLARIS_LEAVE_TEST";

    #[test]
    fn what_never_answers_does_not_keep_the_program_alive() {
        let start = Instant::now();
        let mut run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "leave::tests::alone", "--ignored"])
            .env(ALONE, "1")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let end = loop {
            match run.try_wait().unwrap() {
                Some(end) => break Some(end),
                None if start.elapsed() > Duration::from_secs(30) => break None,
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let _ = run.kill();
        assert!(end.expect("it is still there").success());
    }

    #[test]
    #[ignore = "what the test above starts: it ends its process"]
    fn alone() {
        if std::env::var_os(ALONE).is_none() {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.spawn_blocking(|| std::thread::sleep(Duration::from_secs(600)));
        after(Duration::from_millis(300));
        // As iced does once its window is gone.
        drop(runtime);
        panic!("the runtime did not wait");
    }
}
