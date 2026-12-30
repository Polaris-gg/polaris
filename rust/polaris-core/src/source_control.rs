//! Settings → Source Control (`SourceControlSettings.tsx`): what it keeps, and the programs that
//! Polaris uses for it, as they are on this computer.

use crate::pulls::Method;
use crate::writing::Writing;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceControl {
    /// Seconds from one look at the remote to the next. 0: only when something is done with it.
    pub fetch: u32,
    pub writing: Writing,
    /// The first part of the names of new worktrees' branches. It can be empty.
    pub prefix: String,
    /// How a pull request is merged where its repository leaves the choice.
    pub merge: Option<Method>,
}

impl Default for SourceControl {
    fn default() -> Self {
        Self { fetch: 60, writing: Writing::default(), prefix: "polaris".into(), merge: None }
    }
}

impl SourceControl {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// What was typed as a prefix, as a branch can be named: `Ann Lee/fix` is `Ann-Lee/fix`.
pub fn prefix_of(typed: &str) -> String {
    let part = |part: &str| {
        let words: Vec<&str> = part.split(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c))).filter(|w| !w.is_empty()).collect();
        let part = words.join("-").replace("..", ".");
        part.trim_matches(['.', '-']).trim_end_matches(".lock").to_owned()
    };
    typed.split('/').map(part).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/")
}

/// A program, its version, and who is signed in with it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tool {
    pub version: Option<String>,
    pub accounts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tools {
    pub git: Tool,
    /// GitHub's.
    pub gh: Tool,
    /// Forgejo's, which is for Gitea too.
    pub fj: Tool,
}

async fn ask(program: &str, args: &[&str]) -> Option<(String, bool)> {
    let program = crate::sandbox::find_in_path(program, &std::env::var("PATH").unwrap_or_default())?;
    crate::setup::output(&program, args).await
}

/// Asks the programs themselves. GitHub's asks its server whether the sign-in is still good.
pub async fn look() -> Tools {
    let version = async |program: &str| ask(program, &["--version"]).await.filter(|(_, well)| *well).map(|(said, _)| version_in(&said));
    let (git, gh, fj, signed) = tokio::join!(version("git"), version("gh"), version("fj"), ask("gh", &["auth", "status"]));
    let hosts = if fj.is_some() { crate::forgejo::known_hosts() } else { vec![] };
    Tools {
        git: Tool { version: git, accounts: vec![] },
        gh: Tool { version: gh, accounts: signed.map(|(said, _)| accounts_in(&said)).unwrap_or_default() },
        fj: Tool { version: fj, accounts: hosts },
    }
}

/// `git version 2.51.0.windows.1` → `2.51.0.windows.1`
fn version_in(said: &str) -> String {
    let line = said.lines().next().unwrap_or_default();
    line.split_whitespace().map(|w| w.trim_start_matches('v')).find(|w| w.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(line).to_owned()
}

/// Whose sign-ins work, in the words of `gh auth status`. Those of another server than GitHub's name
/// it.
fn accounts_in(said: &str) -> Vec<String> {
    let one = |line: &str| {
        let (host, rest) = line.split_once("Logged in to ")?.1.split_once(' ')?;
        let name = ["account ", "as "].iter().find_map(|word| rest.strip_prefix(word))?.split_whitespace().next()?;
        Some(if host == "github.com" { name.to_owned() } else { format!("{name} on {host}") })
    };
    said.lines().filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_typed_becomes_a_prefix() {
        let all = ["polaris", " Ann Lee / fix ", "/", "", "a//b/", "-x.", "ann:~^b", "a..b.lock"].map(prefix_of);
        assert_eq!(all, ["polaris", "Ann-Lee/fix", "", "", "a/b", "x", "ann-b", "a.b"]);
    }

    #[test]
    fn the_programs_say_who_is_signed_in() {
        assert_eq!(["git version 2.51.0.windows.1", "gh version 2.83.1 (2025-11-13)\nhttps://…", "fj v0.3.0", "odd"].map(version_in), ["2.51.0.windows.1", "2.83.1", "0.3.0", "odd"]);
        let said = "github.com\n  ✓ Logged in to github.com account ann (keyring)\n  - Active account: true\n  - Token: gho_****\n  X Failed to log in to github.com account old (keyring)\n\nghe.example.com\n  ✓ Logged in to ghe.example.com as ben (/home/ben/hosts.yml)\n";
        assert_eq!(accounts_in(said), ["ann", "ben on ghe.example.com"]);
        assert!(accounts_in("You are not logged into any GitHub hosts. To log in, run: gh auth login").is_empty());
    }

    #[test]
    fn settings_from_before_have_the_usual() {
        let old: SourceControl = serde_json::from_str(r#"{"merge":"squash"}"#).unwrap();
        assert_eq!(old, SourceControl { merge: Some(Method::Squash), ..SourceControl::default() });
        assert!(SourceControl::default().is_default());
    }
}
