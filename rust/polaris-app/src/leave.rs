//! The end of the program.

use std::time::Duration;

/// How long the program may go on without its window.
const LIMIT: Duration = Duration::from_secs(5);

/// Ends the program soon after `wait`, whatever still runs in it. Once the window is gone, iced
/// waits for all that runs on the side, and a question to the system that gets no answer would
/// keep a program nobody sees alive: with its network port, and with its file, which an update
/// replaces. Everything there is to save has to be saved before.
pub fn for_certain(wait: Duration) {
    // A test that closes the window goes on.
    if !cfg!(test) {
        after(wait + LIMIT);
    }
}

fn after(wait: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        polaris_core::saving::all_written();
        std::process::exit(0);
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
