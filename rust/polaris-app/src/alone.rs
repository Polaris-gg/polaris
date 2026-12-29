//! For tests with the whole app. It reads its folder from the environment, which all tests of a
//! program share. So such a test starts itself again as a process of its own, with folders of its
//! own and no agent on its path.

use std::path::PathBuf;

const FOLDER: &str = "POLARIS_TEST_ALONE";

/// Runs `test`, which is ignored otherwise, in a process of its own.
pub fn run(test: &str) {
    let dir = std::env::temp_dir().join(format!("polaris-{}-{}", test.replace("::", "-"), std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let run = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--ignored", "--nocapture"])
        .env(FOLDER, &dir)
        .env("POLARIS_HOME", dir.join("polaris"))
        .env("POLARIS_NO_DESKTOP_ENTRY", "1")
        .envs(["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA"].map(|k| (k, dir.join("home"))))
        .env("PATH", dir.join("home"))
        .output()
        .unwrap();
    let said = format!("{}\n{}", String::from_utf8_lossy(&run.stdout), String::from_utf8_lossy(&run.stderr));
    assert!(run.status.success() && said.contains("1 passed"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The folder of such a process. Without one, the test would use the state of whoever runs the
/// tests.
pub fn folder() -> Option<PathBuf> {
    std::env::var_os(FOLDER).map(PathBuf::from)
}
