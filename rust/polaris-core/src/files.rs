//! The files of a project: what is in a folder, a search by name, and what is in a file.

use crate::attachment::percent_decode;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

/// The files under `dir`, by their paths from there. Walks and skips like [`search`].
pub fn under(dir: &Path, budget: usize) -> Vec<PathBuf> {
    let mut out = vec![];
    walk(dir, budget, |_, path, is_dir| {
        if !is_dir {
            out.extend(path.strip_prefix(dir).map(Path::to_owned));
        }
    });
    out.sort();
    out
}

/// The file of this name somewhere under `dir`: the one nearest to it, or the only one whose name
/// is the same but for the case of its letters. Walks and skips like [`search`].
pub fn by_name(dir: &Path, name: &str, budget: usize) -> Option<PathBuf> {
    let folded = name.to_lowercase();
    let mut found: Vec<(bool, PathBuf)> = vec![];
    walk(dir, budget, |other, path, is_dir| {
        if !is_dir && other.to_lowercase() == folded {
            found.push((other == name, path.to_owned()));
        }
    });
    let near = |path: &PathBuf| (path.components().count(), path.as_os_str().len());
    let same = found.iter().filter(|(same, _)| *same).map(|(_, path)| path).min_by_key(|path| near(path)).cloned();
    same.or_else(|| if found.len() == 1 { found.pop().map(|(_, path)| path) } else { None })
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

/// As much of a file as is read to be shown.
pub const SHOWN: usize = 1 << 20;

/// The text of a file, as far as it is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Content {
    pub text: String,
    /// How large the whole file is.
    pub bytes: u64,
    /// There is more in it than [`SHOWN`].
    pub cut: bool,
    /// What stands before the text in the file: nothing, or [`MARK`]. `None`: the text is not all
    /// that is there, letter by letter, so another one cannot take its place.
    pub start: Option<&'static str>,
}

/// What some programs begin a text with, to say how it is written.
pub const MARK: &str = "\u{feff}";

/// Why the text of a file is not shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    Gone,
    /// A folder, a pipe, a device.
    NotAFile,
    /// It is in a folder by its name, but leads out of it.
    Outside,
    /// It has no text in it. How large it is.
    Binary(u64),
    Failed(String),
}

impl From<std::io::Error> for Unread {
    fn from(e: std::io::Error) -> Unread {
        if e.kind() == std::io::ErrorKind::NotFound { Unread::Gone } else { Unread::Failed(e.to_string()) }
    }
}

/// At most the first `most` bytes of a file, and how large it is. What has a name in `root` has to
/// be in there once all links are followed; a file elsewhere, such as a report that an agent wrote
/// to a temporary folder, is read as it is.
pub fn bytes(path: &Path, root: &Path, most: usize) -> Result<(Vec<u8>, u64), Unread> {
    if path.starts_with(root) && !path.canonicalize()?.starts_with(root.canonicalize()?) {
        return Err(Unread::Outside);
    }
    // Asked before it is opened: that would wait for somebody to write into a pipe.
    let about = std::fs::metadata(path)?;
    if !about.is_file() {
        return Err(Unread::NotAFile);
    }
    let mut held = vec![];
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(path)?, most as u64), &mut held)?;
    let size = about.len().max(held.len() as u64);
    Ok((held, size))
}

/// Reads the text of a file to show it ([`bytes`]).
pub fn read(path: &Path, root: &Path) -> Result<Content, Unread> {
    let (mut held, bytes) = self::bytes(path, root, SHOWN + 1)?;
    let cut = held.len() > SHOWN;
    held.truncate(SHOWN);
    if cut {
        held.truncate(whole(&held));
    }
    if held.contains(&0) {
        return Err(Unread::Binary(bytes));
    }
    let text = String::from_utf8_lossy(&held);
    let (start, words) = text.strip_prefix(MARK).map_or(("", &*text), |rest| (MARK, rest));
    // (It is borrowed as long as every letter in it could be read.)
    let exact = !cut && matches!(text, Cow::Borrowed(_));
    Ok(Content { text: words.to_owned(), bytes, cut, start: exact.then_some(start) })
}

/// What became of a file that was to be saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Saved {
    Done,
    /// Something else is in it by now than what was edited: nothing was written.
    Changed,
    Failed(String),
}

/// Writes what was edited into a file that held `before`. With `anyway`, also over something else
/// that is in it by now.
pub fn save(path: &Path, before: &str, text: &str, anyway: bool) -> Saved {
    // One after the other: what is written last is what was edited last.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock();
    if !anyway {
        match std::fs::read_to_string(path) {
            // Whoever changed it had the same idea.
            Ok(now) if now == text => return Saved::Done,
            Ok(now) if now == before => {}
            _ => return Saved::Changed,
        }
    }
    std::fs::write(path, text).map_or_else(|why| Saved::Failed(why.to_string()), |()| Saved::Done)
}

/// Where the last letter that is all there ends.
fn whole(text: &[u8]) -> usize {
    let len = text.len();
    for back in 1..=len.min(3) {
        let letter = match text[len - back] {
            // In the middle of one.
            0x80..=0xbf => continue,
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xff => 4,
            _ => 1,
        };
        return if letter > back { len - back } else { len };
    }
    len
}

/// The file on this computer that a link in a text leads to: by a file URL, by its path, or by its
/// path from `folder` on.
pub fn linked(link: &str, folder: Option<&Path>) -> Option<PathBuf> {
    let url = link.strip_prefix("file://").map(|rest| rest.strip_prefix("localhost").unwrap_or(rest));
    // A single letter is a drive of Windows.
    let elsewhere = |(scheme, _): (&str, &str)| scheme.len() > 1 && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
    if url.is_none() && link.split_once(':').is_some_and(elsewhere) {
        return None;
    }
    let named = url.unwrap_or(link);
    let bare = named.split(['?', '#']).next().unwrap_or(named);
    [named.to_owned(), percent_decode(named), percent_decode(bare)].into_iter().find_map(|name| {
        // In a URL the drive is behind a slash: "/C:/pictures/a.png".
        let name = name.strip_prefix('/').filter(|rest| rest.as_bytes().get(1) == Some(&b':')).unwrap_or(&name);
        let path = folder.map_or_else(|| PathBuf::from(name), |folder| folder.join(name));
        (path.is_absolute() && here(&path, folder) && path.is_file()).then_some(path)
    })
}

/// Whether a path stays on this computer, or on the one that `folder` is on. Only to ask whether
/// there is a file at `\\server\share` would sign in to that server.
pub(crate) fn here(path: &Path, folder: Option<&Path>) -> bool {
    use std::path::{Component, Prefix};
    let drive = |path: &Path| path.components().next().filter(|c| matches!(c, Component::Prefix(p) if !matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))).map(|c| c.as_os_str().to_owned());
    drive(path).is_none_or(|server| folder.and_then(drive) == Some(server))
}

/// Files that would start a program when opened with the default app:
/// desktop launchers, Windows programs and scripts, and anything executable.
pub fn launches_something(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let launches = ["desktop", "exe", "bat", "cmd", "com", "msi", "ps1", "vbs", "app", "command", "appimage", "sh", "jar"].contains(&ext.as_str());
    #[cfg(unix)]
    let launches = launches || {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    launches
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_leads_to_a_file_on_this_computer() {
        let dir = std::env::temp_dir().join(format!("polaris-linked-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("docs/img")).unwrap();
        let (map, odd) = (dir.join("docs/img/a map.png"), dir.join("docs/100%25.png"));
        std::fs::write(&map, "").unwrap();
        std::fs::write(&odd, "").unwrap();
        let docs = dir.join("docs");
        let from_docs = |link: &str| linked(link, Some(&docs)).map(|path| path.canonicalize().unwrap());
        let is = |path: &Path| Some(path.canonicalize().unwrap());
        for link in ["img/a map.png", "img/a%20map.png", "./img/a%20map.png?raw=true#top", "../docs/img/a map.png"] {
            assert_eq!(from_docs(link), is(&map), "{link}");
        }
        assert_eq!(from_docs("100%25.png"), is(&odd), "it is called that");
        // By the whole path a folder is not needed.
        let whole = map.to_string_lossy();
        assert_eq!(linked(&whole, None), Some(map.clone()));
        assert_eq!(linked(&crate::platform::file_uri(&map).replace("%5C", "/").replace("%3A", ":").replace("file://C", "file:///C"), None).map(|p| p.canonicalize().unwrap()), is(&map));
        assert_eq!(linked("img/a map.png", None), None);
        for link in ["https://example.com/img/a.png", "data:image/png;base64,AAAA", "mailto:a@b.c", "img", "img/none.png", "file://img/a map.png/x"] {
            assert_eq!(from_docs(link), None, "{link}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn no_other_computer_is_asked_for_a_file() {
        let share = Path::new(r"\\server\share\project");
        for path in [r"\\server\share\a.png", "//server/share/a.png", r"\\?\UNC\server\share\a.png", r"\\?\GLOBALROOT\Device\Mup\server\share\a.png", r"\\.\pipe\a"] {
            assert!(!here(Path::new(path), None) && !here(Path::new(path), Some(Path::new(r"C:\project"))), "{path}");
        }
        assert!([r"C:\a.png", r"\\?\C:\a.png", r"\a.png", "a.png"].iter().all(|path| here(Path::new(path), None)));
        // The project is there itself.
        assert!(here(&share.join("a.png"), Some(share)) && !here(Path::new(r"\\other\share\a.png"), Some(share)));
    }

    #[test]
    fn a_file_is_read_as_far_as_it_is_shown() {
        let dir = std::env::temp_dir().join(format!("polaris-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("project/src")).unwrap();
        let project = dir.join("project");
        let read_of = |name: &str, bytes: &[u8]| {
            std::fs::write(project.join(name), bytes).unwrap();
            read(&project.join(name), &project)
        };
        let text = |text: &str, bytes: u64, start: Option<&'static str>| Ok(Content { text: text.into(), bytes, cut: false, start });
        assert_eq!(read_of("empty", b""), text("", 0, Some("")));
        assert_eq!(read_of("a.txt", "\u{feff}caf\u{e9}\r\n".as_bytes()), text("caf\u{e9}\r\n", 10, Some(MARK)), "without the mark in front");
        assert_eq!(read_of("latin", b"caf\xe9 ol\xe9"), text("caf\u{fffd} ol\u{fffd}", 8, None), "what is no letter is shown as one that is not known");
        assert_eq!(read_of("image", b"\x89PNG\x00"), Err(Unread::Binary(5)));
        // A letter that the end of the first part cuts in two is left out.
        let long = "a".repeat(SHOWN - 1) + "\u{e9} and so on";
        let shown = read_of("long", long.as_bytes()).unwrap();
        assert_eq!((shown.text.len(), shown.bytes, shown.cut, shown.start), (SHOWN - 1, long.len() as u64, true, None));
        assert!(!read_of("just", &vec![b'a'; SHOWN]).unwrap().cut);
        assert_eq!(read(&project.join("src"), &project), Err(Unread::NotAFile));
        assert_eq!(read(&project.join("not-there"), &project), Err(Unread::Gone));
        assert_eq!(bytes(&project.join("image"), &project, 4), Ok((b"\x89PNG".to_vec(), 5)), "a picture, as far as wanted");
        // Elsewhere, by its own name.
        std::fs::write(dir.join("report"), "done").unwrap();
        assert_eq!(read(&dir.join("report"), &project), text("done", 4, Some("")));
        assert_eq!(read(&project.join("../report"), &project), Err(Unread::Outside), "but not by a name inside");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("report"), project.join("link")).unwrap();
            assert_eq!(read(&project.join("link"), &project), Err(Unread::Outside));
            std::os::unix::fs::symlink(project.join("a.txt"), project.join("inside")).unwrap();
            assert!(read(&project.join("inside"), &project).is_ok());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_text_is_cut_between_letters() {
        for (text, end) in [("abc", 3), ("ab\u{e9}", 4), ("a\u{20ac}", 4), ("\u{1f980}", 4), ("", 0)] {
            assert_eq!(whole(text.as_bytes()), end, "{text}");
        }
        assert_eq!(whole("a\u{20ac}".as_bytes().split_at(3).0), 1);
        assert_eq!(whole("ab\u{1f980}".as_bytes().split_at(5).0), 2);
        assert_eq!(whole("ab\u{1f980}".as_bytes().split_at(3).0), 2);
        assert_eq!(whole(&[0x80, 0x80, 0x80, 0x80]), 4, "no letter at all");
    }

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
