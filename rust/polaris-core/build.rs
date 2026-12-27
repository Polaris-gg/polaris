//! Records the git commit Polaris is built from (`POLARIS_COMMIT`), for the
//! updater, and the commit of `main` that goes back to (`POLARIS_BASE`). An already set
//! `POLARIS_COMMIT` wins; outside a checkout both stay unset.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=POLARIS_COMMIT");
    println!("cargo:rerun-if-env-changed=POLARIS_BASE");
    let log = Path::new("../../.git/logs/HEAD");
    if log.exists() {
        println!("cargo:rerun-if-changed=../../.git/logs/HEAD");
    }
    if std::env::var_os("POLARIS_COMMIT").is_some() {
        return;
    }
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|c| c.len() >= 7)
    };
    if let Some(commit) = git(&["rev-parse", "HEAD"]) {
        println!("cargo:rustc-env=POLARIS_COMMIT={commit}");
    }
    if let Some(base) = git(&["merge-base", "HEAD", "origin/main"]) {
        println!("cargo:rustc-env=POLARIS_BASE={base}");
    }
}
