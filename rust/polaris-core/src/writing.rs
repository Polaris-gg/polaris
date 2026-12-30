//! How commit messages and the descriptions of pull requests are worded (`TextGenerationPresets.ts`),
//! and the template that a repository has for them (`PrTemplateDetection.ts`): what goes along with
//! the question to the agent that writes them.

use crate::pulls::git_sync;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    /// Like the repository's latest commits, and by what it tells agents.
    #[default]
    Repository,
    Conventional,
    /// By the user's own words.
    Custom,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Writing {
    pub style: Style,
    /// The user's own words for it.
    pub words: String,
    /// Descriptions follow the repository's template, if it has one.
    pub templates: bool,
}

impl Default for Writing {
    fn default() -> Self {
        Self { style: Style::default(), words: String::new(), templates: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Message,
    Description,
}

/// This much of a file goes along.
const FILE_MAX: usize = 8_000;

/// What the agent is told of the style. `claude`: Claude Code writes, which has a file of its own
/// for what a repository tells it. Blocking.
pub fn notes(dir: &Path, by: &Writing, what: What, claude: bool) -> String {
    let said = match (by.style, what) {
        (Style::Custom, _) => by.words.trim(),
        (Style::Conventional, What::Message) => "Use Conventional Commits for the first line. Prefer the narrowest accurate type, and include a scope only when it is obvious from the diff.",
        // The title is not the agent's to write.
        (Style::Conventional, What::Description) => "",
        (Style::Repository, What::Message) => "Follow the repository's established commit message style where the examples below show it.",
        (Style::Repository, What::Description) => "Follow the repository's established style for pull requests where the examples below show it.",
    };
    let mut out = if said.is_empty() { String::new() } else { format!("\nAdditional instructions:\n{said}\n") };
    if by.style == Style::Repository {
        let subjects = git_sync(dir, &["log", "-n", "20", "--no-merges", "--format=- %s"]).unwrap_or_default();
        if !subjects.is_empty() {
            out += &format!("\nRecent commit subjects from this repository:\n{subjects}\n");
        }
        for name in ["AGENTS.md"].into_iter().chain(claude.then_some("CLAUDE.md")) {
            if let Some(words) = own_file(dir, name) {
                out += &format!("\nThe repository's {name}:\n{words}\n");
            }
        }
    }
    out
}

/// A file of the folder's, unless it is a link that leads out of it.
fn own_file(dir: &Path, name: &str) -> Option<String> {
    let path = dir.join(name).canonicalize().ok()?;
    if !path.starts_with(dir.canonicalize().ok()?) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    cut(&String::from_utf8_lossy(&bytes))
}

fn cut(words: &str) -> Option<String> {
    let words = words.trim();
    let end = words.floor_char_boundary(FILE_MAX);
    (!words.is_empty()).then(|| if end < words.len() { format!("{}\n[cut here]", &words[..end]) } else { words.to_owned() })
}

/// The repository's template for descriptions, as the branch `base` has it. Blocking.
pub fn template(dir: &Path, base: &str) -> Option<String> {
    const NAME: &str = "pull_request_template";
    let places = [".github", "docs", "pull_request_template.md", "PULL_REQUEST_TEMPLATE.md", NAME, "PULL_REQUEST_TEMPLATE"];
    let list = git_sync(dir, &[&["ls-tree", "-r", "-z", "--full-tree", base, "--"], places.as_slice()].concat())?;
    // Files, not links: `100644 blob 1234abcd<tab>docs/notes.md`.
    let files = list.split('\0').filter_map(|line| line.split_once('\t')).filter(|(about, _)| about.starts_with("100"));
    let files: Vec<(&str, &str)> = files.filter_map(|(about, path)| Some((about.rsplit(' ').next()?, path))).collect();
    let folders = [".github/", "", "docs/"];
    // The rest of a path in a folder, told by its parts without regard to case.
    let inside = |path: &str, folder: &str| path.strip_prefix(folder).map(|rest| rest.to_ascii_lowercase());
    let single = folders.iter().find_map(|folder| files.iter().find(|(_, path)| inside(path, folder).is_some_and(|rest| rest == format!("{NAME}.md"))));
    // A folder of several is for picking one by hand.
    let only = || {
        folders.iter().find_map(|folder| {
            let is = |rest: String| rest.strip_prefix(NAME).and_then(|r| r.strip_prefix('/')).is_some_and(|name| name.ends_with(".md") && !name.contains('/'));
            let mut there = files.iter().filter(|(_, path)| inside(path, folder).is_some_and(is));
            there.next().filter(|_| there.next().is_none())
        })
    };
    cut(&git_sync(dir, &["cat-file", "blob", single.or_else(only)?.0])?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Repo(PathBuf);

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Repo {
        fn new() -> Repo {
            let dir = std::env::temp_dir().join(crate::model::new_id("polaris-writing"));
            std::fs::create_dir_all(&dir).unwrap();
            let repo = Repo(dir);
            repo.git(&["init", "-q", "-b", "main"]);
            repo
        }

        fn git(&self, args: &[&str]) {
            assert!(crate::platform::cmd("git").arg("-C").arg(&self.0).args(["-c", "user.name=T", "-c", "user.email=t@example.com"]).args(args).status().unwrap().success(), "{args:?}");
        }

        /// Commits the files, and says which template it finds.
        fn with(&self, files: &[(&str, &str)]) -> Option<String> {
            for (path, words) in files {
                std::fs::create_dir_all(self.0.join(path).parent().unwrap()).unwrap();
                std::fs::write(self.0.join(path), words).unwrap();
            }
            self.git(&["add", "."]);
            self.git(&["commit", "-q", "-m", "docs: say how"]);
            template(&self.0, "main")
        }
    }

    #[test]
    fn the_agent_is_told_the_style() {
        let repo = Repo::new();
        let by = |style| Writing { style, words: " Rhyme. ".into(), ..Writing::default() };
        let says = |by: &Writing, what, claude| notes(&repo.0, by, what, claude);
        assert!(!says(&by(Style::Repository), What::Message, false).contains("Recent commit"), "there is no commit yet");
        repo.with(&[("AGENTS.md", "Commits begin with a verb.\n"), ("CLAUDE.md", &format!("Read {}", "é".repeat(FILE_MAX)))]);
        let (codex, claude) = (says(&by(Style::Repository), What::Message, false), says(&by(Style::Repository), What::Description, true));
        assert!(codex.contains("- docs: say how\n") && codex.contains("AGENTS.md:\nCommits begin with a verb.\n") && !codex.contains("CLAUDE.md"));
        assert!(claude.contains("CLAUDE.md:\nRead é") && claude.trim_end().ends_with("[cut here]"));
        assert!(says(&by(Style::Conventional), What::Message, false).contains("Conventional Commits"));
        assert_eq!(says(&by(Style::Conventional), What::Description, true), "");
        assert_eq!(says(&by(Style::Custom), What::Message, true), "\nAdditional instructions:\nRhyme.\n");
        assert_eq!(says(&Writing { style: Style::Custom, ..Writing::default() }, What::Message, true), "");
        // What is saved by a later version does not keep the rest from being read.
        assert_eq!(serde_json::from_str::<Writing>("{}").unwrap(), Writing::default());
    }

    #[test]
    fn the_template_is_the_one_that_counts() {
        let repo = Repo::new();
        assert_eq!(template(&repo.0, "main"), None, "nothing is committed");
        assert_eq!(repo.with(&[("docs/guide.md", "no")]), None);
        assert_eq!(repo.with(&[(".github/PULL_REQUEST_TEMPLATE/fix.md", "## Fix\n")]).as_deref(), Some("## Fix"));
        assert_eq!(repo.with(&[(".github/PULL_REQUEST_TEMPLATE/feature.md", "## New\n")]), None, "one of two is for the user to pick");
        assert_eq!(repo.with(&[("docs/pull_request_template.md", "in docs")]).as_deref(), Some("in docs"));
        assert_eq!(repo.with(&[("PULL_REQUEST_TEMPLATE.md", "at the top")]).as_deref(), Some("at the top"));
        assert_eq!(repo.with(&[(".github/pull_request_template.md", "## What\n<!-- why -->\n")]).as_deref(), Some("## What\n<!-- why -->"));
        // As the branch has it, not as it lies there.
        std::fs::write(repo.0.join(".github/pull_request_template.md"), "changed").unwrap();
        assert_eq!(template(&repo.0, "main").as_deref(), Some("## What\n<!-- why -->"));
    }
}
