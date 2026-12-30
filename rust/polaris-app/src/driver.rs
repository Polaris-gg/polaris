//! Where the graphics driver fails. wgpu ends the program then: at the start, when a window cannot
//! be drawn to, and later, when the driver is gone (it was updated, or it crashed). Polaris starts
//! again, and draws on the processor.

use anyhow::Context;
use polaris_core::{platform, update};
use std::path::Path;

/// What iced goes by.
const BACKEND: &str = "ICED_BACKEND";
/// Set for a Polaris that was started again.
const FAILED: &str = "POLARIS_DRIVER_FAILED";

/// Listens for it. What failed is said on the error output, as of any other fault.
pub fn watch() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        usual(panic);
        let theirs = is_the_drivers(panic.payload_as_str().unwrap_or_default(), panic.location().map_or("", |at| at.file()));
        // Not where somebody has said what is to draw, and so not a second time.
        if theirs && std::env::var_os(BACKEND).is_none() && again().is_ok() {
            // The way back through the window's own code is not open everywhere (macOS), and the
            // driver may not let go of a program that leaves in order.
            platform::end_now(1);
        }
    }));
}

/// Whether a fault comes from what talks to the driver. wgpu's own words name the place of its
/// caller.
fn is_the_drivers(said: &str, file: &str) -> bool {
    file.contains("wgpu") || said.starts_with("wgpu error")
}

fn again() -> anyhow::Result<()> {
    let program = platform::this_program().context("cannot tell where Polaris runs from")?;
    update::restart(&program, &[(BACKEND, Some("tiny-skia")), (FAILED, Some("1"))])
}

/// Whether this Polaris was started again because of it.
pub fn failed() -> bool {
    std::env::var_os(FAILED).is_some()
}

/// Starts a new Polaris, which tries the driver again.
pub fn restart(program: &Path) -> anyhow::Result<()> {
    let fresh: &[_] = if failed() { &[(BACKEND, None), (FAILED, None)] } else { &[] };
    update::restart(program, fresh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const ALONE: &str = "POLARIS_DRIVER_TEST";

    #[test]
    fn a_fault_of_the_driver_is_told_from_our_own() {
        assert!(is_the_drivers("wgpu error: Validation Error", "library/core/src/ops/function.rs"));
        assert!(is_the_drivers("Error in Surface::configure: Validation Error", "/home/runner/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/wgpu-27.0.1/src/backend/wgpu_core.rs"));
        assert!(is_the_drivers("Create surface: Hal", r"C:\Users\runner\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\iced_wgpu-0.14.0\src\window\compositor.rs"));
        assert!(!is_the_drivers("index out of bounds", "polaris-app/src/chat.rs"));
    }

    #[test]
    fn polaris_starts_again_without_the_driver() {
        let dir = std::env::temp_dir().join(format!("polaris-driver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut run = std::process::Command::new(std::env::current_exe().unwrap());
        run.args(["--exact", "driver::tests::alone", "--ignored"]).env(ALONE, &dir).env("POLARIS_HOME", &dir).env_remove(BACKEND);
        let first = run.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().unwrap();
        assert_eq!(first.code(), Some(1));
        let (start, back) = (Instant::now(), dir.join("back"));
        while !back.exists() && start.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(std::fs::read_to_string(&back).unwrap(), "tiny-skia");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "what the test above starts: it ends its process"]
    fn alone() {
        let Some(dir) = std::env::var_os(ALONE).map(std::path::PathBuf::from) else { return };
        if failed() {
            std::fs::write(dir.join("new"), std::env::var(BACKEND).unwrap()).unwrap();
            return std::fs::rename(dir.join("new"), dir.join("back")).unwrap();
        }
        watch();
        panic!("wgpu error: Validation Error");
    }
}
