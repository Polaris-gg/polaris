//! Folder listings for the project panel's file tree.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// Folders first, then files, each by name without case. `.git` is left out.
/// An unreadable folder lists as empty.
pub fn list_dir(dir: &Path) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Entry> = read
        .flatten()
        .filter(|e| e.file_name() != ".git")
        .map(|e| {
            // Follow symlinks for the folder test, so a linked folder opens like one.
            let is_dir = std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir());
            Entry { name: e.file_name().to_string_lossy().into_owned(), path: e.path(), is_dir }
        })
        .collect();
    out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    out
}

/// Folders a search never walks into: version control, dependencies and build output.
const SKIP: &[&str] = &[".git", "node_modules", "target", ".venv", "venv", "__pycache__", "dist", "build", ".next", ".cache"];

/// Walks `dir` level by level, at most `budget` entries, and hands each one's name, path and
/// whether it is a folder to `each`. Skips the folders in `SKIP`.
fn walk(dir: &Path, budget: usize, mut each: impl FnMut(&str, &Path, bool)) {
    let (mut seen, mut queue) = (0usize, std::collections::VecDeque::from([dir.to_path_buf()]));
    while let Some(d) = queue.pop_front() {
        let Ok(read) = std::fs::read_dir(&d) else { continue };
        for e in read.flatten() {
            seen += 1;
            if seen > budget {
                return;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            // No following links here: a link to a parent folder would loop.
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if is_dir && SKIP.contains(&name.as_str()) {
                continue;
            }
            each(&name, &e.path(), is_dir);
            if is_dir {
                queue.push_back(e.path());
            }
        }
    }
}

/// Files and folders under `dir` whose name contains `query` (no case), as paths relative to
/// `dir`, shortest first, at most `limit`. Walks at most `budget` entries, so a huge folder
/// answers quickly, and skips the folders in `SKIP`.
pub fn search(dir: &Path, query: &str, limit: usize, budget: usize) -> Vec<String> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    walk(dir, budget, |name, path, _| {
        if name.to_lowercase().contains(&q) {
            out.push(path.strip_prefix(dir).unwrap_or(path).to_string_lossy().into_owned());
        }
    });
    out.sort_by_key(|p| (p.len(), p.to_lowercase()));
    out.truncate(limit);
    out
}

/// A file or folder a search found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// From the searched folder, with `/` between the names on every system.
    pub path: String,
    pub is_dir: bool,
}

/// A path with `/` between its names, whatever this system writes there.
fn slashed(path: &str) -> String {
    if std::path::MAIN_SEPARATOR == '/' { path.to_owned() } else { path.replace(std::path::MAIN_SEPARATOR, "/") }
}

/// What the composer lists after `@`: the files and folders under `dir` whose name contains
/// `query` (no case). A query with a `/` in it is read as a piece of the path. The name itself
/// leads, then names that start with the query, then the rest, each shortest first. Walks and
/// skips like [`search`].
pub fn find(dir: &Path, query: &str, limit: usize, budget: usize) -> Vec<Hit> {
    let q = slashed(query.trim()).to_lowercase();
    if q.is_empty() {
        return vec![];
    }
    let by_path = q.contains('/');
    let mut out: Vec<(u8, Hit)> = vec![];
    walk(dir, budget, |name, path, is_dir| {
        let rel = slashed(&path.strip_prefix(dir).unwrap_or(path).to_string_lossy());
        let held = if by_path { rel.to_lowercase() } else { name.to_lowercase() };
        let rank = match held.find(&q) {
            Some(0) if held.len() == q.len() => 0,
            Some(0) => 1,
            Some(_) => 2,
            None => return,
        };
        out.push((rank, Hit { path: rel, is_dir }));
    });
    out.sort_by_cached_key(|(rank, hit)| (*rank, hit.path.len(), hit.path.to_lowercase()));
    out.truncate(limit);
    out.into_iter().map(|(_, hit)| hit).collect()
}

/// Files that would start a program when opened with the default app:
/// desktop launchers, Windows programs and scripts, and anything executable.
pub fn launches_something(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ["desktop", "exe", "bat", "cmd", "com", "msi", "ps1", "vbs", "app", "command", "appimage", "sh", "jar"].contains(&ext.as_str()) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_first_and_no_git() {
        let dir = std::env::temp_dir().join(format!("polaris-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("b.txt"), "").unwrap();
        std::fs::write(dir.join("A.md"), "").unwrap();
        let names: Vec<String> = list_dir(&dir).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["src", "A.md", "b.txt"]);
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::write(dir.join("src/deep/main.rs"), "").unwrap();
        std::fs::create_dir_all(dir.join("node_modules/main")).unwrap();
        assert_eq!(search(&dir, "MAIN", 10, 1000), ["src/deep/main.rs"].map(|p| p.replace('/', std::path::MAIN_SEPARATOR_STR)), "skips dependencies, ignores case");
        assert_eq!(search(&dir, "", 10, 1000), Vec::<String>::new());
        assert!(search(&dir, "b", 10, 1).len() <= 1, "stops at the budget");
        std::fs::write(dir.join("src/mainly.rs"), "").unwrap();
        std::fs::create_dir_all(dir.join("docs/main")).unwrap();
        let found: Vec<(String, bool)> = find(&dir, "Main", 10, 1000).into_iter().map(|h| (h.path, h.is_dir)).collect();
        assert_eq!(found, [("docs/main".to_owned(), true), ("src/mainly.rs".to_owned(), false), ("src/deep/main.rs".to_owned(), false)], "the name itself, then what starts with it; slashes on every system");
        let found: Vec<String> = find(&dir, "src/de", 10, 1000).into_iter().map(|h| h.path).collect();
        assert_eq!(found, ["src/deep", "src/deep/main.rs"], "a query with a slash is a piece of the path");
        assert!(find(&dir, " ", 10, 1000).is_empty());
        assert!(launches_something(Path::new("x/run.desktop")));
        assert!(!launches_something(&dir.join("A.md")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
